//! Live gateway request logs (`/api/gateway/logs`, `/api/gateway/logs/stream`, `/api/gateway/logs/capture`):
//! SSE streaming, `/v1/*` telemetry, 401/403 rejection logging without credential leaks, scope enforcement,
//! clear, and session payload capture toggle.

use super::tests_security::{fixture, req, send, LAN, LOOPBACK};
use super::*;
use aiw_runtimes::{ChatDelta, TokenUsage};
use http_body_util::BodyExt;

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
    assert_eq!(snap["entries"].as_array().unwrap().len(), 5);

    let (st, _, _) = send(&app, req("DELETE", "/api/gateway/logs", None, &[], None)).await;
    assert_eq!(st, StatusCode::OK);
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
