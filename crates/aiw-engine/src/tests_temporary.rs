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
