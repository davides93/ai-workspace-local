use super::tests::app;
use super::*;
use std::sync::Arc;

#[tokio::test]
async fn temporary_session_rest_lifecycle_create_list_reflect_save() {
    let (app, e, _d, _w) = app().await;

    // Worktree isolation is rejected for temporary sessions.
    let (st, err) =
        dispatch(app.clone(), "POST", "/api/sessions", Some(json!({"agent_id": "operator", "isolation": "worktree", "temporary": true})))
            .await;
    assert_eq!(st, 400, "{err}");

    // Create a temporary session.
    let (st, created) =
        dispatch(app.clone(), "POST", "/api/sessions", Some(json!({"agent_id": "operator", "title": "Scratchpad", "temporary": true})))
            .await;
    assert_eq!(st, 200, "{created}");
    assert_eq!(created["ephemeral"].as_bool(), Some(true));
    let id = created["id"].as_str().unwrap().to_string();

    // Excluded from GET /api/sessions, but readable via GET /api/sessions/{id}.
    let (st, list) = dispatch(app.clone(), "GET", "/api/sessions", None).await;
    assert_eq!(st, 200, "{list}");
    assert!(!list.as_array().unwrap().iter().any(|s| s["id"].as_str() == Some(id.as_str())));

    let (st, detail) = dispatch(app.clone(), "GET", &format!("/api/sessions/{id}"), None).await;
    assert_eq!(st, 200, "{detail}");
    assert_eq!(detail["ephemeral"].as_bool(), Some(true));

    // Send a message in the temporary session.
    let (st, run) =
        dispatch(app.clone(), "POST", &format!("/api/sessions/{id}/runs"), Some(json!({"input": "secret_rest_phrase_7711"}))).await;
    assert_eq!(st, 200, "{run}");
    let run_id = run["run_id"].as_str().unwrap();
    for _ in 0..200 {
        if e.run_done(run_id) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(e.run_done(run_id), "run should complete");

    // Not searchable via FTS5 prior to save.
    let (st, hits) = dispatch(app.clone(), "GET", "/api/sessions?q=secret_rest_phrase_7711", None).await;
    assert_eq!(st, 200, "{hits}");
    assert!(hits.as_array().unwrap().is_empty());

    // Manual reflection is rejected with 400.
    let (st, ref_err) = dispatch(app.clone(), "POST", &format!("/api/sessions/{id}/reflect"), None).await;
    assert_eq!(st, 400, "{ref_err}");

    // Promote to persistent history via POST /api/sessions/{id}/save.
    let (st, saved) = dispatch(app.clone(), "POST", &format!("/api/sessions/{id}/save"), None).await;
    assert_eq!(st, 200, "{saved}");
    assert_ne!(saved["ephemeral"].as_bool(), Some(true));

    // Now listed in GET /api/sessions and searchable via FTS5.
    let (st, list_after) = dispatch(app.clone(), "GET", "/api/sessions", None).await;
    assert_eq!(st, 200, "{list_after}");
    assert!(list_after.as_array().unwrap().iter().any(|s| s["id"].as_str() == Some(id.as_str())));

    let (st, hits_after) = dispatch(app.clone(), "GET", "/api/sessions?q=secret_rest_phrase_7711", None).await;
    assert_eq!(st, 200, "{hits_after}");
    let hit_ids: Vec<&str> = hits_after.as_array().unwrap().iter().map(|s| s["id"].as_str().unwrap()).collect();
    assert_eq!(hit_ids, vec![id.as_str()]);
}

#[tokio::test]
async fn temporary_session_rest_overrides_export_retry_regenerate_edit_and_versions() {
    let (app, e, _d, _w) = app().await;
    e.register_native_runtime(
        "llama-embedded",
        Arc::new(aiw_runtimes::ScriptedBackend::new(vec![
            aiw_runtimes::ScriptedBackend::text_turn("Prima risposta HTTP"),
            aiw_runtimes::ScriptedBackend::text_turn("Risposta rigenerata HTTP"),
            aiw_runtimes::ScriptedBackend::text_turn("Risposta dopo edit HTTP"),
            aiw_runtimes::ScriptedBackend::text_turn("Risposta dopo retry HTTP"),
        ])),
    );

    let (st, created) =
        dispatch(app.clone(), "POST", "/api/sessions", Some(json!({"agent_id": "operator", "title": "HTTP Temp", "temporary": true})))
            .await;
    assert_eq!(st, 200, "{created}");
    let id = created["id"].as_str().unwrap().to_string();

    // PATCH inference_overrides and system_prompt returns 200 on temporary session.
    let (st, patched) = dispatch(
        app.clone(),
        "PATCH",
        &format!("/api/sessions/{id}"),
        Some(json!({
            "inference_overrides": {"temperature": 0.3, "max_tokens": 256},
            "system_prompt": "Rispondi in una riga."
        })),
    )
    .await;
    assert_eq!(st, 200, "{patched}");
    assert_eq!(patched["ephemeral"].as_bool(), Some(true));
    assert_eq!(patched["inference_overrides"]["temperature"].as_f64(), Some(0.3));
    assert_eq!(patched["system_prompt"].as_str(), Some("Rispondi in una riga."));

    let wait_done = |rid: &str| {
        let e = e.clone();
        let rid = rid.to_string();
        async move {
            for _ in 0..200 {
                if e.run_done(&rid) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(15)).await;
            }
            assert!(e.run_done(&rid), "run {rid} should complete");
        }
    };

    // Turn 1.
    let (st, run1) =
        dispatch(app.clone(), "POST", &format!("/api/sessions/{id}/runs"), Some(json!({"input": "Domanda iniziale HTTP"}))).await;
    assert_eq!(st, 200, "{run1}");
    wait_done(run1["run_id"].as_str().unwrap()).await;

    // Export returns all in-memory messages.
    let (st, exp) = dispatch(app.clone(), "GET", &format!("/api/sessions/{id}/export?format=json"), None).await;
    assert_eq!(st, 200, "{exp}");
    let exp_str = exp.to_string();
    assert!(exp_str.contains("Domanda iniziale HTTP"), "{exp_str}");
    assert!(exp_str.contains("Prima risposta HTTP"), "{exp_str}");

    let msgs = e.messages(&id).unwrap();
    let user_id = msgs[0].id.clone();
    let asst_id = msgs[1].id.clone();

    // Regenerate returns 200.
    let (st, run2) = dispatch(app.clone(), "POST", &format!("/api/sessions/{id}/messages/{asst_id}/regenerate"), Some(json!({}))).await;
    assert_eq!(st, 200, "{run2}");
    wait_done(run2["run_id"].as_str().unwrap()).await;

    // Edit returns 200.
    let (st, run3) = dispatch(
        app.clone(),
        "POST",
        &format!("/api/sessions/{id}/messages/{user_id}/edit"),
        Some(json!({"content": "Domanda modificata HTTP"})),
    )
    .await;
    assert_eq!(st, 200, "{run3}");
    wait_done(run3["run_id"].as_str().unwrap()).await;

    // Versions endpoints return 200.
    let (st, mvers) = dispatch(app.clone(), "GET", &format!("/api/sessions/{id}/messages/{user_id}/versions"), None).await;
    assert_eq!(st, 200, "{mvers}");
    assert_eq!(mvers["total"].as_u64(), Some(3));
    let v1_id = mvers["versions"][0]["id"].as_str().unwrap().to_string();

    let (st, svers) = dispatch(app.clone(), "GET", &format!("/api/sessions/{id}/versions"), None).await;
    assert_eq!(st, 200, "{svers}");
    assert_eq!(svers[&user_id]["total"].as_u64(), Some(3));

    // Activate version returns 200.
    let (st, act) = dispatch(app.clone(), "POST", &format!("/api/sessions/{id}/messages/{user_id}/versions/{v1_id}/activate"), None).await;
    assert_eq!(st, 200, "{act}");
    assert_eq!(act["active_index"].as_u64(), Some(1));

    // Retry returns 200.
    let (st, run4) = dispatch(app.clone(), "POST", &format!("/api/sessions/{id}/runs/retry"), Some(json!({}))).await;
    assert_eq!(st, 200, "{run4}");
    wait_done(run4["run_id"].as_str().unwrap()).await;
    assert_eq!(e.messages(&id).unwrap()[1].content, "Risposta dopo retry HTTP");
}
