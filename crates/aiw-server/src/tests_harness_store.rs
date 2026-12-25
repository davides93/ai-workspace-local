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

#[tokio::test]
async fn agent_binding_endpoints() {
    let (app, e, ..) = app().await;
    let before = dispatch(app.clone(), "GET", "/api/agents", None).await;
    let (st, v) = dispatch(app.clone(), "GET", "/api/agents/operator/harness", None).await;
    assert_eq!((st, v), (200, json!({"mode": "none"})));
    assert_eq!(dispatch(app.clone(), "GET", "/api/agents/fantasma/harness", None).await.0, 404);
    let put = |body: Value| dispatch(app.clone(), "PUT", "/api/agents/operator/harness", Some(body));
    assert_eq!(put(json!({"mode": "own"})).await.0, 400);
    assert_eq!(put(json!({"mode": "own", "harness_id": "../x"})).await.0, 404);
    assert_eq!(put(json!({"mode": "own", "harness_id": "hrn_0123456789abcdef0123"})).await.0, 404);
    assert_eq!(dispatch(app.clone(), "PUT", "/api/agents/fantasma/harness", Some(json!({"mode": "none"}))).await.0, 404);
    let (_, s) = dispatch(app.clone(), "POST", "/api/harness/import", Some(json!({"agent_id": "operator"}))).await;
    let id = s["id"].as_str().unwrap().to_string();
    assert_eq!(put(json!({"mode": "inherit", "harness_id": id})).await.0, 422);
    // Linked agents change in /api/agents only for the linked one.
    let (st, v) = put(json!({"mode": "own", "harness_id": id})).await;
    assert_eq!((st, v["harness_id"].as_str()), (200, Some(id.as_str())));
    assert_eq!(e.agent("operator").unwrap().harness.unwrap().mode, aiw_core::api::HarnessMode::Own);
    // A save of the agent without the field keeps the binding.
    let mut a = serde_json::to_value(e.agent("operator").unwrap()).unwrap();
    a.as_object_mut().unwrap().remove("harness");
    assert_eq!(dispatch(app.clone(), "PUT", "/api/agents/operator", Some(a)).await.0, 200);
    assert_eq!(dispatch(app.clone(), "GET", "/api/agents/operator/harness", None).await.1["mode"], "own");
    // A full save with an explicit `none` clears the field; an invalid explicit binding is refused.
    let mut a = serde_json::to_value(e.agent("operator").unwrap()).unwrap();
    a["harness"] = json!({"mode": "own", "harness_id": "hrn_0123456789abcdef0123"});
    assert_eq!(dispatch(app.clone(), "PUT", "/api/agents/operator", Some(a.clone())).await.0, 404);
    a["harness"] = json!({"mode": "none"});
    assert_eq!(dispatch(app.clone(), "PUT", "/api/agents/operator", Some(a)).await.0, 200);
    assert!(serde_json::to_value(e.agent("operator").unwrap()).unwrap().get("harness").is_none());
    let (st, v) = put(json!({"mode": "own", "harness_id": id})).await;
    assert_eq!(st, 200, "{v}");
    let (st, v) = put(json!({"mode": "none"})).await;
    assert_eq!((st, v), (200, json!({"mode": "none"})));
    assert!(dispatch(app.clone(), "GET", "/api/agents", None).await.1.as_array().unwrap().iter().all(|a| a.get("harness").is_none()));
    assert_eq!(dispatch(app, "GET", "/api/agents", None).await, before);
}

// The same file drives `apps/ui/src/features/settings/components/HarnessVersions.test.tsx`: the UI sends
// `snapshotRequest` as it is and translates `activationRefusal`, so neither side can drift on its own.
#[tokio::test]
async fn the_ui_snapshot_body_is_accepted_and_its_refusal_is_structured() {
    let (app, ..) = app().await;
    let (st, s) = dispatch(app.clone(), "POST", "/api/harness/import", Some(json!({"agent_id": "coder"}))).await;
    assert_eq!(st, 200, "{s}");
    let id = s["id"].as_str().unwrap().to_string();
    let contract = include_str!("../../../apps/ui/src/features/settings/components/harness-snapshot.contract.json");
    let contract: Value = serde_json::from_str(&contract.replace("HARNESS_ID", &id)).unwrap();
    let request = contract["snapshotRequest"].clone();
    let versions = format!("/api/harness/{id}/versions");

    // The parent of the snapshot: an active version with a skill.
    let parent = json!({"files": request["files"], "origin": "manuale", "parent": {"harness_id": id, "version": 0}});
    assert_eq!(dispatch(app.clone(), "POST", &versions, Some(parent)).await.0, 200);
    let activate = json!({"version": 1, "expected_active": 0});
    assert_eq!(dispatch(app.clone(), "POST", &format!("/api/harness/{id}/activate"), Some(activate)).await.0, 200);

    let mut unnamed = request.clone();
    unnamed["files"]["prompt.md"] = json!("Sei un ingegnere software.");
    let (st, v) = dispatch(app.clone(), "POST", &versions, Some(unnamed)).await;
    assert_eq!((st, &v), (400, &contract["activationRefusal"]));
    let (_, list) = dispatch(app.clone(), "GET", "/api/harness", None).await;
    assert_eq!(list[0]["versions"], json!([0, 1]), "a refusal saves nothing");

    let (st, v) = dispatch(app.clone(), "POST", &versions, Some(request.clone())).await;
    assert_eq!((st, v), (200, json!({"version": 2})));
    let (st, saved) = dispatch(app, "GET", &format!("{versions}/2"), None).await;
    assert_eq!((st, &saved["files"]), (200, &request["files"]));
}

#[tokio::test]
async fn a_paired_device_cannot_reach_the_agent_binding() {
    let (app, ..) = app().await;
    let (_, _, created) =
        send(&app, req("POST", "/api/tokens", Some(LOOPBACK), &[("host", "127.0.0.1:7777")], Some(json!({"name": "d", "kind": "device"}))))
            .await;
    let bearer = format!("Bearer {}", created["token"].as_str().unwrap());
    for m in ["GET", "PUT"] {
        let body = (m == "PUT").then(|| json!({"mode": "none"}));
        let (st, ..) = send(
            &app,
            req(m, "/api/agents/operator/harness", Some(LAN), &[("host", "192.168.1.5:7777"), ("authorization", &bearer)], body),
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{m}");
    }
}

/// «Save as assistant» creates a new id: an `own` binding copied from the base agent is refused,
/// the body the UI sends (prompt of the active version, no binding) is saved.
#[tokio::test]
async fn a_copy_of_an_agent_cannot_keep_its_own_harness() {
    let (app, e, ..) = app().await;
    let (_, s) = dispatch(app.clone(), "POST", "/api/harness/import", Some(json!({"agent_id": "operator"}))).await;
    let id = s["id"].as_str().unwrap().to_string();
    let bind = json!({"mode": "own", "harness_id": id});
    assert_eq!(dispatch(app.clone(), "PUT", "/api/agents/operator/harness", Some(bind.clone())).await.0, 200);
    let mut copy = serde_json::to_value(e.agent("operator").unwrap()).unwrap();
    assert_eq!(copy["harness"], bind);
    copy["id"] = json!("copy");
    let (st, v) = dispatch(app.clone(), "PUT", "/api/agents/copy", Some(copy.clone())).await;
    assert_eq!(st, 422, "{v}");
    assert!(e.agent("copy").is_err());

    let (_, version) = dispatch(app.clone(), "GET", &format!("/api/harness/{id}/versions/0"), None).await;
    copy.as_object_mut().unwrap().remove("harness");
    copy["system_prompt"] = version["files"]["prompt.md"].clone();
    let (st, v) = dispatch(app, "PUT", "/api/agents/copy", Some(copy)).await;
    assert_eq!(st, 200, "{v}");
    assert!(e.agent("copy").unwrap().harness.is_none());
    assert!(e.agent("operator").unwrap().harness.is_some());
}
