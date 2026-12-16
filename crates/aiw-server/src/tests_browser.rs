//! The live view of the browser over the real router: who may see and drive it, what a frame looks like, that the input is
//! the person's only, and that nothing of it (frames, keys, typed text, titles, addresses) is in the audit or in an error.

use super::tests_security::{fixture, req, send, LAN};
use super::*;
use aiw_tools::browser::fake::{FakeCdp, Reply};
use aiw_tools::{ToolContext, ToolOutput};

fn token(e: &Engine, kind: &str) -> String {
    format!("Bearer {}", e.create_api_token("Prova", kind, None, None, None).unwrap().token)
}

async fn as_token(app: &Router, auth: &str, method: &str, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
    let (st, _, v) = send(app, req(method, uri, Some(LAN), &[("host", "192.168.1.5:7777"), ("authorization", auth)], body)).await;
    (st, v)
}

/// An engine whose browser is a fake Chrome the person attached, with its tab open (an action of the agent started it).
async fn running() -> (Router, Engine, FakeCdp, tempfile::TempDir, tempfile::TempDir) {
    let (app, e, a, b) = fixture(vec![]).await;
    let fake = FakeCdp::start(|req, _| match req.method.as_str() {
        "Page.getLayoutMetrics" => {
            Some(Reply::ok(json!({"cssVisualViewport": {"clientWidth": 800.0, "clientHeight": 600.0, "pageX": 0.0, "pageY": 0.0}})))
        }
        "Page.captureScreenshot" => Some(Reply::ok(json!({"data": "SlBFRy1EQVRJ"}))),
        _ => None,
    })
    .await;
    e.browser().set_attach(Some(fake.url.clone()));
    let ctx = ToolContext::new("run1", e.workspace_root());
    let out: ToolOutput = e.tool_registry().get("browser_snapshot").unwrap().call(json!({}), &ctx).await.unwrap();
    assert!(!out.is_error, "{}", out.content);
    (app, e, fake, a, b)
}

#[tokio::test]
async fn the_live_view_is_the_owners_a_paired_device_neither_sees_nor_drives_the_browser() {
    let (app, e, _fake, _a, _b) = running().await;
    use crate::scopes::{required_scope, Required};
    use aiw_engine::tokens::Scope;
    let routes = [
        ("GET", "/api/browser", None),
        ("GET", "/api/browser/frame", None),
        ("POST", "/api/browser/control", Some(json!({"action": "take"}))),
        ("POST", "/api/browser/input", Some(json!({"type": "text", "text": "x"}))),
        ("POST", "/api/browser/dialog", Some(json!({"action": "accept"}))),
    ];
    for (method, path, _) in &routes {
        assert_eq!(required_scope(method, path), Some(Required::Scope(Scope::Full)), "{method} {path}");
    }
    let (dev, gw) = (token(&e, "device"), token(&e, "gateway"));
    for (method, path, body) in &routes {
        for (who, auth) in [("device", &dev), ("gateway", &gw)] {
            let (st, v) = as_token(&app, auth, method, path, body.clone()).await;
            assert_eq!(st, StatusCode::FORBIDDEN, "{who}: {method} {path}: {v}");
            assert!(!v.to_string().contains("e.example") && !v.to_string().contains("JPEG"), "{who}: {v}");
        }
    }
    // The paired device did not move anything: the agent still has the browser.
    assert_eq!(e.browser_state().await.control.mode, aiw_tools::browser::Mode::Agent);
    // The owner (this computer) gets through.
    let (st, v) = dispatch(app.clone(), "GET", "/api/browser", None).await;
    assert_eq!((st, v["running"].clone(), v["mode"].clone()), (200, json!(true), json!("agent")), "{v}");
}

#[tokio::test]
async fn the_frame_is_a_json_data_url_that_is_never_cached_and_never_starts_a_browser() {
    let (app, _e, _fake, _a, _b) = running().await;
    let (st, headers, v) = send(&app, req("GET", "/api/browser/frame", None, &[], None)).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    assert_eq!(headers.get("cache-control").and_then(|h| h.to_str().ok()), Some("no-store"));
    assert_eq!((v["running"].clone(), v["width"].clone(), v["height"].clone()), (json!(true), json!(800), json!(600)));
    assert_eq!(v["image"], "data:image/jpeg;base64,SlBFRy1EQVRJ");
    // The state is not cached either.
    let (_, headers, _) = send(&app, req("GET", "/api/browser", None, &[], None)).await;
    assert_eq!(headers.get("cache-control").and_then(|h| h.to_str().ok()), Some("no-store"));
    // With no browser running the route says so and does not launch one.
    let (app2, e2, _a2, _b2) = fixture(vec![]).await;
    let (st, v) = dispatch(app2.clone(), "GET", "/api/browser/frame", None).await;
    assert_eq!((st, v), (200, json!({"running": false})));
    assert!(!e2.browser_state().await.running);
}

#[tokio::test]
async fn the_person_takes_the_browser_types_in_it_and_gives_it_back() {
    let (app, e, fake, _a, _b) = running().await;
    let post = |path: &'static str, body: Value| {
        let app = app.clone();
        async move { dispatch(app, "POST", path, Some(body)).await }
    };
    // Not their turn: the input is refused and nothing reaches the page.
    let (st, v) = post("/api/browser/input", json!({"type": "text", "text": "PASSWORD-DI-PROVA"})).await;
    assert_eq!(st, 409, "{v}");
    assert!(!v.to_string().contains("PASSWORD-DI-PROVA"), "{v}");
    assert!(fake.commands("Input.insertText").is_empty());
    let (st, v) = post("/api/browser/control", json!({"action": "take"})).await;
    assert_eq!((st, v["mode"].clone()), (200, json!("human")), "{v}");
    let (st, v) = post("/api/browser/input", json!({"type": "text", "text": "PASSWORD-DI-PROVA"})).await;
    assert_eq!((st, v), (200, json!({})));
    assert_eq!(fake.commands("Input.insertText")[0].params["text"], "PASSWORD-DI-PROVA");
    let (st, _) = post("/api/browser/input", json!({"type": "click", "x": 0.5, "y": 0.5})).await;
    assert_eq!(st, 200);
    let (st, v) = post("/api/browser/control", json!({"action": "give_back"})).await;
    assert_eq!((st, v["mode"].clone(), v["stale"].clone()), (200, json!("agent"), json!(true)), "{v}");
    // Back to the agent: the person's input is refused again.
    assert_eq!(post("/api/browser/input", json!({"type": "text", "text": "x"})).await.0, 409);

    // Nothing the person typed is in the audit or in what the API said; the rows are the transitions.
    let rows: Vec<_> = e.audit().into_iter().filter(|a| a.action == "browser.control").collect();
    assert_eq!(rows.len(), 2, "{rows:?}");
    for a in e.audit() {
        assert!(!a.detail.contains("PASSWORD-DI-PROVA") && !a.detail.contains("JPEG"), "{a:?}");
    }
}

#[tokio::test]
async fn bodies_that_do_not_fit_are_refused_with_a_fixed_sentence_that_never_quotes_what_was_typed() {
    let (app, _e, _fake, _a, _b) = running().await;
    let typed = "PASSWORD-DI-PROVA";
    let bodies = [
        format!(r#"{{"type":"text","text":"{typed}"#),        // cut off
        format!(r#"{{"type":"tastiera","text":"{typed}"}}"#), // an unknown kind
        format!(r#"{{"type":"key","key":"{typed}"}}"#),       // a key that does not exist
        format!(r#"{{"type":"text","text":"{typed}","extra":{typed:?}}}"#),
        typed.to_string(),
    ];
    for body in bodies {
        use tower::ServiceExt;
        let r = axum::http::Request::builder()
            .method("POST")
            .uri("/api/browser/input")
            .header("content-type", "application/json")
            .body(Body::from(body.clone()))
            .unwrap();
        let res = app.clone().oneshot(r).await.unwrap();
        let status = res.status().as_u16();
        let text = String::from_utf8_lossy(&axum::body::to_bytes(res.into_body(), 1 << 20).await.unwrap()).into_owned();
        assert!(status == 400 || status == 409, "{body}: {status} {text}");
        assert!(!text.contains(typed), "{body}: the error quotes what was typed: {text}");
    }
    let (st, v) = dispatch(app.clone(), "POST", "/api/browser/control", Some(json!({"action": "vola"}))).await;
    assert_eq!(st, 400, "{v}");
    let (st, _) = dispatch(app.clone(), "POST", "/api/browser/dialog", Some(json!({"action": "boh"}))).await;
    assert_eq!(st, 400);
}

/// A writer that keeps everything the logs say.
#[derive(Clone, Default)]
struct Captured(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for Captured {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Captured {
    type Writer = Captured;
    fn make_writer(&'a self) -> Captured {
        self.clone()
    }
}

#[tokio::test]
async fn nothing_the_person_types_or_sees_reaches_the_logs_and_the_addresses_in_them_have_no_query() {
    use tracing_subscriber::util::SubscriberInitExt;
    let logs = Captured::default();
    // The most the app can log: everything at `trace`, with the rules that hold whatever `RUST_LOG` says.
    let filter =
        aiw_core::QUIET_LOG_TARGETS.iter().fold(tracing_subscriber::EnvFilter::new("trace"), |f, d| f.add_directive(d.parse().unwrap()));
    let _guard = tracing_subscriber::fmt().with_env_filter(filter).with_writer(logs.clone()).with_ansi(false).finish().set_default();
    let (app, e, fake, _a, _b) = running().await;
    let (typed, code) = ("PASSWORD-DI-PROVA", "CODICE-DI-PROVA");
    for (path, body) in [
        ("/api/browser/control", json!({"action": "take"})),
        ("/api/browser/input", json!({"type": "text", "text": typed})),
        ("/api/browser/input", json!({"type": "key", "key": "x"})),
        ("/api/browser/input", json!({"type": "click", "x": 0.5, "y": 0.5})),
    ] {
        let (st, v) = dispatch(app.clone(), "POST", path, Some(body)).await;
        assert_eq!(st, 200, "{path}: {v}");
    }
    let (st, _) = dispatch(app.clone(), "GET", "/api/browser/frame", None).await;
    assert_eq!(st, 200);
    // A page that asks for an address the policy refuses, with a code in its query: it is logged (that is useful), without the query.
    fake.push(aiw_tools::browser::fake::event(
        Some("S2"),
        "Fetch.requestPaused",
        json!({"requestId": "r1", "request": {"url": format!("http://127.0.0.1:9/cb?code={code}#t={code}")}}),
    ));
    fake.wait_for(|r| r.method == "Fetch.failRequest").await;
    let (st, _) = dispatch(app.clone(), "POST", "/api/browser/control", Some(json!({"action": "give_back"}))).await;
    assert_eq!(st, 200);
    let text = String::from_utf8_lossy(&logs.0.lock().unwrap()).into_owned();
    for secret in [typed, code, "JPEG-DATI", "SlBFRy1EQVRJ"] {
        assert!(!text.contains(secret), "{secret} is in the logs:\n{text}");
    }
    assert!(text.contains("request blocked by network policy") && text.contains("127.0.0.1:9/cb"), "the block is logged:\n{text}");
    drop(e);
}

#[tokio::test]
async fn a_phone_looks_only_after_the_computer_says_yes_and_only_looks() {
    let (app, e, _fake, _a, _b) = running().await;
    let dev = token(&e, "device");
    let other = token(&e, "device");
    let gw = token(&e, "gateway");

    // Without a yes: no frame; the state says there is no request. A gateway token is no device.
    let (st, v) = as_token(&app, &dev, "GET", "/api/browser/view", None).await;
    assert_eq!((st, v["state"].as_str()), (StatusCode::OK, Some("none")), "{v}");
    let (st, v) = as_token(&app, &dev, "GET", "/api/browser/view/frame", None).await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{v}");
    assert_eq!(as_token(&app, &gw, "POST", "/api/browser/view/request", None).await.0, StatusCode::FORBIDDEN);

    // Asking is not a yes, and the phone cannot answer for itself: the answering routes are the computer's.
    let (st, v) = as_token(&app, &dev, "POST", "/api/browser/view/request", None).await;
    assert_eq!((st, v["state"].as_str()), (StatusCode::OK, Some("pending")), "{v}");
    assert_eq!(as_token(&app, &dev, "GET", "/api/browser/view/frame", None).await.0, StatusCode::FORBIDDEN);
    assert_eq!(as_token(&app, &dev, "GET", "/api/browser/view/requests", None).await.0, StatusCode::FORBIDDEN);
    let (_, v) = dispatch(app.clone(), "GET", "/api/browser/view/requests", None).await;
    let id = v["requests"][0]["id"].as_str().expect("the computer sees the request").to_string();
    assert_eq!(as_token(&app, &dev, "POST", &format!("/api/browser/view/requests/{id}/approve"), None).await.0, StatusCode::FORBIDDEN);
    assert_eq!(as_token(&app, &dev, "POST", "/api/browser/view/revoke", None).await.0, StatusCode::FORBIDDEN);

    // The computer says yes: this phone gets frames, another phone does not, and nothing else opens.
    let (st, _) = dispatch(app.clone(), "POST", &format!("/api/browser/view/requests/{id}/approve"), None).await;
    assert_eq!(st, StatusCode::OK);
    let (st, v) = as_token(&app, &dev, "GET", "/api/browser/view/frame", None).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    assert!(v["image"].as_str().is_some_and(|i| i.starts_with("data:image/jpeg;base64,")), "{v}");
    assert_eq!(as_token(&app, &other, "GET", "/api/browser/view/frame", None).await.0, StatusCode::FORBIDDEN);
    for (method, path, body) in [
        ("GET", "/api/browser", None),
        ("GET", "/api/browser/frame", None),
        ("POST", "/api/browser/control", Some(json!({"action": "take"}))),
        ("POST", "/api/browser/input", Some(json!({"type": "text", "text": "x"}))),
        ("POST", "/api/browser/dialog", Some(json!({"action": "accept"}))),
    ] {
        assert_eq!(as_token(&app, &dev, method, path, body).await.0, StatusCode::FORBIDDEN, "{method} {path}");
    }
    assert_eq!(e.browser_state().await.control.mode, aiw_tools::browser::Mode::Agent, "looking does not move the agent");

    // «Basta» on the computer ends it at once.
    let (st, _) = dispatch(app.clone(), "POST", "/api/browser/view/revoke", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(as_token(&app, &dev, "GET", "/api/browser/view/frame", None).await.0, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn device_and_a2a_tokens_cannot_invoke_browser_tools_or_approve_browser_actions() {
    use aiw_runtimes::ScriptedBackend;
    use std::sync::Arc;
    use std::time::Duration;

    let (app, e, _fake, _a, _b) = running().await;
    let dev = token(&e, "device");
    let a2a_scopes = vec!["a2a".to_string()];
    let a2a = format!("Bearer {}", e.create_api_token("A2A client", "gateway", None, None, Some(&a2a_scopes)).unwrap().token);

    // 1. Both Device and A2a tokens receive 403 on GET /api/browser.
    assert_eq!(as_token(&app, &dev, "GET", "/api/browser", None).await.0, StatusCode::FORBIDDEN);
    assert_eq!(as_token(&app, &a2a, "GET", "/api/browser", None).await.0, StatusCode::FORBIDDEN);

    // 2. Sessions route: POST /api/sessions + POST /api/sessions/{id}/runs with Device token.
    let backend_ses =
        ScriptedBackend::new(vec![ScriptedBackend::tool_turn("t1", "browser_tabs", json!({})), ScriptedBackend::text_turn("Fatto")]);
    e.register_native_runtime("llama-embedded", Arc::new(backend_ses.clone()));
    let (st, ses) = as_token(&app, &dev, "POST", "/api/sessions", Some(json!({"agent_id": "browser"}))).await;
    assert_eq!(st, StatusCode::OK, "{ses}");
    let sid = ses["id"].as_str().unwrap().to_string();
    let (st, run_v) = as_token(&app, &dev, "POST", &format!("/api/sessions/{sid}/runs"), Some(json!({"input": "Elenca le schede"}))).await;
    assert_eq!(st, StatusCode::OK, "{run_v}");
    let run_id = run_v["run_id"].as_str().unwrap().to_string();
    for _ in 0..300 {
        if e.run_done(&run_id) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(e.run_done(&run_id));
    {
        let reqs = backend_ses.requests.lock().unwrap();
        assert!(!reqs.is_empty());
        assert!(
            reqs[0].tools.iter().all(|t| !aiw_engine::is_browser_tool(&t.function.name)),
            "session run with Device token exposed browser_* tools: {:?}",
            reqs[0].tools.iter().map(|t| &t.function.name).collect::<Vec<_>>()
        );
    }

    // 3. AG-UI route: POST /agui/browser with Device token.
    let backend_agui =
        ScriptedBackend::new(vec![ScriptedBackend::tool_turn("t2", "browser_tabs", json!({})), ScriptedBackend::text_turn("Fatto agui")]);
    e.register_native_runtime("llama-embedded", Arc::new(backend_agui.clone()));
    let agui_body = json!({
        "threadId": "thr-dev-browser",
        "runId": "r-dev-browser",
        "messages": [{"id": "m1", "role": "user", "content": "Elenca le schede"}]
    });
    let mut r = req("POST", "/agui/browser", Some(LAN), &[("host", "192.168.1.5:7777"), ("authorization", dev.as_str())], Some(agui_body));
    r.extensions_mut().insert(crate::security::TlsConn);
    let res = tower::ServiceExt::oneshot(app.clone(), r).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let _ = axum::body::to_bytes(res.into_body(), 1 << 20).await.unwrap();
    {
        let reqs = backend_agui.requests.lock().unwrap();
        assert!(!reqs.is_empty());
        assert!(
            reqs[0].tools.iter().all(|t| !aiw_engine::is_browser_tool(&t.function.name)),
            "AG-UI run with Device token exposed browser_* tools: {:?}",
            reqs[0].tools.iter().map(|t| &t.function.name).collect::<Vec<_>>()
        );
    }

    // 4. A2A route: POST /a2a (SendMessage with metadata.agent = "browser") with A2a token.
    let backend_a2a =
        ScriptedBackend::new(vec![ScriptedBackend::tool_turn("t3", "browser_tabs", json!({})), ScriptedBackend::text_turn("Fatto a2a")]);
    e.register_native_runtime("llama-embedded", Arc::new(backend_a2a.clone()));
    let a2a_body = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "SendMessage",
        "params": {
            "message": {
                "messageId": "m-a2a-1",
                "role": "ROLE_USER",
                "parts": [{"text": "Elenca le schede"}]
            },
            "metadata": {"agent": "browser"}
        }
    });
    let (st, a2a_res) = as_token(&app, &a2a, "POST", "/a2a", Some(a2a_body)).await;
    assert_eq!(st, StatusCode::OK, "{a2a_res}");
    {
        let reqs = backend_a2a.requests.lock().unwrap();
        assert!(!reqs.is_empty());
        assert!(
            reqs[0].tools.iter().all(|t| !aiw_engine::is_browser_tool(&t.function.name)),
            "A2A run exposed browser_* tools: {:?}",
            reqs[0].tools.iter().map(|t| &t.function.name).collect::<Vec<_>>()
        );
    }

    // Audit confirms browser_tabs was never allowed/executed.
    let (st, audit_v) = dispatch(app.clone(), "GET", "/api/audit", None).await;
    assert_eq!(st, StatusCode::OK);
    let entries = audit_v.as_array().expect("audit array");
    assert!(
        entries.iter().all(|a| !(a["tool"].as_str() == Some("browser_tabs") && a["decision"].as_str() == Some("allow"))),
        "browser_tabs must never be allowed in audit: {entries:?}"
    );

    // 5. POST /api/approvals/{id} with Device token on a pending `browser_click` approval returns 403.
    let backend_click = ScriptedBackend::new(vec![
        ScriptedBackend::tool_turn("c1", "browser_click", json!({"ref": "1"})),
        ScriptedBackend::text_turn("Fatto click"),
    ]);
    e.register_native_runtime("llama-embedded", Arc::new(backend_click));
    let (st, owner_ses) = dispatch(app.clone(), "POST", "/api/sessions", Some(json!({"agent_id": "browser"}))).await;
    assert_eq!(st, StatusCode::OK, "{owner_ses}");
    let owner_sid = owner_ses["id"].as_str().unwrap().to_string();
    let (st, owner_run_v) =
        dispatch(app.clone(), "POST", &format!("/api/sessions/{owner_sid}/runs"), Some(json!({"input": "Clicca il pulsante"}))).await;
    assert_eq!(st, StatusCode::OK, "{owner_run_v}");
    let owner_run_id = owner_run_v["run_id"].as_str().unwrap().to_string();
    let apr_id = {
        let mut found = None;
        for _ in 0..300 {
            if let Some(a) = e.approvals().into_iter().find(|a| a.tool == "browser_click") {
                found = Some(a.id);
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        found.expect("expected pending browser_click approval")
    };
    let (st, v) = as_token(&app, &dev, "POST", &format!("/api/approvals/{apr_id}"), Some(json!({"decision": "allow"}))).await;
    assert_eq!(st, StatusCode::FORBIDDEN, "Device token must get 403 on browser_click approval: {v}");
    assert_eq!(e.approvals().len(), 1, "approval must stay open after 403");

    // Owner on loopback can approve it (200).
    let (st, v) = dispatch(app.clone(), "POST", &format!("/api/approvals/{apr_id}"), Some(json!({"decision": "allow"}))).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    for _ in 0..300 {
        if e.run_done(&owner_run_id) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(e.run_done(&owner_run_id));
}

#[tokio::test]
async fn agui_resume_with_device_token_returns_403_for_browser_click_approval() {
    use aiw_runtimes::ScriptedBackend;
    use std::sync::Arc;

    let (app, e, _fake, _a, _b) = running().await;
    let backend = ScriptedBackend::new(vec![
        ScriptedBackend::tool_turn("c1", "browser_click", json!({"ref": "1"})),
        ScriptedBackend::text_turn("Fatto"),
    ]);
    e.register_native_runtime("llama-embedded", Arc::new(backend));

    // Owner starts an AG-UI run on `browser` with interrupts enabled; `browser_click` pauses for approval.
    let start_body = json!({
        "threadId": "thr-browser-resume",
        "runId": "r1",
        "messages": [{"id": "m1", "role": "user", "content": "Clicca il pulsante"}],
        "forwardedProps": {"aiw": {"interactive": ["interrupts"]}}
    });
    let res = tower::ServiceExt::oneshot(app.clone(), req("POST", "/agui/browser", None, &[], Some(start_body))).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = String::from_utf8(axum::body::to_bytes(res.into_body(), 1 << 20).await.unwrap().to_vec()).unwrap();
    let interrupt_id = body
        .lines()
        .filter_map(|l| l.strip_prefix("data: "))
        .filter_map(|d| serde_json::from_str::<Value>(d).ok())
        .find(|ev| ev["type"] == "RUN_FINISHED")
        .and_then(|ev| ev["outcome"]["interrupts"][0]["id"].as_str().map(String::from))
        .expect("expected RUN_FINISHED interrupt for browser_click");
    assert_eq!(e.approvals().len(), 1);

    // Paired device attempts AG-UI resume to approve `browser_click`: must return 403 and keep approval open.
    let dev = token(&e, "device");
    let resume_body = json!({
        "threadId": "thr-browser-resume",
        "runId": "r2",
        "messages": [{"id": "m1", "role": "user", "content": "Clicca il pulsante"}],
        "resume": [{"interruptId": interrupt_id, "status": "resolved", "payload": {"approved": true}}]
    });
    let mut r = req(
        "POST",
        "/agui/browser",
        Some(LAN),
        &[("host", "192.168.1.5:7777"), ("authorization", dev.as_str())],
        Some(resume_body.clone()),
    );
    r.extensions_mut().insert(crate::security::TlsConn);
    let res = tower::ServiceExt::oneshot(app.clone(), r).await.unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN, "Device AG-UI resume on browser_click must return 403");
    assert_eq!(e.approvals().len(), 1, "approval must remain open after 403");

    // Owner denies via AG-UI resume to cleanly finish the run.
    let mut owner_deny = resume_body;
    owner_deny["resume"][0]["payload"] = json!({"approved": false});
    let res = tower::ServiceExt::oneshot(app.clone(), req("POST", "/agui/browser", None, &[], Some(owner_deny))).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let _ = axum::body::to_bytes(res.into_body(), 1 << 20).await.unwrap();
    assert!(e.approvals().is_empty());
}
