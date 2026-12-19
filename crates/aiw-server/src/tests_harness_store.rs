//! Harness store endpoints (PR 3a): list, import, versions, save, activate/rollback, scope.

use super::tests::app;
use super::tests_security::{req, send, LAN, LOOPBACK};
use super::*;

#[tokio::test]
async fn empty_engine_lists_nothing_and_creates_nothing() {
    let (app, e, ..) = app().await;
    let (st, v) = dispatch(app, "GET", "/api/harness", None).await;
    assert_eq!(st, 200, "{v}");
    assert_eq!(v, json!([]));
    assert!(!e.data_dirs().root.join("harness").exists());
}

#[tokio::test]
async fn import_save_activate_rollback() {
    let (app, e, ..) = app().await;
    let agents_before = dispatch(app.clone(), "GET", "/api/agents", None).await;

    let (st, s) = dispatch(app.clone(), "POST", "/api/harness/import", Some(json!({"agent_id": "operator"}))).await;
    assert_eq!(st, 200, "{s}");
    assert_eq!((s["scope"].as_str(), s["active"].as_u64(), s["versions"].clone()), (Some("agent"), Some(0), json!([0])));
    assert_eq!(s["agent_id"], "operator");
    let id = s["id"].as_str().unwrap().to_string();

    let (st, v0) = dispatch(app.clone(), "GET", &format!("/api/harness/{id}/versions/0"), None).await;
    assert_eq!(st, 200, "{v0}");
    assert_eq!(v0["files"]["prompt.md"], e.agent("operator").unwrap().system_prompt);

    let (st, _) = dispatch(app.clone(), "POST", "/api/harness/import", Some(json!({"agent_id": "operator"}))).await;
    assert_eq!(st, 409);
    let (st, _) = dispatch(app.clone(), "POST", "/api/harness/import", Some(json!({"agent_id": "fantasma"}))).await;
    assert_eq!(st, 404);

    let files = json!({"prompt.md": "Be brief."});
    let body = json!({"files": files, "origin": "manuale", "parent": {"harness_id": id, "version": 0}});
    let (st, r) = dispatch(app.clone(), "POST", &format!("/api/harness/{id}/versions"), Some(body)).await;
    assert_eq!((st, r["version"].as_u64()), (200, Some(1)), "{r}");
    let (_, s) = dispatch(app.clone(), "GET", &format!("/api/harness/{id}"), None).await;
    assert_eq!(s["active"], 0);

    let bad = json!({"files": {"HARNESS.toml": "x"}, "origin": "manuale"});
    assert_eq!(dispatch(app.clone(), "POST", &format!("/api/harness/{id}/versions"), Some(bad)).await.0, 400);
    let secret = json!({"files": {"prompt.md": "key sk-abcdefghijklmnopqrstuvwxyz0123456789"}, "origin": "manuale"});
    assert_eq!(dispatch(app.clone(), "POST", &format!("/api/harness/{id}/versions"), Some(secret)).await.0, 400);
    let (_, s) = dispatch(app.clone(), "GET", &format!("/api/harness/{id}"), None).await;
    assert_eq!(s["versions"], json!([0, 1]));

    let act = |v: u32, exp: u32| json!({"version": v, "expected_active": exp});
    let path = format!("/api/harness/{id}/activate");
    let (st, s) = dispatch(app.clone(), "POST", &path, Some(act(1, 0))).await;
    assert_eq!((st, s["active"].as_u64()), (200, Some(1)), "{s}");
    assert_eq!(dispatch(app.clone(), "POST", &path, Some(act(1, 0))).await.0, 409);
    let (st, s) = dispatch(app.clone(), "POST", &path, Some(act(0, 1))).await;
    assert_eq!((st, s["active"].as_u64()), (200, Some(0)), "{s}");

    let (st, list) = dispatch(app.clone(), "GET", "/api/harness", None).await;
    assert_eq!((st, list.as_array().map(|a| a.len())), (200, Some(1)));
    assert_eq!(dispatch(app.clone(), "GET", "/api/agents", None).await, agents_before);
}

#[tokio::test]
async fn unknown_harness_and_version_are_404() {
    let (app, ..) = app().await;
    assert_eq!(dispatch(app.clone(), "GET", "/api/harness/hrn_x", None).await.0, 404);
    let (_, s) = dispatch(app.clone(), "POST", "/api/harness/import", Some(json!({"agent_id": "operator"}))).await;
    let id = s["id"].as_str().unwrap();
    assert_eq!(dispatch(app, "GET", &format!("/api/harness/{id}/versions/9"), None).await.0, 404);
}

#[tokio::test]
async fn a_paired_device_cannot_reach_the_store() {
    let (app, ..) = app().await;
    let (st, _, created) =
        send(&app, req("POST", "/api/tokens", Some(LOOPBACK), &[("host", "127.0.0.1:7777")], Some(json!({"name": "d", "kind": "device"}))))
            .await;
    assert_eq!(st, StatusCode::OK, "{created}");
    let bearer = format!("Bearer {}", created["token"].as_str().unwrap());
    let (st, ..) =
        send(&app, req("GET", "/api/harness", Some(LAN), &[("host", "192.168.1.5:7777"), ("authorization", &bearer)], None)).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
}
