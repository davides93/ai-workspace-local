//! The model of a conversation chosen from the chat: it wins over the agent's profile for the next runs and can be cleared.

use super::tests::{engine, wait_finished};
use super::*;
use aiw_runtimes::ScriptedBackend;

fn profile(id: &str, runtime: &str, model: &str) -> InferenceProfile {
    InferenceProfile {
        id: id.into(),
        name: id.into(),
        description: None,
        runtime_id: runtime.into(),
        model: model.into(),
        params: InferenceParams { context: Some(8192), ..Default::default() },
    }
}

#[tokio::test]
async fn the_chosen_model_is_used_by_the_next_runs_and_can_be_cleared() {
    let (e, _d, _w) = engine(vec![]).await;
    let base =
        ScriptedBackend::new(vec![ScriptedBackend::text_turn("dal principale"), ScriptedBackend::text_turn("ancora dal principale")]);
    let other = ScriptedBackend::new(vec![ScriptedBackend::text_turn("dal secondo")]);
    e.register_native_runtime("llama-embedded", Arc::new(base.clone()));
    e.register_native_runtime("ort-genai", Arc::new(other.clone()));
    e.save_profile(profile("grande", "ort-genai", "grande")).unwrap();
    let s = e.create_session("operator", None).unwrap();
    assert_eq!(s.profile, None);

    // Unknown profile: refused, nothing stored.
    assert!(e.set_session_profile(&s.id, Some("non-esiste")).is_err());
    assert_eq!(e.session(&s.id).unwrap().profile, None);

    let s = e.set_session_profile(&s.id, Some("grande")).unwrap();
    assert_eq!(s.profile.as_deref(), Some("grande"));
    assert_eq!(e.sessions().unwrap().iter().find(|x| x.id == s.id).unwrap().profile.as_deref(), Some("grande"));
    let run = e.start_run(&s.id, "ciao".into()).await.unwrap();
    wait_finished(&e, &run).await;
    assert_eq!(other.requests.lock().unwrap().len(), 1, "the chosen model answered");
    assert_eq!(base.requests.lock().unwrap().len(), 0);

    // Back to the agent's own profile.
    let s = e.set_session_profile(&s.id, None).unwrap();
    assert_eq!(s.profile, None);
}

#[tokio::test]
async fn a_team_session_refuses_a_model_of_its_own() {
    let (e, _d, _w) = engine(vec![]).await;
    e.save_profile(profile("grande", "llama-embedded", "grande")).unwrap();
    let team = e.teams().unwrap().into_iter().next();
    if let Some(t) = team {
        let s = e.create_session(&format!("{TEAM_PREFIX}{}", t.id), None).unwrap();
        assert!(e.set_session_profile(&s.id, Some("grande")).is_err());
    }
}

#[tokio::test]
async fn pinned_and_archived_timestamps_roundtrip() {
    let (e, _d, _w) = engine(vec![]).await;
    let s = e.create_session("operator", Some("Importante".into())).unwrap();
    assert_eq!(s.pinned_at, None);
    assert_eq!(s.archived_at, None);

    let s = e.set_session_pinned(&s.id, true).unwrap();
    assert!(s.pinned_at.is_some());
    assert_eq!(s.archived_at, None);
    let listed = e.sessions().unwrap();
    assert!(listed.iter().find(|x| x.id == s.id).unwrap().pinned_at.is_some());

    let s = e.set_session_archived(&s.id, true).unwrap();
    assert!(s.pinned_at.is_some());
    assert!(s.archived_at.is_some());
    assert!(!e.sessions().unwrap().iter().any(|x| x.id == s.id));
    assert!(e.sessions_filtered(None, true).unwrap().iter().any(|x| x.id == s.id));

    let s = e.set_session_pinned(&s.id, false).unwrap();
    assert_eq!(s.pinned_at, None);
    assert!(s.archived_at.is_some());
    let s = e.set_session_archived(&s.id, false).unwrap();
    assert_eq!(s.archived_at, None);

    assert!(matches!(e.set_session_pinned("ses_missing", true), Err(Error::NotFound(_))));
    assert!(matches!(e.set_session_archived("ses_missing", true), Err(Error::NotFound(_))));
}

#[tokio::test]
async fn engine_sessions_hides_proactive_sessions_by_default() {
    let (e, _d, _w) = engine(vec![]).await;
    let normal = e.create_session("operator", Some("Normale".into())).unwrap();
    let proactive = e.create_session(&format!("{}operator", proactive::PROACTIVE_PREFIX), Some("Proposta".into())).unwrap();

    let visible = e.sessions().unwrap();
    assert!(visible.iter().any(|x| x.id == normal.id));
    assert!(!visible.iter().any(|x| x.id == proactive.id));

    let exported = e.0.store.all_sessions().unwrap();
    assert!(exported.iter().any(|x| x.id == normal.id));
    assert!(exported.iter().any(|x| x.id == proactive.id));
}

#[tokio::test]
async fn the_chosen_approval_mode_overrides_session_and_can_be_cleared() {
    let (e, _d, _w) = engine(vec![]).await;
    let s = e.create_session("operator", None).unwrap();
    assert_eq!(s.mode, None);

    assert!(e.set_session_mode(&s.id, Some("invalid"), true).is_err());
    assert_eq!(e.session(&s.id).unwrap().mode, None);

    let s = e.set_session_mode(&s.id, Some("plan"), true).unwrap();
    assert_eq!(s.mode.as_deref(), Some("plan"));
    assert_eq!(e.sessions().unwrap().iter().find(|x| x.id == s.id).unwrap().mode.as_deref(), Some("plan"));

    let s = e.set_session_mode(&s.id, None, true).unwrap();
    assert_eq!(s.mode, None);
}

#[tokio::test]
async fn starting_a_new_run_supersedes_a_run_paused_on_ask_user() {
    let ask_turn = ScriptedBackend::tool_turn(
        "c1",
        "ask_user",
        serde_json::json!({
            "kind": "confirm",
            "message": "Procedo con il riordino?"
        }),
    );
    let follow_turn = ScriptedBackend::text_turn("Va bene, cambio argomento!");
    let (e, _d, _w) = engine(vec![ask_turn, follow_turn]).await;
    let s = e.create_session("assistant", None).unwrap();
    let origin = RunOrigin { owner: true, questions: true, secrets: true };
    let run1 = e.start_run_from(&s.id, "riordina i file".into(), None, None, None, vec![], Some(origin)).await.unwrap();

    // Wait until the first run pauses on the open question.
    for _ in 0..100 {
        if !e.questions().is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!(e.questions().len(), 1, "first run should pause on ask_user");

    // Sending a new message on the same session declines the open question and supersedes run1 without 409.
    let run2 = e.start_run(&s.id, "Anzi, parliamo d'altro".into()).await.expect("must supersede without Conflict");
    assert_ne!(run1, run2);
    wait_finished(&e, &run2).await;
    assert!(e.questions().is_empty(), "open question must be closed");

    let evs = e.run_events(&run1);
    assert!(
        evs.iter().any(|ev| matches!(&ev.event.event, AgEvent::Custom { name, value } if name == "aiw.question_resolved" && value["outcome"] == "declined")),
        "paused question must be resolved as declined before superseding"
    );
}

#[tokio::test]
async fn starting_a_new_run_declines_open_secret_request_before_starting_normal_turn() {
    let secret_turn = ScriptedBackend::tool_turn(
        "c1",
        "aiw_secret_request",
        serde_json::json!({
            "target": "setting:search.brave_api_key",
            "label": "Brave API key"
        }),
    );
    let follow_turn = ScriptedBackend::text_turn("Ok, saltiamo la chiave.");
    let (e, _d, _w) = engine(vec![secret_turn, follow_turn]).await;
    let s = e.create_session("assistant", None).unwrap();
    let origin = RunOrigin { owner: true, questions: true, secrets: true };
    let run1 = e.start_run_from(&s.id, "configura la ricerca".into(), None, None, None, vec![], Some(origin)).await.unwrap();

    for _ in 0..100 {
        if !e.secret_requests().is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!(e.secret_requests().len(), 1, "first run should pause on aiw_secret_request");

    // Free-text turn during an open secret prompt must decline the secret request and start a normal chat turn.
    let run2 = e.start_run(&s.id, "Lascia stare la chiave, fai altro".into()).await.expect("must supersede without Conflict");
    assert_ne!(run1, run2);
    wait_finished(&e, &run2).await;
    assert!(e.secret_requests().is_empty(), "secret request must be closed");

    let evs = e.run_events(&run1);
    assert!(
        evs.iter().any(|ev| matches!(&ev.event.event, AgEvent::Custom { name, value } if name == "aiw.secret_resolved" && value["outcome"] == "declined")),
        "paused secret request must be resolved as declined"
    );
}

#[tokio::test]
async fn sessions_batches_metadata_with_single_session_parity_and_ignores_orphans() {
    let (e, _d, _w) = engine(vec![]).await;
    e.save_profile(profile("grande", "llama-embedded", "grande")).unwrap();
    let s1 = e.create_session("operator", Some("Con metadati".into())).unwrap();
    let s2 = e.create_session("operator", Some("Senza metadati".into())).unwrap();

    let wt = WorktreeInfo {
        path: "/tmp/wt".into(),
        root: "/tmp/wt/sub".into(),
        branch: "aiw/test".into(),
        base: "abc1234".into(),
        repo: "/tmp/repo".into(),
    };
    let suggestion = TopicSuggestion { topic: "Nuovo tema".into(), message_id: "msg_1".into(), reason: Some("cambio argomento".into()) };

    e.0.store.put_doc("worktree", &s1.id, &wt).unwrap();
    e.set_session_profile(&s1.id, Some("grande")).unwrap();
    e.set_session_mode(&s1.id, Some("plan"), true).unwrap();
    e.0.store.put_doc("session_routing_mode", &s1.id, &"local_only".to_string()).unwrap();
    e.0.store.put_doc("session_topic_suggestion", &s1.id, &suggestion).unwrap();

    // Orphaned metadata documents must be ignored gracefully without affecting returned sessions.
    e.0.store.put_doc("worktree", "ses_orphan", &wt).unwrap();
    e.0.store.put_doc("session_profile", "ses_orphan", &"grande".to_string()).unwrap();
    e.0.store.put_doc("session_mode", "ses_orphan", &"plan".to_string()).unwrap();
    e.0.store.put_doc("session_routing_mode", "ses_orphan", &"local_only".to_string()).unwrap();
    e.0.store.put_doc("session_topic_suggestion", "ses_orphan", &suggestion).unwrap();

    let listed = e.sessions().unwrap();
    let got1 = listed.iter().find(|s| s.id == s1.id).unwrap();
    let got2 = listed.iter().find(|s| s.id == s2.id).unwrap();
    assert_eq!(got1, &e.session(&s1.id).unwrap());
    assert_eq!(got2, &e.session(&s2.id).unwrap());
    assert_eq!(got1.worktree.as_ref(), Some(&wt));
    assert_eq!(got1.profile.as_deref(), Some("grande"));
    assert_eq!(got1.mode.as_deref(), Some("plan"));
    assert_eq!(got1.routing_mode.as_deref(), Some("local_only"));
    assert_eq!(got1.topic_suggestion.as_ref(), Some(&suggestion));
    assert_eq!(got2.worktree, None);
    assert_eq!(got2.profile, None);
    assert_eq!(got2.mode, None);
    assert_eq!(got2.routing_mode, None);
    assert_eq!(got2.topic_suggestion, None);
}

#[tokio::test]
async fn sessions_uses_constant_query_count_across_varying_session_counts() {
    let (e, _d, _w) = engine(vec![]).await;
    let attach_metadata = |id: &str| {
        let wt = WorktreeInfo {
            path: format!("/tmp/wt/{id}"),
            root: format!("/tmp/wt/{id}"),
            branch: format!("aiw/{id}"),
            base: "abc1234".into(),
            repo: "/tmp/repo".into(),
        };
        let suggestion = TopicSuggestion { topic: format!("Topic {id}"), message_id: "msg_1".into(), reason: None };
        e.0.store.put_doc("worktree", id, &wt).unwrap();
        e.0.store.put_doc("session_profile", id, &"default".to_string()).unwrap();
        e.0.store.put_doc("session_mode", id, &"plan".to_string()).unwrap();
        e.0.store.put_doc("session_routing_mode", id, &"local_only".to_string()).unwrap();
        e.0.store.put_doc("session_topic_suggestion", id, &suggestion).unwrap();
    };

    let first = e.create_session("operator", Some("Session 0".into())).unwrap();
    attach_metadata(&first.id);

    e.0.store.reset_query_count();
    let list_1 = e.sessions().unwrap();
    let queries_for_1 = e.0.store.query_count();
    assert_eq!(list_1.len(), 1);
    assert!(queries_for_1 > 0);

    for i in 1..15 {
        let s = e.create_session("operator", Some(format!("Session {i}"))).unwrap();
        attach_metadata(&s.id);
    }

    e.0.store.reset_query_count();
    let list_15 = e.sessions().unwrap();
    let queries_for_15 = e.0.store.query_count();
    assert_eq!(list_15.len(), 15);
    assert_eq!(queries_for_15, queries_for_1, "Engine::sessions must run a constant number of SQLite queries regardless of session count");
}

#[tokio::test]
async fn session_mode_escalation_is_restricted_to_owner_and_workspace_ceiling() {
    let (e, _d, _w) = engine(vec![]).await;
    let s = e.create_session("operator", None).unwrap();

    // Non-owner cannot loosen above the effective ceiling (`ask`).
    for looser in ["auto-edit", "auto", "yolo"] {
        let err = e.set_session_mode(&s.id, Some(looser), false).unwrap_err();
        assert!(matches!(err, Error::Denied(_)), "expected Denied for non-owner {looser}, got {err:?}");
    }
    assert_eq!(e.session(&s.id).unwrap().mode, None);

    // Non-owner can tighten to `plan`, set equal to ceiling (`ask`), or clear (`None`).
    assert_eq!(e.set_session_mode(&s.id, Some("plan"), false).unwrap().mode.as_deref(), Some("plan"));
    assert_eq!(e.set_session_mode(&s.id, Some("ask"), false).unwrap().mode.as_deref(), Some("ask"));
    assert_eq!(e.set_session_mode(&s.id, None, false).unwrap().mode, None);

    // Owner keeps full control when workspace has not tightened `policy.mode`.
    assert_eq!(e.set_session_mode(&s.id, Some("yolo"), true).unwrap().mode.as_deref(), Some("yolo"));
    assert_eq!(e.set_session_mode(&s.id, None, true).unwrap().mode, None);

    // When the workspace layer tightens `policy.mode` to `plan`, even the owner cannot loosen past it.
    e.set_config("workspace", "policy.mode", serde_json::json!("plan")).unwrap();
    for looser in ["ask", "auto-edit", "auto", "yolo"] {
        let err_owner = e.set_session_mode(&s.id, Some(looser), true).unwrap_err();
        assert!(matches!(err_owner, Error::Denied(_)), "expected Denied for owner {looser} under workspace plan, got {err_owner:?}");
        let err_dev = e.set_session_mode(&s.id, Some(looser), false).unwrap_err();
        assert!(matches!(err_dev, Error::Denied(_)), "expected Denied for non-owner {looser} under workspace plan, got {err_dev:?}");
    }
    assert_eq!(e.set_session_mode(&s.id, Some("plan"), true).unwrap().mode.as_deref(), Some("plan"));
    assert_eq!(e.set_session_mode(&s.id, None, true).unwrap().mode, None);
}

#[tokio::test]
async fn read_only_and_workspace_restricted_runs_clamp_stored_yolo_session_mode() {
    let (e, _d, ws) = engine(vec![]).await;
    let backend = Arc::new(ScriptedBackend::new(vec![
        ScriptedBackend::text_turn("proactive ok"),
        ScriptedBackend::text_turn("channel ro ok"),
        ScriptedBackend::tool_turn("w1", "write_file", serde_json::json!({"path": "blocked.txt", "content": "nope"})),
        ScriptedBackend::text_turn("workspace clamped"),
    ]));
    e.register_native_runtime("llama-embedded", backend.clone());

    // 1. Proactive session with persisted "yolo" override must still run in "plan" mode.
    let pro = e.create_session(&format!("{}operator", proactive::PROACTIVE_PREFIX), None).unwrap();
    e.0.store.put_doc("session_mode", &pro.id, &"yolo".to_string()).unwrap();
    let r1 = e.start_run(&pro.id, "controlla".into()).await.unwrap();
    wait_finished(&e, &r1).await;

    // 2. ReadOnly channel session with persisted "yolo" override must still run in "plan" mode.
    let ch_ro = e.create_session(&format!("{}ro:operator", channels::AGENT_PREFIX), None).unwrap();
    e.0.store.put_doc("session_mode", &ch_ro.id, &"yolo".to_string()).unwrap();
    let r2 = e.start_run(&ch_ro.id, "leggi".into()).await.unwrap();
    wait_finished(&e, &r2).await;

    // 3. Normal session with persisted "yolo" override under workspace-tightened "plan" must clamp to "plan".
    let normal = e.create_session("operator", None).unwrap();
    e.0.store.put_doc("session_mode", &normal.id, &"yolo".to_string()).unwrap();
    e.set_config("workspace", "policy.mode", serde_json::json!("plan")).unwrap();
    let r3 = e.start_run(&normal.id, "scrivi".into()).await.unwrap();
    wait_finished(&e, &r3).await;

    assert!(!ws.path().join("blocked.txt").exists(), "workspace-clamped plan mode must deny write_file");
    let reqs = backend.requests.lock().unwrap();
    assert!(reqs.len() >= 3, "expected at least 3 model requests, got {}", reqs.len());
    for (idx, req) in reqs.iter().enumerate() {
        let sys = req
            .messages
            .iter()
            .find(|m| m.role == "system")
            .and_then(|m| match m.content.as_ref() {
                Some(aiw_runtimes::MsgContent::Text(t)) => Some(t.as_str()),
                _ => None,
            })
            .unwrap_or("");
        assert!(sys.contains("- Modalità di approvazione: plan."), "request #{idx} was not clamped to plan mode: {sys}");
    }
}

fn turn_test_msg(id: &str, role: &str, content: &str, ts: &str) -> ChatMessage {
    ChatMessage {
        id: id.into(),
        role: role.into(),
        content: content.into(),
        reasoning: None,
        tool_calls: None,
        tool_call_id: None,
        name: None,
        attachments: None,
        error_code: None,
        error_params: None,
        created_at: ts.into(),
    }
}

#[test]
fn turn_suffix_hashes_match_per_tail_hashes_and_detect_mutations() {
    let msgs: Vec<(i64, ChatMessage)> = (0..6usize)
        .map(|i| {
            let role = if i % 2 == 0 { "user" } else { "assistant" };
            ((i + 1) as i64, turn_test_msg(&format!("m{i}"), role, &format!("contenuto {i}"), "2026-01-01T10:00:00Z"))
        })
        .collect();

    let suffix_all = store::turn_suffix_hashes_from(&msgs, 0).unwrap();
    assert_eq!(suffix_all.len(), msgs.len());
    for i in 0..msgs.len() {
        let tail: Vec<ChatMessage> = msgs[i..].iter().map(|(_, m)| m.clone()).collect();
        let expected = store::turn_messages_content_hash(&tail).unwrap();
        assert_eq!(suffix_all[i], expected, "suffix hash mismatch at index {i}");
    }

    let suffix_from_2 = store::turn_suffix_hashes_from(&msgs, 2).unwrap();
    assert_eq!(suffix_from_2, suffix_all[2..]);

    // Mutating message 3 changes suffixes 0..=3 and leaves suffixes 4.. unchanged.
    let mut mutated = msgs.clone();
    mutated[3].1.content = "contenuto modificato".into();
    let mutated_hashes = store::turn_suffix_hashes_from(&mutated, 0).unwrap();
    for i in 0..=3 {
        assert_ne!(mutated_hashes[i], suffix_all[i], "suffix {i} must change when message 3 changes");
    }
    for i in 4..msgs.len() {
        assert_eq!(mutated_hashes[i], suffix_all[i], "suffix {i} must stay identical");
    }
}

#[tokio::test]
async fn session_versions_uses_constant_query_count_and_never_selects_messages_json() {
    let (e, _d, _w) = engine(vec![]).await;
    let s = e.create_session("operator", Some("Versioned".into())).unwrap();

    // Seed 40 messages (20 user/assistant turns).
    let msgs: Vec<ChatMessage> = (0..40usize)
        .map(|i| {
            let role = if i % 2 == 0 { "user" } else { "assistant" };
            turn_test_msg(&format!("msg_{i:03}"), role, &format!("Messaggio {i}"), &format!("2026-01-01T10:{:02}:00Z", i))
        })
        .collect();
    e.0.store.append_messages(&s.id, &msgs).unwrap();

    // Save 2 versions for 1 anchor.
    let mut alt0 = msgs[0..].to_vec();
    alt0[0].content = "Altra versione 0".into();
    e.0.store.save_turn_version(&s.id, &msgs[0].id, &alt0).unwrap();

    e.0.store.reset_query_count();
    let sql_log = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    e.0.store.trace_sql(Some(sql_log.clone()));
    let res_1 = e.session_versions(&s.id).unwrap();
    e.0.store.trace_sql(None);
    let queries_for_1 = e.0.store.query_count();
    assert_eq!(res_1.len(), 2, "anchor + assistant follower for 1 edited turn");
    assert!(queries_for_1 > 0);
    assert!(
        sql_log.lock().unwrap().iter().all(|sql| !sql.contains("messages_json")),
        "session_versions must never select messages_json: {:?}",
        *sql_log.lock().unwrap()
    );

    // Now add saved versions across 15 anchors total (2 archived snapshots each).
    for turn in 1..15usize {
        let anchor_idx = turn * 2;
        let anchor_id = &msgs[anchor_idx].id;
        for v in 0..2usize {
            let mut snap = msgs[anchor_idx..].to_vec();
            snap[0].content = format!("Archivio {v} per turno {turn}");
            e.0.store.save_turn_version(&s.id, anchor_id, &snap).unwrap();
        }
    }

    e.0.store.reset_query_count();
    sql_log.lock().unwrap().clear();
    e.0.store.trace_sql(Some(sql_log.clone()));
    let res_15 = e.session_versions(&s.id).unwrap();
    e.0.store.trace_sql(None);
    let queries_for_15 = e.0.store.query_count();

    assert_eq!(res_15.len(), 30, "15 edited turns * (user anchor + assistant follower)");
    assert_eq!(
        queries_for_15, queries_for_1,
        "Engine::session_versions must execute a constant number of SQLite queries regardless of edited anchor count"
    );
    assert!(
        sql_log.lock().unwrap().iter().all(|sql| !sql.contains("messages_json")),
        "session_versions must never select messages_json with 15 anchors: {:?}",
        *sql_log.lock().unwrap()
    );

    // Single-anchor message_versions must also avoid reading messages_json.
    sql_log.lock().unwrap().clear();
    e.0.store.trace_sql(Some(sql_log.clone()));
    let single = e.message_versions(&s.id, &msgs[2].id).unwrap();
    e.0.store.trace_sql(None);
    assert_eq!(single.total, 3);
    assert_eq!(single.active_index, 3);
    assert_eq!(single.versions.last().unwrap().id, "current");
    assert!(
        sql_log.lock().unwrap().iter().all(|sql| !sql.contains("messages_json")),
        "message_versions must never select messages_json: {:?}",
        *sql_log.lock().unwrap()
    );
}

#[tokio::test]
async fn turn_versions_end_to_end_edit_regenerate_activate_and_current() {
    let (e, _d, _w) = engine(vec![]).await;
    let backend = Arc::new(ScriptedBackend::new(vec![
        ScriptedBackend::text_turn("Risposta iniziale"),
        ScriptedBackend::text_turn("Risposta dopo modifica"),
        ScriptedBackend::text_turn("Risposta rigenerata"),
    ]));
    e.register_native_runtime("llama-embedded", backend);

    let s = e.create_session("operator", None).unwrap();
    let r1 = e.start_run(&s.id, "Domanda 1".into()).await.unwrap();
    wait_finished(&e, &r1).await;

    let initial_msgs = e.messages(&s.id).unwrap();
    assert_eq!(initial_msgs.len(), 2);
    let user_id = initial_msgs[0].id.clone();

    // Edit the user prompt -> archives v1, live tail is unarchived "current" (index 2).
    let r2 = e.edit_message(&s.id, &user_id, "Domanda 1 modificata".into(), None, None, vec![], None).await.unwrap();
    wait_finished(&e, &r2).await;

    let map_after_edit = e.session_versions(&s.id).unwrap();
    let info_edit = map_after_edit.get(&user_id).expect("edited turn must appear in session_versions");
    assert_eq!(info_edit.total, 2);
    assert_eq!(info_edit.active_index, 2);
    assert!(!info_edit.versions[0].active);
    assert_eq!(info_edit.versions[1].id, "current");
    assert!(info_edit.versions[1].active);
    let v1_id = info_edit.versions[0].id.clone();

    // Regenerate the assistant answer -> archives v2, live tail is unarchived "current" (index 3).
    let after_edit_msgs = e.messages(&s.id).unwrap();
    let assistant_id = after_edit_msgs[1].id.clone();
    assert_eq!(map_after_edit.get(&assistant_id), Some(info_edit));

    let r3 = e.regenerate_message(&s.id, &assistant_id, None, None, vec![], None).await.unwrap();
    wait_finished(&e, &r3).await;

    let map_after_regen = e.session_versions(&s.id).unwrap();
    let info_regen = map_after_regen.get(&user_id).unwrap();
    assert_eq!(info_regen.total, 3);
    assert_eq!(info_regen.active_index, 3);
    assert_eq!(info_regen.versions[2].id, "current");

    // Activate v1 -> archives the regenerated tail as v3, restores v1, and marks index 1 active (no "current").
    let activated = e.activate_message_version(&s.id, &user_id, &v1_id).unwrap();
    assert_eq!(activated.total, 3);
    assert_eq!(activated.active_index, 1);
    assert!(activated.versions[0].active);
    assert!(activated.versions.iter().all(|v| v.id != "current"));

    let restored_msgs = e.messages(&s.id).unwrap();
    assert_eq!(restored_msgs[0].content, "Domanda 1");
    assert_eq!(restored_msgs[1].content, "Risposta iniziale");
    assert_eq!(e.session_versions(&s.id).unwrap().get(&user_id), Some(&activated));
    assert_eq!(e.message_versions(&s.id, &user_id).unwrap(), activated);
}

#[tokio::test]
async fn save_turn_version_deduplicates_via_content_hash_without_sql_blob_predicate() {
    let (e, _d, _w) = engine(vec![]).await;
    let s = e.create_session("operator", None).unwrap();
    let tail_a = vec![
        turn_test_msg("u1", "user", "Ciao", "2026-01-01T10:00:00Z"),
        turn_test_msg("a1", "assistant", "Salve", "2026-01-01T10:00:01Z"),
    ];
    let tail_b = vec![
        turn_test_msg("u1", "user", "Ciao", "2026-01-01T10:00:00Z"),
        turn_test_msg("a1", "assistant", "Buongiorno", "2026-01-01T10:00:02Z"),
    ];

    let sql_log = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    e.0.store.trace_sql(Some(sql_log.clone()));
    let r1 = e.0.store.save_turn_version(&s.id, "u1", &tail_a).unwrap();
    let r2 = e.0.store.save_turn_version(&s.id, "u1", &tail_a).unwrap();
    let r3 = e.0.store.save_turn_version(&s.id, "u1", &tail_b).unwrap();
    e.0.store.trace_sql(None);

    assert_eq!(r1.id, r2.id, "identical tail must deduplicate to the existing row");
    assert_eq!(r1.version_index, 1);
    assert_eq!(r3.version_index, 2);
    assert_ne!(r1.content_hash, r3.content_hash);
    assert_eq!(r1.content_hash, store::turn_messages_content_hash(&tail_a).unwrap());

    let traced = sql_log.lock().unwrap();
    assert!(
        traced.iter().any(|sql| sql.contains("content_hash=?3")),
        "save_turn_version must look up candidates by content_hash: {traced:?}"
    );
    assert!(
        traced.iter().all(|sql| !sql.contains("AND messages_json=")),
        "save_turn_version must not compare full messages_json in SQL WHERE clause: {traced:?}"
    );
}

#[tokio::test]
async fn session_and_sessions_filtered_execute_at_most_3_queries_regardless_of_history() {
    let (e, _d, _w) = engine(vec![]).await;

    // Seed many historical/archived sessions with all 7 metadata docs and channel bindings.
    for i in 0..40 {
        let s = e.create_session("operator", Some(format!("Archived {i}"))).unwrap();
        e.0.store.put_doc("session_profile", &s.id, &"default".to_string()).unwrap();
        e.0.store.put_doc("session_mode", &s.id, &"plan".to_string()).unwrap();
        e.0.store.put_doc("session_routing_mode", &s.id, &"local_only".to_string()).unwrap();
        e.0.store
            .put_doc(
                "session_inference_overrides",
                &s.id,
                &aiw_core::api::InferenceOverrides { temperature: Some(0.2), ..Default::default() },
            )
            .unwrap();
        e.0.store.put_doc("session_system_prompt", &s.id, &"prompt storico".to_string()).unwrap();
        e.0.store.put_doc("channel_conv", &format!("ch|{i}"), &serde_json::json!({"session_id": s.id, "kind": "telegram"})).unwrap();
        e.set_session_archived(&s.id, true).unwrap();
    }

    let target = e.create_session("operator", Some("UniqueNeedleSession".into())).unwrap();
    let wt = WorktreeInfo {
        path: "/tmp/wt/target".into(),
        root: "/tmp/wt/target".into(),
        branch: "aiw/target".into(),
        base: "abc".into(),
        repo: "/tmp/repo".into(),
    };
    let ov = aiw_core::api::InferenceOverrides { temperature: Some(0.4), ..Default::default() };
    let suggestion = TopicSuggestion { topic: "Nuovo topic".into(), message_id: "m1".into(), reason: None };
    e.0.store.put_doc("worktree", &target.id, &wt).unwrap();
    e.0.store.put_doc("session_profile", &target.id, &"default".to_string()).unwrap();
    e.0.store.put_doc("session_mode", &target.id, &"plan".to_string()).unwrap();
    e.0.store.put_doc("session_routing_mode", &target.id, &"local_only".to_string()).unwrap();
    e.0.store.put_doc("session_inference_overrides", &target.id, &ov).unwrap();
    e.0.store.put_doc("session_system_prompt", &target.id, &"custom prompt".to_string()).unwrap();
    e.0.store.put_doc("session_topic_suggestion", &target.id, &suggestion).unwrap();
    e.0.store.put_doc("channel_conv", "ch|target", &serde_json::json!({"session_id": target.id, "kind": "slack"})).unwrap();
    e.0.store.put_doc("channel_context", "ctx_target", &serde_json::json!({"id": "ctx_target", "session_id": target.id})).unwrap();

    e.0.store.reset_query_count();
    let got = e.session(&target.id).unwrap();
    let single_queries = e.0.store.query_count();
    assert!(single_queries <= 3, "Engine::session must execute at most 3 queries, ran {single_queries}");
    assert_eq!(got.worktree.as_ref(), Some(&wt));
    assert_eq!(got.channel.as_deref(), Some("shared"));
    assert_eq!(got.profile.as_deref(), Some("default"));
    assert_eq!(got.mode.as_deref(), Some("plan"));
    assert_eq!(got.routing_mode.as_deref(), Some("local_only"));
    assert_eq!(got.inference_overrides.as_ref(), Some(&ov));
    assert_eq!(got.system_prompt.as_deref(), Some("custom prompt"));
    assert_eq!(got.topic_suggestion.as_ref(), Some(&suggestion));

    e.0.store.reset_query_count();
    let filtered = e.sessions_filtered(Some("UniqueNeedleSession"), false).unwrap();
    let filtered_queries = e.0.store.query_count();
    assert!(filtered_queries <= 3, "Engine::sessions_filtered must execute at most 3 queries, ran {filtered_queries}");
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0], got);

    e.0.store.reset_query_count();
    let empty = e.sessions_filtered(Some("NoSuchSessionEver"), false).unwrap();
    assert!(empty.is_empty());
    assert_eq!(e.0.store.query_count(), 1, "empty sessions_filtered result must skip hydration queries");
}

#[tokio::test]
async fn start_run_body_reuses_hydrated_session_fields_without_redundant_get_doc_queries() {
    let (e, _d, _w) = engine(vec![]).await;
    let backend = Arc::new(ScriptedBackend::new(vec![ScriptedBackend::text_turn("fatto")]));
    e.register_native_runtime("llama-embedded", backend.clone());

    let s = e.create_session("operator", Some("Run reuse".into())).unwrap();
    e.set_session_mode(&s.id, Some("plan"), true).unwrap();
    e.set_session_system_prompt(&s.id, Some("Rispondi con una sola parola.")).unwrap();
    e.set_session_profile(&s.id, Some("default")).unwrap();
    e.set_session_inference_overrides(&s.id, Some(aiw_core::api::InferenceOverrides { temperature: Some(0.15), ..Default::default() }))
        .unwrap();

    let sql_log = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    e.0.store.trace_sql(Some(sql_log.clone()));
    let run_id = e.start_run(&s.id, "ciao".into()).await.unwrap();
    e.0.store.trace_sql(None);
    wait_finished(&e, &run_id).await;

    let statements = sql_log.lock().unwrap();
    for forbidden in ["session_mode", "session_system_prompt", "session_profile", "session_inference_overrides"] {
        let redundant = statements.iter().any(|sql| sql.contains("SELECT json FROM documents WHERE kind=") && sql.contains(forbidden));
        assert!(
            !redundant,
            "start_run_body must not re-query `{forbidden}` via get_doc after hydrating Session; traced SQL: {statements:?}"
        );
    }

    // Confirm the hydrated overrides were still applied to the model request.
    let reqs = backend.requests.lock().unwrap();
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].temperature, Some(0.15));
    let sys = reqs[0]
        .messages
        .iter()
        .find(|m| m.role == "system")
        .and_then(|m| match m.content.as_ref() {
            Some(aiw_runtimes::MsgContent::Text(t)) => Some(t.as_str()),
            _ => None,
        })
        .unwrap_or("");
    assert!(sys.contains("Rispondi con una sola parola."), "session system_prompt was not applied: {sys}");
    assert!(sys.contains("- Modalità di approvazione: plan."), "session mode was not applied: {sys}");
}
