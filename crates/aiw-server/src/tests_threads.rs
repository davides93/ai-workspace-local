use super::tests::app;
use super::*;

#[tokio::test]
async fn proactive_internal_sessions_are_filtered_from_default_list() {
    let (app, e, _d, _w) = app().await;
    let user_ses = e.create_session("operator", Some("User chat".into())).unwrap();
    let internal_ses = e.create_session("proactive:operator", Some("Proposta: controllo".into())).unwrap();
    assert_eq!(user_ses.kind, "user");
    assert_eq!(internal_ses.kind, "internal");

    let (st, list) = dispatch(app, "GET", "/api/sessions", None).await;
    assert_eq!(st, 200, "{list}");
    let ids: Vec<&str> = list.as_array().unwrap().iter().map(|s| s["id"].as_str().unwrap()).collect();
    assert!(ids.contains(&user_ses.id.as_str()));
    assert!(!ids.contains(&internal_ses.id.as_str()), "internal proactive session must not leak into /api/sessions");

    // Still accessible for direct lookup / exports.
    assert_eq!(e.session(&internal_ses.id).unwrap().kind, "internal");
}

#[tokio::test]
async fn pin_archive_and_fts5_message_search_via_rest() {
    let (app, e, _d, _w) = app().await;
    let s1 = e.create_session("operator", Some("Analisi PDF".into())).unwrap();
    let s2 = e.create_session("operator", Some("Riunione mensile".into())).unwrap();

    // Persist a message with a phrase that does NOT appear in the session title.
    let (st, _) = dispatch(
        app.clone(),
        "POST",
        &format!("/api/sessions/{}/runs", s1.id),
        Some(json!({"input": "Cerca il documento preventivo_alpha_9981 nella cartella Downloads"})),
    )
    .await;
    assert_eq!(st, 200);

    // Full-text search matches message content via SQLite FTS5.
    let (st, hits) = dispatch(app.clone(), "GET", "/api/sessions?q=preventivo_alpha_9981", None).await;
    assert_eq!(st, 200, "{hits}");
    let hit_ids: Vec<&str> = hits.as_array().unwrap().iter().map(|s| s["id"].as_str().unwrap()).collect();
    assert_eq!(hit_ids, vec![s1.id.as_str()]);

    // Pin s2: pinned_at is set and s2 appears first in /api/sessions.
    let (st, pinned) = dispatch(app.clone(), "PATCH", &format!("/api/sessions/{}", s2.id), Some(json!({"pinned": true}))).await;
    assert_eq!(st, 200, "{pinned}");
    assert!(pinned["pinned_at"].is_string());

    let (st, list) = dispatch(app.clone(), "GET", "/api/sessions", None).await;
    assert_eq!(st, 200);
    assert_eq!(list[0]["id"].as_str(), Some(s2.id.as_str()), "pinned session should sort first");

    // Archive s2: hidden by default, shown when include_archived=true.
    let (st, archived) = dispatch(app.clone(), "PATCH", &format!("/api/sessions/{}", s2.id), Some(json!({"archived": true}))).await;
    assert_eq!(st, 200, "{archived}");
    assert!(archived["archived_at"].is_string());

    let (st, active_only) = dispatch(app.clone(), "GET", "/api/sessions", None).await;
    assert_eq!(st, 200);
    assert!(!active_only.as_array().unwrap().iter().any(|s| s["id"].as_str() == Some(s2.id.as_str())));

    let (st, with_archived) = dispatch(app.clone(), "GET", "/api/sessions?include_archived=true", None).await;
    assert_eq!(st, 200);
    assert!(with_archived.as_array().unwrap().iter().any(|s| s["id"].as_str() == Some(s2.id.as_str())));

    // Unpin & unarchive restores s2.
    let (st, restored) =
        dispatch(app.clone(), "PATCH", &format!("/api/sessions/{}", s2.id), Some(json!({"pinned": false, "archived": false}))).await;
    assert_eq!(st, 200, "{restored}");
    assert!(restored["pinned_at"].is_null());
    assert!(restored["archived_at"].is_null());
}

#[tokio::test]
async fn branch_session_copies_history_and_runs_concurrently_without_conflict() {
    let (app, e, _d, _w) = app().await;
    let parent = e.create_session("planner", Some("Progetto PDF".into())).unwrap();
    let (st, run_a) = dispatch(
        app.clone(),
        "POST",
        &format!("/api/sessions/{}/runs", parent.id),
        Some(json!({"input": "Quanti PDF ci sono in Downloads?"})),
    )
    .await;
    assert_eq!(st, 200, "{run_a}");

    // Wait briefly so the user message is persisted before branching.
    let msgs = e.messages(&parent.id).unwrap();
    let fork_mid = msgs[0].id.clone();

    // Branch from the parent while its run may still be active (or right after).
    let (st, child) = dispatch(
        app.clone(),
        "POST",
        &format!("/api/sessions/{}/branch", parent.id),
        Some(json!({"fork_message_id": fork_mid, "title": "Ordine per anno (branch)"})),
    )
    .await;
    assert_eq!(st, 200, "{child}");
    assert_eq!(child["parent_id"].as_str(), Some(parent.id.as_str()));
    assert_eq!(child["fork_message_id"].as_str(), Some(fork_mid.as_str()));
    let child_id = child["id"].as_str().unwrap();

    // Child copied the parent history up to fork_message_id.
    let child_msgs = e.messages(child_id).unwrap();
    assert_eq!(child_msgs.len(), 1);
    assert_eq!(child_msgs[0].content, "Quanti PDF ci sono in Downloads?");

    // Starting a run on the child thread succeeds without Error::Conflict.
    let (st, run_b) =
        dispatch(app.clone(), "POST", &format!("/api/sessions/{child_id}/runs"), Some(json!({"input": "Ordina i file per anno"}))).await;
    assert_eq!(st, 200, "{run_b}");
    assert!(run_b["run_id"].is_string());
}

#[tokio::test]
async fn background_topic_and_dismiss_suggestion_never_move_messages() {
    let (app, e, _d, _w) = app().await;
    let ses = e.create_session("planner", Some("Riordino PDF".into())).unwrap();

    // Turn 1: PDFs
    let (st, _) = dispatch(
        app.clone(),
        "POST",
        &format!("/api/sessions/{}/runs", ses.id),
        Some(json!({"input": "Quanti PDF ci sono in Downloads e quanto pesano?"})),
    )
    .await;
    assert_eq!(st, 200);
    // Wait for run 1 to finish.
    for _ in 0..40 {
        if e.active_run(&ses.id).is_none() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    e.update_session_topic_bg(&ses.id);
    let updated = e.session(&ses.id).unwrap();
    assert_eq!(updated.topic.as_deref(), Some("Files & PDFs"));

    // Turn 2: Strong topic shift to vendor quotes
    let (st, _) = dispatch(
        app.clone(),
        "POST",
        &format!("/api/sessions/{}/runs", ses.id),
        Some(json!({"input": "Controlla anche le offerte dei fornitori e confronta i preventivi"})),
    )
    .await;
    assert_eq!(st, 200);
    for _ in 0..40 {
        if e.active_run(&ses.id).is_none() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    e.update_session_topic_bg(&ses.id);
    let with_sugg = e.session(&ses.id).unwrap();
    assert!(with_sugg.topic_suggestion.is_some(), "expected topic shift suggestion");
    let msg_count_before = e.messages(&ses.id).unwrap().len();

    // Dismissing suggestion leaves all messages untouched.
    let (st, dismissed) =
        dispatch(app.clone(), "PATCH", &format!("/api/sessions/{}", ses.id), Some(json!({"dismiss_topic_suggestion": true}))).await;
    assert_eq!(st, 200, "{dismissed}");
    assert!(dismissed["topic_suggestion"].is_null());
    assert_eq!(e.messages(&ses.id).unwrap().len(), msg_count_before);
}

#[tokio::test]
async fn branch_session_suffix_extract_moves_topic_shift_and_preserves_topic() {
    let (app, e, _d, _w) = app().await;
    let parent = e.create_session("planner", Some("Riordino PDF".into())).unwrap();

    // Turn 1: PDFs
    let (st, _) = dispatch(
        app.clone(),
        "POST",
        &format!("/api/sessions/{}/runs", parent.id),
        Some(json!({"input": "Quanti PDF ci sono in Downloads e quanto pesano?"})),
    )
    .await;
    assert_eq!(st, 200);
    for _ in 0..40 {
        if e.active_run(&parent.id).is_none() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    e.update_session_topic_bg(&parent.id);

    // Turn 2: Strong topic shift to vendor quotes
    let (st, _) = dispatch(
        app.clone(),
        "POST",
        &format!("/api/sessions/{}/runs", parent.id),
        Some(json!({"input": "Controlla anche le offerte dei fornitori e confronta i preventivi"})),
    )
    .await;
    assert_eq!(st, 200);
    for _ in 0..40 {
        if e.active_run(&parent.id).is_none() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    e.update_session_topic_bg(&parent.id);

    let with_sugg = e.session(&parent.id).unwrap();
    let sugg = with_sugg.topic_suggestion.expect("expected topic shift suggestion");
    let parent_before = e.messages(&parent.id).unwrap();
    assert!(parent_before.len() >= 4, "expected 2 user+assistant turns: {parent_before:?}");

    let (st, child) = dispatch(
        app.clone(),
        "POST",
        &format!("/api/sessions/{}/branch", parent.id),
        Some(json!({
            "mode": "suffix_extract",
            "fork_message_id": sugg.message_id,
            "title": sugg.topic,
            "topic": sugg.topic,
        })),
    )
    .await;
    assert_eq!(st, 200, "{child}");
    assert_eq!(child["parent_id"].as_str(), Some(parent.id.as_str()));
    assert_eq!(child["topic"].as_str(), Some(sugg.topic.as_str()));

    let child_id = child["id"].as_str().unwrap();
    let child_msgs = e.messages(child_id).unwrap();
    assert!(child_msgs.len() >= 2, "child must contain new-topic user message and assistant reply");
    assert!(child_msgs[0].content.contains("fornitori"));
    assert_eq!(child_msgs[1].role, "assistant");

    let parent_after = e.messages(&parent.id).unwrap();
    assert_eq!(parent_after.len(), parent_before.len() - child_msgs.len());
    assert!(!parent_after.iter().any(|m| m.content.contains("fornitori")));
    assert!(e.session(&parent.id).unwrap().topic_suggestion.is_none());
}

#[tokio::test]
async fn stale_topic_suggestion_is_cleared_on_ontopic_turn_and_legacy_label_matches() {
    let (app, e, _d, _w) = app().await;
    let ses = e.create_session("planner", Some("Riordino PDF".into())).unwrap();

    // Simulate a legacy session saved with an Italian topic label from inbox_router.
    e.set_session_topic(&ses.id, Some("Documenti & File")).unwrap();

    // Turn 1: Files & PDFs
    let (st, _) = dispatch(
        app.clone(),
        "POST",
        &format!("/api/sessions/{}/runs", ses.id),
        Some(json!({"input": "Archivio documenti nella cartella locale"})),
    )
    .await;
    assert_eq!(st, 200);
    for _ in 0..40 {
        if e.active_run(&ses.id).is_none() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }

    // Turn 2: Different tokens but still Files & PDFs -> must NOT trigger a false shift against legacy label.
    let (st, _) = dispatch(
        app.clone(),
        "POST",
        &format!("/api/sessions/{}/runs", ses.id),
        Some(json!({"input": "Riordina i PDF in Downloads per anno"})),
    )
    .await;
    assert_eq!(st, 200);
    for _ in 0..40 {
        if e.active_run(&ses.id).is_none() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    e.update_session_topic_bg(&ses.id);
    assert!(
        e.session(&ses.id).unwrap().topic_suggestion.is_none(),
        "legacy Italian topic label should not trigger a false shift suggestion"
    );

    // Turn 3: Real shift to Quotes & Vendors creates a suggestion.
    let (st, _) = dispatch(
        app.clone(),
        "POST",
        &format!("/api/sessions/{}/runs", ses.id),
        Some(json!({"input": "Controlla anche le offerte dei fornitori e confronta i preventivi"})),
    )
    .await;
    assert_eq!(st, 200);
    for _ in 0..40 {
        if e.active_run(&ses.id).is_none() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    e.update_session_topic_bg(&ses.id);
    let shifted = e.session(&ses.id).unwrap();
    assert_eq!(shifted.topic_suggestion.as_ref().map(|s| s.topic.as_str()), Some("Quotes & Vendors"));

    // Turn 4: Returning to the original topic clears the stale suggestion.
    let (st, _) = dispatch(
        app.clone(),
        "POST",
        &format!("/api/sessions/{}/runs", ses.id),
        Some(json!({"input": "Rinomina i PDF in Downloads per data"})),
    )
    .await;
    assert_eq!(st, 200);
    for _ in 0..40 {
        if e.active_run(&ses.id).is_none() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    e.update_session_topic_bg(&ses.id);
    assert!(
        e.session(&ses.id).unwrap().topic_suggestion.is_none(),
        "stale topic suggestion should be cleared on an on-topic follow-up turn"
    );
}
