//! Per-session FIFO message queue tests: SQLite persistence, ON DELETE CASCADE,
//! temporary session in-memory isolation, attachment validation, FIFO auto-drain,
//! pause on cancel/error, and immediate send-now preemption.

use super::tests::{engine, wait_finished};
use super::*;
use aiw_core::api::{AttachmentUpload, MAX_ATTACHMENTS_TOTAL_BYTES};
use aiw_runtimes::{ChatBackend, ChatDelta, ChatRequest, DeltaStream};
use async_trait::async_trait;
use base64::Engine as _;
use futures::StreamExt;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use tokio::sync::Notify;

struct GatedTurn {
    reply: String,
    gate: Option<(Arc<Notify>, Arc<Notify>)>,
    fail: bool,
}

struct GatedBackend {
    turns: Mutex<VecDeque<GatedTurn>>,
    prompts: Mutex<Vec<String>>,
}

impl GatedBackend {
    fn new(turns: Vec<GatedTurn>) -> Self {
        Self { turns: Mutex::new(turns.into()), prompts: Mutex::new(Vec::new()) }
    }

    fn user_prompts(&self) -> Vec<String> {
        self.prompts.lock().unwrap().clone()
    }
}

#[async_trait]
impl ChatBackend for GatedBackend {
    async fn list_models(&self) -> Result<Vec<String>> {
        Ok(vec!["gated".into()])
    }

    async fn chat(&self, req: ChatRequest, cancel: CancellationToken) -> Result<DeltaStream> {
        let last_user = req
            .messages
            .iter()
            .rev()
            .find(|m| m.role == "user")
            .and_then(|m| match m.content.as_ref() {
                Some(aiw_runtimes::MsgContent::Text(t)) => Some(t.clone()),
                _ => None,
            })
            .unwrap_or_default();
        self.prompts.lock().unwrap().push(last_user);
        let turn = self.turns.lock().unwrap().pop_front().unwrap_or(GatedTurn { reply: "ok".into(), gate: None, fail: false });

        let stream = futures::stream::once(async move {
            if let Some((started, release)) = turn.gate {
                started.notify_one();
                tokio::select! {
                    _ = release.notified() => {}
                    _ = cancel.cancelled() => {
                        return Err(Error::Cancelled);
                    }
                }
            }
            if cancel.is_cancelled() {
                return Err(Error::Cancelled);
            }
            if turn.fail {
                return Err(Error::other("simulated model failure"));
            }
            Ok(ChatDelta::Text(turn.reply))
        })
        .chain(futures::stream::once(async { Ok(ChatDelta::Done { finish_reason: Some("stop".into()) }) }))
        .boxed();
        Ok(stream)
    }
}

fn sqlite_count(db_path: &Path, sql: &str, param: &str) -> i64 {
    let conn = rusqlite::Connection::open(db_path).expect("open sqlite db");
    conn.query_row(sql, [param], |r| r.get(0)).expect("query count")
}

#[tokio::test]
async fn saved_session_queue_persists_in_sqlite_and_cascades_on_delete() {
    let (e, data, _ws) = engine(vec![]).await;
    let ses = e.create_session("operator", Some("Queue Persistence".into())).unwrap();

    let att = AttachmentUpload {
        name: "note.txt".into(),
        mime: "text/plain".into(),
        data: base64::engine::general_purpose::STANDARD.encode(b"hello queue"),
    };
    let q1 = e
        .enqueue_message(
            &ses.id,
            EnqueueMessageInput {
                input: "First follow-up".into(),
                uploads: vec![att],
                knowledge_collections: vec!["kb-1".into()],
                thinking: Some(ThinkingMode::Deep),
                web_search: Some(WebSearchMode::On),
                origin: Some(RunOrigin { owner: true, questions: true, secrets: true }),
            },
        )
        .await
        .unwrap();
    let q2 = e.enqueue_message(&ses.id, EnqueueMessageInput { input: "Second follow-up".into(), ..Default::default() }).await.unwrap();

    assert_eq!(q1.seq, 1);
    assert_eq!(q2.seq, 2);
    assert_eq!(q1.attachments.len(), 1);
    assert_eq!(q1.attachments[0].name, "note.txt");
    assert_eq!(q1.attachments[0].size, 11);

    // Edit q1 text while preserving its attachments and settings.
    let edited = e
        .update_queued_message(&ses.id, &q1.id, UpdateQueuedMessageInput { input: "First follow-up (edited)".into(), ..Default::default() })
        .await
        .unwrap();
    assert_eq!(edited.input, "First follow-up (edited)");
    assert_eq!(edited.attachments.len(), 1);
    assert_eq!(edited.knowledge_collections, vec!["kb-1".to_string()]);
    assert_eq!(edited.thinking, Some(ThinkingMode::Deep));
    assert_eq!(edited.web_search, Some(WebSearchMode::On));

    // Reopen Store directly to verify SQLite persistence across reloads/restarts.
    let db = data.path().join("aiw.db");
    assert_eq!(sqlite_count(&db, "SELECT COUNT(*) FROM queued_messages WHERE session_id = ?1", &ses.id), 2);
    {
        let reopened = store::Store::open(&db).unwrap();
        let rows = reopened.list_queued_messages(&ses.id).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].input, "First follow-up (edited)");
        assert_eq!(rows[1].input, "Second follow-up");
    }

    // Delete q2, verify only q1 remains.
    e.delete_queued_message(&ses.id, &q2.id).unwrap();
    assert_eq!(e.list_queued_messages(&ses.id).unwrap().len(), 1);

    // Delete session -> ON DELETE CASCADE clears queued_messages.
    e.delete_session(&ses.id).unwrap();
    assert_eq!(sqlite_count(&db, "SELECT COUNT(*) FROM queued_messages WHERE session_id = ?1", &ses.id), 0);
}

#[tokio::test]
async fn temporary_session_queue_stays_in_memory_only_and_migrates_on_save() {
    let (e, data, _ws) = engine(vec![]).await;
    let ses = e.create_temporary_session("operator", Some("Temp Queue".into())).unwrap();

    let q1 = e.enqueue_message(&ses.id, EnqueueMessageInput { input: "Ephemeral follow-up".into(), ..Default::default() }).await.unwrap();
    assert_eq!(e.list_queued_messages(&ses.id).unwrap().len(), 1);

    // Zero SQLite rows for temporary session.
    let db = data.path().join("aiw.db");
    assert_eq!(sqlite_count(&db, "SELECT COUNT(*) FROM queued_messages WHERE session_id = ?1", &ses.id), 0);

    // Promoting to saved history migrates the queued item into SQLite.
    e.save_temporary_session(&ses.id).unwrap();
    assert_eq!(sqlite_count(&db, "SELECT COUNT(*) FROM queued_messages WHERE session_id = ?1", &ses.id), 1);
    let items = e.list_queued_messages(&ses.id).unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].id, q1.id);
}

#[tokio::test]
async fn enqueue_validates_empty_and_attachment_limits() {
    let (e, _data, _ws) = engine(vec![]).await;
    let ses = e.create_session("operator", Some("Validation".into())).unwrap();

    // Empty input without attachments rejected.
    let err = e.enqueue_message(&ses.id, EnqueueMessageInput { input: "   ".into(), ..Default::default() }).await.unwrap_err();
    assert!(matches!(err, Error::Invalid(_)));

    // Invalid base64 attachment rejected.
    let bad_att = AttachmentUpload { name: "bad.bin".into(), mime: "application/octet-stream".into(), data: "not!valid!base64".into() };
    let err = e
        .enqueue_message(&ses.id, EnqueueMessageInput { input: "hi".into(), uploads: vec![bad_att], ..Default::default() })
        .await
        .unwrap_err();
    assert!(matches!(err, Error::Invalid(_)));

    // Oversized attachment payload (> MAX_ATTACHMENTS_TOTAL_BYTES) rejected at enqueue time.
    let big = AttachmentUpload {
        name: "huge.bin".into(),
        mime: "application/octet-stream".into(),
        data: "A".repeat((MAX_ATTACHMENTS_TOTAL_BYTES / 3 * 4) + 1024),
    };
    let err =
        e.enqueue_message(&ses.id, EnqueueMessageInput { input: "hi".into(), uploads: vec![big], ..Default::default() }).await.unwrap_err();
    assert!(matches!(err, Error::Invalid(_)));
}

#[tokio::test]
async fn queue_auto_drains_in_fifo_order_when_run_succeeds() {
    let started = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let backend = Arc::new(GatedBackend::new(vec![
        GatedTurn { reply: "Reply 1".into(), gate: Some((started.clone(), release.clone())), fail: false },
        GatedTurn { reply: "Reply 2".into(), gate: None, fail: false },
        GatedTurn { reply: "Reply 3".into(), gate: None, fail: false },
    ]));
    let (e, _data, _ws) = engine(vec![]).await;
    e.register_native_runtime("llama-embedded", backend.clone());

    let ses = e.create_session("operator", Some("FIFO Drain".into())).unwrap();
    let run1 = e.start_run(&ses.id, "Prompt 1".into()).await.unwrap();
    started.notified().await;

    // Enqueue two follow-ups while run1 is actively running.
    e.enqueue_message(&ses.id, EnqueueMessageInput { input: "Prompt 2".into(), ..Default::default() }).await.unwrap();
    e.enqueue_message(&ses.id, EnqueueMessageInput { input: "Prompt 3".into(), ..Default::default() }).await.unwrap();
    assert_eq!(e.list_queued_messages(&ses.id).unwrap().len(), 2);

    // Release run1: engine should auto-drain Prompt 2 then Prompt 3 in FIFO order.
    release.notify_one();
    wait_finished(&e, &run1).await;

    for _ in 0..200 {
        let msgs = e.messages(&ses.id).unwrap();
        if msgs.len() >= 6 && e.active_run(&ses.id).is_none() && e.list_queued_messages(&ses.id).unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    assert!(e.list_queued_messages(&ses.id).unwrap().is_empty());
    assert_eq!(backend.user_prompts(), vec!["Prompt 1", "Prompt 2", "Prompt 3"]);
    let msgs = e.messages(&ses.id).unwrap();
    let contents: Vec<&str> = msgs.iter().map(|m| m.content.as_str()).collect();
    assert_eq!(contents, vec!["Prompt 1", "Reply 1", "Prompt 2", "Reply 2", "Prompt 3", "Reply 3"]);
}

#[tokio::test]
async fn queue_pauses_auto_drain_on_cancel_and_send_now_preempts_active_run() {
    let started1 = Arc::new(Notify::new());
    let release1 = Arc::new(Notify::new());
    let started2 = Arc::new(Notify::new());
    let release2 = Arc::new(Notify::new());
    let backend = Arc::new(GatedBackend::new(vec![
        GatedTurn { reply: "Reply 1 (cancelled)".into(), gate: Some((started1.clone(), release1.clone())), fail: false },
        GatedTurn { reply: "Reply urgent".into(), gate: Some((started2.clone(), release2.clone())), fail: false },
        GatedTurn { reply: "Reply remaining".into(), gate: None, fail: false },
    ]));
    let (e, _data, _ws) = engine(vec![]).await;
    e.register_native_runtime("llama-embedded", backend.clone());

    let ses = e.create_session("operator", Some("Pause and SendNow".into())).unwrap();
    let run1 = e.start_run(&ses.id, "Initial".into()).await.unwrap();
    started1.notified().await;

    let q1 = e.enqueue_message(&ses.id, EnqueueMessageInput { input: "Remaining first".into(), ..Default::default() }).await.unwrap();
    let q2 = e.enqueue_message(&ses.id, EnqueueMessageInput { input: "Urgent second".into(), ..Default::default() }).await.unwrap();

    // Manually stop run1: queue must pause (both items remain queued).
    e.cancel_run(&run1).unwrap();
    wait_finished(&e, &run1).await;
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert_eq!(e.list_queued_messages(&ses.id).unwrap().len(), 2);
    assert!(e.active_run(&ses.id).is_none());

    // Now trigger Send now on q2 while idle -> starts q2, leaving q1 queued until q2 succeeds.
    let run2 = e.send_queued_message_now(&ses.id, &q2.id, None).await.unwrap();
    started2.notified().await;
    assert_eq!(e.list_queued_messages(&ses.id).unwrap().len(), 1);
    assert_eq!(e.list_queued_messages(&ses.id).unwrap()[0].id, q1.id);

    // Release q2 -> succeeds and auto-drains q1!
    release2.notify_one();
    wait_finished(&e, &run2).await;
    for _ in 0..200 {
        if e.list_queued_messages(&ses.id).unwrap().is_empty() && e.active_run(&ses.id).is_none() && backend.user_prompts().len() >= 3 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    assert!(e.list_queued_messages(&ses.id).unwrap().is_empty());
    assert_eq!(backend.user_prompts(), vec!["Initial", "Urgent second", "Remaining first"]);
}

#[tokio::test]
async fn send_now_cancels_active_run_and_dispatches_selected_item_immediately() {
    let started = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let backend = Arc::new(GatedBackend::new(vec![
        GatedTurn { reply: "Never finishes".into(), gate: Some((started.clone(), release.clone())), fail: false },
        GatedTurn { reply: "Urgent reply".into(), gate: None, fail: false },
    ]));
    let (e, _data, _ws) = engine(vec![]).await;
    e.register_native_runtime("llama-embedded", backend.clone());

    let ses = e.create_session("operator", Some("Preempt".into())).unwrap();
    let _run1 = e.start_run(&ses.id, "Slow prompt".into()).await.unwrap();
    started.notified().await;

    let q1 = e.enqueue_message(&ses.id, EnqueueMessageInput { input: "Urgent correction".into(), ..Default::default() }).await.unwrap();
    let run2 = e.send_queued_message_now(&ses.id, &q1.id, None).await.unwrap();
    wait_finished(&e, &run2).await;

    assert!(e.list_queued_messages(&ses.id).unwrap().is_empty());
    assert_eq!(backend.user_prompts(), vec!["Slow prompt", "Urgent correction"]);
}
