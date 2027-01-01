//! Live gateway request logs (`/api/gateway/logs`, `/api/gateway/logs/stream`, `/api/gateway/logs/capture`):
//! SSE streaming, `/v1/*` telemetry, 401/403 rejection logging without credential leaks, scope enforcement,
//! clear, and session payload capture toggle.

use super::tests_security::{fixture, req, send, LAN, LOOPBACK};
use super::*;
use aiw_runtimes::{ChatBackend, ChatDelta, ChatRequest, DeltaStream, TokenUsage};
use http_body_util::BodyExt;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;
use tower::ServiceExt as _;

fn parse_sse_json_frames(buf: &str) -> Vec<Value> {
    let complete = buf.rfind('\n').map_or("", |i| &buf[..i]);
    complete
        .lines()
        .filter_map(|l| l.strip_prefix("data:"))
        .map(|d| serde_json::from_str(d.trim()).unwrap_or_else(|e| panic!("invalid SSE JSON ({e}): {d}")))
        .collect()
}

async fn read_entries_until(body: &mut axum::body::Body, pred: impl Fn(&[Value]) -> bool) -> Vec<Value> {
    let mut text = String::new();
    let fut = async {
        loop {
            let entries = parse_sse_json_frames(&text);
            if pred(&entries) {
                return entries;
            }
            match body.frame().await {
                Some(Ok(frame)) => {
                    if let Ok(data) = frame.into_data() {
                        text.push_str(&String::from_utf8_lossy(&data));
                    }
                }
                _ => return parse_sse_json_frames(&format!("{text}\n")),
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(5), fut).await.unwrap_or_else(|_| panic!("timed out waiting for gateway log SSE entries"))
}

#[tokio::test]
async fn gateway_logs_require_full_owner_scope() {
    let (app, e, _d, _w) = fixture(vec![]).await;
    let dev = e.create_api_token("Phone", "device", None, None, None).unwrap().token;
    let gw = e.create_api_token("App", "gateway", None, None, None).unwrap().token;
    let owner = e.token().to_string();

    for (method, path, body) in [
        ("GET", "/api/gateway/logs", None),
        ("DELETE", "/api/gateway/logs", None),
        ("GET", "/api/gateway/logs/stream", None),
        ("PUT", "/api/gateway/logs/capture", Some(json!({ "enabled": true }))),
    ] {
        // Unauthenticated from LAN -> 401
        let res = tower::ServiceExt::oneshot(app.clone(), req(method, path, Some(LAN), &[("host", "192.168.1.5:7777")], body.clone()))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED, "{method} {path} unauth");

        // DEVICE token -> 403
        let auth_dev = format!("Bearer {dev}");
        let res = tower::ServiceExt::oneshot(
            app.clone(),
            req(method, path, Some(LAN), &[("host", "192.168.1.5:7777"), ("authorization", &auth_dev)], body.clone()),
        )
        .await
        .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN, "{method} {path} device");

        // GATEWAY token -> 403
        let auth_gw = format!("Bearer {gw}");
        let res = tower::ServiceExt::oneshot(
            app.clone(),
            req(method, path, Some(LAN), &[("host", "192.168.1.5:7777"), ("authorization", &auth_gw)], body.clone()),
        )
        .await
        .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN, "{method} {path} gateway");

        // Owner over TLS -> 200
        let auth_owner = format!("Bearer {owner}");
        let mut r = req(method, path, Some(LAN), &[("host", "192.168.1.5:7777"), ("authorization", &auth_owner)], body);
        r.extensions_mut().insert(security::TlsConn);
        let res = tower::ServiceExt::oneshot(app.clone(), r).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK, "{method} {path} owner");
    }
}

#[tokio::test]
async fn v1_requests_stream_live_entries_with_metrics_and_clear() {
    let turns = vec![
        vec![
            ChatDelta::Text("Hello ".into()),
            ChatDelta::Text("OpenAI".into()),
            ChatDelta::Usage(TokenUsage { prompt_tokens: 42, completion_tokens: 18, ..Default::default() }),
            ChatDelta::Done { finish_reason: Some("stop".into()) },
        ],
        vec![
            ChatDelta::Text("Hello Anthropic".into()),
            ChatDelta::Usage(TokenUsage { prompt_tokens: 30, completion_tokens: 12, ..Default::default() }),
            ChatDelta::Done { finish_reason: Some("stop".into()) },
        ],
        vec![
            ChatDelta::Text("Streamed ".into()),
            ChatDelta::Text("chunk".into()),
            ChatDelta::Usage(TokenUsage { prompt_tokens: 25, completion_tokens: 9, ..Default::default() }),
            ChatDelta::Done { finish_reason: Some("stop".into()) },
        ],
    ];
    let (app, _e, _d, _w) = fixture(turns).await;

    // Open live SSE stream first.
    let sse_res = tower::ServiceExt::oneshot(app.clone(), req("GET", "/api/gateway/logs/stream", None, &[], None)).await.unwrap();
    assert_eq!(sse_res.status(), StatusCode::OK);
    let mut sse_body = sse_res.into_body();
    let first = tokio::time::timeout(Duration::from_secs(2), sse_body.frame()).await.unwrap().unwrap().unwrap();
    assert!(String::from_utf8_lossy(first.data_ref().unwrap()).contains(": connected"));

    // 1. GET /v1/models
    let (st, _, _) = send(&app, req("GET", "/v1/models", Some(LOOPBACK), &[("host", "127.0.0.1:7777")], None)).await;
    assert_eq!(st, StatusCode::OK);

    // 2. POST /v1/chat/completions (non-streaming)
    let (st, _, _) = send(
        &app,
        req(
            "POST",
            "/v1/chat/completions",
            Some(LOOPBACK),
            &[("host", "127.0.0.1:7777")],
            Some(json!({"model": "default", "messages": [{"role": "user", "content": "hi"}]})),
        ),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    // 3. POST /v1/messages (non-streaming)
    let (st, _, _) = send(
        &app,
        req(
            "POST",
            "/v1/messages",
            Some(LOOPBACK),
            &[("host", "127.0.0.1:7777")],
            Some(json!({"model": "default", "max_tokens": 64, "messages": [{"role": "user", "content": "hi"}]})),
        ),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    // 4. POST /v1/chat/completions (streaming)
    let stream_res = tower::ServiceExt::oneshot(
        app.clone(),
        req(
            "POST",
            "/v1/chat/completions",
            Some(LOOPBACK),
            &[("host", "127.0.0.1:7777")],
            Some(json!({"model": "default", "stream": true, "messages": [{"role": "user", "content": "hi"}]})),
        ),
    )
    .await
    .unwrap();
    assert_eq!(stream_res.status(), StatusCode::OK);
    // Drain the SSE response body so the stream finishes and emits the log entry.
    let _ = axum::body::to_bytes(stream_res.into_body(), 1 << 20).await.unwrap();

    // 5. POST /v1/embeddings (503 when no embedding model loaded, still logged!)
    let (st, _, _) = send(
        &app,
        req(
            "POST",
            "/v1/embeddings",
            Some(LOOPBACK),
            &[("host", "127.0.0.1:7777")],
            Some(json!({"model": "nomic-embed-text", "input": "hello world"})),
        ),
    )
    .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE);

    let entries = read_entries_until(&mut sse_body, |evs| evs.len() >= 5).await;
    assert_eq!(entries[0]["path"], "/v1/models");
    assert_eq!(entries[0]["protocol"], "openai");
    assert_eq!(entries[0]["status"], 200);

    assert_eq!(entries[1]["path"], "/v1/chat/completions");
    assert_eq!(entries[1]["protocol"], "openai");
    assert_eq!(entries[1]["status"], 200);
    assert_eq!(entries[1]["prompt_tokens"], 42);
    assert_eq!(entries[1]["completion_tokens"], 18);
    assert_eq!(entries[1]["stream"], false);
    assert!(entries[1].get("request_body").is_none(), "payload capture is off by default");

    assert_eq!(entries[2]["path"], "/v1/messages");
    assert_eq!(entries[2]["protocol"], "anthropic");
    assert_eq!(entries[2]["status"], 200);
    assert_eq!(entries[2]["prompt_tokens"], 30);
    assert_eq!(entries[2]["completion_tokens"], 12);

    assert_eq!(entries[3]["path"], "/v1/chat/completions");
    assert_eq!(entries[3]["stream"], true);
    assert_eq!(entries[3]["prompt_tokens"], 25);
    assert_eq!(entries[3]["completion_tokens"], 9);

    assert_eq!(entries[4]["path"], "/v1/embeddings");
    assert_eq!(entries[4]["status"], 503);
    assert!(entries[4]["error"].as_str().is_some());

    // Snapshot returns the same 5 entries, then DELETE clears them.
    let (st, _, snap) = send(&app, req("GET", "/api/gateway/logs", None, &[], None)).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(snap["capture_payloads"], false);
    assert_eq!(snap["capacity"], 500);
    assert_eq!(snap["entries"].as_array().unwrap().len(), 5);

    let (st, _, v) = send(&app, req("DELETE", "/api/gateway/logs", None, &[], None)).await;
    assert_eq!((st, &v), (StatusCode::OK, &json!({ "cleared": 5 })));
    let (_, _, snap2) = send(&app, req("GET", "/api/gateway/logs", None, &[], None)).await;
    assert_eq!(snap2["entries"].as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn rejected_401_and_403_v1_requests_are_logged_without_leaking_credentials() {
    let (app, _e, _d, _w) = fixture(vec![]).await;

    // 401: remote request with secret token that is invalid
    let secret = "sk-super-secret-do-not-leak-999";
    let auth = format!("Bearer {secret}");
    let (st, _, _) = send(
        &app,
        req(
            "POST",
            "/v1/chat/completions",
            Some(LAN),
            &[("host", "192.168.1.5:7777"), ("authorization", &auth), ("x-api-key", secret), ("cookie", "sid=topsecret")],
            Some(json!({"model": "x", "messages": []})),
        ),
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    // 403: disallowed origin from loopback
    let (st, _, _) = send(
        &app,
        req(
            "POST",
            "/v1/messages",
            Some(LOOPBACK),
            &[("host", "127.0.0.1:7777"), ("origin", "http://evil.example"), ("x-api-key", secret)],
            Some(json!({"model": "x", "messages": []})),
        ),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    // 403: CORS preflight from disallowed origin
    let (st, _, _) = send(
        &app,
        req(
            "OPTIONS",
            "/v1/messages",
            Some(LOOPBACK),
            &[
                ("host", "127.0.0.1:7777"),
                ("origin", "http://evil.example"),
                ("access-control-request-method", "POST"),
                ("authorization", &auth),
            ],
            None,
        ),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    let (_, _, snap) = send(&app, req("GET", "/api/gateway/logs", None, &[], None)).await;
    let raw_json = snap.to_string();
    assert!(!raw_json.contains(secret), "credentials must never appear in gateway logs: {raw_json}");
    assert!(!raw_json.contains("topsecret"), "cookies must never appear in gateway logs: {raw_json}");

    let entries = snap["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 3);
    assert_eq!(entries[0]["status"], 401);
    assert_eq!(entries[0]["path"], "/v1/chat/completions");
    assert!(entries[0]["error"].as_str().is_some());

    assert_eq!(entries[1]["status"], 403);
    assert_eq!(entries[1]["path"], "/v1/messages");
    assert_eq!(entries[1]["protocol"], "anthropic");
    assert_eq!(entries[1]["headers"]["origin"], "http://evil.example");

    assert_eq!(entries[2]["status"], 403);
    assert_eq!(entries[2]["method"], "OPTIONS");
    assert_eq!(entries[2]["path"], "/v1/messages");
}

#[tokio::test]
async fn payload_capture_toggle_enables_session_body_previews() {
    let (app, _e, _d, _w) = fixture(vec![]).await;
    let (st, _, v) = send(&app, req("PUT", "/api/gateway/logs/capture", None, &[], Some(json!({ "enabled": true })))).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(v["capture_payloads"], true);

    let (st, _, _) = send(&app, req("GET", "/v1/models", Some(LOOPBACK), &[("host", "127.0.0.1:7777")], None)).await;
    assert_eq!(st, StatusCode::OK);

    let (_, _, snap) = send(&app, req("GET", "/api/gateway/logs", None, &[], None)).await;
    assert_eq!(snap["capture_payloads"], true);
    let entry = &snap["entries"][0];
    assert!(entry["response_body"].as_str().unwrap().contains("\"object\":\"list\""));
}

const PROMPT: &str = "il mio prompt segreto";

async fn post(app: &Router, path: &str, body: Value) -> (StatusCode, Value) {
    let (st, _, v) = send(app, req("POST", path, Some(LOOPBACK), &[("host", "127.0.0.1:7777")], Some(body))).await;
    (st, v)
}

async fn entries(app: &Router) -> Vec<Value> {
    let (_, _, snap) = send(app, req("GET", "/api/gateway/logs", None, &[], None)).await;
    snap["entries"].as_array().unwrap().clone()
}

async fn set_capture(app: &Router, enabled: bool) {
    let (st, _, _) = send(app, req("PUT", "/api/gateway/logs/capture", None, &[], Some(json!({ "enabled": enabled })))).await;
    assert_eq!(st, StatusCode::OK);
}

/// Bodies whose type error quotes the prompt: the client gets the API's own error shape, the log only a category.
#[tokio::test]
async fn a_refused_body_is_quoted_to_the_client_and_never_in_the_log() {
    let (app, _e, _d, _w) = fixture(vec![]).await;
    let bodies = [
        ("/v1/chat/completions", json!({ "model": "default", "messages": PROMPT })),
        ("/v1/embeddings", json!({ "input": "x", "encoding_format": [PROMPT], "model": PROMPT.len() })),
        ("/v1/audio/speech", json!({ "input": "x", "speed": PROMPT })),
    ];
    for (path, body) in &bodies {
        let (st, v) = post(&app, path, body.clone()).await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{path}");
        assert_eq!(v["error_code"], "request.invalid_data", "{path}: {v}");
        let error = v["error"].as_str().unwrap();
        assert!(error.starts_with("dati non validi: ") && error.contains("(riga 1, colonna "), "{path}: {error}");
        assert!(v["error_params"]["detail"].is_string(), "{path}: {v}");
    }
    let logged = entries(&app).await;
    assert_eq!(logged.len(), bodies.len());
    for entry in &logged {
        assert_eq!(entry["status"], 400);
        assert_eq!(entry["error"], "richiesta non valida");
    }
    assert!(!json!(logged).to_string().contains(PROMPT), "{logged:?}");

    // With capture on the detail is there, and turning it off takes it away again.
    set_capture(&app, true).await;
    post(&app, "/v1/chat/completions", bodies[0].1.clone()).await;
    let last = entries(&app).await.pop().unwrap();
    assert!(last["error"].as_str().unwrap().contains(PROMPT) && last["request_body"].as_str().unwrap().contains(PROMPT), "{last}");
    set_capture(&app, false).await;
    assert!(!json!(entries(&app).await).to_string().contains(PROMPT));
}

#[tokio::test]
async fn a_body_that_is_not_json_is_refused_as_before() {
    let (app, _e, _d, _w) = fixture(vec![]).await;
    for (content_type, body, code) in
        [("application/json", "{\"messages\": [", "request.invalid_json"), ("text/plain", "{}", "request.missing_json_content_type")]
    {
        let mut r =
            req("POST", "/v1/chat/completions", Some(LOOPBACK), &[("host", "127.0.0.1:7777"), ("content-type", content_type)], None);
        *r.body_mut() = axum::body::Body::from(body);
        let (st, _, v) = send(&app, r).await;
        assert_eq!((st, v["error_code"].as_str()), (StatusCode::BAD_REQUEST, Some(code)), "{v}");
    }
    assert_eq!(entries(&app).await.len(), 2);
}

/// A runtime that answers with an error quoting the request, as an OpenAI-compatible server may do, or with the given
/// pieces and then silence.
struct FakeRuntime(Option<Vec<ChatDelta>>);

#[async_trait::async_trait]
impl ChatBackend for FakeRuntime {
    async fn list_models(&self) -> aiw_core::Result<Vec<String>> {
        Ok(vec!["scripted".into()])
    }
    async fn chat(&self, req: ChatRequest, _cancel: CancellationToken) -> aiw_core::Result<DeltaStream> {
        match &self.0 {
            None => Err(Error::Runtime(format!("400 Bad Request: {}", serde_json::to_string(&req.messages).unwrap()))),
            Some(deltas) => Ok(futures::stream::iter(deltas.clone().into_iter().map(Ok)).chain(futures::stream::pending()).boxed()),
        }
    }
}

#[tokio::test]
async fn an_upstream_error_that_echoes_the_prompt_is_not_logged() {
    let (app, e, _d, _w) = fixture(vec![]).await;
    e.register_native_runtime("llama-embedded", Arc::new(FakeRuntime(None)));
    let body = json!({ "model": "default", "max_tokens": 9, "messages": [{ "role": "user", "content": PROMPT }] });
    for path in ["/v1/chat/completions", "/v1/messages"] {
        let (st, v) = post(&app, path, body.clone()).await;
        assert!(st.is_server_error() && v.to_string().contains(PROMPT), "the client still gets the detail: {st} {v}");
    }
    let logged = entries(&app).await;
    assert_eq!(logged.len(), 2);
    assert!(logged.iter().all(|e| e["error"] == "errore del motore o del server"), "{logged:?}");
    assert!(!json!(logged).to_string().contains(PROMPT));
}

/// Reads `frames` frames of a streamed answer and hangs up.
async fn stream_and_hang_up(app: &Router, path: &str, frames: usize) {
    let body = json!({ "model": "default", "max_tokens": 9, "stream": true, "messages": [{ "role": "user", "content": "ciao" }] });
    stream_body_and_hang_up(app, path, body, frames).await;
}

async fn stream_body_and_hang_up(app: &Router, path: &str, body: Value, frames: usize) {
    let res = tower::ServiceExt::oneshot(app.clone(), req("POST", path, Some(LOOPBACK), &[("host", "127.0.0.1:7777")], Some(body)))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let mut body = res.into_body();
    for _ in 0..frames {
        tokio::time::timeout(Duration::from_secs(5), body.frame()).await.unwrap().unwrap().unwrap();
    }
}

#[tokio::test]
async fn a_client_that_hangs_up_is_logged_as_disconnected() {
    let (app, e, _d, _w) = fixture(vec![]).await;
    e.register_native_runtime("llama-embedded", Arc::new(FakeRuntime(Some(vec![ChatDelta::Text("Ciao".into())]))));
    for (path, frames) in [("/v1/chat/completions", 2), ("/v1/messages", 3)] {
        stream_and_hang_up(&app, path, frames).await;
        let last = entries(&app).await.pop().unwrap();
        assert_eq!((last["path"].as_str(), last["status"].as_u64()), (Some(path), Some(499)), "{last}");
        assert_eq!(last["error"], "client disconnesso prima della fine della risposta");
        assert!(last["ttft_ms"].is_u64() && last.get("prompt_tokens").is_none(), "{last}");
    }

    // A client that leaves once the model has said it is done has the whole answer.
    let whole = vec![ChatDelta::Text("Ciao".into()), ChatDelta::Done { finish_reason: Some("stop".into()) }];
    e.register_native_runtime("llama-embedded", Arc::new(FakeRuntime(Some(whole))));
    stream_and_hang_up(&app, "/v1/chat/completions", 3).await;
    let last = entries(&app).await.pop().unwrap();
    assert!(last["status"] == 200 && last.get("error").is_none(), "{last}");
}

/// Turning capture off while an answer is still streaming forgets that exchange for good: turning it on again before the
/// end does not bring it back, in the log or to who is watching it live.
#[tokio::test]
async fn a_stream_running_while_capture_is_turned_off_and_on_again_is_not_captured() {
    let (app, e, _d, _w) = fixture(vec![]).await;
    e.register_native_runtime("llama-embedded", Arc::new(FakeRuntime(Some(vec![ChatDelta::Text("risposta segreta".into())]))));
    let live = tower::ServiceExt::oneshot(app.clone(), req("GET", "/api/gateway/logs/stream", None, &[], None)).await.unwrap();
    let mut live = live.into_body();
    let body = json!({ "model": "default", "max_tokens": 9, "stream": true, "messages": [{ "role": "user", "content": PROMPT }] });
    let secret = |v: &Value| v.to_string().contains("segret");
    let input = json!({ "model": "default", "input": PROMPT, "stream": true });
    for (path, frames, body) in [("/v1/chat/completions", 2, &body), ("/v1/messages", 3, &body), ("/v1/responses", 5, &input)] {
        for interrupted in [false, true] {
            set_capture(&app, true).await;
            let r = req("POST", path, Some(LOOPBACK), &[("host", "127.0.0.1:7777")], Some(body.clone()));
            let mut answer = tower::ServiceExt::oneshot(app.clone(), r).await.unwrap().into_body();
            for _ in 0..frames {
                tokio::time::timeout(Duration::from_secs(5), answer.frame()).await.unwrap().unwrap().unwrap();
            }
            if interrupted {
                set_capture(&app, false).await;
                set_capture(&app, true).await;
            }
            drop(answer);
            let logged = entries(&app).await.pop().unwrap();
            let sent = read_entries_until(&mut live, |evs| !evs.is_empty()).await.pop().unwrap();
            for entry in [logged, sent] {
                assert_eq!(entry["path"], path);
                assert_eq!(secret(&entry), !interrupted, "{entry}");
            }
        }
    }
}

/// Sends the first half of `body`, runs `then` once the server is reading it, sends the rest and waits for the answer.
async fn post_slowly(app: &Router, path: &str, body: &Value, then: impl std::future::Future<Output = ()>) -> StatusCode {
    let text = body.to_string();
    let (head, tail) = text.split_at(text.len() - 1);
    let (head, tail) = (head.to_string(), tail.to_string());
    let (reading, polled) = tokio::sync::oneshot::channel::<()>();
    let (go_on, rest) = tokio::sync::oneshot::channel::<()>();
    let chunks = futures::stream::once(async move {
        let _ = reading.send(());
        Ok::<String, std::io::Error>(head)
    })
    .chain(futures::stream::once(async move {
        let _ = rest.await;
        Ok(tail)
    }));
    let mut request = req("POST", path, Some(LOOPBACK), &[("host", "127.0.0.1:7777"), ("content-type", "application/json")], None);
    *request.body_mut() = Body::from_stream(chunks);
    let running = tokio::spawn(app.clone().oneshot(request));
    polled.await.unwrap();
    then.await;
    go_on.send(()).unwrap();
    let response = running.await.unwrap().unwrap();
    let status = response.status();
    response.into_body().collect().await.unwrap();
    status
}

#[tokio::test]
async fn a_body_still_arriving_when_capture_is_turned_on_is_not_captured() {
    const ANSWER: &str = "SAMPLE_ANSWER";
    let message = json!([{"role": "user", "content": PROMPT}]);
    let calls = [
        ("/v1/chat/completions", json!({"model": "default", "messages": message})),
        ("/v1/messages", json!({"model": "default", "max_tokens": 16, "messages": message})),
        ("/v1/messages/count_tokens", json!({"model": "default", "messages": message})),
        ("/v1/embeddings", json!({"model": "nessuno", "input": PROMPT})),
        ("/v1/audio/speech", json!({"model": "tts-1", "voice": "nessuna", "input": PROMPT})),
        ("/v1/responses", json!({"model": "default", "input": PROMPT})),
    ];
    let (app, _e, _d, _w) = fixture(vec![vec![ChatDelta::Text(ANSWER.into())]; calls.len()]).await;
    let mut live = app.clone().oneshot(req("GET", "/api/gateway/logs/stream", None, &[], None)).await.unwrap().into_body();
    for (path, body) in calls {
        set_capture(&app, false).await;
        post_slowly(&app, path, &body, set_capture(&app, true)).await;
        let logged = entries(&app).await.pop().unwrap();
        let sent = read_entries_until(&mut live, |seen| !seen.is_empty()).await.pop().unwrap();
        for entry in [logged, sent] {
            assert_eq!(entry["path"], path);
            let text = entry.to_string();
            assert!(!text.contains(PROMPT) && !text.contains(ANSWER), "{path}: {text}");
        }
        // The next one comes in with capture on.
        post_slowly(&app, path, &body, async {}).await;
        let logged = entries(&app).await.pop().unwrap();
        assert!(logged["request_body"].as_str().unwrap().contains(PROMPT), "{path}: {logged}");
        read_entries_until(&mut live, |seen| !seen.is_empty()).await;
    }
}

fn outcome(entry: &Value) -> (&str, &str, u64) {
    (entry["method"].as_str().unwrap(), entry["path"].as_str().unwrap(), entry["status"].as_u64().unwrap())
}

#[tokio::test]
async fn responses_api_requests_are_logged_without_their_text() {
    let turn = || {
        vec![
            ChatDelta::Text("risposta riservata".into()),
            ChatDelta::Usage(TokenUsage { prompt_tokens: 11, completion_tokens: 7, tokens_per_s: None, ttft_ms: None }),
            ChatDelta::Done { finish_reason: Some("stop".into()) },
        ]
    };
    let (app, _e, _d, _w) = fixture(vec![turn(), turn(), turn()]).await;
    let ask = json!({ "model": "default", "input": PROMPT });

    let (st, whole) = post(&app, "/v1/responses", ask.clone()).await;
    assert_eq!(st, StatusCode::OK, "{whole}");
    let mut streamed = ask.clone();
    streamed["stream"] = json!(true);
    let sse = req("POST", "/v1/responses", Some(LOOPBACK), &[("host", "127.0.0.1:7777")], Some(streamed));
    let sse = tower::ServiceExt::oneshot(app.clone(), sse).await.unwrap().into_body().collect().await.unwrap().to_bytes();
    assert!(String::from_utf8_lossy(&sse).contains("response.completed"));

    let id = whole["id"].as_str().unwrap();
    let path = format!("/v1/responses/{id}");
    for (method, expected) in
        [("GET", StatusCode::OK), ("DELETE", StatusCode::OK), ("GET", StatusCode::NOT_FOUND), ("DELETE", StatusCode::NOT_FOUND)]
    {
        let (st, _, v) = send(&app, req(method, &path, Some(LOOPBACK), &[("host", "127.0.0.1:7777")], None)).await;
        assert_eq!(st, expected, "{method}: {v}");
    }

    // Every way to be refused before the model runs.
    for (body, expected) in [
        (json!({ "model": "default", "input": PROMPT, "store": PROMPT }), 400),
        (json!({ "model": "default", "input": PROMPT, "previous_response_id": id }), 404),
    ] {
        let (st, v) = post(&app, "/v1/responses", body).await;
        assert_eq!(st, expected, "{v}");
    }
    let mut malformed =
        req("POST", "/v1/responses", Some(LOOPBACK), &[("host", "127.0.0.1:7777"), ("content-type", "application/json")], None);
    *malformed.body_mut() = axum::body::Body::from(format!("{{\"input\": \"{PROMPT}\""));
    let (st, _, v) = send(&app, malformed).await;
    assert_eq!((st, v["error_code"].as_str()), (StatusCode::BAD_REQUEST, Some("request.invalid_json")), "{v}");

    let logged = entries(&app).await;
    assert_eq!(logged.len(), 9, "{logged:?}");
    for (entry, stream) in logged.iter().zip([false, true]) {
        assert_eq!(outcome(entry), ("POST", "/v1/responses", 200));
        assert_eq!((&entry["protocol"], &entry["stream"]), (&json!("openai"), &json!(stream)));
        assert_eq!((&entry["requested_model"], &entry["resolved_model"]), (&json!("default"), &json!("scripted")));
        assert_eq!((&entry["prompt_tokens"], &entry["completion_tokens"]), (&json!(11), &json!(7)));
        assert!(entry["ttft_ms"].is_u64() && entry.get("error").is_none(), "{entry}");
    }
    assert_eq!(outcome(&logged[2]), ("GET", path.as_str(), 200));
    assert_eq!(outcome(&logged[3]), ("DELETE", path.as_str(), 200));
    assert_eq!(outcome(&logged[4]), ("GET", path.as_str(), 404));
    assert_eq!(outcome(&logged[5]), ("DELETE", path.as_str(), 404));
    assert_eq!(outcome(&logged[6]), ("POST", "/v1/responses", 400));
    assert_eq!(outcome(&logged[7]), ("POST", "/v1/responses", 404));
    assert_eq!(outcome(&logged[8]), ("POST", "/v1/responses", 400));
    assert!(logged[4..].iter().all(|e| e["error"].is_string()));
    let all = json!(logged).to_string();
    assert!(!all.contains(PROMPT) && !all.contains("risposta riservata"), "{all}");

    // With capture on both texts are there.
    set_capture(&app, true).await;
    post(&app, "/v1/responses", ask).await;
    let last = entries(&app).await.pop().unwrap();
    assert!(
        last["request_body"].as_str().unwrap().contains(PROMPT) && last["response_body"].as_str().unwrap().contains("risposta riservata")
    );
}

#[tokio::test]
async fn a_responses_stream_that_fails_or_is_dropped_is_logged() {
    let (app, e, _d, _w) = fixture(vec![]).await;
    let ask = json!({ "model": "default", "input": PROMPT, "stream": true });
    e.register_native_runtime("llama-embedded", Arc::new(FakeRuntime(None)));
    let (st, v) = post(&app, "/v1/responses", ask.clone()).await;
    assert!(st.is_server_error() && v.to_string().contains(PROMPT), "{st} {v}");

    e.register_native_runtime("llama-embedded", Arc::new(FakeRuntime(Some(vec![ChatDelta::Text("Ciao".into())]))));
    stream_body_and_hang_up(&app, "/v1/responses", ask.clone(), 5).await;

    e.register_native_runtime("llama-embedded", Arc::new(BrokenStream));
    let broken = req("POST", "/v1/responses", Some(LOOPBACK), &[("host", "127.0.0.1:7777")], Some(ask));
    let sse = tower::ServiceExt::oneshot(app.clone(), broken).await.unwrap().into_body().collect().await.unwrap().to_bytes();
    assert!(String::from_utf8_lossy(&sse).contains("response.failed"));

    let logged = entries(&app).await;
    let seen: Vec<_> = logged.iter().map(|e| (e["status"].as_u64().unwrap(), e["error"].as_str().unwrap())).collect();
    assert_eq!(
        seen,
        [
            (500, "errore del motore o del server"),
            (499, "client disconnesso prima della fine della risposta"),
            (502, "errore del motore durante la risposta"),
        ]
    );
    assert!(logged[1]["ttft_ms"].is_u64());
    assert!(!json!(logged).to_string().contains(PROMPT));
}

/// Fails after the first piece, quoting the request.
struct BrokenStream;

#[async_trait::async_trait]
impl ChatBackend for BrokenStream {
    async fn list_models(&self) -> aiw_core::Result<Vec<String>> {
        Ok(vec!["scripted".into()])
    }
    async fn chat(&self, _req: ChatRequest, _cancel: CancellationToken) -> aiw_core::Result<DeltaStream> {
        Ok(futures::stream::iter([Ok(ChatDelta::Text("Ciao".into())), Err(Error::Runtime(format!("crash: {PROMPT}")))]).boxed())
    }
}
