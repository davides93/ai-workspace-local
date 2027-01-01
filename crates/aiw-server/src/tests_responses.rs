use super::tests_security::{req, send, LAN, LOOPBACK};
use super::*;
use aiw_engine::EngineOptions;
use aiw_runtimes::{ChatBackend, ChatDelta, ChatRequest, DeltaStream, TokenUsage};
use async_trait::async_trait;
use axum::body::Body;
use axum::http::Request as HttpRequest;
use futures::stream;
use std::sync::{Arc, Mutex};
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;

/// Recording backend that captures every [`ChatRequest`] and replays scripted delta sequences.
struct RecordingBackend {
    turns: Mutex<std::collections::VecDeque<Vec<ChatDelta>>>,
    requests: Arc<Mutex<Vec<ChatRequest>>>,
}

impl RecordingBackend {
    fn new(turns: Vec<Vec<ChatDelta>>, requests: Arc<Mutex<Vec<ChatRequest>>>) -> Self {
        Self { turns: Mutex::new(turns.into()), requests }
    }
}

#[async_trait]
impl ChatBackend for RecordingBackend {
    async fn list_models(&self) -> aiw_core::Result<Vec<String>> {
        Ok(vec!["scripted".into()])
    }

    async fn chat(&self, req: ChatRequest, _cancel: CancellationToken) -> aiw_core::Result<DeltaStream> {
        self.requests.lock().unwrap().push(req);
        let deltas = self
            .turns
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| vec![ChatDelta::Text("ok".into()), ChatDelta::Done { finish_reason: Some("stop".into()) }]);
        Ok(Box::pin(stream::iter(deltas.into_iter().map(Ok))))
    }
}

async fn make_app(
    data_dir: &std::path::Path,
    ws_dir: &std::path::Path,
    turns: Vec<Vec<ChatDelta>>,
) -> (Router, Engine, Arc<Mutex<Vec<ChatRequest>>>) {
    let e = Engine::new(EngineOptions {
        data_dir: Some(data_dir.into()),
        workspace_root: Some(ws_dir.into()),
        mode: "daemon".into(),
        offline: true,
        ..Default::default()
    })
    .await
    .unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    e.register_native_runtime("llama-embedded", Arc::new(RecordingBackend::new(turns, seen.clone())));
    e.save_profile(InferenceProfile {
        id: "default".into(),
        name: "Default".into(),
        description: None,
        runtime_id: "llama-embedded".into(),
        model: "scripted".into(),
        params: Default::default(),
    })
    .unwrap();
    (router(e.clone(), None), e, seen)
}

async fn raw_post(app: Router, path: &str, body: Value) -> (StatusCode, String, String) {
    let req = HttpRequest::builder()
        .method("POST")
        .uri(path)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let res = app.oneshot(req).await.unwrap();
    let status = res.status();
    let content_type = res.headers().get(axum::http::header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
    let bytes = axum::body::to_bytes(res.into_body(), usize::MAX).await.unwrap();
    (status, content_type, String::from_utf8_lossy(&bytes).into_owned())
}

fn parse_sse(raw: &str) -> Vec<(String, Value)> {
    let mut events = Vec::new();
    for block in raw.split("\n\n") {
        let mut ev = String::new();
        let mut data = String::new();
        for line in block.lines() {
            if let Some(rest) = line.strip_prefix("event:") {
                ev = rest.trim().to_string();
            } else if let Some(rest) = line.strip_prefix("data:") {
                data.push_str(rest.trim());
            }
        }
        if !ev.is_empty() && !data.is_empty() {
            events.push((ev, serde_json::from_str(&data).unwrap()));
        }
    }
    events
}

#[tokio::test]
async fn non_streaming_string_and_structured_input_and_get_delete() {
    let data = tempfile::tempdir().unwrap();
    let ws = tempfile::tempdir().unwrap();
    let (app, _e, seen) = make_app(
        data.path(),
        ws.path(),
        vec![
            vec![
                ChatDelta::Reasoning("step 1".into()),
                ChatDelta::Text("Ciao!".into()),
                ChatDelta::Usage(TokenUsage { prompt_tokens: 11, completion_tokens: 7, ..Default::default() }),
                ChatDelta::Done { finish_reason: Some("stop".into()) },
            ],
            vec![
                ChatDelta::ToolCall {
                    index: 0,
                    id: Some("call_weather".into()),
                    name: Some("get_weather".into()),
                    arguments: "{\"city\":\"Rome\"}".into(),
                },
                ChatDelta::Done { finish_reason: Some("tool_calls".into()) },
            ],
        ],
    )
    .await;

    // 1. String input with instructions & reasoning.effort.
    let (st, out) = dispatch(
        app.clone(),
        "POST",
        "/v1/responses",
        Some(json!({
            "model": "default",
            "instructions": "Rispondi in italiano",
            "reasoning": {"effort": "medium"},
            "input": "Saluta"
        })),
    )
    .await;
    assert_eq!(st, 200, "{out}");
    let resp_id = out["id"].as_str().unwrap().to_string();
    assert!(resp_id.starts_with("resp_"), "id should use resp_ prefix: {resp_id}");
    assert_eq!(out["object"], "response");
    assert_eq!(out["status"], "completed");
    assert_eq!(out["output_text"], "Ciao!");
    assert_eq!(out["usage"]["input_tokens"], 11);
    assert_eq!(out["usage"]["output_tokens"], 7);
    assert_eq!(out["usage"]["total_tokens"], 18);
    assert_eq!(out["output"].as_array().unwrap().len(), 2);
    assert_eq!(out["output"][0]["type"], "reasoning");
    assert_eq!(out["output"][1]["type"], "message");

    // 2. GET /v1/responses/{id} returns the stored response.
    let (st, got) = dispatch(app.clone(), "GET", &format!("/v1/responses/{resp_id}"), None).await;
    assert_eq!(st, 200, "{got}");
    assert_eq!(got["id"], resp_id);
    assert_eq!(got["output_text"], "Ciao!");

    // 3. Structured item input with tools returns function_call output.
    let (st, out2) = dispatch(
        app.clone(),
        "POST",
        "/v1/responses",
        Some(json!({
            "model": "default",
            "tools": [{"type": "function", "name": "get_weather", "description": "Weather", "parameters": {"type": "object"}}],
            "input": [{"type": "message", "role": "user", "content": [{"type": "input_text", "text": "Meteo a Roma?"}]}]
        })),
    )
    .await;
    assert_eq!(st, 200, "{out2}");
    assert_eq!(out2["output"][0]["type"], "function_call");
    assert_eq!(out2["output"][0]["call_id"], "call_weather");
    assert_eq!(out2["output"][0]["name"], "get_weather");

    // Verify captured ChatRequest had thinking enabled for turn 1.
    {
        let reqs = seen.lock().unwrap();
        assert_eq!(reqs.len(), 2);
        assert!(reqs[0].thinking.unwrap().enabled);
        assert_eq!(reqs[0].messages[0].role, "system");
        assert_eq!(reqs[0].messages[0].text(), "Rispondi in italiano");
    }

    // 4. DELETE /v1/responses/{id} removes the response; subsequent GET returns 404.
    let (st, del) = dispatch(app.clone(), "DELETE", &format!("/v1/responses/{resp_id}"), None).await;
    assert_eq!(st, 200, "{del}");
    assert_eq!(del["deleted"], true);
    let (st, _) = dispatch(app, "GET", &format!("/v1/responses/{resp_id}"), None).await;
    assert_eq!(st, 404);
}

#[tokio::test]
async fn streaming_emits_ordered_sse_lifecycle_events() {
    let data = tempfile::tempdir().unwrap();
    let ws = tempfile::tempdir().unwrap();
    let (app, _e, _seen) = make_app(
        data.path(),
        ws.path(),
        vec![vec![
            ChatDelta::Reasoning("thinking".into()),
            ChatDelta::Text("Hello ".into()),
            ChatDelta::Text("stream".into()),
            ChatDelta::ToolCall { index: 0, id: Some("call_1".into()), name: Some("ping".into()), arguments: "{\"x\":1}".into() },
            ChatDelta::Usage(TokenUsage { prompt_tokens: 8, completion_tokens: 12, ..Default::default() }),
            ChatDelta::Done { finish_reason: Some("tool_calls".into()) },
        ]],
    )
    .await;

    let (st, ct, raw) = raw_post(app.clone(), "/v1/responses", json!({"model": "default", "input": "hi", "stream": true})).await;
    assert_eq!(st, StatusCode::OK, "{raw}");
    assert!(ct.contains("text/event-stream"), "unexpected content-type: {ct}");

    let events = parse_sse(&raw);
    let names: Vec<&str> = events.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names.first().copied(), Some("response.created"));
    assert_eq!(names.get(1).copied(), Some("response.in_progress"));
    assert!(names.contains(&"response.output_item.added"));
    assert!(names.contains(&"response.content_part.added"));
    assert!(names.contains(&"response.reasoning_text.delta"));
    assert!(names.contains(&"response.output_text.delta"));
    assert!(names.contains(&"response.function_call_arguments.delta"));
    assert!(names.contains(&"response.output_item.done"));
    assert_eq!(names.last().copied(), Some("response.completed"));

    // The completed streamed response should also be persisted by default (store: true).
    let completed = &events.last().unwrap().1["response"];
    let resp_id = completed["id"].as_str().unwrap();
    assert_eq!(completed["output_text"], "Hello stream");
    let (st, got) = dispatch(app, "GET", &format!("/v1/responses/{resp_id}"), None).await;
    assert_eq!(st, 200, "{got}");
    assert_eq!(got["output_text"], "Hello stream");
}

#[tokio::test]
async fn previous_response_id_reconstructs_context_across_restart() {
    let data = tempfile::tempdir().unwrap();
    let ws = tempfile::tempdir().unwrap();

    // First server instance: turn 1 produces a tool call.
    let resp1_id = {
        let (app, _e, _seen) = make_app(
            data.path(),
            ws.path(),
            vec![vec![
                ChatDelta::ToolCall {
                    index: 0,
                    id: Some("call_42".into()),
                    name: Some("lookup".into()),
                    arguments: "{\"k\":\"v\"}".into(),
                },
                ChatDelta::Done { finish_reason: Some("tool_calls".into()) },
            ]],
        )
        .await;
        let (st, out) = dispatch(app, "POST", "/v1/responses", Some(json!({"model": "default", "input": "Find value of k"}))).await;
        assert_eq!(st, 200, "{out}");
        out["id"].as_str().unwrap().to_string()
    };

    // Second server instance on the same data_dir (simulating a full restart):
    // send function_call_output with previous_response_id.
    let (app2, _e2, seen2) = make_app(
        data.path(),
        ws.path(),
        vec![vec![ChatDelta::Text("The value is 42.".into()), ChatDelta::Done { finish_reason: Some("stop".into()) }]],
    )
    .await;
    let (st, out2) = dispatch(
        app2.clone(),
        "POST",
        "/v1/responses",
        Some(json!({
            "model": "default",
            "previous_response_id": resp1_id,
            "input": [{"type": "function_call_output", "call_id": "call_42", "output": "42"}]
        })),
    )
    .await;
    assert_eq!(st, 200, "{out2}");
    assert_eq!(out2["output_text"], "The value is 42.");
    assert_eq!(out2["previous_response_id"], resp1_id);

    // Check that the reconstructed ChatRequest contains turn 1's user message, assistant tool_call, and turn 2's tool output.
    {
        let reqs = seen2.lock().unwrap();
        assert_eq!(reqs.len(), 1);
        let roles: Vec<&str> = reqs[0].messages.iter().map(|m| m.role.as_str()).collect();
        assert_eq!(roles, vec!["user", "assistant", "tool"]);
        assert_eq!(reqs[0].messages[0].text(), "Find value of k");
        assert_eq!(reqs[0].messages[1].tool_calls.as_ref().unwrap()[0].function.name, "lookup");
        assert_eq!(reqs[0].messages[2].name.as_deref(), Some("lookup"));
        assert_eq!(reqs[0].messages[2].text(), "42");
    }

    // Unknown or deleted previous_response_id returns HTTP 404.
    let (st, _) = dispatch(
        app2,
        "POST",
        "/v1/responses",
        Some(json!({"model": "default", "previous_response_id": "resp_does_not_exist", "input": "hi"})),
    )
    .await;
    assert_eq!(st, 404);
}

#[tokio::test]
async fn store_false_leaves_no_record_on_disk() {
    let data = tempfile::tempdir().unwrap();
    let ws = tempfile::tempdir().unwrap();
    let (app, _e, _seen) = make_app(
        data.path(),
        ws.path(),
        vec![vec![ChatDelta::Text("secret answer".into()), ChatDelta::Done { finish_reason: Some("stop".into()) }]],
    )
    .await;

    let (st, out) =
        dispatch(app.clone(), "POST", "/v1/responses", Some(json!({"model": "default", "input": "sensitive prompt", "store": false})))
            .await;
    assert_eq!(st, 200, "{out}");
    assert_eq!(out["store"], false);
    assert_eq!(out["output_text"], "secret answer");
    let resp_id = out["id"].as_str().unwrap();

    // GET must return 404 because nothing was persisted.
    let (st, _) = dispatch(app, "GET", &format!("/v1/responses/{resp_id}"), None).await;
    assert_eq!(st, 404);
}

#[tokio::test]
async fn invalid_or_unsupported_parameters_return_400() {
    let data = tempfile::tempdir().unwrap();
    let ws = tempfile::tempdir().unwrap();
    let (app, _e, _seen) = make_app(data.path(), ws.path(), vec![]).await;

    for bad_body in [
        json!({"model": "default", "input": "hi", "tools": [{"type": "web_search_preview"}]}),
        json!({"model": "default", "input": "hi", "tools": [{"type": "file_search"}]}),
        json!({"model": "default", "input": "hi", "tools": [{"type": "code_interpreter"}]}),
        json!({"model": "default", "input": "hi", "tools": [{"type": "mcp", "server_label": "x"}]}),
        json!({"model": "default", "input": "hi", "text": {"format": {"type": "json_schema", "name": "bad", "schema": {"type": "banana"}}}}),
        json!({"model": "default", "input": "hi", "text": {"format": {"type": "yaml"}}}),
        json!({"model": "default", "input": "hi", "reasoning": {"effort": "extreme"}}),
        json!({"model": "default", "input": "hi", "background": true}),
        json!({"model": "default", "input": "hi", "store": "false"}),
        json!({"model": "default", "input": "hi", "stream": "true"}),
        json!({"model": "default", "input": "hi", "tool_choice": "required"}),
        json!({"model": "default", "input": "hi", "max_output_tokens": 4_294_967_297u64}),
    ] {
        let (st, out) = dispatch(app.clone(), "POST", "/v1/responses", Some(bad_body.clone())).await;
        assert_eq!(st, 400, "expected 400 for {bad_body}, got {st}: {out}");
    }
}

#[tokio::test]
async fn a_token_cannot_read_continue_or_delete_the_conversation_of_another() {
    let data = tempfile::tempdir().unwrap();
    let ws = tempfile::tempdir().unwrap();
    let (app, e, seen) = make_app(data.path(), ws.path(), vec![]).await;
    let token = |name: &str| format!("Bearer {}", e.create_api_token(name, "gateway", None, None, None).unwrap().token);
    let (a, b) = (token("A"), token("B"));
    let owner = format!("Bearer {}", e.token());
    let call = |method: &'static str, uri: String, auth: String, body: Option<Value>| {
        let app = app.clone();
        async move {
            let headers = [("host", "192.168.1.5:7777"), ("authorization", auth.as_str())];
            let (st, _, v) = send(&app, req(method, &uri, Some(LAN), &headers, body)).await;
            (st.as_u16(), v)
        }
    };
    let (st, out) = call("POST", "/v1/responses".into(), a.clone(), Some(json!({"model": "default", "input": "private"}))).await;
    assert_eq!(st, 200, "{out}");
    let id = out["id"].as_str().unwrap().to_string();
    let uri = format!("/v1/responses/{id}");
    let next = json!({"model": "default", "input": "go on", "previous_response_id": id});

    // The owner token over plain HTTP from the network is isolated too: it does not see sessions of others either.
    for other in [&b, &owner] {
        assert_eq!(call("GET", uri.clone(), other.clone(), None).await.0, 404);
        assert_eq!(call("DELETE", uri.clone(), other.clone(), None).await.0, 404);
        assert_eq!(call("POST", "/v1/responses".into(), other.clone(), Some(next.clone())).await.0, 404);
    }
    assert_eq!(seen.lock().unwrap().len(), 1, "a refused request never reaches the model");

    assert_eq!(call("POST", "/v1/responses".into(), a.clone(), Some(next)).await.0, 200);
    let (st, _, v) = send(&app, req("GET", &uri, Some(LOOPBACK), &[("host", "127.0.0.1:7777")], None)).await;
    assert_eq!(st, 200, "the person at this computer sees everything: {v}");
    assert_eq!(call("DELETE", uri.clone(), a.clone(), None).await.0, 200);
    assert_eq!(call("GET", uri, a, None).await.0, 404);
}

/// Over plain HTTP from the network the owner token is not the person at this computer: knowing the id is not enough.
#[tokio::test]
async fn the_owner_token_from_the_network_does_not_reach_local_conversations() {
    let data = tempfile::tempdir().unwrap();
    let ws = tempfile::tempdir().unwrap();
    let (app, e, seen) = make_app(data.path(), ws.path(), vec![]).await;
    let owner = format!("Bearer {}", e.token());
    let call = |method: &'static str, uri: String, local: bool, auth: bool, body: Option<Value>| {
        let (app, owner) = (app.clone(), owner.clone());
        async move {
            let (from, host) = if local { (LOOPBACK, "127.0.0.1:7777") } else { (LAN, "192.168.1.5:7777") };
            let mut headers = vec![("host", host)];
            if auth {
                headers.push(("authorization", owner.as_str()));
            }
            let (st, _, v) = send(&app, req(method, &uri, Some(from), &headers, body)).await;
            (st.as_u16(), v)
        }
    };
    let create = || "/v1/responses".to_string();
    let new = |input: &str| Some(json!({"model": "default", "input": input}));

    for auth in [false, true] {
        let (st, out) = call("POST", create(), true, auth, new("private")).await;
        assert_eq!(st, 200, "{out}");
        let id = out["id"].as_str().unwrap();
        let uri = format!("/v1/responses/{id}");
        let asked = seen.lock().unwrap().len();
        assert_eq!(call("GET", uri.clone(), false, true, None).await.0, 404);
        assert_eq!(call("DELETE", uri.clone(), false, true, None).await.0, 404);
        let next = json!({"model": "default", "input": "go on", "previous_response_id": id});
        assert_eq!(call("POST", create(), false, true, Some(next)).await.0, 404);
        assert_eq!(seen.lock().unwrap().len(), asked, "a refused request never reaches the model");
        assert_eq!(call("GET", uri, true, auth, None).await.0, 200, "it is still there for the person at this computer");
    }

    // What it creates from the network it can use again, and so can the person at this computer.
    let (_, out) = call("POST", create(), false, true, new("from the network")).await;
    let uri = format!("/v1/responses/{}", out["id"].as_str().unwrap());
    assert_eq!(call("GET", uri.clone(), true, false, None).await.0, 200);
    assert_eq!(call("GET", uri.clone(), false, true, None).await.0, 200);
    assert_eq!(call("DELETE", uri, false, true, None).await.0, 200);
}

#[tokio::test]
async fn tools_are_echoed_and_a_truncated_stream_ends_as_incomplete() {
    let data = tempfile::tempdir().unwrap();
    let ws = tempfile::tempdir().unwrap();
    let cut = vec![ChatDelta::Text("half an ans".into()), ChatDelta::Done { finish_reason: Some("length".into()) }];
    let (app, _e, seen) = make_app(data.path(), ws.path(), vec![cut]).await;
    let tool = json!({"type": "function", "name": "ping", "description": "Ping", "parameters": {"type": "object"}});
    let body = json!({"model": "default", "input": "hi", "stream": true, "tools": [tool], "tool_choice": "none"});
    let (st, _, raw) = raw_post(app.clone(), "/v1/responses", body).await;
    assert_eq!(st, StatusCode::OK, "{raw}");
    assert!(seen.lock().unwrap()[0].tools.is_empty(), "`none` keeps the tools away from the model");
    let events = parse_sse(&raw);
    let (name, last) = events.last().unwrap();
    assert_eq!(name, "response.incomplete");
    assert_eq!(last["response"]["status"], "incomplete");
    assert_eq!(last["response"]["tool_choice"], "none");
    assert_eq!(last["response"]["tools"][0]["name"], "ping");
    assert_eq!(last["response"]["tools"][0]["parameters"], json!({"type": "object"}));
    let id = last["response"]["id"].as_str().unwrap();
    let (st, got) = dispatch(app, "GET", &format!("/v1/responses/{id}"), None).await;
    assert_eq!((st, &got), (200, &last["response"]), "what is stored is what was sent");
}
