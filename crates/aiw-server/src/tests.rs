use super::*;
use aiw_engine::EngineOptions;
use aiw_runtimes::ScriptedBackend;
use std::sync::Arc;

pub(crate) async fn app() -> (Router, Engine, tempfile::TempDir, tempfile::TempDir) {
    app_on(None).await
}

/// `device` overrides the probed hardware (two engines in one test are two devices).
pub(crate) async fn app_on(device: Option<DeviceProfile>) -> (Router, Engine, tempfile::TempDir, tempfile::TempDir) {
    let data = tempfile::tempdir().unwrap();
    let ws = tempfile::tempdir().unwrap();
    let e = Engine::new(EngineOptions {
        data_dir: Some(data.path().into()),
        workspace_root: Some(ws.path().into()),
        mode: "daemon".into(),
        offline: true,
        device,
        ..Default::default()
    })
    .await
    .unwrap();
    e.register_native_runtime(
        "llama-embedded",
        Arc::new(ScriptedBackend::new(vec![
            ScriptedBackend::tool_turn("c1", "list_dir", json!({"path": "."})),
            ScriptedBackend::text_turn("Vuota"),
            ScriptedBackend::text_turn("Ciao dal gateway"),
        ])),
    );
    e.save_profile(InferenceProfile {
        id: "default".into(),
        name: "T".into(),
        description: None,
        runtime_id: "llama-embedded".into(),
        model: "scripted".into(),
        params: Default::default(),
    })
    .unwrap();
    (router(e.clone(), None), e, data, ws)
}

/// `GET /api/containers` always answers with a state the UI knows, whatever is installed on the machine running the test.
#[tokio::test]
async fn containers_status_has_a_known_state() {
    let (app, _e, _d, _w) = app().await;
    let (st, body) = dispatch(app, "GET", "/api/containers", None).await;
    assert_eq!(st, 200, "{body}");
    let state = body["state"].as_str().unwrap();
    assert!(["ready", "compose_missing", "engine_stopped", "not_installed"].contains(&state), "{body}");
    let hint = body["hint"].as_str().unwrap();
    assert!(["none", "install_docker", "start_docker", "install_compose"].contains(&hint), "{body}");
    assert_eq!(body["engines"].as_array().unwrap().len(), 2);
    assert!(body["os"].is_string());
}

/// The computer of an agent: an unknown agent is 404, a bad id is not a folder, and a computer never started is `absent`.
#[tokio::test]
async fn agent_computer_routes() {
    let (app, _e, _d, _w) = app().await;
    let (st, _) = dispatch(app.clone(), "GET", "/api/containers/computers/nessuno", None).await;
    assert_eq!(st, 404);
    let (st, body) = dispatch(app.clone(), "GET", "/api/containers/computers/planner", None).await;
    assert_eq!(st, 200, "{body}");
    assert_eq!((body["state"].as_str(), body["project"].as_str()), (Some("absent"), Some("aiw-computer-planner")));
    // Starting needs a Docker that runs with Compose: where there is none (CI, this test) the answer says why and nothing is written.
    let (st, body) = dispatch(app, "POST", "/api/containers/computers/planner/up", None).await;
    assert!(st == 409 || st == 200, "{st} {body}");
}

#[tokio::test]
async fn rest_run_and_gateway_roundtrip() {
    let (app, e, _d, _w) = app().await;
    let (st, sys) = dispatch(app.clone(), "GET", "/api/system", None).await;
    assert_eq!(st, 200);
    assert!(sys["pairing_code"].is_string(), "local callers see the pairing code");
    let (_, rts) = dispatch(app.clone(), "GET", "/api/runtimes", None).await;
    assert!(rts.as_array().unwrap().len() >= 25);
    let (st, ses) = dispatch(app.clone(), "POST", "/api/sessions", Some(json!({"agent_id": "planner"}))).await;
    assert_eq!(st, 200, "{ses}");
    let sid = ses["id"].as_str().unwrap().to_string();
    let (st, run) = dispatch(app.clone(), "POST", &format!("/api/sessions/{sid}/runs"), Some(json!({"input": "Cosa c'è qui?"}))).await;
    assert_eq!(st, 200, "{run}");
    let rid = run["run_id"].as_str().unwrap().to_string();
    for _ in 0..200 {
        if e.run_done(&rid) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let (_, evs) = dispatch(app.clone(), "GET", &format!("/api/runs/{rid}/events.json"), None).await;
    let types: Vec<String> = evs.as_array().unwrap().iter().map(|e| e["event"]["type"].as_str().unwrap().to_string()).collect();
    assert_eq!(types.first().map(String::as_str), Some("RUN_STARTED"));
    assert_eq!(types.last().map(String::as_str), Some("RUN_FINISHED"));
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    let (_, msgs) = dispatch(app.clone(), "GET", &format!("/api/sessions/{sid}/messages"), None).await;
    assert_eq!(msgs.as_array().unwrap().len(), 4);

    // OpenAI-compatible gateway (non-streaming) backed by the same runtime.
    let (st, out) = dispatch(
        app.clone(),
        "POST",
        "/v1/chat/completions",
        Some(json!({"model": "default", "messages": [{"role": "user", "content": "ciao"}]})),
    )
    .await;
    assert_eq!(st, 200, "{out}");
    assert_eq!(out["choices"][0]["message"]["content"], "Ciao dal gateway");
    let (_, models) = dispatch(app.clone(), "GET", "/v1/models", None).await;
    assert!(models["data"].as_array().unwrap().iter().any(|m| m["id"] == "default"));

    // Validation errors map to 4xx.
    let (st, _) =
        dispatch(app.clone(), "PUT", "/api/config", Some(json!({"layer": "global", "key": "policy.mode", "value": "nope"}))).await;
    assert_eq!(st, 400);
    // An unknown session has no messages to show: 404, like every other route of a session.
    let (st, _) = dispatch(app, "GET", "/api/sessions/none/messages", None).await;
    assert_eq!(st, 404);
}

#[tokio::test]
async fn the_search_key_never_comes_back_from_the_config_route() {
    let (app, _e, _d, _w) = app().await;
    let put = |key: &str, value: Value| json!({"layer": "global", "key": key, "value": value});
    let (st, out) = dispatch(app.clone(), "PUT", "/api/config", Some(put("search.brave_api_key", json!("chiave-segreta")))).await;
    assert_eq!(st, 200, "{out}");
    assert!(!out.to_string().contains("chiave-segreta"), "{out}");
    assert_eq!(out["effective"]["search.brave_api_key"], aiw_core::api::SECRET_MASK);
    let (_, got) = dispatch(app.clone(), "GET", "/api/config", None).await;
    assert!(!got.to_string().contains("chiave-segreta"), "{got}");
    let (st, _) = dispatch(app.clone(), "PUT", "/api/config", Some(put("search.searxng_url", json!("gopher://x")))).await;
    assert_eq!(st, 400);
    let (st, _) = dispatch(app, "PUT", "/api/config", Some(put("search.provider", json!("bing")))).await;
    assert_eq!(st, 400);
}

#[tokio::test]
async fn lan_requests_need_the_token() {
    let (app, e, _d, _w) = app().await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    // Simulate a LAN peer by rewriting ConnectInfo to a private address.
    let lan_app = app.layer(axum::middleware::from_fn(|mut req: Request, next: Next| async move {
        req.extensions_mut().insert(ConnectInfo(SocketAddr::from(([192, 168, 1, 50], 5555))));
        next.run(req).await
    }));
    tokio::spawn(async move { axum::serve(listener, lan_app.into_make_service_with_connect_info::<SocketAddr>()).await.unwrap() });
    let base = format!("http://{addr}");
    let client = reqwest_like_get(&format!("{base}/api/system"), None).await;
    assert_eq!(client.0, 401);
    let ok = reqwest_like_get(&format!("{base}/api/system"), Some(e.token())).await;
    assert_eq!(ok.0, 200);
    assert!(ok.1.get("pairing_code").is_none(), "remote callers never see the pairing code");
}

/// Minimal HTTP GET without extra dependencies.
pub(crate) async fn reqwest_like_get(url: &str, token: Option<&str>) -> (u16, Value) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let u = url.strip_prefix("http://").unwrap();
    let (host, path) = u.split_once('/').unwrap();
    let mut s = tokio::net::TcpStream::connect(host).await.unwrap();
    let auth = token.map(|t| format!("Authorization: Bearer {t}\r\n")).unwrap_or_default();
    s.write_all(format!("GET /{path} HTTP/1.1\r\nHost: {host}\r\n{auth}Connection: close\r\n\r\n").as_bytes()).await.unwrap();
    let mut buf = Vec::new();
    s.read_to_end(&mut buf).await.unwrap();
    let text = String::from_utf8_lossy(&buf).to_string();
    let status: u16 = text.split_whitespace().nth(1).unwrap().parse().unwrap();
    let body = text.split("\r\n\r\n").nth(1).unwrap_or("");
    // chunked encoding may wrap the JSON; extract the outermost object
    let start = body.find('{').unwrap_or(0);
    let end = body.rfind('}').map(|i| i + 1).unwrap_or(body.len());
    (status, serde_json::from_str(&body[start..end]).unwrap_or(Value::Null))
}

#[tokio::test]
async fn anthropic_messages_gateway() {
    let (app, _e, _d, _w) = app().await;
    // first scripted turn is a tool call → Anthropic tool_use block
    let (st, out) = dispatch(
        app.clone(),
        "POST",
        "/v1/messages",
        Some(json!({"model": "claude-sonnet-x", "max_tokens": 200, "tools": [{"name": "list_dir", "description": "d", "input_schema": {"type": "object"}}], "messages": [{"role": "user", "content": "elenca"}]})),
    )
    .await;
    assert_eq!(st, 200, "{out}");
    assert_eq!(out["type"], "message");
    assert_eq!(out["stop_reason"], "tool_use");
    assert_eq!(out["content"][0]["type"], "tool_use");
    assert_eq!(out["content"][0]["input"]["path"], ".");
    let (st, out) = dispatch(
        app.clone(),
        "POST",
        "/v1/messages",
        Some(json!({"model": "default", "max_tokens": 50, "messages": [{"role": "user", "content": "ciao"}]})),
    )
    .await;
    assert_eq!(st, 200);
    assert_eq!(out["content"][0]["text"], "Vuota");
    assert_eq!(out["stop_reason"], "end_turn");
    let (_, n) =
        dispatch(app, "POST", "/v1/messages/count_tokens", Some(json!({"messages": [{"role": "user", "content": "ciao a tutti"}]}))).await;
    assert!(n["input_tokens"].as_u64().unwrap() > 0);
}

#[tokio::test]
async fn gateway_endpoints_block_remote_models_when_cloud_egress_disabled() {
    let (app, e, _d, _w) = app().await;
    e.register_native_runtime("remote-openai", Arc::new(aiw_runtimes::ScriptedBackend::new(vec![])));
    e.save_profile(aiw_core::api::InferenceProfile {
        id: "cloud-remote".into(),
        name: "Cloud Remote".into(),
        description: None,
        runtime_id: "remote-openai".into(),
        model: "gpt-4o".into(),
        params: Default::default(),
    })
    .unwrap();
    e.set_config("global", "privacy.allow_cloud_models", json!(false)).unwrap();

    for (path, body) in [
        ("/v1/chat/completions", json!({"model": "cloud-remote", "messages": [{"role": "user", "content": "hi"}]})),
        ("/v1/chat/completions", json!({"model": "remote-openai/gpt-4o", "messages": [{"role": "user", "content": "hi"}]})),
        ("/v1/messages", json!({"model": "cloud-remote", "max_tokens": 32, "messages": [{"role": "user", "content": "hi"}]})),
        ("/v1/messages", json!({"model": "remote-openai/gpt-4o", "max_tokens": 32, "messages": [{"role": "user", "content": "hi"}]})),
    ] {
        let (st, out) = dispatch(app.clone(), "POST", path, Some(body)).await;
        assert_eq!(st, 403, "{path} should return 403 Forbidden when cloud egress is blocked, got {st}: {out}");
    }
}

#[tokio::test]
async fn mcp_server_works_with_our_mcp_client() {
    let (app, _e, _d, ws) = app().await;
    std::fs::write(ws.path().join("hello.txt"), "ciao").unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).await.unwrap() });
    let cfg = McpServerConfig {
        id: "x".into(),
        name: "aiw".into(),
        transport: "http".into(),
        command: None,
        args: None,
        url: Some(format!("http://{addr}/mcp")),
        env: None,
        headers: None,
        enabled: true,
        sampling: false,
        oauth_client_id: None,
        sandbox: "off".into(),
        sandbox_network: true,
    };
    let client = aiw_tools::mcp::McpClient::connect(&cfg).await.unwrap();
    assert!(client.tools().iter().any(|t| t.name == "list_dir" && t.read_only));
    assert!(client.tools().iter().any(|t| t.name == "aiw_agent_run"));
    let out = client.call_tool("list_dir", json!({"path": "."}), None).await.unwrap();
    assert!(!out.is_error && out.content.contains("hello.txt"), "{}", out.content);
    let denied = client.call_tool("read_file", json!({"path": "/etc/passwd"}), None).await.unwrap();
    assert!(denied.is_error, "outside the workspace must fail: {}", denied.content);
}

#[tokio::test]
async fn webhook_runs_the_workflow_with_the_payload() {
    let (app, e, _d, ws) = app().await;
    std::fs::write(ws.path().join("ordine-42.txt"), "x").unwrap();
    let wf = e
        .save_workflow(
            serde_json::from_value(json!({
                "id": "hook", "name": "Da webhook", "enabled": true, "trigger": {"kind": "webhook"}, "inputs": {},
                "steps": [{"id": "find", "kind": "tool", "tool": "glob", "args": {"pattern": "*{{inputs.order}}*"}}]
            }))
            .unwrap(),
        )
        .unwrap();
    let WorkflowTrigger::Webhook { secret } = &wf.trigger else { panic!("trigger") };
    assert!(secret.len() >= 32, "secret generated on save");

    let call = |hdr: Option<(&'static str, String)>| {
        let mut b = Request::builder().method("POST").uri("/hooks/hook").header("content-type", "application/json");
        if let Some((k, v)) = hdr {
            b = b.header(k, v);
        }
        b.body(Body::from(r#"{"order": "42"}"#)).unwrap()
    };
    let r = tower::ServiceExt::oneshot(app.clone(), call(Some(("x-aiw-secret", "sbagliato".into())))).await.unwrap();
    assert_eq!(r.status(), StatusCode::FORBIDDEN);
    let r = tower::ServiceExt::oneshot(app.clone(), call(None)).await.unwrap();
    assert_eq!(r.status(), StatusCode::FORBIDDEN);

    // GitHub-style HMAC signature of the body.
    let mac = aiw_engine::webhook::hmac_sha256(secret.as_bytes(), br#"{"order": "42"}"#);
    let sig = format!("sha256={}", aiw_core::hex_encode(&mac));
    let r = tower::ServiceExt::oneshot(app.clone(), call(Some(("x-hub-signature-256", sig)))).await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let v: Value = serde_json::from_slice(&axum::body::to_bytes(r.into_body(), 1 << 20).await.unwrap()).unwrap();
    let run_id = v["run_id"].as_str().unwrap().to_string();
    for _ in 0..200 {
        if e.workflow_runs().iter().any(|r| r.id == run_id && r.status == "succeeded") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let run = e.workflow_runs().into_iter().find(|r| r.id == run_id).unwrap();
    assert_eq!(run.status, "succeeded", "{run:?}");
    assert!(run.steps[0].output.as_deref().unwrap_or_default().contains("ordine-42.txt"));

    // The plain secret works too.
    let r = tower::ServiceExt::oneshot(app, call(Some(("x-aiw-secret", secret.clone())))).await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);
}

async fn rpc(app: &Router, body: Value) -> Value {
    let req = Request::builder()
        .method("POST")
        .uri("/a2a")
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let r = tower::ServiceExt::oneshot(app.clone(), req).await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    serde_json::from_slice(&axum::body::to_bytes(r.into_body(), 1 << 20).await.unwrap()).unwrap()
}

#[tokio::test]
async fn a2a_card_and_tasks() {
    let (app, _e, _d, _w) = app().await;
    let req = Request::builder().uri("/.well-known/agent-card.json").header("host", "pc.local:7777").body(Body::empty()).unwrap();
    let r = tower::ServiceExt::oneshot(app.clone(), req).await.unwrap();
    let card: Value = serde_json::from_slice(&axum::body::to_bytes(r.into_body(), 1 << 20).await.unwrap()).unwrap();
    assert_eq!(card["supportedInterfaces"][0]["url"], "http://pc.local:7777/a2a");
    assert_eq!(card["supportedInterfaces"][0]["protocolBinding"], "JSONRPC");
    assert!(card["skills"].as_array().unwrap().iter().any(|s| s["id"] == "operator"));

    // A2A 1.0: SendMessage (blocking) → completed Task with the answer as artifact.
    let v = rpc(
        &app,
        json!({"jsonrpc": "2.0", "id": 1, "method": "SendMessage", "params": {
            "message": {"role": "ROLE_USER", "messageId": "m1", "parts": [{"text": "Cosa c'è nella cartella?"}]}
        }}),
    )
    .await;
    let task = &v["result"]["task"];
    assert_eq!(task["status"]["state"], "TASK_STATE_COMPLETED", "{v}");
    assert_eq!(task["artifacts"][0]["parts"][0]["text"], "Vuota");
    assert_eq!(task["history"][1]["role"], "ROLE_AGENT");
    let tid = task["id"].as_str().unwrap();
    let ctx = task["contextId"].as_str().unwrap();
    let got = rpc(&app, json!({"jsonrpc": "2.0", "id": 2, "method": "GetTask", "params": {"id": tid}})).await;
    assert_eq!(got["result"]["id"], tid);

    // 0.3 names and shapes, same context → same session.
    let v = rpc(&app, json!({"jsonrpc": "2.0", "id": 3, "method": "message/send", "params": {
        "message": {"role": "user", "kind": "message", "messageId": "m2", "contextId": ctx, "parts": [{"kind": "text", "text": "E poi?"}]}
    }}))
    .await;
    assert_eq!(v["result"]["kind"], "task");
    assert_eq!(v["result"]["status"]["state"], "completed", "{v}");
    assert_eq!(v["result"]["artifacts"][0]["parts"][0]["kind"], "text");

    let bad = rpc(&app, json!({"jsonrpc": "2.0", "id": 4, "method": "SendMessage", "params": {"message": {"parts": [{"text": "x"}]}, "metadata": {"agent": "nessuno"}}})).await;
    assert_eq!(bad["error"]["code"], -32602);
    let none = rpc(&app, json!({"jsonrpc": "2.0", "id": 5, "method": "CancelTask", "params": {"id": "task_x"}})).await;
    assert_eq!(none["error"]["code"], -32001);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pairs_with_another_device_over_http() {
    let (_app_a, a, _da, _wa) = app().await;
    let mut phone = a.device();
    phone.id = "telefono-di-prova".into();
    phone.name = "Telefono di prova".into();
    phone.os = "android".into();
    let (app_b, b, _db, _wb) = app_on(Some(phone)).await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app_b.into_make_service_with_connect_info::<SocketAddr>()).await.unwrap() });

    assert!(a.pair_with_peer(&addr.to_string(), "000000", None).await.is_err(), "wrong code is refused");
    let peer = a.pair_with_peer(&format!("http://{addr}/"), &b.pairing_code(), None).await.unwrap();
    assert_eq!(peer.name, "Telefono di prova");
    assert_eq!(peer.address, format!("http://{addr}"));
    assert!(a.peers().iter().any(|p| p.id == peer.id));

    // Its gateway is now the aiw-peer runtime, its tools and agents an MCP server.
    let rt = a.runtimes().into_iter().find(|r| r.id == "aiw-peer").unwrap();
    assert_eq!(rt.settings["base_url"], format!("http://{addr}/v1"));
    let mcp = a.mcp_servers().into_iter().find(|m| m.config.id == format!("peer-{}", peer.id)).unwrap();
    assert_eq!(mcp.status, "connected", "{:?}", mcp.error);
    assert!(mcp.tools.iter().any(|t| t.ends_with("aiw_agent_run")), "{:?}", mcp.tools);

    a.remove_peer(&peer.id).await.unwrap();
    assert!(a.peers().is_empty());
    assert!(a.mcp_servers().iter().all(|m| m.config.id != format!("peer-{}", peer.id)));
}

/// 16 kHz mono 16-bit PCM WAV of `ms` milliseconds of silence.
fn wav(ms: u32) -> Vec<u8> {
    let data_len = 32 * ms;
    let mut b = Vec::new();
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data_len).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&16_000u32.to_le_bytes());
    b.extend_from_slice(&32_000u32.to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data_len.to_le_bytes());
    b.resize(b.len() + data_len as usize, 0);
    b
}

/// Sends a non-JSON body through the router; returns the status and the body (JSON or text).
async fn send_bytes(app: Router, path: &str, content_type: &str, body: Vec<u8>) -> (u16, Value) {
    use tower::ServiceExt;
    let req = axum::http::Request::builder().method("POST").uri(path).header("content-type", content_type).body(Body::from(body)).unwrap();
    let res = app.oneshot(req).await.unwrap();
    let status = res.status().as_u16();
    let bytes = axum::body::to_bytes(res.into_body(), 1 << 20).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned())))
}

/// OpenAI-style multipart upload to `/v1/audio/transcriptions`.
async fn upload(app: Router, audio: Vec<u8>, response_format: &str) -> (u16, Value) {
    let b = "aiwBoundary7MA4YWxk";
    let mut body = format!(
        "--{b}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.wav\"\r\nContent-Type: application/octet-stream\r\n\r\n"
    )
    .into_bytes();
    body.extend_from_slice(&audio);
    body.extend_from_slice(
        format!("\r\n--{b}\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\nwhisper-1\r\n--{b}\r\nContent-Disposition: form-data; name=\"response_format\"\r\n\r\n{response_format}\r\n--{b}--\r\n").as_bytes(),
    );
    send_bytes(app, "/v1/audio/transcriptions", &format!("multipart/form-data; boundary={b}"), body).await
}

/// Stand-in for whisper.cpp's server: `GET /` and multipart `POST /inference`. Records the fields.
async fn fake_whisper() -> (String, Arc<std::sync::Mutex<Vec<String>>>) {
    let seen: Arc<std::sync::Mutex<Vec<String>>> = Arc::default();
    let log = seen.clone();
    let app = Router::new().route("/", get(|| async { "whisper.cpp server" })).route(
        "/inference",
        post(move |mut form: axum::extract::Multipart| {
            let log = log.clone();
            async move {
                let mut fields = Vec::new();
                while let Some(f) = form.next_field().await.unwrap() {
                    let name = f.name().unwrap_or_default().to_string();
                    let ct = f.content_type().unwrap_or_default().to_string();
                    let data = f.bytes().await.unwrap();
                    fields.push(match name.as_str() {
                        "file" => format!("file:{ct}:{}", aiw_runtimes::stt::wav_info(&data).map(|w| w.duration_ms).unwrap_or(0)),
                        _ => format!("{name}={}", String::from_utf8_lossy(&data)),
                    });
                }
                log.lock().unwrap().push(fields.join(" "));
                Json(json!({"text": " Ciao dal microfono.\n [BLANK_AUDIO]"}))
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (format!("http://{addr}"), seen)
}

#[tokio::test]
async fn voice_transcribes_with_whisper_and_never_bounces_between_devices() {
    use base64::Engine as _;
    let (app, e, _d, _w) = app().await;
    let set = |e: &Engine, id: &str, key: &str, v: &str| {
        let mut m = Map::new();
        m.insert(key.into(), json!(v));
        e.update_runtime_settings(id, m).unwrap();
    };
    let (_, st) = dispatch(app.clone(), "GET", "/api/voice", None).await;
    assert_eq!(st["available"], false, "{st}");
    assert!(st["detail"].as_str().unwrap().contains("whisper.cpp"), "{st}");

    // whisper-server already running (started by the user): used as it is.
    let (base, seen) = fake_whisper().await;
    set(&e, "whisper-server", "base_url", &base);
    e.refresh_runtimes().await;
    let (_, st) = dispatch(app.clone(), "GET", "/api/voice", None).await;
    assert_eq!((st["available"].as_bool(), st["runtime"].as_str()), (Some(true), Some("whisper-server")), "{st}");

    // Raw WAV from the web UI.
    let (code, t) = send_bytes(app.clone(), "/api/voice/transcribe?language=it", "audio/wav", wav(1200)).await;
    assert_eq!(code, 200, "{t}");
    assert_eq!(
        (t["text"].as_str(), t["duration_ms"].as_u64(), t["language"].as_str()),
        (Some("Ciao dal microfono."), Some(1200), Some("it"))
    );
    // JSON + base64 from the app's IPC bridge.
    let audio = base64::engine::general_purpose::STANDARD.encode(wav(500));
    let (code, t) = dispatch(app.clone(), "POST", "/api/voice/transcribe", Some(json!({"audio": audio, "mime": "audio/wav"}))).await;
    assert_eq!((code, t["duration_ms"].as_u64()), (200, Some(500)), "{t}");
    // OpenAI-compatible multipart (other apps, paired devices).
    let (code, t) = upload(app.clone(), wav(300), "text").await;
    assert_eq!((code, t.as_str()), (200, Some("Ciao dal microfono.")));
    let (code, t) = upload(app.clone(), wav(300), "verbose_json").await;
    assert_eq!((code, t["duration"].as_f64()), (200, Some(0.3)), "{t}");
    // Not audio.
    let (code, _) = send_bytes(app.clone(), "/api/voice/transcribe", "audio/wav", b"not audio".to_vec()).await;
    assert_eq!(code, 400);
    let log = seen.lock().unwrap().clone();
    assert!(log[0].contains("file:audio/wav:1200") && log[0].contains("language=it") && log[0].contains("response_format=json"), "{log:?}");
    assert!(!log[1].contains("language="), "with language auto nothing is forced: {log:?}");

    // Only a paired device left: blocked under default local_only, allowed in hybrid_auto,
    // and a request that came from another device is still never forwarded (no bouncing).
    set(&e, "whisper-server", "base_url", "");
    set(&e, "aiw-peer", "base_url", "http://127.0.0.1:9/v1");
    e.refresh_runtimes().await;
    let (_, st) = dispatch(app.clone(), "GET", "/api/voice", None).await;
    assert_eq!((st["available"].as_bool(), st["runtime"].as_str()), (Some(false), None), "{st}");
    e.set_config("global", "routing.mode", json!("hybrid_auto")).unwrap();
    let (_, st) = dispatch(app.clone(), "GET", "/api/voice", None).await;
    assert_eq!(st["runtime"], "aiw-peer", "{st}");
    let (code, err) = upload(app.clone(), wav(300), "json").await;
    assert_eq!(code, 422, "{err}");
}

#[tokio::test]
async fn voice_stt_blocks_remote_egress_under_policy() {
    use axum::routing::post;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let hits = Arc::new(AtomicUsize::new(0));
    let seen = hits.clone();
    let mock = Router::new().route(
        "/v1/audio/transcriptions",
        post(move || {
            let seen = seen.clone();
            async move {
                seen.fetch_add(1, Ordering::SeqCst);
                axum::Json(json!({"text": "should not be reached"}))
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mock_url = format!("http://{}/v1", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, mock).await.unwrap() });

    let (app, e, _d, _w) = app().await;
    e.set_config("global", "routing.mode", json!("local_only")).unwrap();
    e.set_config("global", "privacy.allow_cloud_models", json!(false)).unwrap();
    // A paired device is external even through a loopback tunnel; remote-openai on loopback counts as
    // local (#287), so the blocked cases point it at a non-loopback address that is never contacted.
    let mut m = Map::new();
    m.insert("base_url".into(), json!(mock_url));
    e.update_runtime_settings("aiw-peer", m).unwrap();
    let mut m = Map::new();
    m.insert("base_url".into(), json!("https://api.example.invalid/v1"));
    e.update_runtime_settings("remote-openai", m).unwrap();

    // Case 1 (auto -> aiw-peer): must not advertise or reach mock listener.
    let (_, st) = dispatch(app.clone(), "GET", "/api/voice", None).await;
    assert_eq!((st["available"].as_bool(), st["runtime"].as_str()), (Some(false), None), "{st}");
    let (code, _) = send_bytes(app.clone(), "/api/voice/transcribe", "audio/wav", wav(300)).await;
    assert_ne!(code, 200);
    assert_eq!(hits.load(Ordering::SeqCst), 0);

    // Case 2 & 3 (explicit remote-openai): HTTP 403 on both endpoints and 0 hits.
    e.set_config("global", "voice.stt_runtime", json!("remote-openai")).unwrap();
    let (code, err) = send_bytes(app.clone(), "/api/voice/transcribe", "audio/wav", wav(300)).await;
    assert_eq!(code, 403, "{err}");
    let (code, err) = upload(app.clone(), wav(300), "json").await;
    assert_eq!(code, 403, "{err}");
    assert_eq!(hits.load(Ordering::SeqCst), 0);

    // Explicit aiw-peer: HTTP 403 on both endpoints and 0 hits.
    e.set_config("global", "voice.stt_runtime", json!("aiw-peer")).unwrap();
    let (code, err) = send_bytes(app.clone(), "/api/voice/transcribe", "audio/wav", wav(300)).await;
    assert_eq!(code, 403, "{err}");
    let (code, err) = upload(app.clone(), wav(300), "json").await;
    assert_eq!(code, 403, "{err}");
    assert_eq!(hits.load(Ordering::SeqCst), 0);

    // hybrid_ask with allow_cloud_models = true: still HTTP 403 and 0 hits.
    e.set_config("global", "privacy.allow_cloud_models", json!(true)).unwrap();
    e.set_config("global", "routing.mode", json!("hybrid_ask")).unwrap();
    e.set_config("global", "voice.stt_runtime", json!("remote-openai")).unwrap();
    let (code, err) = send_bytes(app.clone(), "/api/voice/transcribe", "audio/wav", wav(300)).await;
    assert_eq!(code, 403, "{err}");
    let (code, err) = upload(app.clone(), wav(300), "json").await;
    assert_eq!(code, 403, "{err}");
    assert_eq!(hits.load(Ordering::SeqCst), 0);

    // hybrid_auto with allow_cloud_models = true: explicit remote-openai succeeds.
    let mut m = Map::new();
    m.insert("base_url".into(), json!(mock_url));
    e.update_runtime_settings("remote-openai", m).unwrap();
    e.set_config("global", "routing.mode", json!("hybrid_auto")).unwrap();
    let (code, t) = send_bytes(app.clone(), "/api/voice/transcribe", "audio/wav", wav(300)).await;
    assert_eq!(code, 200, "{t}");
    assert_eq!(t["text"], "should not be reached");
    assert_eq!(hits.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn voice_endpoints_refuse_in_the_api_error_shape() {
    use axum::http::header::CONTENT_TYPE;
    use tower::ServiceExt;
    let (app, _e, _d, _w) = app().await;
    // Not multipart / no file field / audio that is not WAV: JSON errors in Italian.
    let (code, err) = send_bytes(app.clone(), "/v1/audio/transcriptions", "application/json", b"{}".to_vec()).await;
    assert_eq!(code, 400, "{err}");
    assert!(err["error"].as_str().unwrap().contains("multipart"), "{err}");
    let b = "aiwB";
    let empty = format!("--{b}\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\nwhisper-1\r\n--{b}--\r\n").into_bytes();
    let (code, err) = send_bytes(app.clone(), "/v1/audio/transcriptions", &format!("multipart/form-data; boundary={b}"), empty).await;
    assert_eq!((code, err["error"].as_str()), (400, Some("manca il campo file")));
    let (code, err) = send_bytes(app.clone(), "/api/voice/transcribe", "application/json", b"{\"audio\": 5}".to_vec()).await;
    assert_eq!(code, 400, "{err}");
    let (code, err) = send_bytes(app.clone(), "/api/voice/transcribe", "application/json", b"{\"audio\": \"!!\"}".to_vec()).await;
    assert_eq!((code, err["error"].as_str()), (400, Some("l'audio non è base64 valido")));
    // The size limits hold on both routes, with a 413 and an Italian message.
    let big = vec![0u8; aiw_engine::voice::MAX_AUDIO_BYTES / 3 * 4 + (2 << 20)];
    let (code, err) = send_bytes(app.clone(), "/api/voice/transcribe", "audio/wav", big.clone()).await;
    assert_eq!(code, 413, "{err}");
    assert!(err["error"].as_str().unwrap().contains("limite"), "{err}");
    let (code, err) = upload(app.clone(), big, "json").await;
    assert_eq!(code, 413, "{err}");
    assert!(err["error"].as_str().unwrap().contains("limite"), "{err}");
    // The routes sit behind the router's middleware (hardening headers).
    let res = app
        .oneshot(
            axum::http::Request::builder()
                .method("POST")
                .uri("/v1/audio/transcriptions")
                .header(CONTENT_TYPE, "text/plain")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.headers().get("x-frame-options").map(|v| v.to_str().unwrap()), Some("DENY"));
}

#[tokio::test]
async fn a_run_takes_an_optional_reasoning_override() {
    let (app, e, _d, _w) = app().await;
    let (_, ses) = dispatch(app.clone(), "POST", "/api/sessions", Some(json!({"agent_id": "planner"}))).await;
    let sid = ses["id"].as_str().unwrap().to_string();
    let path = format!("/api/sessions/{sid}/runs");
    // an unknown value is refused before anything starts
    let (st, _) = dispatch(app.clone(), "POST", &path, Some(json!({"input": "ciao", "thinking": "tanto"}))).await;
    assert!(st == 400 || st == 422, "{st}");
    // a known value, like the old body without it, starts the run
    let (st, run) = dispatch(app.clone(), "POST", &path, Some(json!({"input": "ciao", "thinking": "off"}))).await;
    assert_eq!(st, 200, "{run}");
    let rid = run["run_id"].as_str().unwrap().to_string();
    for _ in 0..200 {
        if e.run_done(&rid) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let (st, run) = dispatch(app.clone(), "POST", &path, Some(json!({"input": "ancora"}))).await;
    assert_eq!(st, 200, "{run}");
}

#[tokio::test]
async fn attachments_travel_as_base64_and_come_back_unchanged() {
    use base64::Engine as _;
    let b64 = |b: &[u8]| base64::engine::general_purpose::STANDARD.encode(b);
    let (app, e, d, _w) = app().await;
    let (_, ses) = dispatch(app.clone(), "POST", "/api/sessions", Some(json!({"agent_id": "planner"}))).await;
    let sid = ses["id"].as_str().unwrap().to_string();
    let path = format!("/api/sessions/{sid}/runs");
    let bytes: Vec<u8> = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3];
    // no text, one file: allowed
    let body = json!({"input": "", "attachments": [{"name": "foto.png", "mime": "image/png", "data": b64(&bytes)}]});
    let (st, run) = dispatch(app.clone(), "POST", &path, Some(body)).await;
    assert_eq!(st, 200, "{run}");
    let rid = run["run_id"].as_str().unwrap().to_string();
    for _ in 0..200 {
        if e.run_done(&rid) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    let (_, msgs) = dispatch(app.clone(), "GET", &format!("/api/sessions/{sid}/messages"), None).await;
    let att = msgs[0]["attachments"][0].clone();
    assert_eq!(
        (att["name"].as_str(), att["mime"].as_str(), att["kind"].as_str(), att["size"].as_u64()),
        (Some("foto.png"), Some("image/png"), Some("image"), Some(11))
    );
    assert!(att.get("data").is_none() && att.get("path").is_none(), "metadata only: {att}");
    let id = att["id"].as_str().unwrap();
    let (st, got) = dispatch(app.clone(), "GET", &format!("/api/sessions/{sid}/attachments/{id}"), None).await;
    assert_eq!(st, 200, "{got}");
    assert_eq!(got["name"], "foto.png");
    assert_eq!(base64::engine::general_purpose::STANDARD.decode(got["data"].as_str().unwrap()).unwrap(), bytes);
    // unknown or hostile ids: 404 in JSON
    for bad in ["att_000000000000", "..%2F..%2Fetc%2Fpasswd", "x"] {
        let (st, err) = dispatch(app.clone(), "GET", &format!("/api/sessions/{sid}/attachments/{bad}"), None).await;
        assert_eq!(st, 404, "{bad}: {err}");
        assert!(err["error"].is_string(), "{err}");
    }
    let (st, _) = dispatch(app.clone(), "GET", &format!("/api/sessions/none/attachments/{id}"), None).await;
    assert_eq!(st, 404);
    // over the limits: 400 in JSON, nothing starts
    let too_many: Vec<Value> = (0..9).map(|i| json!({"name": format!("{i}.txt"), "data": b64(b"x")})).collect();
    let (st, err) = dispatch(app.clone(), "POST", &path, Some(json!({"input": "ciao", "attachments": too_many}))).await;
    assert_eq!(st, 400, "{err}");
    assert!(err["error"].as_str().unwrap().contains("al massimo 8 file"));
    let big = vec![b'a'; (10 << 20) + 1];
    let (st, err) = dispatch(app.clone(), "POST", &path, Some(json!({"attachments": [{"name": "grande.txt", "data": b64(&big)}]}))).await;
    assert_eq!(st, 400, "{err}");
    assert!(err["error"].as_str().unwrap().contains("troppo grande"));
    // text and files both missing
    let (st, _) = dispatch(app.clone(), "POST", &path, Some(json!({"input": ""}))).await;
    assert_eq!(st, 400);
    // deleting the session removes the files
    let (st, _) = dispatch(app, "DELETE", &format!("/api/sessions/{sid}"), None).await;
    assert_eq!(st, 200);
    assert!(!d.path().join("attachments").join(&sid).exists());
}

/// Stand-in for a speech server (Kokoro-FastAPI): `POST /v1/audio/speech`, 10 ms of audio per
/// character of the input. Records the bodies.
async fn fake_speech() -> (String, Arc<std::sync::Mutex<Vec<Value>>>) {
    let seen: Arc<std::sync::Mutex<Vec<Value>>> = Arc::default();
    let log = seen.clone();
    let app = Router::new().route(
        "/v1/audio/speech",
        axum::routing::post(move |axum::Json(body): axum::Json<Value>| {
            let log = log.clone();
            async move {
                let ms = body["input"].as_str().unwrap_or_default().chars().count() as u32 * 10;
                log.lock().unwrap().push(body);
                ([(axum::http::header::CONTENT_TYPE, "audio/wav")], wav(ms))
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (format!("http://{addr}"), seen)
}

#[tokio::test]
async fn voice_speaks_through_the_api_and_the_gateway() {
    use base64::Engine as _;
    use tower::ServiceExt;
    let (app, e, _d, _w) = app().await;

    // Nothing configured: the status says the system voices speak, and speak refuses (422).
    let (_, st) = dispatch(app.clone(), "GET", "/api/voice", None).await;
    assert_eq!(
        (st["tts"]["engine"].as_str(), st["tts"]["neural"].as_bool(), st["tts"]["max_chars"].as_u64()),
        (Some("system"), Some(false), Some(4000)),
        "{st}"
    );
    let (code, err) = dispatch(app.clone(), "POST", "/api/voice/speak", Some(json!({"text": "Ciao a tutti."}))).await;
    assert_eq!(code, 422, "{err}");
    assert!(err["error"].as_str().unwrap().contains("voce neurale"), "{err}");

    let (base, seen) = fake_speech().await;
    e.set_config("device", "voice.tts.server_url", json!(base)).unwrap();
    let (_, st) = dispatch(app.clone(), "GET", "/api/voice", None).await;
    assert_eq!((st["tts"]["engine"].as_str(), st["tts"]["any_language"].as_bool()), (Some("openai"), Some(true)), "{st}");

    // JSON with the audio as base64 (the app's bridge): two sentences, joined.
    let (code, out) =
        dispatch(app.clone(), "POST", "/api/voice/speak", Some(json!({"text": "Ciao a tutti. Come stai?", "language": "it"}))).await;
    assert_eq!(code, 200, "{out}");
    assert_eq!(out["mime"], "audio/wav");
    let audio = base64::engine::general_purpose::STANDARD.decode(out["audio"].as_str().unwrap()).unwrap();
    let info = aiw_runtimes::stt::wav_info(&audio).unwrap();
    assert_eq!(info.duration_ms, 230, "13 + 10 characters at 10 ms each");
    assert_eq!(seen.lock().unwrap().len(), 2);

    // Too long, empty.
    let (code, err) = dispatch(app.clone(), "POST", "/api/voice/speak", Some(json!({"text": "a".repeat(4001)}))).await;
    assert_eq!(code, 400, "{err}");
    let (code, _) = dispatch(app.clone(), "POST", "/api/voice/speak", Some(json!({"text": " "}))).await;
    assert_eq!(code, 400);

    // The OpenAI-compatible gateway answers with the WAV itself.
    let post = |body: Value| {
        axum::http::Request::builder()
            .method("POST")
            .uri("/v1/audio/speech")
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap()
    };
    let res = app
        .clone()
        .oneshot(post(json!({"model": "tts-1", "input": "Ciao a tutti.", "voice": "im_nicola", "response_format": "wav"})))
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 200);
    assert_eq!(res.headers().get("content-type").and_then(|v| v.to_str().ok()), Some("audio/wav"));
    assert_eq!(res.headers().get("x-frame-options").map(|v| v.to_str().unwrap()), Some("DENY"), "behind the same middleware");
    let bytes = axum::body::to_bytes(res.into_body(), 1 << 20).await.unwrap();
    assert_eq!(aiw_runtimes::stt::wav_info(&bytes).unwrap().duration_ms, 130);
    assert_eq!(seen.lock().unwrap().last().unwrap()["voice"], "im_nicola");
    // mp3 is not offered, and the error is in the API's shape.
    let res = app.clone().oneshot(post(json!({"input": "Ciao.", "response_format": "mp3"}))).await.unwrap();
    assert_eq!(res.status().as_u16(), 400);
    let bytes = axum::body::to_bytes(res.into_body(), 1 << 20).await.unwrap();
    assert!(String::from_utf8_lossy(&bytes).contains("WAV"));
    // Nothing is ever forwarded to a paired device: without an engine the answer is a refusal.
    e.set_config("device", "voice.tts.server_url", json!("")).unwrap();
    let mut m = Map::new();
    m.insert("base_url".into(), json!("http://127.0.0.1:9/v1"));
    e.update_runtime_settings("aiw-peer", m).unwrap();
    let res = app.clone().oneshot(post(json!({"input": "Ciao."}))).await.unwrap();
    assert_eq!(res.status().as_u16(), 422);
}

/// A tool that returns a screenshot, like `browser_screenshot`.
struct FakeShot;

#[async_trait::async_trait]
impl aiw_tools::Tool for FakeShot {
    fn name(&self) -> &str {
        "fake_screenshot"
    }
    fn description(&self) -> &str {
        "screenshot finto"
    }
    fn parameters(&self) -> Value {
        json!({"type": "object", "properties": {}})
    }
    fn risk(&self) -> aiw_tools::Risk {
        aiw_tools::Risk::Read
    }
    async fn call(&self, _args: Value, _ctx: &aiw_tools::ToolContext) -> aiw_core::Result<aiw_tools::ToolOutput> {
        Ok(aiw_tools::ToolOutput {
            content: "Screenshot allegato.".into(),
            images: vec!["data:image/png;base64,iVBORw0KGgo=".into()],
            is_error: false,
        })
    }
}

#[tokio::test]
async fn session_images_endpoint_lists_the_screenshots_of_the_runs() {
    let (app, e, _d, _w) = app().await;
    e.register_native_runtime(
        "llama-embedded",
        Arc::new(ScriptedBackend::new(vec![
            ScriptedBackend::tool_turn("c1", "fake_screenshot", json!({})),
            ScriptedBackend::text_turn("Vedo"),
        ])),
    );
    e.tool_registry().register(Arc::new(FakeShot));
    let (_, ses) = dispatch(app.clone(), "POST", "/api/sessions", Some(json!({"agent_id": "coder"}))).await;
    let sid = ses["id"].as_str().unwrap().to_string();
    let path = format!("/api/sessions/{sid}/images");

    // No runs yet: an empty list, not an error.
    let (st, none) = dispatch(app.clone(), "GET", &path, None).await;
    assert_eq!((st, &none), (200, &json!([])));

    let (st, run) = dispatch(app.clone(), "POST", &format!("/api/sessions/{sid}/runs"), Some(json!({"input": "Fai uno screenshot"}))).await;
    assert_eq!(st, 200, "{run}");
    let rid = run["run_id"].as_str().unwrap().to_string();
    for _ in 0..200 {
        if e.run_done(&rid) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let (st, imgs) = dispatch(app.clone(), "GET", &path, None).await;
    assert_eq!(st, 200, "{imgs}");
    assert_eq!(imgs, json!([{"run_id": rid, "toolCallId": "c1", "mime": "image/png", "data": "iVBORw0KGgo="}]));

    // An unknown session is a JSON 404.
    let (st, err) = dispatch(app, "GET", "/api/sessions/ses_non_esiste/images", None).await;
    assert_eq!(st, 404, "{err}");
    assert!(err.is_object(), "{err}");
}

#[tokio::test]
async fn accept_language_localizes_config_runtimes_oauth_and_errors() {
    let (app, e, _d, _w) = app().await;

    // 1. GET /api/config respects Accept-Language: en under default ui.language = "auto".
    let (st, cfg_en) = dispatch_with_locale(app.clone(), "GET", "/api/config", None, Some("en-US,en;q=0.9")).await;
    assert_eq!(st, 200, "{cfg_en}");
    assert_eq!(cfg_en["schema"]["properties"]["privacy.allow_cloud_models"]["title"], "Allow remote or cloud models");
    assert_eq!(cfg_en["schema"]["properties"]["ui.mode"]["title"], "Interface mode");

    // Non-Italian languages also resolve to English.
    let (st, cfg_fr) = dispatch_with_locale(app.clone(), "GET", "/api/config", None, Some("fr-FR,fr;q=0.9")).await;
    assert_eq!(st, 200, "{cfg_fr}");
    assert_eq!(cfg_fr["schema"]["properties"]["privacy.allow_cloud_models"]["title"], "Allow remote or cloud models");

    // Italian returns Italian schema.
    let (st, cfg_it) = dispatch_with_locale(app.clone(), "GET", "/api/config", None, Some("it-IT")).await;
    assert_eq!(st, 200, "{cfg_it}");
    assert_eq!(cfg_it["schema"]["properties"]["privacy.allow_cloud_models"]["title"], "Consenti modelli remoti o cloud");

    // 2. GET /api/runtimes returns localized English names, descriptions, and settings schemas.
    let (st, rts_en) = dispatch_with_locale(app.clone(), "GET", "/api/runtimes", None, Some("en")).await;
    assert_eq!(st, 200, "{rts_en}");
    let remote = rts_en.as_array().unwrap().iter().find(|r| r["id"] == "remote-openai").unwrap();
    assert_eq!(remote["name"], "OpenAI-compatible endpoint");
    assert_eq!(remote["settings_schema"]["properties"]["api_key"]["title"], "API key (optional)");
    assert_eq!(remote["settings_schema"]["properties"]["privacy_mode"]["title"], "Privacy mode");

    // 3. OAuth callback renders English HTML when Accept-Language: en is sent.
    let (st, html) = dispatch_with_locale(app.clone(), "GET", "/api/mcp/oauth/callback?error=access_denied", None, Some("en")).await;
    assert_eq!(st, 400);
    let body = html.as_str().unwrap();
    assert!(body.contains("<html lang=\"en\">") && body.contains("Sign-in failed"), "{body}");

    // 4. Structured cloud_egress_blocked error carries code, params, and English message under ui.language = "auto" + Accept-Language: en.
    e.set_config("global", "privacy.allow_cloud_models", json!(false)).unwrap();
    e.set_config("global", "routing.mode", json!("hybrid_auto")).unwrap();
    e.save_profile(InferenceProfile {
        id: "cloud-test".into(),
        name: "Cloud".into(),
        description: None,
        runtime_id: "remote-openai".into(),
        model: "gpt-4.1-mini".into(),
        params: Default::default(),
    })
    .unwrap();
    let mut ag = e.agents().unwrap().into_iter().find(|a| a.id == "planner").unwrap();
    ag.inference_profile = "cloud-test".into();
    e.save_agent(ag).unwrap();
    let (st, ses) = dispatch_with_locale(app.clone(), "POST", "/api/sessions", Some(json!({"agent_id": "planner"})), Some("en")).await;
    assert_eq!(st, 200, "{ses}");
    let sid = ses["id"].as_str().unwrap();
    let (st, err) =
        dispatch_with_locale(app.clone(), "POST", &format!("/api/sessions/{sid}/runs"), Some(json!({"input": "Hello"})), Some("en")).await;
    assert_eq!(st, 403, "{err}");
    assert_eq!(err["code"], "cloud_egress_blocked");
    assert_eq!(err["params"]["runtime_id"], "remote-openai");
    assert!(err["error"].as_str().unwrap().contains("Remote cloud models are blocked"), "{err}");
}

fn init_git_repo(dir: &std::path::Path) {
    let run = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_EDITOR", "true")
            .env("LC_ALL", "C")
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?} failed: {}", String::from_utf8_lossy(&out.stderr));
    };
    run(&["init", "-q", "-b", "main"]);
    run(&["config", "core.autocrlf", "false"]);
    std::fs::write(dir.join("hello.txt"), "uno\n").unwrap();
    run(&["add", "."]);
    run(&["-c", "user.name=AI Workspace", "-c", "user.email=aiw@localhost", "commit", "-q", "-m", "init"]);
}

#[tokio::test]
async fn worktree_session_http_lifecycle() {
    let (app, _e, _d, ws) = app().await;
    init_git_repo(ws.path());

    // Default / "none" isolation creates a normal session without a worktree.
    let (st, plain) = dispatch(app.clone(), "POST", "/api/sessions", Some(json!({"agent_id": "coder"}))).await;
    assert_eq!(st, 200, "{plain}");
    assert!(plain.get("worktree").is_none_or(Value::is_null), "{plain}");
    let (st, explicit_none) = dispatch(app.clone(), "POST", "/api/sessions", Some(json!({"agent_id": "coder", "isolation": "none"}))).await;
    assert_eq!(st, 200, "{explicit_none}");
    assert!(explicit_none.get("worktree").is_none_or(Value::is_null), "{explicit_none}");

    // 1. POST /api/sessions with isolation: "worktree"
    let (st, ses) =
        dispatch(app.clone(), "POST", "/api/sessions", Some(json!({"agent_id": "coder", "title": "Isolata", "isolation": "worktree"})))
            .await;
    assert_eq!(st, 200, "{ses}");
    let sid = ses["id"].as_str().unwrap().to_string();
    let wt_root = std::path::PathBuf::from(ses["worktree"]["root"].as_str().unwrap());
    let wt_path = std::path::PathBuf::from(ses["worktree"]["path"].as_str().unwrap());
    assert!(wt_root.is_dir());

    // Edit a file and add a new file inside the worktree; main checkout stays untouched.
    std::fs::write(wt_root.join("hello.txt"), "uno\ndue\n").unwrap();
    std::fs::write(wt_root.join("nuovo.txt"), "ciao\n").unwrap();
    assert_eq!(std::fs::read_to_string(ws.path().join("hello.txt")).unwrap(), "uno\n");

    // 2. GET /api/sessions/{id}/worktree
    let (st, status) = dispatch(app.clone(), "GET", &format!("/api/sessions/{sid}/worktree"), None).await;
    assert_eq!(st, 200, "{status}");
    let mut files: Vec<String> = status["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| format!("{} {}", f["status"].as_str().unwrap(), f["path"].as_str().unwrap()))
        .collect();
    files.sort();
    assert_eq!(files, vec!["A nuovo.txt", "M hello.txt"]);
    assert!(status["diff"].as_str().unwrap().contains("+due"));

    // 3. POST /api/sessions/{id}/worktree/apply
    let (st, applied) = dispatch(app.clone(), "POST", &format!("/api/sessions/{sid}/worktree/apply"), None).await;
    assert_eq!(st, 200, "{applied}");
    assert!(applied["files"].as_array().unwrap().is_empty(), "{applied}");
    assert_eq!(std::fs::read_to_string(ws.path().join("hello.txt")).unwrap(), "uno\ndue\n");
    assert_eq!(std::fs::read_to_string(ws.path().join("nuovo.txt")).unwrap(), "ciao\n");

    // 4. DELETE /api/sessions/{id}/worktree
    let (st, discarded) = dispatch(app.clone(), "DELETE", &format!("/api/sessions/{sid}/worktree"), None).await;
    assert_eq!(st, 200, "{discarded}");
    assert_eq!(discarded, json!({}));
    assert!(!wt_path.exists());
    let (st, _) = dispatch(app.clone(), "GET", &format!("/api/sessions/{sid}/worktree"), None).await;
    assert_eq!(st, 400);

    // 5. DELETE /api/sessions/{id} on a worktree-isolated session removes both the worktree and session.
    let (st, ses2) = dispatch(app.clone(), "POST", "/api/sessions", Some(json!({"agent_id": "coder", "isolation": "worktree"}))).await;
    assert_eq!(st, 200, "{ses2}");
    let sid2 = ses2["id"].as_str().unwrap().to_string();
    let wt_path2 = std::path::PathBuf::from(ses2["worktree"]["path"].as_str().unwrap());
    assert!(wt_path2.is_dir());

    let (st, deleted) = dispatch(app.clone(), "DELETE", &format!("/api/sessions/{sid2}"), None).await;
    assert_eq!(st, 200, "{deleted}");
    assert_eq!(deleted, json!({}));
    assert!(!wt_path2.exists());
    let (st, _) = dispatch(app, "GET", &format!("/api/sessions/{sid2}"), None).await;
    assert_eq!(st, 404);
}

#[test]
fn worktree_handlers_do_not_block_single_tokio_worker() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Instant;

    async fn assert_non_blocking(app: Router, label: &str, method: &'static str, path: String, body: Option<Value>) -> Value {
        let done = Arc::new(AtomicBool::new(false));
        let done_bg = done.clone();
        let app_bg = app.clone();
        let t0 = Instant::now();
        let task = tokio::spawn(async move {
            let res = dispatch(app_bg, method, &path, body).await;
            done_bg.store(true, Ordering::SeqCst);
            (res, Instant::now())
        });

        // Yield so the single worker thread polls `task` first.
        // If the handler runs synchronously on the worker thread, `task` blocks until
        // all Git commands finish and sets `done = true` before this task can resume.
        // When offloaded via `spawn_blocking`, `task` yields immediately and the lightweight
        // request below completes while `task` is still pending on the blocking pool.
        tokio::task::yield_now().await;
        let (st_sys, sys_body) = dispatch(app, "GET", "/api/system", None).await;
        let concurrent_latency = t0.elapsed();
        let finished_before_lightweight = done.load(Ordering::SeqCst);

        let ((st, out), end) = task.await.unwrap();
        let op_latency = end.duration_since(t0);
        eprintln!(
            "single-worker latency ({label}): lightweight={concurrent_latency:?}, op={op_latency:?}, op_finished_first={finished_before_lightweight}"
        );

        assert_eq!(st_sys, 200, "{label}: {sys_body}");
        assert_eq!(st, 200, "{label}: {out}");
        assert!(
            !finished_before_lightweight,
            "{label}: lightweight GET /api/system was blocked until handler finished (lightweight={concurrent_latency:?}, op={op_latency:?})"
        );
        out
    }

    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().unwrap();
    rt.block_on(async {
        // Run inside a spawned task so both the worktree request and the concurrent lightweight
        // request share the exact same single Tokio worker thread.
        tokio::spawn(async {
            let (app, _e, _d, ws) = app().await;
            init_git_repo(ws.path());

            let ses = assert_non_blocking(
                app.clone(),
                "create_session",
                "POST",
                "/api/sessions".into(),
                Some(json!({"agent_id": "coder", "isolation": "worktree"})),
            )
            .await;
            let sid = ses["id"].as_str().unwrap().to_string();
            let wt_root = std::path::PathBuf::from(ses["worktree"]["root"].as_str().unwrap());
            for i in 0..20 {
                std::fs::write(wt_root.join(format!("file_{i}.txt")), format!("line {i}\n").repeat(200)).unwrap();
            }

            assert_non_blocking(app.clone(), "worktree_status", "GET", format!("/api/sessions/{sid}/worktree"), None).await;
            assert_non_blocking(app.clone(), "worktree_apply", "POST", format!("/api/sessions/{sid}/worktree/apply"), None).await;
            assert_non_blocking(app.clone(), "worktree_discard", "DELETE", format!("/api/sessions/{sid}/worktree"), None).await;

            let ses2 = assert_non_blocking(
                app.clone(),
                "create_session_2",
                "POST",
                "/api/sessions".into(),
                Some(json!({"agent_id": "coder", "isolation": "worktree"})),
            )
            .await;
            let sid2 = ses2["id"].as_str().unwrap().to_string();
            assert_non_blocking(app, "delete_session", "DELETE", format!("/api/sessions/{sid2}"), None).await;
        })
        .await
        .unwrap();
    });
}

#[test]
fn attachment_handlers_do_not_block_single_tokio_worker() {
    use base64::Engine as _;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Instant;
    use tower::ServiceExt;

    async fn send_raw(app: Router, method: &'static str, path: &str, body: Option<Vec<u8>>) -> (u16, Value) {
        let mut builder = axum::http::Request::builder().method(method).uri(path);
        let body = match body {
            Some(bytes) => {
                builder = builder.header("content-type", "application/json");
                Body::from(bytes)
            }
            None => Body::empty(),
        };
        let req = builder.body(body).unwrap();
        let res = app.oneshot(req).await.unwrap();
        let status = res.status().as_u16();
        let bytes = axum::body::to_bytes(res.into_body(), 64 << 20).await.unwrap();
        let val = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, val)
    }

    async fn assert_non_blocking(app: Router, label: &str, method: &'static str, path: String, body: Option<Vec<u8>>) -> Value {
        let done = Arc::new(AtomicBool::new(false));
        let done_bg = done.clone();
        let app_bg = app.clone();
        let t0 = Instant::now();
        let task = tokio::spawn(async move {
            let res = send_raw(app_bg, method, &path, body).await;
            done_bg.store(true, Ordering::SeqCst);
            (res, Instant::now())
        });

        tokio::task::yield_now().await;
        let (st_sys, sys_body) = dispatch(app, "GET", "/api/system", None).await;
        let concurrent_latency = t0.elapsed();
        let finished_before_lightweight = done.load(Ordering::SeqCst);

        let ((st, out), end) = task.await.unwrap();
        let op_latency = end.duration_since(t0);
        eprintln!(
            "single-worker latency ({label}): lightweight={concurrent_latency:?}, op={op_latency:?}, op_finished_first={finished_before_lightweight}"
        );

        assert_eq!(st_sys, 200, "{label}: {sys_body}");
        assert_eq!(st, 200, "{label}: {out}");
        assert!(
            !finished_before_lightweight,
            "{label}: lightweight GET /api/system was blocked until handler finished (lightweight={concurrent_latency:?}, op={op_latency:?})"
        );
        out
    }

    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().unwrap();
    rt.block_on(async {
        tokio::spawn(async {
            let (app, e, _d, _ws) = app().await;
            let (st, ses) = dispatch(app.clone(), "POST", "/api/sessions", Some(json!({"agent_id": "planner"}))).await;
            assert_eq!(st, 200, "{ses}");
            let sid = ses["id"].as_str().unwrap().to_string();

            // 8 MB PNG payload: exercises base64 decode, disk write, and base64 re-encode on blocking threads.
            let mut payload = vec![0xABu8; 8 << 20];
            payload[..8].copy_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
            let encoded = base64::engine::general_purpose::STANDARD.encode(&payload);
            let run_body = serde_json::to_vec(&json!({
                "input": "Analizza immagine",
                "attachments": [{
                    "name": "grande.png",
                    "mime": "image/png",
                    "data": encoded,
                }]
            }))
            .unwrap();

            let run =
                assert_non_blocking(app.clone(), "start_run_8mb_upload", "POST", format!("/api/sessions/{sid}/runs"), Some(run_body)).await;
            let rid = run["run_id"].as_str().unwrap().to_string();
            for _ in 0..200 {
                if e.run_done(&rid) {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }

            let (st, msgs) = dispatch(app.clone(), "GET", &format!("/api/sessions/{sid}/messages"), None).await;
            assert_eq!(st, 200, "{msgs}");
            let att_id = msgs[0]["attachments"][0]["id"].as_str().unwrap().to_string();

            let downloaded =
                assert_non_blocking(app, "get_attachment_8mb_download", "GET", format!("/api/sessions/{sid}/attachments/{att_id}"), None)
                    .await;
            assert_eq!(downloaded["name"], "grande.png");
            assert_eq!(downloaded["mime"], "image/png");
            assert_eq!(downloaded["data"].as_str().unwrap().len(), encoded.len());
        })
        .await
        .unwrap();
    });
}

async fn assert_non_blocking_json(app: Router, label: &str, method: &'static str, path: String, body: Option<Value>) -> Value {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Instant;

    let done = Arc::new(AtomicBool::new(false));
    let done_bg = done.clone();
    let app_bg = app.clone();
    let t0 = Instant::now();
    let task = tokio::spawn(async move {
        let res = dispatch(app_bg, method, &path, body).await;
        done_bg.store(true, Ordering::SeqCst);
        (res, Instant::now())
    });

    tokio::task::yield_now().await;
    let (st_sys, sys_body) = dispatch(app, "GET", "/api/system", None).await;
    let concurrent_latency = t0.elapsed();
    let finished_before_lightweight = done.load(Ordering::SeqCst);

    let ((st, out), end) = task.await.unwrap();
    let op_latency = end.duration_since(t0);
    eprintln!(
        "single-worker latency ({label}): lightweight={concurrent_latency:?}, op={op_latency:?}, op_finished_first={finished_before_lightweight}"
    );

    assert_eq!(st_sys, 200, "{label}: {sys_body}");
    assert_eq!(st, 200, "{label}: {out}");
    assert!(
        !finished_before_lightweight,
        "{label}: lightweight GET /api/system was blocked until handler finished (lightweight={concurrent_latency:?}, op={op_latency:?})"
    );
    out
}

/// Verifies on a single-worker Tokio runtime that a fast handler yields to `spawn_blocking` on its
/// first poll rather than executing synchronously on the worker thread, and that `GET /api/system`
/// completes while the offloaded future is in flight.
async fn assert_offloaded_json(app: Router, label: &str, method: &'static str, path: String, body: Option<Value>) -> Value {
    use std::future::Future;
    use std::task::Poll;

    let mut fut = Box::pin(dispatch(app.clone(), method, &path, body));
    let yielded = std::future::poll_fn(|cx| match fut.as_mut().poll(cx) {
        Poll::Pending => Poll::Ready(true),
        Poll::Ready(_) => Poll::Ready(false),
    })
    .await;
    assert!(yielded, "{label}: handler completed synchronously on the single Tokio worker without offloading");

    let (st_sys, sys_body) = dispatch(app, "GET", "/api/system", None).await;
    assert_eq!(st_sys, 200, "{label}: {sys_body}");

    let (st, out) = fut.await;
    assert_eq!(st, 200, "{label}: {out}");
    out
}

#[test]
fn branch_session_handler_does_not_block_single_tokio_worker() {
    use base64::Engine as _;

    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().unwrap();
    rt.block_on(async {
        tokio::spawn(async {
            let (app, e, _d, _ws) = app().await;
            let (st, ses) = dispatch(app.clone(), "POST", "/api/sessions", Some(json!({"agent_id": "planner"}))).await;
            assert_eq!(st, 200, "{ses}");
            let sid = ses["id"].as_str().unwrap().to_string();

            let mut payload = vec![0xCDu8; 8 << 20];
            payload[..8].copy_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
            let encoded = base64::engine::general_purpose::STANDARD.encode(&payload);
            let (st, run) = dispatch(
                app.clone(),
                "POST",
                &format!("/api/sessions/{sid}/runs"),
                Some(json!({
                    "input": "Messaggio con allegato",
                    "attachments": [{
                        "name": "allegato.png",
                        "mime": "image/png",
                        "data": encoded,
                    }]
                })),
            )
            .await;
            assert_eq!(st, 200, "{run}");
            let rid = run["run_id"].as_str().unwrap().to_string();
            for _ in 0..200 {
                if e.run_done(&rid) {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }

            let branched = assert_non_blocking_json(
                app,
                "branch_session",
                "POST",
                format!("/api/sessions/{sid}/branch"),
                Some(json!({"title": "Branch concorrente"})),
            )
            .await;
            assert_eq!(branched["parent_id"].as_str(), Some(sid.as_str()));
        })
        .await
        .unwrap();
    });
}

#[test]
fn checkpoint_and_rewind_handlers_do_not_block_single_tokio_worker() {
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().unwrap();
    rt.block_on(async {
        tokio::spawn(async {
            let (app, e, data, ws) = app().await;
            let (st, ses) = dispatch(app.clone(), "POST", "/api/sessions", Some(json!({"agent_id": "planner"}))).await;
            assert_eq!(st, 200, "{ses}");
            let sid = ses["id"].as_str().unwrap().to_string();

            let (st, run) = dispatch(app.clone(), "POST", &format!("/api/sessions/{sid}/runs"), Some(json!({"input": "Ciao"}))).await;
            assert_eq!(st, 200, "{run}");
            let rid = run["run_id"].as_str().unwrap().to_string();
            for _ in 0..200 {
                if e.run_done(&rid) {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }

            let ckpt_dir = data.path().join("checkpoints").join(&rid);
            std::fs::create_dir_all(&ckpt_dir).unwrap();
            let mut created = Vec::new();
            for i in 0..250 {
                let restore_name = format!("orig_{i}.txt");
                let created_name = format!("new_{i}.txt");
                std::fs::write(ws.path().join(&restore_name), format!("modified {i}\n").repeat(200)).unwrap();
                std::fs::write(ckpt_dir.join(&restore_name), format!("original {i}\n").repeat(200)).unwrap();
                std::fs::write(ws.path().join(&created_name), format!("created {i}\n").repeat(200)).unwrap();
                created.push(created_name);
            }
            std::fs::write(
                ckpt_dir.join(".aiw-run.json"),
                json!({"root": ws.path().display().to_string(), "created": created}).to_string(),
            )
            .unwrap();

            let list =
                assert_non_blocking_json(app.clone(), "session_checkpoints", "GET", format!("/api/sessions/{sid}/checkpoints"), None).await;
            assert_eq!(list.as_array().map(|a| a.len()), Some(1), "{list}");

            let info = assert_non_blocking_json(app.clone(), "run_checkpoint", "GET", format!("/api/runs/{rid}/checkpoint"), None).await;
            assert_eq!(info["restore"].as_array().map(|a| a.len()), Some(250));
            assert_eq!(info["delete"].as_array().map(|a| a.len()), Some(250));

            let rewound = assert_non_blocking_json(app, "run_rewind", "POST", format!("/api/runs/{rid}/rewind"), None).await;
            assert_eq!(rewound["restored"].as_array().map(|a| a.len()), Some(250));
            assert_eq!(rewound["deleted"].as_array().map(|a| a.len()), Some(250));
        })
        .await
        .unwrap();
    });
}

#[test]
fn harness_handlers_do_not_block_single_tokio_worker() {
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().unwrap();
    rt.block_on(async {
        tokio::spawn(async {
            let (app, _e, _d, _ws) = app().await;

            let imported = assert_non_blocking_json(
                app.clone(),
                "harness_import",
                "POST",
                "/api/harness/import".into(),
                Some(json!({"agent_id": "operator"})),
            )
            .await;
            let hid = imported["id"].as_str().unwrap().to_string();

            let list = assert_offloaded_json(app.clone(), "harness_list", "GET", "/api/harness".into(), None).await;
            assert_eq!(list.as_array().map(|a| a.len()), Some(1));

            let summary = assert_offloaded_json(app.clone(), "harness_summary", "GET", format!("/api/harness/{hid}"), None).await;
            assert_eq!(summary["id"].as_str(), Some(hid.as_str()));

            let v0 = assert_offloaded_json(app.clone(), "harness_version", "GET", format!("/api/harness/{hid}/versions/0"), None).await;
            assert!(v0["files"]["prompt.md"].is_string());

            let saved = assert_non_blocking_json(
                app.clone(),
                "harness_save",
                "POST",
                format!("/api/harness/{hid}/versions"),
                Some(json!({
                    "files": {"prompt.md": "Be concise and accurate.\n".repeat(100)},
                    "origin": "manuale",
                    "parent": {"harness_id": hid, "version": 0}
                })),
            )
            .await;
            assert_eq!(saved["version"].as_u64(), Some(1));

            let activated = assert_offloaded_json(
                app.clone(),
                "harness_activate",
                "POST",
                format!("/api/harness/{hid}/activate"),
                Some(json!({"version": 1, "expected_active": 0})),
            )
            .await;
            assert_eq!(activated["active"].as_u64(), Some(1));

            let binding =
                assert_offloaded_json(app.clone(), "harness_agent_binding", "GET", "/api/agents/operator/harness".into(), None).await;
            assert_eq!(binding["mode"], "none");

            let updated = assert_offloaded_json(
                app,
                "harness_set_agent_binding",
                "PUT",
                "/api/agents/operator/harness".into(),
                Some(json!({"mode": "own", "harness_id": hid})),
            )
            .await;
            assert_eq!(updated["mode"], "own");
        })
        .await
        .unwrap();
    });
}

#[test]
fn dataset_handlers_do_not_block_single_tokio_worker() {
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().unwrap();
    rt.block_on(async {
        tokio::spawn(async {
            let (app, _e, _d, _ws) = app().await;

            let suite = "id: somme\nname: Somme\ntasks:\n  - id: due\n    prompt: quanto fa 1+1?\n    graders: [{ kind: output_matches, pattern: '^2$' }]\n";
            let (st, saved_suite) = dispatch(app.clone(), "PUT", "/api/evals/somme", Some(json!({"text": suite}))).await;
            assert_eq!(st, 200, "{saved_suite}");

            let jsonl: String = (0..20)
                .map(|i| {
                    serde_json::to_string(&json!({
                        "messages": [
                            {"role": "user", "content": format!("Domanda numero {i}")},
                            {"role": "assistant", "content": format!("Risposta numero {i}")},
                        ]
                    }))
                    .unwrap()
                })
                .collect::<Vec<_>>()
                .join("\n");

            let imported = assert_non_blocking_json(
                app.clone(),
                "import_sft_dataset",
                "POST",
                "/api/dataset-import".into(),
                Some(json!({"name": "SFT Test", "jsonl": jsonl})),
            )
            .await;
            let ds_id = imported["id"].as_str().unwrap().to_string();

            let built = assert_non_blocking_json(
                app.clone(),
                "build_dataset",
                "POST",
                "/api/datasets".into(),
                Some(json!({"method": "grpo", "suite": "somme", "repeat": 100})),
            )
            .await;
            assert_eq!(built["method"], "grpo");

            let list = assert_offloaded_json(app.clone(), "datasets", "GET", "/api/datasets".into(), None).await;
            assert_eq!(list.as_array().map(|a| a.len()), Some(2));

            let single = assert_offloaded_json(app.clone(), "dataset", "GET", format!("/api/datasets/{ds_id}"), None).await;
            assert_eq!(single["id"].as_str(), Some(ds_id.as_str()));

            let deleted = assert_offloaded_json(app, "delete_dataset", "DELETE", format!("/api/datasets/{ds_id}"), None).await;
            assert_eq!(deleted, json!({"deleted": true}));
        })
        .await
        .unwrap();
    });
}
