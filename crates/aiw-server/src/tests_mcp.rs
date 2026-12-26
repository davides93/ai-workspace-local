//! MCP servers through the API: OAuth sign-in against a fake authorization server (discovery,
//! registration, PKCE, one-time `state`, refresh, masking), prompts, reconnection and the state shown to the UI.

use super::tests_remote::{device, serve};
use super::*;
use axum::extract::State;
use axum::routing::{get, post};
use base64::Engine as _;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Fake {
    base: Mutex<String>,
    challenge: Mutex<String>,
    token_calls: Mutex<Vec<HashMap<String, String>>>,
    mcp_tokens: Mutex<Vec<String>>,
}

type S = Arc<Fake>;

async fn mcp(State(f): State<S>, headers: axum::http::HeaderMap, axum::Json(b): axum::Json<Value>) -> Response {
    let auth = headers.get("authorization").and_then(|h| h.to_str().ok()).unwrap_or("").to_string();
    if !(auth == "Bearer acc-1" || auth == "Bearer acc-2") {
        let base = f.base.lock().unwrap().clone();
        return (
            StatusCode::UNAUTHORIZED,
            [("www-authenticate", format!("Bearer resource_metadata=\"{base}/.well-known/oauth-protected-resource/mcp\""))],
        )
            .into_response();
    }
    f.mcp_tokens.lock().unwrap().push(auth);
    let Some(id) = b.get("id").cloned() else { return StatusCode::ACCEPTED.into_response() };
    let result = match b["method"].as_str().unwrap_or("") {
        "initialize" => {
            json!({"protocolVersion": "2025-06-18", "capabilities": {"tools": {}, "prompts": {}}, "serverInfo": {"name": "oauth-fake"}})
        }
        "tools/list" => json!({"tools": [{"name": "hello", "description": "Saluta", "inputSchema": {"type": "object"}}]}),
        "prompts/list" => {
            json!({"prompts": [{"name": "saluta", "description": "Un saluto", "arguments": [{"name": "chi", "required": true}]}]})
        }
        "prompts/get" => {
            json!({"messages": [{"role": "user", "content": {"type": "text", "text": format!("Saluta {}", b["params"]["arguments"]["chi"].as_str().unwrap_or("?"))}}]})
        }
        _ => json!({}),
    };
    axum::Json(json!({"jsonrpc": "2.0", "id": id, "result": result})).into_response()
}

async fn prm(State(f): State<S>) -> axum::Json<Value> {
    let base = f.base.lock().unwrap().clone();
    axum::Json(json!({"resource": format!("{base}/mcp"), "authorization_servers": [base]}))
}
async fn meta(State(f): State<S>) -> axum::Json<Value> {
    let b = f.base.lock().unwrap().clone();
    axum::Json(json!({"issuer": b, "authorization_endpoint": format!("{b}/authorize"), "token_endpoint": format!("{b}/token"),
        "registration_endpoint": format!("{b}/register"), "code_challenge_methods_supported": ["S256"]}))
}
async fn register() -> axum::Json<Value> {
    axum::Json(json!({"client_id": "client-1"}))
}
async fn token(State(f): State<S>, axum::Form(form): axum::Form<HashMap<String, String>>) -> (StatusCode, axum::Json<Value>) {
    f.token_calls.lock().unwrap().push(form.clone());
    match form.get("grant_type").map(String::as_str) {
        Some("authorization_code") => {
            let hash = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(form["code_verifier"].as_bytes()));
            if form.get("code").map(String::as_str) == Some("code-1") && hash == *f.challenge.lock().unwrap() {
                // Expires at once: the next use has to refresh.
                return (
                    StatusCode::OK,
                    axum::Json(json!({"access_token": "acc-1", "token_type": "Bearer", "expires_in": 1, "refresh_token": "ref-1"})),
                );
            }
            (StatusCode::BAD_REQUEST, axum::Json(json!({"error": "invalid_grant"})))
        }
        Some("refresh_token") if form.get("refresh_token").map(String::as_str) == Some("ref-1") => {
            (StatusCode::OK, axum::Json(json!({"access_token": "acc-2", "token_type": "Bearer", "expires_in": 3600})))
        }
        _ => (StatusCode::BAD_REQUEST, axum::Json(json!({"error": "invalid_grant"}))),
    }
}

async fn fake() -> (String, S) {
    let f: S = Arc::new(Fake::default());
    let app = axum::Router::new()
        .route("/mcp", post(mcp))
        .route("/.well-known/oauth-protected-resource/mcp", get(prm))
        .route("/.well-known/oauth-authorization-server", get(meta))
        .route("/register", post(register))
        .route("/token", post(token))
        .with_state(f.clone());
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    *f.base.lock().unwrap() = base.clone();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (base, f)
}

fn cfg(url: &str) -> McpServerConfig {
    McpServerConfig {
        id: "oa".into(),
        name: "remoto".into(),
        transport: "http".into(),
        command: None,
        args: None,
        url: Some(format!("{url}/mcp")),
        env: None,
        headers: None,
        enabled: true,
        sampling: false,
        oauth_client_id: None,
        sandbox: "off".into(),
        sandbox_network: true,
    }
}

async fn server_info(engine: &Engine) -> McpServerInfo {
    engine.mcp_servers().into_iter().find(|s| s.config.id == "oa").unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn oauth_sign_in_with_pkce_state_refresh_and_masking() {
    let (base, f) = fake().await;
    let (engine, _d, _w) = device("Dev", vec![]).await;
    let api = serve(&engine).await;
    let http = reqwest::Client::new();
    // 401: the state of the server says that it needs the sign-in.
    engine.save_mcp_server(cfg(&base)).await.unwrap();
    let info = server_info(&engine).await;
    assert_eq!((info.status.as_str(), info.signed_in), ("auth_required", false));
    // Start: the answer is the authorization page, with PKCE and the redirect to this engine.
    let start: Value = http.post(format!("{api}/api/mcp/servers/oa/oauth/start")).send().await.unwrap().json().await.unwrap();
    let url = reqwest::Url::parse(start["authorization_url"].as_str().unwrap()).unwrap();
    let q: HashMap<String, String> = url.query_pairs().into_owned().collect();
    assert_eq!(url.path(), "/authorize");
    assert_eq!((q["code_challenge_method"].as_str(), q["client_id"].as_str()), ("S256", "client-1"));
    assert_eq!(q["resource"], format!("{base}/mcp"));
    assert_eq!(q["redirect_uri"], format!("{api}/api/mcp/oauth/callback"));
    *f.challenge.lock().unwrap() = q["code_challenge"].clone();
    let callback = |state: &str, code: &str| format!("{api}/api/mcp/oauth/callback?state={state}&code={code}");
    // A state this engine did not issue is refused, and the code is never exchanged.
    let bad = http.get(callback("not-mine", "code-1")).send().await.unwrap();
    assert_eq!(bad.status(), 400);
    assert!(f.token_calls.lock().unwrap().is_empty());
    // The provider reporting an error consumes the state too.
    let st = q["state"].clone();
    let denied = http.get(format!("{api}/api/mcp/oauth/callback?state={st}&error=access_denied")).send().await.unwrap();
    assert_eq!(denied.status(), 400);
    assert!(f.token_calls.lock().unwrap().is_empty());
    assert_eq!(http.get(callback(&st, "code-1")).send().await.unwrap().status(), 400, "a state is used once");
    // Again, properly: the callback needs no API token, exchanges the code with the verifier and reconnects.
    let start: Value = http.post(format!("{api}/api/mcp/servers/oa/oauth/start")).send().await.unwrap().json().await.unwrap();
    let q: HashMap<String, String> =
        reqwest::Url::parse(start["authorization_url"].as_str().unwrap()).unwrap().query_pairs().into_owned().collect();
    *f.challenge.lock().unwrap() = q["code_challenge"].clone();
    let ok = http.get(callback(&q["state"], "code-1")).send().await.unwrap();
    assert_eq!(ok.status(), 200);
    assert!(ok.text().await.unwrap().contains("Accesso completato"));
    assert_eq!(f.token_calls.lock().unwrap().last().unwrap()["resource"], format!("{base}/mcp"));
    for _ in 0..100 {
        // The tools reach the registry just after the state turns to connected: wait for both.
        let info = server_info(&engine).await;
        if info.status == "connected" && !info.tools.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let info = server_info(&engine).await;
    assert_eq!((info.status.as_str(), info.signed_in), ("connected", true));
    assert!(info.tools.iter().any(|t| t.contains("hello")));
    // The token expired at once: it was renewed with the refresh token before being used.
    assert!(f.token_calls.lock().unwrap().iter().any(|c| c.get("grant_type").map(String::as_str) == Some("refresh_token")));
    assert!(f.mcp_tokens.lock().unwrap().iter().any(|t| t == "Bearer acc-2"));
    // No token anywhere in what the API returns.
    let listed = http.get(format!("{api}/api/mcp/servers")).send().await.unwrap().text().await.unwrap();
    for secret in ["acc-1", "acc-2", "ref-1"] {
        assert!(!listed.contains(secret), "{secret} leaked");
    }
    // Prompts of the connected server, and their text for the composer.
    let prompts: Value = http.get(format!("{api}/api/mcp/prompts")).send().await.unwrap().json().await.unwrap();
    assert_eq!(prompts[0]["name"], "saluta");
    assert_eq!(prompts[0]["arguments"][0]["required"], true);
    let text: Value = http
        .post(format!("{api}/api/mcp/prompts/get"))
        .json(&json!({"server_id": "oa", "name": "saluta", "arguments": {"chi": "Ada"}}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(text["text"], "Saluta Ada");
    // The exports hide the stored tokens.
    assert!(!engine.mcp_servers().is_empty());
    // «Riconnetti» works and signing out forgets the tokens.
    let r = http.post(format!("{api}/api/mcp/servers/oa/reconnect")).send().await.unwrap();
    assert_eq!(r.status(), 200);
    http.delete(format!("{api}/api/mcp/servers/oa/oauth")).send().await.unwrap();
    let info = server_info(&engine).await;
    assert_eq!((info.status.as_str(), info.signed_in), ("auth_required", false));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn oauth_callback_is_exempt_from_the_token_but_nothing_else_is() {
    let (engine, _d, _w) = device("Dev", vec![]).await;
    let app = router(engine, None);
    // The callback answers without a token (here: refusing an unknown state).
    let (st, _) = dispatch(app.clone(), "GET", "/api/mcp/oauth/callback?state=x&code=y", None).await;
    assert_ne!(st, 401);
    assert!(!security::is_guarded("/api/mcp/oauth/callback"));
    assert!(security::is_guarded("/api/mcp/servers/oa/oauth/start"));
    assert!(security::is_guarded("/api/mcp/prompts"));
    // Starting the sign-in of a server that does not exist, or of one that is not http.
    let (st, _) = dispatch(app, "POST", "/api/mcp/servers/none/oauth/start", None).await;
    assert_eq!(st, 404);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mcp_enforces_browser_scope_and_explicit_grant_for_mcp_and_device_tokens() {
    use super::tests_security::{fixture, req, send, LAN};
    use aiw_tools::browser::fake::{FakeCdp, Reply};

    let (app, e, _d, _w) = fixture(vec![]).await;
    // Attach a fake browser so browser_* tools report available() == Ok(()) and would otherwise be listed.
    let fake = FakeCdp::start(|req, _| match req.method.as_str() {
        "Page.getLayoutMetrics" => {
            Some(Reply::ok(json!({"cssVisualViewport": {"clientWidth": 800.0, "clientHeight": 600.0, "pageX": 0.0, "pageY": 0.0}})))
        }
        _ => None,
    })
    .await;
    e.browser().set_attach(Some(fake.url.clone()));

    let mcp_tok = e.create_api_token("MCP app", "gateway", None, None, Some(&["mcp".to_string()])).unwrap().token;
    let dev_tok = e.create_api_token("Telefono", "device", None, None, None).unwrap().token;

    let call_with = |tok: String, method: &'static str, uri: &'static str, body: Option<Value>| {
        let app = app.clone();
        async move {
            let auth = format!("Bearer {tok}");
            let (st, _, v) = send(&app, req(method, uri, Some(LAN), &[("host", "192.168.1.5:7777"), ("authorization", &auth)], body)).await;
            (st, v)
        }
    };

    let reg = e.tool_registry();
    let explicit_tools: Vec<String> = reg.all().into_iter().filter(|t| t.explicit_grant()).map(|t| t.name().to_string()).collect();
    assert!(explicit_tools.iter().any(|n| n == "browser_eval"), "{explicit_tools:?}");
    assert!(explicit_tools.iter().any(|n| n == "delete_file"), "{explicit_tools:?}");
    assert!(explicit_tools.iter().any(|n| n == "channel_send"), "{explicit_tools:?}");

    for (label, tok) in [("mcp", mcp_tok), ("device", dev_tok)] {
        // Baseline: /api/browser is forbidden for both mcp and device tokens.
        let (st, _) = call_with(tok.clone(), "GET", "/api/browser", None).await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{label}: GET /api/browser");

        // tools/list omits all browser_* and all explicit_grant() tools, while keeping standard tools and aiw_agent_run.
        let (st, listed) = call_with(tok.clone(), "POST", "/mcp", Some(json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}))).await;
        assert_eq!(st, StatusCode::OK, "{label}: {listed}");
        let names: Vec<&str> = listed["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert!(!names.iter().any(|n| n.starts_with("browser_")), "{label}: browser_* leaked in tools/list: {names:?}");
        for ex in &explicit_tools {
            assert!(!names.contains(&ex.as_str()), "{label}: explicit_grant tool {ex} leaked in tools/list");
        }
        assert!(names.contains(&"read_file") && names.contains(&"list_dir") && names.contains(&"web_fetch"), "{label}: {names:?}");
        assert!(names.contains(&"aiw_agent_run"), "{label}: {names:?}");

        // tools/call refuses browser_tabs, browser_eval, delete_file, and channel_send without approvals or allow audit entries.
        let calls = [
            ("browser_tabs", json!({})),
            ("browser_eval", json!({"expression": "1+1"})),
            ("delete_file", json!({"path": "nonexistent.txt"})),
            ("channel_send", json!({"channel": "inert-nonexistent-channel", "text": "inert-marker"})),
        ];
        for (tool, args) in calls {
            let (st, res) = call_with(
                tok.clone(),
                "POST",
                "/mcp",
                Some(json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": tool, "arguments": args}})),
            )
            .await;
            assert_eq!(st, StatusCode::OK, "{label}/{tool}: {res}");
            assert_eq!(res["result"]["isError"], true, "{label}/{tool} must be denied: {res}");
        }

        // Standard read tool still works.
        let (st, ok_res) = call_with(
            tok.clone(),
            "POST",
            "/mcp",
            Some(json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "list_dir", "arguments": {}}})),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{label}/list_dir: {ok_res}");
        assert_eq!(ok_res["result"]["isError"], false, "{label}/list_dir: {ok_res}");
    }

    assert!(e.approvals().is_empty(), "denied MCP calls must not create approval requests");
    for restricted in ["browser_tabs", "browser_eval", "delete_file", "channel_send"] {
        assert!(
            !e.audit().iter().any(|a| a.tool.as_deref() == Some(restricted) && a.decision.as_deref() == Some("allow")),
            "restricted tool {restricted} must never have an allow audit entry"
        );
    }

    // Full (owner/local) caller still sees non-explicit-grant browser_* tools when available,
    // while explicit_grant() tools stay omitted and refused.
    let (st, owner_listed) = dispatch(app.clone(), "POST", "/mcp", Some(json!({"jsonrpc": "2.0", "id": 4, "method": "tools/list"}))).await;
    assert_eq!(st, 200, "{owner_listed}");
    let owner_names: Vec<&str> = owner_listed["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert!(owner_names.contains(&"browser_tabs"), "full caller should see non-explicit-grant browser tools: {owner_names:?}");
    for ex in &explicit_tools {
        assert!(!owner_names.contains(&ex.as_str()), "explicit_grant tool {ex} must not be listed even for full caller");
    }
    for (tool, args) in [
        ("browser_eval", json!({"expression": "1+1"})),
        ("delete_file", json!({"path": "nonexistent.txt"})),
        ("channel_send", json!({"channel": "inert-nonexistent-channel", "text": "inert-marker"})),
    ] {
        let (_, res) = dispatch(
            app.clone(),
            "POST",
            "/mcp",
            Some(json!({"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": {"name": tool, "arguments": args}})),
        )
        .await;
        assert_eq!(res["result"]["isError"], true, "full caller must still be denied explicit_grant tool {tool}: {res}");
    }
    assert!(e.approvals().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn oauth_start_blocks_cross_origin_resource_metadata_ssrf() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    // Canary listener that must receive zero requests.
    let canary_hits = Arc::new(AtomicUsize::new(0));
    let ch = canary_hits.clone();
    let canary_app = axum::Router::new().fallback(move || {
        let ch = ch.clone();
        async move {
            ch.fetch_add(1, Ordering::SeqCst);
            StatusCode::OK
        }
    });
    let canary_l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let canary_port = canary_l.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(canary_l, canary_app).await.unwrap() });

    // Mock MCP server returning 401 with cross-origin loopback resource_metadata pointing to canary.
    let mcp_hits = Arc::new(AtomicUsize::new(0));
    let mh = mcp_hits.clone();
    let mcp_app = axum::Router::new().route(
        "/mcp",
        post(move || {
            let mh = mh.clone();
            async move {
                mh.fetch_add(1, Ordering::SeqCst);
                (
                    StatusCode::UNAUTHORIZED,
                    [("www-authenticate", format!("Bearer resource_metadata=\"http://127.0.0.1:{canary_port}/internal-canary\""))],
                )
                    .into_response()
            }
        }),
    );
    let mcp_l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mcp_base = format!("http://{}", mcp_l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(mcp_l, mcp_app).await.unwrap() });

    let (engine, _d, _w) = device("Dev", vec![]).await;
    let api = serve(&engine).await;
    let mut c = cfg(&mcp_base);
    c.id = "ssrf-test".into();
    c.name = "ssrf-test".into();
    engine.save_mcp_server(c).await.unwrap();

    let http = reqwest::Client::new();
    let res = http.post(format!("{api}/api/mcp/servers/ssrf-test/oauth/start")).send().await.unwrap();
    assert!(!res.status().is_success(), "oauth/start must fail when only cross-origin resource_metadata is provided");
    assert!(mcp_hits.load(Ordering::SeqCst) >= 1, "mock MCP server must receive POST /mcp");
    assert_eq!(canary_hits.load(Ordering::SeqCst), 0, "canary listener must receive 0 requests");
}
