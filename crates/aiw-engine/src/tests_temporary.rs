//! Temporary (ephemeral) chat mode: in-memory isolation, zero SQLite writes prior to save,
//! reflection blocking, atomic save-to-history promotion with FTS5 indexing, and eviction.

use super::tests::{engine, wait_finished};
use super::*;
use aiw_core::api::AttachmentUpload;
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
