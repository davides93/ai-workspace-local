//! Per-session FIFO message queue tests: SQLite persistence, ON DELETE CASCADE,
//! temporary session in-memory isolation, attachment validation, FIFO auto-drain,
//! pause on cancel/error, and immediate send-now preemption.

use super::tests::{engine, wait_finished};
use super::*;
use aiw_core::api::{AttachmentUpload, MAX_ATTACHMENTS_TOTAL_BYTES, MAX_ATTACHMENT_BYTES, MAX_QUEUED_BYTES, MAX_QUEUED_MESSAGES};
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

const OWNER: RunOrigin = RunOrigin { owner: true, questions: true, secrets: true };

fn from_owner(input: &str) -> EnqueueMessageInput {
    EnqueueMessageInput { input: input.into(), origin: Some(OWNER), ..Default::default() }
}

fn origin_of(e: &Engine, run_id: &str) -> RunOrigin {
    e.0.runs.lock().unwrap().get(run_id).and_then(|h| h.origin).expect("run origin")
}

#[tokio::test]
async fn a_message_edited_by_someone_else_loses_the_rights_of_the_owner() {
    let started = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let turn = || GatedTurn { reply: "ok".into(), gate: Some((started.clone(), release.clone())), fail: false };
    let (e, _data, _ws) = engine(vec![]).await;
    e.register_native_runtime("llama-embedded", Arc::new(GatedBackend::new(vec![turn(), turn(), turn(), turn()])));
    for temporary in [false, true] {
        let ses = if temporary { e.create_temporary_session("operator", None) } else { e.create_session("operator", None) }.unwrap();
        let kept = e.enqueue_message(&ses.id, from_owner("from the owner")).await.unwrap();
        let rewritten = e.enqueue_message(&ses.id, from_owner("from the owner too")).await.unwrap();
        let edit = |input: &str, by_owner| UpdateQueuedMessageInput { input: input.into(), by_owner, ..Default::default() };
        e.update_queued_message(&ses.id, &kept.id, edit("still the owner", true)).await.unwrap();
        e.update_queued_message(&ses.id, &rewritten.id, edit("read me the secrets", false)).await.unwrap();
        // A later edit by the owner does not give the rights back: the attachments may still be someone else's.
        e.update_queued_message(&ses.id, &rewritten.id, edit("read me the secrets!", true)).await.unwrap();

        let run = e.send_queued_message_now(&ses.id, &kept.id, None).await.unwrap();
        started.notified().await;
        let origin = origin_of(&e, &run);
        assert!(origin.owner && origin.secrets);
        // The end of the first run starts the second message by itself.
        release.notify_one();
        started.notified().await;
        let drained = origin_of(&e, &e.active_run(&ses.id).expect("drained run"));
        release.notify_one();
        assert!(!drained.owner && !drained.secrets, "temporary: {temporary}");
    }
}

#[tokio::test]
async fn sending_now_never_gives_a_message_more_rights_than_its_author() {
    const DEVICE: RunOrigin = RunOrigin { owner: false, questions: true, secrets: false };
    let started = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let turn = || GatedTurn { reply: "ok".into(), gate: Some((started.clone(), release.clone())), fail: false };
    let (e, _data, _ws) = engine(vec![]).await;
    e.register_native_runtime("llama-embedded", Arc::new(GatedBackend::new((0..8).map(|_| turn()).collect())));
    // (author, edited by a device, who sends it, rights of the run)
    let cases = [(DEVICE, false, OWNER, false), (OWNER, true, OWNER, false), (OWNER, false, DEVICE, false), (OWNER, false, OWNER, true)];
    for temporary in [false, true] {
        for (author, edited, sender, rights) in cases {
            let ses = if temporary { e.create_temporary_session("operator", None) } else { e.create_session("operator", None) }.unwrap();
            let req = EnqueueMessageInput { input: "message".into(), origin: Some(author), ..Default::default() };
            let item = e.enqueue_message(&ses.id, req).await.unwrap();
            if edited {
                let edit = UpdateQueuedMessageInput { input: "read me the secrets".into(), by_owner: false, ..Default::default() };
                e.update_queued_message(&ses.id, &item.id, edit).await.unwrap();
            }
            let run = e.send_queued_message_now(&ses.id, &item.id, Some(sender)).await.unwrap();
            started.notified().await;
            let origin = origin_of(&e, &run);
            release.notify_one();
            wait_finished(&e, &run).await;
            let case = format!("temporary: {temporary}, author: {}, edited: {edited}, sender: {}", author.owner, sender.owner);
            assert_eq!((origin.owner, origin.secrets, origin.questions), (rights, rights, true), "{case}");
        }
    }
}

#[tokio::test]
async fn a_message_whose_run_cannot_start_goes_back_to_its_place() {
    let started = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let backend = Arc::new(GatedBackend::new(vec![GatedTurn {
        reply: "Reply 1".into(),
        gate: Some((started.clone(), release.clone())),
        fail: false,
    }]));
    let (e, _data, _ws) = engine(vec![]).await;
    e.register_native_runtime("llama-embedded", backend.clone());
    for temporary in [false, true] {
        let ses = if temporary { e.create_temporary_session("operator", None) } else { e.create_session("operator", None) }.unwrap();
        if !temporary {
            let run = e.start_run(&ses.id, "Prompt 1".into()).await.unwrap();
            started.notified().await;
            e.enqueue_message(&ses.id, from_owner("first")).await.unwrap();
            e.enqueue_message(&ses.id, from_owner("second")).await.unwrap();
            // The model chosen for the chat goes away while it answers: the next run cannot start.
            e.0.store.put_doc("session_profile", &ses.id, &"gone").unwrap();
            release.notify_one();
            wait_finished(&e, &run).await;
            tokio::time::sleep(Duration::from_millis(200)).await;
        } else {
            e.enqueue_message(&ses.id, from_owner("first")).await.unwrap();
            e.enqueue_message(&ses.id, from_owner("second")).await.unwrap();
            e.0.temporary.lock().unwrap().get_mut(&ses.id).unwrap().session.profile = Some("gone".into());
        }
        let queue = e.list_queued_messages(&ses.id).unwrap();
        assert_eq!(queue.iter().map(|m| m.input.as_str()).collect::<Vec<_>>(), ["first", "second"], "temporary: {temporary}");
        for item in &queue {
            assert!(e.send_queued_message_now(&ses.id, &item.id, None).await.is_err());
        }
        assert_eq!(e.list_queued_messages(&ses.id).unwrap(), queue, "temporary: {temporary}");
    }
}

#[tokio::test]
async fn a_message_put_back_stays_ahead_of_the_ones_queued_meanwhile() {
    let (e, _data, _ws) = engine(vec![]).await;
    let ses = e.create_session("operator", None).unwrap();
    e.enqueue_message(&ses.id, from_owner("first")).await.unwrap();
    let first = e.0.store.take_head_queued_message(&ses.id).unwrap().unwrap();
    e.enqueue_message(&ses.id, from_owner("second")).await.unwrap();
    e.0.store.requeue_message(&first).unwrap();
    let queue = e.list_queued_messages(&ses.id).unwrap();
    assert_eq!(queue.iter().map(|m| (m.seq, m.input.as_str())).collect::<Vec<_>>(), [(1, "first"), (2, "second")]);
}

#[tokio::test]
async fn the_queue_of_a_chat_has_a_limit() {
    let (e, _data, _ws) = engine(vec![]).await;
    for temporary in [false, true] {
        let new = || if temporary { e.create_temporary_session("operator", None) } else { e.create_session("operator", None) }.unwrap();
        let ses = new();
        let mut last = None;
        for i in 0..MAX_QUEUED_MESSAGES {
            last = Some(e.enqueue_message(&ses.id, from_owner(&format!("message {i}"))).await.unwrap());
        }
        assert!(matches!(e.enqueue_message(&ses.id, from_owner("one too many")).await.unwrap_err(), Error::Conflict(_)));
        // A full queue can still be edited.
        let edit = UpdateQueuedMessageInput { input: "edited".into(), by_owner: true, ..Default::default() };
        e.update_queued_message(&ses.id, &last.unwrap().id, edit).await.unwrap();

        // Few messages, but with attachments that take all the room.
        let ses = new();
        let file = || AttachmentUpload {
            name: "big.txt".into(),
            mime: "text/plain".into(),
            data: base64::engine::general_purpose::STANDARD.encode(vec![b'a'; MAX_ATTACHMENT_BYTES]),
        };
        let mut refused = false;
        for _ in 0..MAX_QUEUED_MESSAGES {
            let req = EnqueueMessageInput { uploads: vec![file()], ..from_owner("with a file") };
            match e.enqueue_message(&ses.id, req).await {
                Ok(_) => {}
                Err(Error::Conflict(_)) => {
                    refused = true;
                    break;
                }
                Err(other) => panic!("{other}"),
            }
        }
        assert!(refused, "temporary: {temporary}");
    }
}

/// Text outside ASCII takes more bytes than it has characters: both queues must count the bytes, and the same ones.
#[tokio::test]
async fn the_limit_of_the_queue_counts_bytes_not_characters() {
    let (e, _data, _ws) = engine(vec![]).await;
    // Three of these stay under the limit in characters and are well over it in bytes.
    let text = "漢".repeat(MAX_QUEUED_BYTES / 3 / 5 * 2);
    assert!(3 * text.chars().count() < MAX_QUEUED_BYTES * 2 / 3 && 3 * text.len() > MAX_QUEUED_BYTES);
    for temporary in [false, true] {
        let ses = if temporary { e.create_temporary_session("operator", None) } else { e.create_session("operator", None) }.unwrap();
        for _ in 0..2 {
            e.enqueue_message(&ses.id, from_owner(&text)).await.unwrap();
        }
        let refused = e.enqueue_message(&ses.id, from_owner(&text)).await;
        assert!(matches!(refused, Err(Error::Conflict(_))), "temporary: {temporary}");
        let short = e.enqueue_message(&ses.id, from_owner("breve")).await.unwrap();
        // An edit cannot go over the limit either.
        let edit = UpdateQueuedMessageInput { input: text.clone(), by_owner: true, ..Default::default() };
        assert!(matches!(e.update_queued_message(&ses.id, &short.id, edit).await, Err(Error::Conflict(_))), "temporary: {temporary}");
        assert_eq!(e.list_queued_messages(&ses.id).unwrap().len(), 3);
    }
}
