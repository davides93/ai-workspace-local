use super::tests::app;
use super::*;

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
