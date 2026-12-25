use super::tests::app;
use super::*;
use aiw_core::api::InferenceProfile;
use aiw_runtimes::{ChatDelta, ScriptedBackend};
use std::sync::Arc;

#[tokio::test]
async fn compare_routes_create_list_select_and_merge() {
    let (app, e, _d, _w) = app().await;
    e.register_native_runtime(
        "llama-embedded",
        Arc::new(ScriptedBackend::new(vec![vec![
            ChatDelta::Text("Answer from Llama Embedded".into()),
            ChatDelta::Done { finish_reason: Some("stop".into()) },
        ]])),
    );
    e.register_native_runtime(
        "ollama",
        Arc::new(ScriptedBackend::new(vec![vec![
            ChatDelta::Text("Answer from Ollama".into()),
            ChatDelta::Done { finish_reason: Some("stop".into()) },
        ]])),
    );
    e.save_profile(InferenceProfile {
        id: "cmp-a".into(),
        name: "Compare A".into(),
        description: None,
        runtime_id: "llama-embedded".into(),
        model: "qwen-7b".into(),
        params: Default::default(),
    })
    .unwrap();
    e.save_profile(InferenceProfile {
        id: "cmp-b".into(),
        name: "Compare B".into(),
        description: None,
        runtime_id: "ollama".into(),
        model: "llama-3.2".into(),
        params: Default::default(),
    })
    .unwrap();

    let (st, created) = dispatch(app.clone(), "POST", "/api/sessions", Some(json!({"agent_id": "operator"}))).await;
    assert_eq!(st, 200, "{created}");
    let sid = created["id"].as_str().unwrap().to_string();

    // Validation: fewer than 2 profiles is rejected with 400.
    let (st, bad) = dispatch(
        app.clone(),
        "POST",
        &format!("/api/sessions/{sid}/compare"),
        Some(json!({"input": "Compare me", "profile_ids": ["cmp-a"]})),
    )
    .await;
    assert_eq!(st, 400, "{bad}");

    // Start a 2-model compare turn.
    let (st, group) = dispatch(
        app.clone(),
        "POST",
        &format!("/api/sessions/{sid}/compare"),
        Some(json!({"input": "Compare these models", "profile_ids": ["cmp-a", "cmp-b"]})),
    )
    .await;
    assert_eq!(st, 200, "{group}");
    let group_id = group["id"].as_str().unwrap().to_string();
    let cand1_id = group["candidates"][1]["id"].as_str().unwrap().to_string();

    // Wait for both candidate runs to finish.
    for _ in 0..200 {
        let (st, list) = dispatch(app.clone(), "GET", &format!("/api/sessions/{sid}/compare"), None).await;
        assert_eq!(st, 200, "{list}");
        let g = &list[0];
        if g["status"].as_str() == Some("completed") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    // Promote candidate 1 via /select.
    let (st, resolved) =
        dispatch(app.clone(), "POST", &format!("/api/sessions/{sid}/compare/{group_id}/select"), Some(json!({"candidate_id": cand1_id})))
            .await;
    assert_eq!(st, 200, "{resolved}");
    assert_eq!(resolved["group"]["status"].as_str(), Some("selected"));
    assert_eq!(resolved["message"]["content"].as_str(), Some("Answer from Ollama"));
    assert_eq!(resolved["versions"]["total"].as_u64(), Some(2));

    // Export still succeeds cleanly with the promoted reply in linear history.
    let (st, exported) = dispatch(app.clone(), "GET", &format!("/api/sessions/{sid}/export"), None).await;
    assert_eq!(st, 200, "{exported}");
}
