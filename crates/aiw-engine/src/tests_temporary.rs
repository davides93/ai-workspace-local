//! Temporary (ephemeral) chat mode: in-memory isolation, zero SQLite writes prior to save,
//! reflection blocking, atomic save-to-history promotion with FTS5 indexing, and eviction.

use super::tests::{engine, wait_finished};
use super::*;
use aiw_agent::RunHost;
use aiw_core::api::{AttachmentUpload, RemoteAgent};
use aiw_runtimes::ScriptedBackend;
use base64::Engine as _;

fn sqlite_count(db_path: &Path, sql: &str, param: &str) -> i64 {
    let conn = rusqlite::Connection::open(db_path).expect("open sqlite db");
    conn.query_row(sql, [param], |r| r.get(0)).expect("query count")
}

fn system_prompt_of(req: &aiw_runtimes::ChatRequest) -> String {
    req.messages
        .iter()
        .find(|m| m.role == "system")
        .and_then(|m| match m.content.as_ref() {
            Some(aiw_runtimes::MsgContent::Text(t)) => Some(t.clone()),
            _ => None,
        })
        .unwrap_or_default()
}

#[tokio::test]
async fn temporary_chat_zero_sqlite_writes_and_attachment_isolation() {
    let backend = ScriptedBackend::new(vec![
        ScriptedBackend::text_turn("Prima risposta effimera"),
        ScriptedBackend::text_turn("Seconda risposta effimera"),
    ]);
    let (e, data, _ws) = engine(vec![]).await;
    e.register_native_runtime("llama-embedded", Arc::new(backend));

    let ses = e.create_temporary_session("operator", Some("Bozza riservata".into())).unwrap();
    assert!(ses.ephemeral);
    assert!(e.is_temporary_session(&ses.id));

    // Excluded from default and archived session lists.
    assert!(!e.sessions_filtered(None, false).unwrap().iter().any(|s| s.id == ses.id));
    assert!(!e.sessions_filtered(None, true).unwrap().iter().any(|s| s.id == ses.id));

    // Turn 1 with an attachment.
    let att_upload = AttachmentUpload {
        name: "notes.txt".into(),
        mime: "text/plain".into(),
        data: base64::engine::general_purpose::STANDARD.encode(b"confidential temporary attachment body"),
    };
    let run1 = e.start_run_attach(&ses.id, "Analizza questo segreto_temp_9001".into(), None, None, vec![att_upload]).await.unwrap();
    wait_finished(&e, &run1).await;

    // Turn 2 plain text.
    let run2 = e.start_run(&ses.id, "Altro dettaglio riservato".into()).await.unwrap();
    wait_finished(&e, &run2).await;

    // Messages and attachment are readable from memory.
    let msgs = e.messages(&ses.id).unwrap();
    assert_eq!(msgs.len(), 4);
    let att_id = msgs[0].attachments.as_ref().unwrap()[0].id.clone();
    let att_data = e.attachment_data(&ses.id, &att_id).unwrap();
    assert_eq!(base64::engine::general_purpose::STANDARD.decode(&att_data.data).unwrap(), b"confidential temporary attachment body");

    // Feedback and rename also stay in memory.
    let assistant_id = msgs.iter().find(|m| m.role == "assistant").unwrap().id.clone();
    let fbk = e.set_feedback(&ses.id, &assistant_id, 1, Some("chiaro".into())).unwrap();
    assert_eq!(fbk.rating, 1);
    assert_eq!(e.session_feedback(&ses.id).unwrap().len(), 1);
    let renamed = e.rename_session(&ses.id, "Titolo temporaneo aggiornato").unwrap();
    assert!(renamed.ephemeral);
    assert_eq!(renamed.title, "Titolo temporaneo aggiornato");

    // Zero rows written to SQLite tables or FTS5 index, and zero attachment files on disk.
    let db = data.path().join("aiw.db");
    assert_eq!(sqlite_count(&db, "SELECT COUNT(*) FROM sessions WHERE id = ?1", &ses.id), 0);
    assert_eq!(sqlite_count(&db, "SELECT COUNT(*) FROM messages WHERE session_id = ?1", &ses.id), 0);
    assert_eq!(sqlite_count(&db, "SELECT COUNT(*) FROM runs WHERE session_id = ?1", &ses.id), 0);
    assert_eq!(sqlite_count(&db, "SELECT COUNT(*) FROM feedback WHERE session_id = ?1", &ses.id), 0);
    assert_eq!(sqlite_count(&db, "SELECT COUNT(*) FROM messages_fts WHERE messages_fts MATCH ?1", "segreto_temp_9001"), 0);
    assert!(!data.path().join("attachments").join(&ses.id).exists());
}

#[tokio::test]
async fn temporary_chat_disallows_worktree_isolation_and_pin_archive() {
    let (e, _data, _ws) = engine(vec![]).await;
    let err = e.create_session_with_temporary("operator", Some("Temp wt".into()), Some("worktree"), true).unwrap_err();
    assert!(matches!(err, Error::Invalid(_)), "expected Invalid error, got {err:?}");

    let ses = e.create_temporary_session("operator", None).unwrap();
    assert!(matches!(e.set_session_pinned(&ses.id, true), Err(Error::Invalid(_))));
    assert!(matches!(e.set_session_archived(&ses.id, true), Err(Error::Invalid(_))));
}

#[tokio::test]
async fn temporary_chat_blocks_automatic_and_manual_reflection() {
    let backend = ScriptedBackend::new(vec![
        ScriptedBackend::text_turn("Risposta da valutare"),
        ScriptedBackend::text_turn(
            &json!({"kind": "memory", "title": "Non deve esistere", "content": "mai", "reason": "test"}).to_string(),
        ),
    ]);
    let (e, _data, _ws) = engine(vec![]).await;
    e.register_native_runtime("llama-embedded", Arc::new(backend));

    let ses = e.create_temporary_session("operator", None).unwrap();
    let run = e.start_run(&ses.id, "Domanda temporanea".into()).await.unwrap();
    wait_finished(&e, &run).await;

    let assistant_id = e.messages(&ses.id).unwrap().into_iter().find(|m| m.role == "assistant").unwrap().id;
    e.set_feedback(&ses.id, &assistant_id, -1, Some("non utile".into())).unwrap();

    // Give any hypothetical background task time to run.
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(e.lessons(None).unwrap().is_empty(), "temporary negative feedback must not trigger reflection");

    // Manual reflect must return a clear invalid error.
    let err = e.reflect(&ses.id, None).await.unwrap_err();
    assert!(matches!(err, Error::Invalid(_)), "expected Invalid error, got {err:?}");
    assert!(e.lessons(None).unwrap().is_empty());
}

#[tokio::test]
async fn save_temporary_session_atomically_persists_and_indexes_fts5() {
    let backend = ScriptedBackend::new(vec![ScriptedBackend::text_turn("Ecco la risposta con parola_salvata_4291")]);
    let (e, data, _ws) = engine(vec![]).await;
    e.register_native_runtime("llama-embedded", Arc::new(backend));

    let ses = e.create_temporary_session("operator", Some("Analisi veloce".into())).unwrap();
    let att_upload = AttachmentUpload {
        name: "brief.txt".into(),
        mime: "text/plain".into(),
        data: base64::engine::general_purpose::STANDARD.encode(b"saved attachment payload"),
    };
    let run = e.start_run_attach(&ses.id, "Cerca token_unico_temp_4291".into(), None, None, vec![att_upload]).await.unwrap();
    wait_finished(&e, &run).await;

    let msgs_before = e.messages(&ses.id).unwrap();
    let att_id = msgs_before[0].attachments.as_ref().unwrap()[0].id.clone();
    let assistant_id = msgs_before.iter().find(|m| m.role == "assistant").unwrap().id.clone();
    e.set_feedback(&ses.id, &assistant_id, 1, Some("ottimo".into())).unwrap();

    // Before save: not searchable in SQLite/FTS5.
    assert!(e.sessions_filtered(Some("token_unico_temp_4291"), false).unwrap().is_empty());

    // Promote to persistent history.
    let saved = e.save_temporary_session(&ses.id).unwrap();
    assert!(!saved.ephemeral);
    assert!(!e.is_temporary_session(&ses.id));

    // Persisted in SQLite, listed in sidebar, and searchable via FTS5.
    let db = data.path().join("aiw.db");
    assert_eq!(sqlite_count(&db, "SELECT COUNT(*) FROM sessions WHERE id = ?1", &ses.id), 1);
    assert_eq!(sqlite_count(&db, "SELECT COUNT(*) FROM messages WHERE session_id = ?1", &ses.id), 2);
    assert_eq!(sqlite_count(&db, "SELECT COUNT(*) FROM feedback WHERE session_id = ?1", &ses.id), 1);
    assert!(e.sessions_filtered(None, false).unwrap().iter().any(|s| s.id == ses.id));
    let fts_hits = e.sessions_filtered(Some("token_unico_temp_4291"), false).unwrap();
    assert_eq!(fts_hits.len(), 1);
    assert_eq!(fts_hits[0].id, ses.id);

    // Attachment is now persisted on disk and readable.
    assert!(data.path().join("attachments").join(&ses.id).exists());
    let att_after = e.attachment_data(&ses.id, &att_id).unwrap();
    assert_eq!(base64::engine::general_purpose::STANDARD.decode(&att_after.data).unwrap(), b"saved attachment payload");

    // Calling save a second time is idempotent and returns the persisted session.
    let saved_again = e.save_temporary_session(&ses.id).unwrap();
    assert!(!saved_again.ephemeral);
    assert_eq!(saved_again.id, ses.id);
}

#[tokio::test]
async fn temporary_chat_explicit_close_and_idle_ttl_eviction() {
    let (e, _data, _ws) = engine(vec![]).await;
    let s1 = e.create_temporary_session("operator", Some("Close me".into())).unwrap();
    let s2 = e.create_temporary_session("operator", Some("Expire me".into())).unwrap();

    // Explicit close evicts immediately.
    e.delete_session(&s1.id).unwrap();
    assert!(matches!(e.session(&s1.id), Err(Error::NotFound(_))));
    assert!(!e.is_temporary_session(&s1.id));

    // Idle TTL eviction removes s2.
    e.set_temporary_session_ttl(Duration::ZERO);
    let evicted = e.evict_expired_temporary_sessions();
    assert!(evicted.contains(&s2.id));
    assert!(matches!(e.session(&s2.id), Err(Error::NotFound(_))));
}

#[tokio::test]
async fn temporary_chat_has_no_memory_tools_and_the_audit_keeps_no_tool_content() {
    let (e, data, _ws) = engine(vec![]).await;
    let sentinel = "segreto_audit_777.txt";
    let backend = ScriptedBackend::new(vec![
        ScriptedBackend::tool_turn("c1", "memory_save", json!({"text": "Non deve salvarsi", "kind": "fact", "explicit": true})),
        ScriptedBackend::tool_turn("c2", "read_file", json!({"path": sentinel})),
        ScriptedBackend::text_turn("fatto"),
    ]);
    e.register_native_runtime("llama-embedded", Arc::new(backend.clone()));

    let tmp = e.create_temporary_session("coder", Some("Riservata".into())).unwrap();
    let run = e.start_run(&tmp.id, "Ricorda questo e leggi il file".into()).await.unwrap();
    wait_finished(&e, &run).await;

    // The memory tools are not even offered to the model, and calling one anyway saves nothing.
    let offered: Vec<String> = backend.requests.lock().unwrap()[0].tools.iter().map(|t| t.function.name.clone()).collect();
    assert!(!offered.iter().any(|n| n.starts_with("memory_")), "memory tools offered in a temporary chat: {offered:?}");
    assert!(!e.memories(None, None).unwrap().iter().any(|m| m.text.contains("Non deve")));
    assert!(e.memory_tool(&tmp.id, "coder", "memory_save", &json!({"text": "x", "explicit": true})).await.is_err());

    // The audit log records the tool call but never its arguments.
    let db = data.path().join("aiw.db");
    assert_eq!(
        sqlite_count(&db, "SELECT COUNT(*) FROM audit WHERE json LIKE '%' || ?1 || '%'", sentinel),
        0,
        "tool arguments reached the audit log"
    );
    assert!(
        sqlite_count(&db, "SELECT COUNT(*) FROM audit WHERE json LIKE '%' || ?1 || '%'", "chat temporanea") > 0,
        "the tool call left no audit entry"
    );
    // Runs never reach SQLite.
    assert_eq!(sqlite_count(&db, "SELECT COUNT(*) FROM runs WHERE session_id = ?1", &tmp.id), 0);
    assert_eq!(sqlite_count(&db, "SELECT COUNT(*) FROM events WHERE run_id = ?1", &run), 0);

    // Control: the same turn in a normal chat does log the arguments (so the assertion above is meaningful).
    let backend2 = ScriptedBackend::new(vec![
        ScriptedBackend::tool_turn("c2", "read_file", json!({"path": sentinel})),
        ScriptedBackend::text_turn("ok"),
    ]);
    e.register_native_runtime("llama-embedded", Arc::new(backend2));
    let normal = e.create_session("coder", None).unwrap();
    let run2 = e.start_run(&normal.id, "leggi".into()).await.unwrap();
    wait_finished(&e, &run2).await;
    assert!(sqlite_count(&db, "SELECT COUNT(*) FROM audit WHERE json LIKE '%' || ?1 || '%'", sentinel) > 0);
}

#[tokio::test]
async fn forking_a_temporary_chat_stays_in_memory() {
    let (e, data, _ws) = engine(vec![]).await;
    e.register_native_runtime("llama-embedded", Arc::new(ScriptedBackend::new(vec![ScriptedBackend::text_turn("risposta")])));
    let parent = e.create_temporary_session("operator", Some("Padre".into())).unwrap();
    let run = e.start_run(&parent.id, "domanda riservata".into()).await.unwrap();
    wait_finished(&e, &run).await;
    let child = e.branch_session(&parent.id, None, None).unwrap();
    assert!(child.ephemeral && e.is_temporary_session(&child.id));
    assert_eq!(e.messages(&child.id).unwrap().len(), 2);
    assert!(e
        .fork_session(&parent.id, BranchOptions { mode: BranchMode::SuffixExtract, fork_message_id: Some("x"), ..Default::default() })
        .is_err());
    let db = data.path().join("aiw.db");
    assert_eq!(sqlite_count(&db, "SELECT COUNT(*) FROM sessions WHERE id = ?1", &child.id), 0);
    assert_eq!(sqlite_count(&db, "SELECT COUNT(*) FROM messages WHERE session_id = ?1", &child.id), 0);
}

#[tokio::test]
async fn temporary_chat_overrides_apply_to_runs_stay_in_memory_and_survive_save() {
    let backend = ScriptedBackend::new(vec![ScriptedBackend::text_turn("Salve!")]);
    let (e, data, _ws) = engine(vec![]).await;
    e.register_native_runtime("llama-embedded", Arc::new(backend.clone()));

    let ses = e.create_temporary_session("operator", Some("Override temp".into())).unwrap();
    let ov = aiw_core::api::InferenceOverrides {
        temperature: Some(0.25),
        top_p: None,
        max_tokens: Some(128),
        context: Some(4096),
        response_format: None,
    };
    let updated = e.set_session_inference_overrides(&ses.id, Some(ov.clone())).unwrap();
    assert!(updated.ephemeral);
    assert_eq!(updated.inference_overrides.as_ref(), Some(&ov));

    let updated = e.set_session_system_prompt(&ses.id, Some("Rispondi solo in latino.")).unwrap();
    assert!(updated.ephemeral);
    assert_eq!(updated.system_prompt.as_deref(), Some("Rispondi solo in latino."));

    // Invalid overrides fail validation without mutating existing in-memory overrides.
    let invalid_ov = aiw_core::api::InferenceOverrides { temperature: Some(9.9), ..Default::default() };
    assert!(matches!(e.set_session_inference_overrides(&ses.id, Some(invalid_ov)), Err(Error::Invalid(_))));
    assert_eq!(e.session(&ses.id).unwrap().inference_overrides.as_ref(), Some(&ov));

    // Zero SQLite document writes before explicit save.
    let db = data.path().join("aiw.db");
    assert_eq!(sqlite_count(&db, "SELECT COUNT(*) FROM documents WHERE id = ?1", &ses.id), 0);

    // Overrides apply to the next temporary run.
    let run = e.start_run(&ses.id, "Saluta".into()).await.unwrap();
    wait_finished(&e, &run).await;
    {
        let reqs = backend.requests.lock().unwrap();
        assert_eq!(reqs.len(), 1);
        assert_eq!(reqs[0].temperature, Some(0.25));
        assert_eq!(reqs[0].max_tokens, Some(128));
        let sys = system_prompt_of(&reqs[0]);
        assert!(sys.contains("Rispondi solo in latino."), "expected custom system prompt, got: {sys}");
    }

    // Save to history persists both overrides into SQLite documents.
    let saved = e.save_temporary_session(&ses.id).unwrap();
    assert!(!saved.ephemeral);
    assert_eq!(saved.inference_overrides.as_ref(), Some(&ov));
    assert_eq!(saved.system_prompt.as_deref(), Some("Rispondi solo in latino."));
    assert_eq!(sqlite_count(&db, "SELECT COUNT(*) FROM documents WHERE id = ?1 AND kind = 'session_inference_overrides'", &ses.id), 1);
    assert_eq!(sqlite_count(&db, "SELECT COUNT(*) FROM documents WHERE id = ?1 AND kind = 'session_system_prompt'", &ses.id), 1);
}

#[tokio::test]
async fn temporary_chat_export_returns_all_messages_with_secrets_redacted() {
    let secret = "sk-ant-api03-1234567890abcdef1234567890abcdef";
    let backend = ScriptedBackend::new(vec![ScriptedBackend::text_turn(&format!("Ricevuto token {secret} nella risposta"))]);
    let (e, data, _ws) = engine(vec![]).await;
    e.register_native_runtime("llama-embedded", Arc::new(backend));

    let ses = e.create_temporary_session("operator", Some("Export effimero".into())).unwrap();
    let run = e.start_run(&ses.id, format!("Ecco il mio segreto {secret}")).await.unwrap();
    wait_finished(&e, &run).await;

    for fmt in ["json", "md", "txt"] {
        let exported = e.export_session(&ses.id, Some(fmt)).unwrap();
        assert!(exported.content.contains("Ecco il mio segreto"), "{fmt} missing user message: {}", exported.content);
        assert!(exported.content.contains("Ricevuto token"), "{fmt} missing assistant message: {}", exported.content);
        assert!(!exported.content.contains(secret), "{fmt} leaked unredacted secret: {}", exported.content);
    }

    let db = data.path().join("aiw.db");
    assert_eq!(sqlite_count(&db, "SELECT COUNT(*) FROM sessions WHERE id = ?1", &ses.id), 0);
    assert_eq!(sqlite_count(&db, "SELECT COUNT(*) FROM messages WHERE session_id = ?1", &ses.id), 0);
}

#[tokio::test]
async fn temporary_chat_retry_regenerate_edit_and_versions_stay_in_memory_and_survive_save() {
    let backend = ScriptedBackend::new(vec![
        ScriptedBackend::text_turn("Risposta iniziale v1"),
        ScriptedBackend::text_turn("Risposta rigenerata v2"),
        ScriptedBackend::text_turn("Risposta dopo edit v3"),
        ScriptedBackend::text_turn("Risposta dopo retry v4"),
    ]);
    let (e, data, _ws) = engine(vec![]).await;
    e.register_native_runtime("llama-embedded", Arc::new(backend));

    let ses = e.create_temporary_session("operator", Some("Versioni temp".into())).unwrap();
    let run1 = e.start_run(&ses.id, "Domanda v1".into()).await.unwrap();
    wait_finished(&e, &run1).await;

    let msgs1 = e.messages(&ses.id).unwrap();
    assert_eq!(msgs1.len(), 2);
    let user_id = msgs1[0].id.clone();
    let asst_v1_id = msgs1[1].id.clone();

    // Seed an in-memory compaction checkpoint covering the turn; regenerate must invalidate it.
    {
        let mut temp = e.0.temporary.lock().unwrap();
        temp.get_mut(&ses.id).unwrap().upsert_compaction(2, "vecchio riassunto");
    }

    // Regenerate assistant message in temporary session (must not 404).
    let run2 = e.regenerate_message(&ses.id, &asst_v1_id, None, None, vec![], None).await.unwrap();
    wait_finished(&e, &run2).await;
    assert!(e.0.temporary.lock().unwrap().get(&ses.id).unwrap().compaction.is_none());
    let msgs2 = e.messages(&ses.id).unwrap();
    assert_eq!(msgs2.len(), 2);
    assert_eq!(msgs2[1].content, "Risposta rigenerata v2");

    // Edit user message in temporary session.
    let run3 = e.edit_message(&ses.id, &user_id, "Domanda modificata".into(), None, None, vec![], None).await.unwrap();
    wait_finished(&e, &run3).await;
    let msgs3 = e.messages(&ses.id).unwrap();
    assert_eq!(msgs3.len(), 2);
    assert_eq!(msgs3[0].content, "Domanda modificata");
    assert_eq!(msgs3[1].content, "Risposta dopo edit v3");

    // Check message_versions and session_versions in memory.
    let versions = e.message_versions(&ses.id, &user_id).unwrap();
    assert_eq!(versions.total, 3);
    assert_eq!(versions.active_index, 3);
    let batch = e.session_versions(&ses.id).unwrap();
    assert_eq!(batch.get(&user_id).unwrap().total, 3);

    // Activate version 1 and verify messages are restored in place.
    let v1_id = versions.versions[0].id.clone();
    let activated = e.activate_message_version(&ses.id, &user_id, &v1_id).unwrap();
    assert_eq!(activated.active_index, 1);
    let msgs_restored = e.messages(&ses.id).unwrap();
    assert_eq!(msgs_restored[0].content, "Domanda v1");
    assert_eq!(msgs_restored[1].content, "Risposta iniziale v1");

    // Retry the last user turn in place (must not 404).
    let run4 = e.retry_run(&ses.id, None, None, vec![], None).await.unwrap();
    wait_finished(&e, &run4).await;
    let msgs4 = e.messages(&ses.id).unwrap();
    assert_eq!(msgs4.len(), 2);
    assert_eq!(msgs4[0].content, "Domanda v1");
    assert_eq!(msgs4[1].content, "Risposta dopo retry v4");

    // Still zero rows in SQLite before explicit save.
    let db = data.path().join("aiw.db");
    assert_eq!(sqlite_count(&db, "SELECT COUNT(*) FROM sessions WHERE id = ?1", &ses.id), 0);
    assert_eq!(sqlite_count(&db, "SELECT COUNT(*) FROM messages WHERE session_id = ?1", &ses.id), 0);
    assert_eq!(sqlite_count(&db, "SELECT COUNT(*) FROM turn_versions WHERE session_id = ?1", &ses.id), 0);

    // Save to history persists turn_versions as well.
    let saved = e.save_temporary_session(&ses.id).unwrap();
    assert!(!saved.ephemeral);
    assert!(sqlite_count(&db, "SELECT COUNT(*) FROM turn_versions WHERE session_id = ?1", &ses.id) >= 3);
    assert!(e.message_versions(&ses.id, &user_id).unwrap().total >= 3);
}

#[tokio::test]
async fn forking_temporary_chat_copies_attachments_and_overrides_independently_of_parent() {
    let backend = ScriptedBackend::new(vec![ScriptedBackend::text_turn("letto")]);
    let (e, data, _ws) = engine(vec![]).await;
    e.register_native_runtime("llama-embedded", Arc::new(backend));

    let parent = e.create_temporary_session("operator", Some("Padre allegati".into())).unwrap();
    let ov = aiw_core::api::InferenceOverrides { temperature: Some(0.4), ..Default::default() };
    e.set_session_inference_overrides(&parent.id, Some(ov.clone())).unwrap();
    e.set_session_system_prompt(&parent.id, Some("Sii conciso.")).unwrap();

    let att_upload = AttachmentUpload {
        name: "fork-note.txt".into(),
        mime: "text/plain".into(),
        data: base64::engine::general_purpose::STANDARD.encode(b"payload sopravvissuto al fork"),
    };
    let run = e.start_run_attach(&parent.id, "Analizza l'allegato".into(), None, None, vec![att_upload]).await.unwrap();
    wait_finished(&e, &run).await;

    let parent_msgs = e.messages(&parent.id).unwrap();
    let att_id = parent_msgs[0].attachments.as_ref().unwrap()[0].id.clone();

    let child = e.branch_session(&parent.id, None, None).unwrap();
    assert!(child.ephemeral && e.is_temporary_session(&child.id));
    assert_eq!(child.inference_overrides.as_ref(), Some(&ov));
    assert_eq!(child.system_prompt.as_deref(), Some("Sii conciso."));

    // Close the parent temporary session; the child must still read its copied attachment.
    e.delete_session(&parent.id).unwrap();
    assert!(matches!(e.session(&parent.id), Err(Error::NotFound(_))));

    let child_att = e.attachment_data(&child.id, &att_id).unwrap();
    assert_eq!(base64::engine::general_purpose::STANDARD.decode(&child_att.data).unwrap(), b"payload sopravvissuto al fork");

    // Zero SQLite writes and zero disk attachment files.
    let db = data.path().join("aiw.db");
    assert_eq!(sqlite_count(&db, "SELECT COUNT(*) FROM sessions WHERE id = ?1", &child.id), 0);
    assert!(!data.path().join("attachments").join(&parent.id).exists());
    assert!(!data.path().join("attachments").join(&child.id).exists());
}

#[tokio::test]
async fn temporary_chat_skips_memory_prompt_and_never_touches_sqlite_memories() {
    let backend =
        ScriptedBackend::new(vec![ScriptedBackend::text_turn("risposta temporanea"), ScriptedBackend::text_turn("risposta normale")]);
    let (e, _data, _ws) = engine(vec![]).await;
    e.register_native_runtime("llama-embedded", Arc::new(backend.clone()));

    let pinned = e
        .memory_create(aiw_core::api::MemoryCreate {
            text: "Segreto fisso: l'utente si chiama Elena".into(),
            kind: Some("about_you".into()),
            pinned: Some(true),
            ..Default::default()
        })
        .unwrap();
    let recalled = e
        .memory_create(aiw_core::api::MemoryCreate {
            text: "Ha un cane di nome Argo".into(),
            kind: Some("about_you".into()),
            pinned: Some(false),
            ..Default::default()
        })
        .unwrap();
    assert!(e.memory(&pinned.id).unwrap().last_used_at.is_none());
    assert!(e.memory(&recalled.id).unwrap().last_used_at.is_none());

    // Temporary chat must neither inject persisted memories nor touch `last_used_at`.
    let tmp = e.create_temporary_session("operator", Some("Privata".into())).unwrap();
    let run_tmp = e.start_run(&tmp.id, "Parlami del cane Argo".into()).await.unwrap();
    wait_finished(&e, &run_tmp).await;
    {
        let reqs = backend.requests.lock().unwrap();
        let sys = system_prompt_of(&reqs[0]);
        assert!(!sys.contains("memoria_fissa"), "pinned memory leaked into temporary chat: {sys}");
        assert!(!sys.contains("appunti_richiamati"), "recalled memory leaked into temporary chat: {sys}");
        assert!(!sys.contains("Elena"), "pinned memory text leaked into temporary chat: {sys}");
        assert!(!sys.contains("Argo"), "recalled memory text leaked into temporary chat: {sys}");
    }
    assert!(e.memory(&pinned.id).unwrap().last_used_at.is_none(), "temporary chat must not touch pinned memory");
    assert!(e.memory(&recalled.id).unwrap().last_used_at.is_none(), "temporary chat must not touch recalled memory");

    // Control: a normal persisted session DOES receive those memories and updates `last_used_at`.
    let normal = e.create_session("operator", Some("Normale".into())).unwrap();
    let run_norm = e.start_run(&normal.id, "Parlami del cane Argo".into()).await.unwrap();
    wait_finished(&e, &run_norm).await;
    {
        let reqs = backend.requests.lock().unwrap();
        let sys = system_prompt_of(&reqs[1]);
        assert!(sys.contains("Elena"), "expected pinned memory in normal chat: {sys}");
        assert!(sys.contains("Argo"), "expected recalled memory in normal chat: {sys}");
    }
    assert!(e.memory(&pinned.id).unwrap().last_used_at.is_some());
    assert!(e.memory(&recalled.id).unwrap().last_used_at.is_some());
}

#[tokio::test]
async fn temporary_chat_redacts_approval_timeout_audit_and_keeps_normal_and_promoted_details() {
    let (e, data, _ws) = engine(vec![]).await;
    let db = data.path().join("aiw.db");

    // 1. Temporary session approval timeout redacts raw tool subject/reason.
    let tmp = e.create_temporary_session("coder", Some("Timeout riservato".into())).unwrap();
    let tmp_sentinel = "curl https://secret.example.invalid/token_timeout_991";
    let tmp_req = ApprovalRequest {
        id: new_id("apr"),
        run_id: new_id("run"),
        tool: "shell".into(),
        args: json!({"cmd": tmp_sentinel}),
        risk: "high".into(),
        reason: format!("conferma richiesta: {tmp_sentinel}"),
    };
    let outcome = e.wait_approval_outcome(tmp_req.clone(), Some(tmp.id.clone()), Some(Duration::from_millis(10))).await;
    assert_eq!(outcome, ApprovalOutcome::TimedOut);
    assert_eq!(
        sqlite_count(&db, "SELECT COUNT(*) FROM audit WHERE json LIKE '%' || ?1 || '%'", tmp_sentinel),
        0,
        "temporary approval timeout leaked raw reason to SQLite audit"
    );
    assert!(
        e.audit().iter().any(|a| a.run_id.as_deref() == Some(tmp_req.run_id.as_str())
            && a.action == "approval"
            && a.decision.as_deref() == Some("timeout")
            && a.detail == TEMPORARY_AUDIT_DETAIL),
        "temporary approval timeout did not record TEMPORARY_AUDIT_DETAIL"
    );

    // 2. Subagent approval timeout (session_id = None, linked via run_parents) is also redacted via is_temporary_run.
    let parent_run = new_id("run");
    let sub_run = new_id("run");
    e.0.runs.lock().unwrap().insert(
        parent_run.clone(),
        RunHandle {
            session_id: Some(tmp.id.clone()),
            cancel: CancellationToken::new(),
            events: vec![],
            images: vec![],
            done: false,
            persisted: false,
            origin: None,
            ephemeral: true,
            user_msg_seq: None,
        },
    );
    e.0.run_parents.lock().unwrap().insert(sub_run.clone(), parent_run.clone());
    assert!(e.is_temporary_run(&sub_run));
    let sub_sentinel = "cat /etc/shadow_subagent_992";
    let sub_req = ApprovalRequest {
        id: new_id("apr"),
        run_id: sub_run.clone(),
        tool: "shell".into(),
        args: json!({"cmd": sub_sentinel}),
        risk: "high".into(),
        reason: format!("conferma richiesta: {sub_sentinel}"),
    };
    let outcome = e.wait_approval_outcome(sub_req, None, Some(Duration::from_millis(10))).await;
    assert_eq!(outcome, ApprovalOutcome::TimedOut);
    assert_eq!(
        sqlite_count(&db, "SELECT COUNT(*) FROM audit WHERE json LIKE '%' || ?1 || '%'", sub_sentinel),
        0,
        "subagent approval timeout in temporary chat leaked raw reason"
    );
    assert!(e.audit().iter().any(|a| a.run_id.as_deref() == Some(sub_run.as_str())
        && a.action == "approval"
        && a.decision.as_deref() == Some("timeout")
        && a.detail == TEMPORARY_AUDIT_DETAIL));
    e.0.run_parents.lock().unwrap().remove(&sub_run);
    e.0.runs.lock().unwrap().remove(&parent_run);

    // 3. Promoted session (saved before timeout) logs the full timeout reason.
    let promoted = e.create_temporary_session("coder", Some("Da promuovere".into())).unwrap();
    let promoted_sentinel = "echo promoted_timeout_993";
    let promoted_req = ApprovalRequest {
        id: new_id("apr"),
        run_id: new_id("run"),
        tool: "shell".into(),
        args: json!({"cmd": promoted_sentinel}),
        risk: "high".into(),
        reason: format!("conferma richiesta: {promoted_sentinel}"),
    };
    let e_promote = e.clone();
    let promoted_id = promoted.id.clone();
    let waiter =
        tokio::spawn(
            async move { e_promote.wait_approval_outcome(promoted_req, Some(promoted_id), Some(Duration::from_millis(80))).await },
        );
    tokio::time::sleep(Duration::from_millis(15)).await;
    e.save_temporary_session(&promoted.id).unwrap();
    assert_eq!(waiter.await.unwrap(), ApprovalOutcome::TimedOut);
    assert!(
        sqlite_count(&db, "SELECT COUNT(*) FROM audit WHERE json LIKE '%' || ?1 || '%'", promoted_sentinel) > 0,
        "promoted session timeout should keep full audit detail"
    );

    // 4. Control: normal persistent session timeout keeps full audit detail.
    let normal = e.create_session("coder", None).unwrap();
    let normal_sentinel = "echo normal_timeout_994";
    let normal_req = ApprovalRequest {
        id: new_id("apr"),
        run_id: new_id("run"),
        tool: "shell".into(),
        args: json!({"cmd": normal_sentinel}),
        risk: "high".into(),
        reason: format!("conferma richiesta: {normal_sentinel}"),
    };
    let outcome = e.wait_approval_outcome(normal_req, Some(normal.id), Some(Duration::from_millis(10))).await;
    assert_eq!(outcome, ApprovalOutcome::TimedOut);
    assert!(sqlite_count(&db, "SELECT COUNT(*) FROM audit WHERE json LIKE '%' || ?1 || '%'", normal_sentinel) > 0);
}

#[tokio::test]
async fn temporary_chat_redacts_agent_handoff_audit_and_keeps_normal_details() {
    let (e, data, _ws) = engine(vec![]).await;
    let db = data.path().join("aiw.db");

    let mut from_agent = e.agent("planner").unwrap();
    from_agent.id = "agente_alfa_segreto".into();
    from_agent.name = "AgenteAlfaSegreto".into();
    e.save_agent(from_agent).unwrap();

    let mut to_agent = e.agent("planner").unwrap();
    to_agent.id = "agente_beta_segreto".into();
    to_agent.name = "AgenteBetaSegreto".into();
    e.save_agent(to_agent).unwrap();

    let backend = ScriptedBackend::new(vec![
        ScriptedBackend::tool_turn("h1", "handoff", json!({"agent": "agente_beta_segreto", "summary": "Passa i dettagli riservati"})),
        ScriptedBackend::text_turn("Fatto in temporanea"),
    ]);
    e.register_native_runtime("llama-embedded", Arc::new(backend));

    let tmp = e.create_temporary_session("agente_alfa_segreto", Some("Handoff effimero".into())).unwrap();
    let _run = e.start_run(&tmp.id, "Passa all'altro agente".into()).await.unwrap();
    for _ in 0..200 {
        let msgs = e.messages(&tmp.id).unwrap();
        let idle = e.active_run(&tmp.id).is_none() && e.session(&tmp.id).unwrap().last_status.as_deref() != Some("running");
        if idle && msgs.last().is_some_and(|m| m.content == "Fatto in temporanea") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(e.session(&tmp.id).unwrap().agent_id, "agente_beta_segreto");

    // The handoff audit entry must exist with TEMPORARY_AUDIT_DETAIL and must not leak session ID or agent names.
    assert!(
        e.audit().iter().any(|a| a.action == "agent.handoff" && a.detail == TEMPORARY_AUDIT_DETAIL),
        "temporary handoff did not record TEMPORARY_AUDIT_DETAIL"
    );
    assert_eq!(
        sqlite_count(&db, "SELECT COUNT(*) FROM audit WHERE json LIKE '%' || ?1 || '%'", &tmp.id),
        0,
        "temporary session id leaked into audit log on handoff"
    );
    assert_eq!(
        sqlite_count(&db, "SELECT COUNT(*) FROM audit WHERE json LIKE '%' || ?1 || '%'", "AgenteAlfaSegreto"),
        0,
        "source agent name leaked into audit log on temporary handoff"
    );
    assert_eq!(
        sqlite_count(&db, "SELECT COUNT(*) FROM audit WHERE json LIKE '%' || ?1 || '%'", "AgenteBetaSegreto"),
        0,
        "target agent name leaked into audit log on temporary handoff"
    );

    // Control: a normal persistent session handoff keeps agent names and session ID in the audit log.
    let backend2 = ScriptedBackend::new(vec![
        ScriptedBackend::tool_turn("h2", "handoff", json!({"agent": "agente_beta_segreto", "summary": "Passa in normale"})),
        ScriptedBackend::text_turn("Fatto in normale"),
    ]);
    e.register_native_runtime("llama-embedded", Arc::new(backend2));
    let normal = e.create_session("agente_alfa_segreto", None).unwrap();
    let _run2 = e.start_run(&normal.id, "Passa in normale".into()).await.unwrap();
    for _ in 0..200 {
        let msgs = e.messages(&normal.id).unwrap();
        let idle = e.active_run(&normal.id).is_none() && e.session(&normal.id).unwrap().last_status.as_deref() != Some("running");
        if idle && msgs.last().is_some_and(|m| m.content == "Fatto in normale") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(sqlite_count(&db, "SELECT COUNT(*) FROM audit WHERE json LIKE '%' || ?1 || '%'", &normal.id) > 0);
    assert!(sqlite_count(&db, "SELECT COUNT(*) FROM audit WHERE json LIKE '%' || ?1 || '%'", "AgenteBetaSegreto") > 0);
}

#[tokio::test]
async fn temporary_chat_redacts_secret_request_and_subagent_interaction_audits() {
    let (e, data, _ws) = engine(vec![]).await;
    let db = data.path().join("aiw.db");
    let target = "setting:search.brave_api_key";
    let owner = RunOrigin { owner: true, questions: true, secrets: true };

    // 1. Temporary session: aiw_secret_request declined must write TEMPORARY_AUDIT_DETAIL without the target.
    let backend = ScriptedBackend::new(vec![
        ScriptedBackend::tool_turn("s1", "aiw_secret_request", json!({"target": target, "label": "Chiave Brave"})),
        ScriptedBackend::text_turn("Capito."),
    ]);
    e.register_native_runtime("llama-embedded", Arc::new(backend));
    let tmp = e.create_temporary_session("assistant", Some("Segreto effimero".into())).unwrap();
    let run = e.start_run_from(&tmp.id, "Imposta la chiave".into(), None, None, None, vec![], Some(owner)).await.unwrap();
    let req = {
        let mut found = None;
        for _ in 0..200 {
            if let Some(r) = e.secret_requests().into_iter().next() {
                found = Some(r);
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        found.expect("secret request was not opened")
    };
    e.respond_secret(&req.id, SecretAnswer { action: "decline".into(), value: None }, true).await.unwrap();
    wait_finished(&e, &run).await;

    assert_eq!(
        sqlite_count(&db, "SELECT COUNT(*) FROM audit WHERE json LIKE '%' || ?1 || '%'", target),
        0,
        "secret.request target leaked into SQLite audit for temporary chat"
    );
    assert!(
        e.audit().iter().any(|a| a.run_id.as_deref() == Some(run.as_str())
            && a.action == "secret.request"
            && a.decision.as_deref() == Some("declined")
            && a.detail == TEMPORARY_AUDIT_DETAIL),
        "temporary secret.request did not record TEMPORARY_AUDIT_DETAIL"
    );

    // 2. Subagent linked to a temporary parent run (session_id = None on sub_run) also redacts interaction audits via root_run.
    let parent_run = new_id("run");
    let sub_run = new_id("run");
    e.0.runs.lock().unwrap().insert(
        parent_run.clone(),
        RunHandle {
            session_id: Some(tmp.id.clone()),
            cancel: CancellationToken::new(),
            events: vec![],
            images: vec![],
            done: false,
            persisted: false,
            origin: Some(owner),
            ephemeral: true,
            user_msg_seq: None,
        },
    );
    e.0.runs.lock().unwrap().insert(
        sub_run.clone(),
        RunHandle {
            session_id: None,
            cancel: CancellationToken::new(),
            events: vec![],
            images: vec![],
            done: false,
            persisted: false,
            origin: Some(owner),
            ephemeral: true,
            user_msg_seq: None,
        },
    );
    e.0.run_parents.lock().unwrap().insert(sub_run.clone(), parent_run.clone());
    assert!(e.session_of_run(&sub_run).is_none());
    assert!(e.is_temporary_run(&sub_run));
    let tool = e.tool_registry().get("aiw_secret_request").unwrap();
    let ctx = aiw_tools::ToolContext::new(&sub_run, e.workspace_root());
    let task = tokio::spawn({
        let tool = tool.clone();
        async move { tool.call(json!({"target": target, "label": "Chiave subagent"}), &ctx).await }
    });
    let sub_req = {
        let mut found = None;
        for _ in 0..200 {
            if let Some(r) = e.secret_requests().into_iter().next() {
                found = Some(r);
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        found.expect("subagent secret request was not opened")
    };
    e.respond_secret(&sub_req.id, SecretAnswer { action: "decline".into(), value: None }, true).await.unwrap();
    task.await.unwrap().unwrap();
    assert_eq!(
        sqlite_count(&db, "SELECT COUNT(*) FROM audit WHERE json LIKE '%' || ?1 || '%'", target),
        0,
        "subagent secret.request target leaked into SQLite audit"
    );
    assert!(e.audit().iter().any(|a| a.run_id.as_deref() == Some(sub_run.as_str())
        && a.action == "secret.request"
        && a.decision.as_deref() == Some("declined")
        && a.detail == TEMPORARY_AUDIT_DETAIL));
    e.0.run_parents.lock().unwrap().remove(&sub_run);
    e.0.runs.lock().unwrap().remove(&sub_run);
    e.0.runs.lock().unwrap().remove(&parent_run);

    // 3. Control: normal persistent session secret.request keeps the target detail in SQLite audit.
    let backend2 = ScriptedBackend::new(vec![
        ScriptedBackend::tool_turn("s2", "aiw_secret_request", json!({"target": target, "label": "Chiave Brave"})),
        ScriptedBackend::text_turn("Ok."),
    ]);
    e.register_native_runtime("llama-embedded", Arc::new(backend2));
    let normal = e.create_session("assistant", None).unwrap();
    let run2 = e.start_run_from(&normal.id, "Imposta la chiave".into(), None, None, None, vec![], Some(owner)).await.unwrap();
    let req2 = {
        let mut found = None;
        for _ in 0..200 {
            if let Some(r) = e.secret_requests().into_iter().next() {
                found = Some(r);
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        found.expect("normal secret request was not opened")
    };
    e.respond_secret(&req2.id, SecretAnswer { action: "decline".into(), value: None }, true).await.unwrap();
    wait_finished(&e, &run2).await;
    assert!(
        e.audit().iter().any(|a| a.run_id.as_deref() == Some(run2.as_str())
            && a.action == "secret.request"
            && a.decision.as_deref() == Some("declined")
            && a.detail == target),
        "normal secret.request should keep target in audit detail"
    );
}

#[tokio::test]
async fn a_closed_temporary_chat_keeps_its_audit_without_content_and_a_saved_one_does_not() {
    let (e, _data, _ws) = engine(vec![]).await;
    let entry = |run: &str, detail: &str| AuditEntry {
        id: new_id("aud"),
        ts: now_rfc3339(),
        run_id: Some(run.into()),
        actor: "agent".into(),
        action: "tool".into(),
        tool: Some("shell".into()),
        decision: Some("deny".into()),
        detail: detail.into(),
    };
    let detail_of = |run: &str, action: &str| {
        let rows = e.audit();
        rows.iter().find(|a| a.run_id.as_deref() == Some(run) && a.action == action).map(|a| a.detail.clone()).expect("audited")
    };
    for (saved, evicted) in [(false, false), (false, true), (true, false)] {
        let chat = e.create_temporary_session("coder", None).unwrap();
        let (run, sub_run, waiting) = (new_id("run"), new_id("run"), new_id("run"));
        {
            let mut temporary = e.0.temporary.lock().unwrap();
            let open = temporary.get_mut(&chat.id).unwrap();
            open.start_run(&run);
            open.finish_run(&run, "completed");
            open.sub_runs.push(sub_run.clone());
        }
        // A confirmation is still waiting when the chat goes away.
        let req = ApprovalRequest {
            id: new_id("apr"),
            run_id: waiting.clone(),
            tool: "shell".into(),
            args: json!({}),
            risk: "high".into(),
            reason: "conferma richiesta: cat diario.txt".into(),
        };
        let (engine, id) = (e.clone(), chat.id.clone());
        let waiter = tokio::spawn(async move { engine.wait_approval_outcome(req, Some(id), Some(Duration::from_millis(300))).await });
        tokio::time::sleep(Duration::from_millis(50)).await;
        if saved {
            e.save_temporary_session(&chat.id).unwrap();
        } else if evicted {
            e.set_temporary_session_ttl(Duration::ZERO);
            assert_eq!(e.evict_expired_temporary_sessions(), vec![chat.id.clone()]);
            e.set_temporary_session_ttl(Duration::from_secs(1800));
        } else {
            e.delete_session(&chat.id).unwrap();
        }
        assert!(!e.is_temporary_session(&chat.id));
        assert_eq!(waiter.await.unwrap(), ApprovalOutcome::TimedOut);
        // What the run writes last, by chat and by run, and what its sub-agent writes.
        EngineHost::new(e.clone(), Some(chat.id.clone()), None).audit(entry(&run, "diario.txt"));
        EngineHost::new(e.clone(), None, None).audit(entry(&sub_run, "diario.txt"));
        for (run, action) in [(&run, "tool"), (&sub_run, "tool"), (&waiting, "approval")] {
            let detail = detail_of(run, action);
            if saved {
                assert!(detail.contains("diario.txt"), "a saved chat keeps the detail: {detail}");
            } else {
                assert_eq!(detail, TEMPORARY_AUDIT_DETAIL, "{action}, evicted: {evicted}");
            }
        }
    }
}

#[tokio::test]
async fn a_temporary_chat_audits_a_remote_delegation_without_the_task() {
    let (e, _data, _ws) = engine(vec![]).await;
    e.save_remote_agent(RemoteAgent {
        id: "lontano".into(),
        name: "Lontano".into(),
        url: "http://127.0.0.1:9/a2a".into(),
        token: String::new(),
        skill: None,
        description: String::new(),
        paired: false,
    })
    .unwrap();
    let chat = e.create_temporary_session("coder", None).unwrap();
    let (run, ordinary) = (new_id("run"), new_id("run"));
    e.0.temporary.lock().unwrap().get_mut(&chat.id).unwrap().start_run(&run);
    for r in [&run, &ordinary] {
        let _ = e.delegate_remote("lontano", "riassumi diario.txt", &CancellationToken::new(), Some(r)).await;
    }
    let details = |run: &str| -> Vec<String> {
        let rows = e.audit();
        rows.into_iter().filter(|a| a.run_id.as_deref() == Some(run) && a.action.starts_with("a2a.")).map(|a| a.detail).collect()
    };
    assert_eq!(details(&run), vec![TEMPORARY_AUDIT_DETAIL; 2]);
    assert!(details(&ordinary).iter().any(|d| d.contains("diario.txt")));
}
