//! OAuth against a fake authorization server running on loopback.

use super::*;
use axum::extract::State;
use axum::routing::{get, post};
use axum::{Form, Json, Router};
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct As {
    base: Mutex<String>,
    token_endpoint: Mutex<Option<String>>,
    issuer: Mutex<Option<String>>,
    prm_resource: Mutex<Option<String>>,
    prm_auth_server: Mutex<Option<String>>,
    no_pkce: Mutex<bool>,
    registered: Mutex<Vec<Value>>,
    challenge: Mutex<String>,
    token_calls: Mutex<Vec<HashMap<String, String>>>,
}

type S = Arc<As>;

async fn prm(State(s): State<S>) -> Json<Value> {
    let base = s.base.lock().unwrap().clone();
    let resource = s.prm_resource.lock().unwrap().clone().unwrap_or(format!("{base}/mcp"));
    let auth_server = s.prm_auth_server.lock().unwrap().clone().unwrap_or(base);
    Json(json!({"resource": resource, "authorization_servers": [auth_server]}))
}

async fn meta(State(s): State<S>) -> Json<Value> {
    let base = s.base.lock().unwrap().clone();
    let mut m = json!({
        "issuer": s.issuer.lock().unwrap().clone().unwrap_or(base.clone()),
        "authorization_endpoint": format!("{base}/authorize"),
        "token_endpoint": s.token_endpoint.lock().unwrap().clone().unwrap_or(format!("{base}/token")),
        "registration_endpoint": format!("{base}/register"),
        "code_challenge_methods_supported": ["S256"]
    });
    if *s.no_pkce.lock().unwrap() {
        m.as_object_mut().unwrap().remove("code_challenge_methods_supported");
    }
    Json(m)
}

async fn register(State(s): State<S>, Json(body): Json<Value>) -> Json<Value> {
    s.registered.lock().unwrap().push(body);
    Json(json!({"client_id": "client-1"}))
}

async fn token(State(s): State<S>, Form(f): Form<HashMap<String, String>>) -> (axum::http::StatusCode, Json<Value>) {
    s.token_calls.lock().unwrap().push(f.clone());
    let bad = |m: &str| (axum::http::StatusCode::BAD_REQUEST, Json(json!({"error": "invalid_grant", "error_description": m})));
    match f.get("grant_type").map(String::as_str) {
        Some("authorization_code") => {
            let verifier = f.get("code_verifier").cloned().unwrap_or_default();
            let hash = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
            if f.get("code").map(String::as_str) != Some("code-1") || hash != *s.challenge.lock().unwrap() {
                return bad("codice o verifier non validi");
            }
            (
                axum::http::StatusCode::OK,
                Json(json!({"access_token": "acc-1", "token_type": "Bearer", "expires_in": 3600, "refresh_token": "ref-1"})),
            )
        }
        Some("refresh_token") if f.get("refresh_token").map(String::as_str) == Some("ref-1") => {
            (axum::http::StatusCode::OK, Json(json!({"access_token": "acc-2", "token_type": "bearer", "expires_in": 3600})))
        }
        _ => bad("richiesta non valida"),
    }
}

async fn fake() -> (String, S) {
    let s: S = Arc::new(As::default());
    let app = Router::new()
        .route("/.well-known/oauth-protected-resource/mcp", get(prm))
        .route("/.well-known/oauth-authorization-server", get(meta))
        .route("/register", post(register))
        .route("/token", post(token))
        .with_state(s.clone());
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    *s.base.lock().unwrap() = base.clone();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (base, s)
}

const REDIRECT: &str = "http://127.0.0.1:7777/api/mcp/oauth/callback";

#[test]
fn parses_the_challenge() {
    let c = parse_www_authenticate(
        r#"Bearer realm="x", resource_metadata="https://a.example/.well-known/oauth-protected-resource", scope="read write""#,
    );
    assert_eq!(c.resource_metadata.as_deref(), Some("https://a.example/.well-known/oauth-protected-resource"));
    assert_eq!(c.scope.as_deref(), Some("read write"));
    assert_eq!(parse_www_authenticate("Bearer"), Challenge::default());
}

#[test]
fn urls_must_be_https_or_loopback() {
    assert!(check_url("https://auth.example/x", "t").is_ok());
    assert!(check_url("http://127.0.0.1:9/x", "t").is_ok());
    assert!(check_url("http://localhost/x", "t").is_ok());
    for bad in [
        "http://auth.example/x",
        "ftp://a/x",
        "https://user:pw@a.example/",
        "https://a.example/#f",
        "javascript:alert(1)",
        "http://127.0.0.1.evil.example/",
    ] {
        assert!(check_url(bad, "t").is_err(), "{bad}");
    }
    assert_eq!(canonical_resource("https://a.example/").unwrap(), "https://a.example");
    assert_eq!(canonical_resource("https://a.example/mcp?x=1").unwrap(), "https://a.example/mcp");
}

#[tokio::test]
async fn happy_path_discovery_registration_pkce_token_and_refresh() {
    let (base, s) = fake().await;
    let url = format!("{base}/mcp");
    let d = discover(&url, &Challenge::default(), true).await.unwrap();
    assert_eq!(d.resource, url);
    assert_eq!(d.token_endpoint, format!("{base}/token"));
    let reg = register_client(&d, REDIRECT, true).await.unwrap();
    assert_eq!(reg.client_id, "client-1");
    assert_eq!(s.registered.lock().unwrap()[0]["redirect_uris"][0], REDIRECT);
    assert_eq!(s.registered.lock().unwrap()[0]["token_endpoint_auth_method"], "none");
    // The browser step: the URL carries PKCE, state and the resource.
    let (verifier, challenge) = pkce();
    let au = Url::parse(&authorization_url(&d, &reg.client_id, REDIRECT, "st-1", &challenge).unwrap()).unwrap();
    let q: HashMap<_, _> = au.query_pairs().into_owned().collect();
    assert_eq!(q["code_challenge_method"], "S256");
    assert_eq!(q["code_challenge"], challenge);
    assert_eq!((q["state"].as_str(), q["response_type"].as_str(), q["resource"].as_str()), ("st-1", "code", url.as_str()));
    assert_eq!(q["redirect_uri"], REDIRECT);
    *s.challenge.lock().unwrap() = challenge;
    // A wrong verifier is refused by the server, the right one gives tokens.
    assert!(exchange_code(&d.token_endpoint, "client-1", None, "code-1", REDIRECT, "wrong", &d.resource, true).await.is_err());
    let t = exchange_code(&d.token_endpoint, "client-1", None, "code-1", REDIRECT, &verifier, &d.resource, true).await.unwrap();
    assert_eq!((t.access_token.as_str(), t.refresh_token.as_deref(), t.expires_in), ("acc-1", Some("ref-1"), Some(3600)));
    assert_eq!(s.token_calls.lock().unwrap().last().unwrap()["resource"], url);
    let t2 = refresh(&d.token_endpoint, "client-1", None, "ref-1", &d.resource, true).await.unwrap();
    assert_eq!(t2.access_token, "acc-2");
    assert!(refresh(&d.token_endpoint, "client-1", None, "other", &d.resource, true).await.is_err());
}

#[tokio::test]
async fn pkce_is_s256_of_a_long_verifier() {
    let (v, c) = pkce();
    assert!(v.len() >= 43 && v.len() <= 128);
    assert_eq!(c, base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(v.as_bytes())));
    assert_ne!(pkce().0, v);
}

#[tokio::test]
async fn a_token_endpoint_on_another_origin_is_refused() {
    let (base, s) = fake().await;
    *s.token_endpoint.lock().unwrap() = Some("http://127.0.0.1:1/token".into());
    let e = discover(&format!("{base}/mcp"), &Challenge::default(), true).await.unwrap_err().to_string();
    assert!(e.contains("altra origine"), "{e}");
    *s.token_endpoint.lock().unwrap() = Some("http://evil.example/token".into());
    assert!(discover(&format!("{base}/mcp"), &Challenge::default(), true).await.is_err());
}

#[tokio::test]
async fn a_wrong_issuer_a_wrong_resource_or_no_pkce_is_refused() {
    let (base, s) = fake().await;
    let url = format!("{base}/mcp");
    *s.issuer.lock().unwrap() = Some("https://attacker.example".into());
    assert!(discover(&url, &Challenge::default(), true).await.unwrap_err().to_string().contains("issuer"));
    *s.issuer.lock().unwrap() = None;
    *s.prm_resource.lock().unwrap() = Some("https://other.example/mcp".into());
    assert!(discover(&url, &Challenge::default(), true).await.unwrap_err().to_string().contains("un'altra risorsa"));
    *s.prm_resource.lock().unwrap() = None;
    *s.no_pkce.lock().unwrap() = true;
    assert!(discover(&url, &Challenge::default(), true).await.unwrap_err().to_string().contains("PKCE"));
}

#[tokio::test]
async fn a_challenge_that_points_to_a_plain_http_remote_address_is_refused() {
    let (base, _) = fake().await;
    let c = Challenge { resource_metadata: Some("http://evil.example/.well-known/oauth-protected-resource".into()), scope: None };
    // The bad hint is skipped (not fetched); the well-known location of the server itself still works.
    assert!(discover(&format!("{base}/mcp"), &c, true).await.is_ok());
}

async fn canary_listener() -> (u16, Arc<AtomicUsize>) {
    let hits = Arc::new(AtomicUsize::new(0));
    let h = hits.clone();
    let app = Router::new().fallback(move || {
        let h = h.clone();
        async move {
            h.fetch_add(1, Ordering::SeqCst);
            axum::http::StatusCode::OK
        }
    });
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (port, hits)
}

#[tokio::test]
async fn cross_origin_resource_metadata_is_never_fetched() {
    let (canary_port, canary_hits) = canary_listener().await;
    // Even on loopback, a resource_metadata hint pointing to another port is cross-origin and must not be fetched.
    let c = Challenge { resource_metadata: Some(format!("http://127.0.0.1:{canary_port}/internal-canary")), scope: None };

    // 1. Server with valid same-origin well-known metadata: skips the cross-origin hint and uses its own origin.
    let (base, _) = fake().await;
    assert!(discover(&format!("{base}/mcp"), &c, true).await.is_ok());
    assert_eq!(canary_hits.load(Ordering::SeqCst), 0, "canary must not be contacted");

    // 2. Server with no well-known metadata: fails without contacting the canary.
    let empty_l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let empty_port = empty_l.local_addr().unwrap().port();
    tokio::spawn(
        async move { axum::serve(empty_l, Router::new().fallback(|| async { axum::http::StatusCode::NOT_FOUND })).await.unwrap() },
    );
    let err = discover(&format!("http://127.0.0.1:{empty_port}/mcp"), &c, true).await;
    assert!(err.is_err());
    assert_eq!(canary_hits.load(Ordering::SeqCst), 0, "canary must not be contacted");
}

#[test]
fn remote_policy_rejects_loopback_and_private_https_targets() {
    // When allow_loopback is false (remote MCP server), loopback (http or https) and private/metadata IPs are refused.
    for blocked in [
        "http://127.0.0.1:8080/x",
        "https://127.0.0.1:8443/x",
        "https://localhost/x",
        "https://sub.localhost/x",
        "https://[::1]:8443/x",
        "https://[::ffff:127.0.0.1]:8443/x",
        "https://169.254.169.254/latest/meta-data/",
        "https://10.0.0.1/token",
        "https://172.16.0.1/token",
        "https://192.168.1.1/token",
        "https://[fe80::1]/token",
        "https://[fc00::1]/token",
        "https://[::ffff:169.254.169.254]/token",
        "https://[::ffff:10.0.0.1]/token",
    ] {
        assert!(check_url_policy(blocked, "t", false).is_err(), "{blocked} must be refused when allow_loopback=false");
    }
    assert!(check_url_policy("https://auth.example/x", "t", false).is_ok());
    assert!(check_url_policy("https://93.184.216.34/x", "t", false).is_ok());

    // Even when allow_loopback is true, non-loopback private/link-local/metadata IPs are still refused.
    for blocked in [
        "https://169.254.169.254/latest/meta-data/",
        "https://10.0.0.1/token",
        "https://172.16.0.1/token",
        "https://192.168.1.1/token",
        "https://[fe80::1]/token",
        "https://[::ffff:169.254.169.254]/token",
        "https://[::ffff:10.0.0.1]/token",
    ] {
        assert!(
            matches!(check_url_policy(blocked, "t", true), Err(Error::Denied(_))),
            "{blocked} must be denied even when allow_loopback=true"
        );
    }
    // Loopback targets remain allowed for local development.
    assert!(check_url_policy("http://127.0.0.1:8080/mcp", "t", true).is_ok());
    assert!(check_url_policy("http://localhost:8080/mcp", "t", true).is_ok());
    assert!(check_url_policy("http://[::1]:8080/mcp", "t", true).is_ok());
    assert!(check_url_policy("https://127.0.0.1:8443/mcp", "t", true).is_ok());
}

#[tokio::test]
async fn private_authorization_servers_and_remote_to_loopback_calls_are_rejected() {
    let (canary_port, canary_hits) = canary_listener().await;
    let (base, s) = fake().await;
    let url = format!("{base}/mcp");

    // Private https:// authorization_servers in PRM are refused before any fetch.
    for bad_as in ["https://169.254.169.254", "https://10.0.0.1", "https://[::ffff:169.254.169.254]"] {
        *s.prm_auth_server.lock().unwrap() = Some(bad_as.into());
        let err = discover(&url, &Challenge::default(), true).await.unwrap_err();
        assert!(matches!(err, Error::Denied(_)), "{bad_as}: {err}");
    }

    // Remote policy (allow_loopback = false) blocks probe, registration, code exchange, and refresh to loopback.
    let canary_http = format!("http://127.0.0.1:{canary_port}/x");
    let canary_https = format!("https://127.0.0.1:{canary_port}/x");
    assert!(probe_challenge(&canary_http, false).await.is_err());
    assert!(probe_challenge(&canary_https, false).await.is_err());
    assert!(exchange_code(&canary_http, "cid", None, "c", REDIRECT, "v", "https://remote.example/mcp", false).await.is_err());
    assert!(exchange_code(&canary_https, "cid", None, "c", REDIRECT, "v", "https://remote.example/mcp", false).await.is_err());
    assert!(refresh(&canary_http, "cid", None, "r", "https://remote.example/mcp", false).await.is_err());
    assert!(refresh(&canary_https, "cid", None, "r", "https://remote.example/mcp", false).await.is_err());
    let d = Discovery {
        resource: "https://remote.example/mcp".into(),
        issuer: format!("https://127.0.0.1:{canary_port}"),
        authorization_endpoint: format!("https://127.0.0.1:{canary_port}/authorize"),
        token_endpoint: canary_https.clone(),
        registration_endpoint: Some(canary_https),
        scope: None,
    };
    assert!(register_client(&d, REDIRECT, false).await.is_err());
    assert_eq!(canary_hits.load(Ordering::SeqCst), 0, "canary must receive zero requests");
}

#[tokio::test]
async fn vet_url_rejects_blocked_dns_and_pins_against_rebinding() {
    let ip = |s: &str| s.parse::<IpAddr>().unwrap();
    let fixed = |ips: Vec<&'static str>| {
        move |_: String, _: u16| {
            let ips = ips.clone();
            async move { Ok(ips.into_iter().map(ip).collect::<Vec<_>>()) }
        }
    };

    // Hostname resolving to loopback or private/metadata IP is rejected under remote policy.
    for ips in
        [vec!["127.0.0.1"], vec!["::1"], vec!["::ffff:127.0.0.1"], vec!["169.254.169.254"], vec!["10.0.0.1"], vec!["::ffff:10.0.0.1"]]
    {
        let r = vet_url_with("https://rebind.example/token", "t", false, fixed(ips.clone())).await;
        assert!(matches!(r, Err(Error::Denied(_))), "{ips:?}: {r:?}");
    }
    // Mixed public + private DNS records are rejected.
    let r = vet_url_with("https://rebind.example/token", "t", false, fixed(vec!["93.184.216.34", "10.0.0.1"])).await;
    assert!(matches!(r, Err(Error::Denied(_))), "{r:?}");

    // Even with allow_loopback=true, private/metadata DNS records are rejected.
    let r = vet_url_with("https://rebind.example/token", "t", true, fixed(vec!["169.254.169.254"])).await;
    assert!(matches!(r, Err(Error::Denied(_))), "{r:?}");

    // DNS rebinding: first resolution returns public IP (pinned in Vetted.addrs), second returns 127.0.0.1 (denied).
    let calls = Arc::new(AtomicUsize::new(0));
    let rebind_resolver = {
        let calls = calls.clone();
        move |_: String, _: u16| {
            let n = calls.fetch_add(1, Ordering::SeqCst);
            async move {
                if n == 0 {
                    Ok(vec![ip("93.184.216.34")])
                } else {
                    Ok(vec![ip("127.0.0.1")])
                }
            }
        }
    };
    let first = vet_url_with("https://rebind.example:8443/token", "t", false, rebind_resolver.clone()).await.unwrap();
    assert_eq!(first.addrs, vec![SocketAddr::new(ip("93.184.216.34"), 8443)]);
    let second = vet_url_with("https://rebind.example:8443/token", "t", false, rebind_resolver).await;
    assert!(matches!(second, Err(Error::Denied(_))), "rebound DNS must be denied: {second:?}");

    // Loopback http://localhost resolution works when allow_loopback=true and rejects non-loopback IPs.
    let ok = vet_url_with("http://localhost:8080/mcp", "t", true, fixed(vec!["127.0.0.1"])).await.unwrap();
    assert_eq!(ok.addrs, vec![SocketAddr::new(ip("127.0.0.1"), 8080)]);
    let bad = vet_url_with("http://localhost:8080/mcp", "t", true, fixed(vec!["93.184.216.34"])).await;
    assert!(matches!(bad, Err(Error::Denied(_))), "http://localhost resolving to non-loopback must be denied: {bad:?}");
}
