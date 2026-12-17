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
async fn session_folders_crud_reorder_assignment_branch_and_safe_delete() {
    let (app, e, _d, _w) = app().await;

    // Reject empty folder name.
    let (st, err) = dispatch(app.clone(), "POST", "/api/session-folders", Some(json!({"name": "   "}))).await;
    assert_eq!(st, 400, "{err}");

    // Create two folders (name is trimmed and whitespace collapsed).
    let (st, f1) = dispatch(app.clone(), "POST", "/api/session-folders", Some(json!({"name": "  Progetto   Alpha  "}))).await;
    assert_eq!(st, 200, "{f1}");
    assert_eq!(f1["name"], "Progetto Alpha");
    assert_eq!(f1["position"], 0);
    assert_eq!(f1["collapsed"], false);
    let f1_id = f1["id"].as_str().unwrap().to_string();

    let (st, f2) = dispatch(app.clone(), "POST", "/api/session-folders", Some(json!({"name": "Ricerca"}))).await;
    assert_eq!(st, 200, "{f2}");
    assert_eq!(f2["position"], 1);
    let f2_id = f2["id"].as_str().unwrap().to_string();

    // Rename and collapse f1.
    let (st, f1_up) =
        dispatch(app.clone(), "PATCH", &format!("/api/session-folders/{f1_id}"), Some(json!({"name": "Alpha", "collapsed": true}))).await;
    assert_eq!(st, 200, "{f1_up}");
    assert_eq!(f1_up["name"], "Alpha");
    assert_eq!(f1_up["collapsed"], true);

    // Reorder folders: f2 before f1.
    let (st, reordered) =
        dispatch(app.clone(), "PUT", "/api/session-folders/reorder", Some(json!({"ids": [f2_id.clone(), f1_id.clone()]}))).await;
    assert_eq!(st, 200, "{reordered}");
    let order: Vec<&str> = reordered.as_array().unwrap().iter().map(|f| f["id"].as_str().unwrap()).collect();
    assert_eq!(order, vec![f2_id.as_str(), f1_id.as_str()]);

    // Create a session directly inside f1.
    let (st, s_in_f1) =
        dispatch(app.clone(), "POST", "/api/sessions", Some(json!({"agent_id": "operator", "title": "Chat in Alpha", "folder_id": f1_id})))
            .await;
    assert_eq!(st, 200, "{s_in_f1}");
    assert_eq!(s_in_f1["folder_id"].as_str(), Some(f1_id.as_str()));
    let s1_id = s_in_f1["id"].as_str().unwrap().to_string();
    let s1_updated_before = s_in_f1["updated_at"].as_str().unwrap().to_string();

    // Branching a session inside a folder inherits the parent's folder_id.
    let (st, child) = dispatch(app.clone(), "POST", &format!("/api/sessions/{s1_id}/branch"), Some(json!({"title": "Branch Alpha"}))).await;
    assert_eq!(st, 200, "{child}");
    assert_eq!(child["parent_id"].as_str(), Some(s1_id.as_str()));
    assert_eq!(child["folder_id"].as_str(), Some(f1_id.as_str()));
    let child_id = child["id"].as_str().unwrap().to_string();

    // Move s1 to f2 and then back to ungrouped: updated_at must NOT change.
    let (st, moved) = dispatch(app.clone(), "PATCH", &format!("/api/sessions/{s1_id}"), Some(json!({"folder_id": f2_id}))).await;
    assert_eq!(st, 200, "{moved}");
    assert_eq!(moved["folder_id"].as_str(), Some(f2_id.as_str()));
    assert_eq!(moved["updated_at"].as_str(), Some(s1_updated_before.as_str()), "moving to folder must not change updated_at");

    // Filter sessions by folder_id.
    let (st, only_f2) = dispatch(app.clone(), "GET", &format!("/api/sessions?folder_id={f2_id}"), None).await;
    assert_eq!(st, 200, "{only_f2}");
    let f2_ids: Vec<&str> = only_f2.as_array().unwrap().iter().map(|s| s["id"].as_str().unwrap()).collect();
    assert_eq!(f2_ids, vec![s1_id.as_str()]);

    // Clear folder assignment with empty string.
    let (st, ungrouped) = dispatch(app.clone(), "PATCH", &format!("/api/sessions/{s1_id}"), Some(json!({"folder_id": ""}))).await;
    assert_eq!(st, 200, "{ungrouped}");
    assert!(ungrouped["folder_id"].is_null());
    assert_eq!(ungrouped["updated_at"].as_str(), Some(s1_updated_before.as_str()), "ungrouping must not change updated_at");

    // Assigning to a non-existent folder fails with 404.
    let (st, _) = dispatch(app.clone(), "PATCH", &format!("/api/sessions/{s1_id}"), Some(json!({"folder_id": "fld_missing"}))).await;
    assert_eq!(st, 404);

    // Delete f1 safely: child session remains intact with folder_id cleared.
    let (st, _) = dispatch(app.clone(), "DELETE", &format!("/api/session-folders/{f1_id}"), None).await;
    assert_eq!(st, 200);
    let child_after = e.session(&child_id).unwrap();
    assert!(child_after.folder_id.is_none(), "deleting folder must ungroup member sessions");
    assert_eq!(child_after.title, "Branch Alpha");
}
