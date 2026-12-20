//! Tests for the unified session fork service (`prefix` and `suffix_extract` modes),
//! isolated attachment copy, compaction checkpoint remapping/invalidation, and in-flight
//! run user-message exclusion.

use super::tests::{engine, wait_finished};
use super::*;
use aiw_core::api::{Attachment, AttachmentKind, SplitSessionRequest, TopicSuggestion};
use aiw_runtimes::{ChatBackend, ChatDelta, ChatRequest, DeltaStream, ScriptedBackend};
use async_trait::async_trait;
use base64::Engine as _;
use futures::stream;
use tokio::sync::Notify;

fn chat_msg(id: &str, role: &str, content: &str) -> ChatMessage {
    ChatMessage {
        id: id.into(),
        role: role.into(),
        content: content.into(),
        reasoning: None,
        tool_calls: None,
        tool_call_id: None,
        name: None,
        attachments: None,
        created_at: now_rfc3339(),
        error_code: None,
        error_params: None,
    }
}

#[tokio::test]
async fn suffix_extract_moves_shifted_turn_and_reply_sets_topic_and_truncates_parent() {
    let (e, _d, _w) = engine(vec![]).await;
    let parent = e.create_session("operator", Some("Analisi PDF".into())).unwrap();
    e.set_session_topic(&parent.id, Some("Files & PDFs")).unwrap();

    let m1 = chat_msg("m_u1", "user", "Quanti PDF ci sono in Downloads?");
    let m2 = chat_msg("m_a1", "assistant", "Ci sono 12 PDF in Downloads.");
    let m3 = chat_msg("m_u2", "user", "Controlla le offerte dei fornitori e confronta i preventivi.");
    let m4 = chat_msg("m_a2", "assistant", "Ecco il confronto dei preventivi dei fornitori.");
    e.0.store.append_messages(&parent.id, &[m1, m2, m3.clone(), m4]).unwrap();

    let suggestion =
        TopicSuggestion { topic: "Vendor Quotes".into(), message_id: m3.id.clone(), reason: Some("Shifted from Files & PDFs".into()) };
    e.0.store.put_doc("session_topic_suggestion", &parent.id, &suggestion).unwrap();

    let child = e
        .fork_session(
            &parent.id,
            BranchOptions {
                fork_message_id: Some(&m3.id),
                title: Some("Vendor Quotes".into()),
                mode: BranchMode::SuffixExtract,
                topic: Some("Vendor Quotes".into()),
            },
        )
        .unwrap();

    assert_eq!(child.parent_id.as_deref(), Some(parent.id.as_str()));
    assert_eq!(child.fork_message_id.as_deref(), Some(m3.id.as_str()));
    assert_eq!(child.topic.as_deref(), Some("Vendor Quotes"));

    let child_msgs = e.messages(&child.id).unwrap();
    assert_eq!(child_msgs.len(), 2, "child must contain both the shifted user prompt and its assistant reply");
    assert_eq!(child_msgs[0].role, "user");
    assert_eq!(child_msgs[0].content, "Controlla le offerte dei fornitori e confronta i preventivi.");
    assert_eq!(child_msgs[1].role, "assistant");
    assert_eq!(child_msgs[1].content, "Ecco il confronto dei preventivi dei fornitori.");

    let parent_msgs = e.messages(&parent.id).unwrap();
    assert_eq!(parent_msgs.len(), 2, "parent must retain only the earlier topic turns");
    assert_eq!(parent_msgs[0].id, "m_u1");
    assert_eq!(parent_msgs[1].id, "m_a1");

    let refreshed_parent = e.session(&parent.id).unwrap();
    assert!(refreshed_parent.topic_suggestion.is_none(), "topic suggestion must be cleared on parent");
    assert_eq!(refreshed_parent.topic.as_deref(), Some("Files & PDFs"));
}

#[tokio::test]
async fn branch_copies_image_and_pdf_sidecar_attachments_surviving_parent_deletion() {
    let (e, _d, _w) = engine(vec![]).await;
    let parent = e.create_session("operator", Some("Allegati".into())).unwrap();

    let parent_dir = e.attachments_dir(&parent.id);
    std::fs::create_dir_all(&parent_dir).unwrap();

    let img_bytes = b"\x89PNG\r\n\x1a\nfake-png-bytes".to_vec();
    let pdf_bytes = b"%PDF-1.4 fake pdf content".to_vec();
    let extracted_text = "Contenuto estratto dal PDF allegato.";

    let img_att = Attachment {
        id: "att_img1".into(),
        name: "screen.png".into(),
        mime: "image/png".into(),
        size: img_bytes.len() as u64,
        kind: AttachmentKind::Image,
    };
    let pdf_att = Attachment {
        id: "att_pdf1".into(),
        name: "contratto.pdf".into(),
        mime: "application/pdf".into(),
        size: pdf_bytes.len() as u64,
        kind: AttachmentKind::Document,
    };

    std::fs::write(parent_dir.join("att_img1-screen.png"), &img_bytes).unwrap();
    std::fs::write(parent_dir.join("att_pdf1-contratto.pdf"), &pdf_bytes).unwrap();
    std::fs::write(parent_dir.join("att_pdf1.extracted.txt"), extracted_text).unwrap();

    let mut u1 = chat_msg("m_att_u1", "user", "Guarda questi file");
    u1.attachments = Some(vec![img_att.clone(), pdf_att.clone()]);
    let a1 = chat_msg("m_att_a1", "assistant", "Visti!");
    e.0.store.append_messages(&parent.id, &[u1, a1]).unwrap();

    let child = e.branch_session(&parent.id, None, Some("Branch allegati".into())).unwrap();

    // Delete parent completely; child must retain isolated copies of both files and the PDF sidecar.
    e.delete_session(&parent.id).unwrap();
    assert!(!e.attachments_dir(&parent.id).exists());

    let img_data = e.attachment_data(&child.id, &img_att.id).unwrap();
    assert_eq!(img_data.name, "screen.png");
    assert_eq!(base64::engine::general_purpose::STANDARD.decode(&img_data.data).unwrap(), img_bytes);

    let pdf_data = e.attachment_data(&child.id, &pdf_att.id).unwrap();
    assert_eq!(pdf_data.name, "contratto.pdf");
    assert_eq!(base64::engine::general_purpose::STANDARD.decode(&pdf_data.data).unwrap(), pdf_bytes);

    let loaded = e.load_attachment_files(&child.id, &[img_att, pdf_att], true);
    assert_eq!(loaded.len(), 2);
    assert!(loaded[0].image.as_deref().is_some_and(|u| u.starts_with("data:image/png;base64,")));
    assert_eq!(loaded[1].text.as_deref(), Some(extracted_text));
}

#[tokio::test]
async fn prefix_branch_remaps_compaction_checkpoint_and_reuses_summary() {
    let (e, _d, _w) = engine(vec![]).await;
    let backend = ScriptedBackend::new(vec![ScriptedBackend::text_turn("Risposta sul branch")]);
    e.register_native_runtime("llama-embedded", Arc::new(backend.clone()));

    let parent = e.create_session("operator", Some("Lunga".into())).unwrap();
    let msgs = vec![
        chat_msg("m1", "user", "OLD_TURN_1_SECRET"),
        chat_msg("m2", "assistant", "OLD_REPLY_1_SECRET"),
        chat_msg("m3", "user", "RECENT_TURN_2"),
        chat_msg("m4", "assistant", "RECENT_REPLY_2"),
    ];
    e.0.store.append_messages(&parent.id, &msgs).unwrap();
    e.0.store.upsert_compaction_checkpoint(&parent.id, 2, "Riassunto compattato turno 1").unwrap();

    // Fork at m4 (seq 4 >= up_to_seq 2): checkpoint must be remapped and persisted on child.
    let child_after = e.branch_session(&parent.id, Some("m4"), Some("Branch dopo checkpoint".into())).unwrap();
    let child_cp = e.0.store.compaction_checkpoint(&child_after.id).unwrap().expect("child must inherit checkpoint");
    assert_eq!(child_cp.up_to_seq, 2);
    assert_eq!(child_cp.summary, "Riassunto compattato turno 1");

    // Running on child must send the compaction summary and NOT reload compacted messages 1..=2.
    let run_id = e.start_run(&child_after.id, "Domanda sul branch".into()).await.unwrap();
    wait_finished(&e, &run_id).await;
    let reqs = backend.requests.lock().unwrap();
    assert_eq!(reqs.len(), 1);
    let rendered = format!("{:?}", reqs[0].messages);
    assert!(rendered.contains("Riassunto compattato turno 1"), "expected summary in prompt: {rendered}");
    assert!(!rendered.contains("OLD_TURN_1_SECRET"), "compacted history must not be reloaded: {rendered}");
    assert!(rendered.contains("RECENT_TURN_2"), "post-checkpoint message must be present: {rendered}");

    // Fork at m1 (seq 1 < up_to_seq 2): checkpoint covers m2 which is absent, so child must NOT inherit it.
    let child_before = e.branch_session(&parent.id, Some("m1"), Some("Branch prima checkpoint".into())).unwrap();
    assert!(e.0.store.compaction_checkpoint(&child_before.id).unwrap().is_none());
}

struct BlockingBackend {
    started: Arc<Notify>,
    release: Arc<Notify>,
}

#[async_trait]
impl ChatBackend for BlockingBackend {
    async fn chat(&self, _req: ChatRequest, _cancel: CancellationToken) -> Result<DeltaStream> {
        self.started.notify_one();
        self.release.notified().await;
        Ok(Box::pin(stream::iter(vec![Ok(ChatDelta::Text("Risposta lenta".into()))])))
    }
    async fn list_models(&self) -> Result<Vec<String>> {
        Ok(vec![])
    }
}

#[tokio::test]
async fn prefix_branch_during_active_run_excludes_in_flight_user_message() {
    let (e, _d, _w) = engine(vec![]).await;
    let started = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    e.register_native_runtime("llama-embedded", Arc::new(BlockingBackend { started: started.clone(), release: release.clone() }));

    let parent = e.create_session("operator", Some("Concorrente".into())).unwrap();
    e.0.store
        .append_messages(&parent.id, &[chat_msg("m1", "user", "Turno completato"), chat_msg("m2", "assistant", "Risposta completata")])
        .unwrap();

    let run_id = e.start_run(&parent.id, "Prompt in corso sul parent".into()).await.unwrap();
    started.notified().await;

    // Parent has 3 persisted messages now (m1, m2, and the in-flight user message).
    assert_eq!(e.messages(&parent.id).unwrap().len(), 3);

    // Branch without fork_message_id while parent run is active: must exclude the in-flight user message.
    let child = e.branch_session(&parent.id, None, Some("Branch concorrente".into())).unwrap();
    let child_msgs = e.messages(&child.id).unwrap();
    assert_eq!(child_msgs.len(), 2, "child must not copy the in-flight parent user message");
    assert_eq!(child_msgs[0].content, "Turno completato");
    assert_eq!(child_msgs[1].content, "Risposta completata");

    release.notify_one();
    wait_finished(&e, &run_id).await;
}

#[tokio::test]
async fn remove_messages_from_and_split_session_clear_invalidated_compaction_checkpoints() {
    let (e, _d, _w) = engine(vec![]).await;
    let backend = ScriptedBackend::new(vec![ScriptedBackend::text_turn("Risposta split")]);
    e.register_native_runtime("llama-embedded", Arc::new(backend));

    // 1. Direct Store::remove_messages_from clears checkpoint with up_to_seq >= removed_seq.
    let s1 = e.create_session("operator", Some("Truncate".into())).unwrap();
    e.0.store
        .append_messages(
            &s1.id,
            &[
                chat_msg("a1", "user", "u1"),
                chat_msg("a2", "assistant", "r1"),
                chat_msg("a3", "user", "u2"),
                chat_msg("a4", "assistant", "r2"),
            ],
        )
        .unwrap();
    e.0.store.upsert_compaction_checkpoint(&s1.id, 3, "stale summary").unwrap();
    let removed = e.0.store.remove_messages_from(&s1.id, "a3").unwrap();
    assert_eq!(removed.len(), 2);
    assert!(e.0.store.compaction_checkpoint(&s1.id).unwrap().is_none());

    // Subsequent lower up_to_seq upsert must now succeed.
    e.0.store.upsert_compaction_checkpoint(&s1.id, 2, "fresh summary").unwrap();
    let cp = e.0.store.compaction_checkpoint(&s1.id).unwrap().expect("new checkpoint must be stored");
    assert_eq!(cp.up_to_seq, 2);
    assert_eq!(cp.summary, "fresh summary");

    // 2. split_session also clears invalidated checkpoints on the source session.
    let s2 = e.create_session("operator", Some("Split source".into())).unwrap();
    e.0.store
        .append_messages(
            &s2.id,
            &[
                chat_msg("b1", "user", "Primo tema"),
                chat_msg("b2", "assistant", "Prima risposta"),
                chat_msg("b3", "user", "Secondo tema da spostare"),
            ],
        )
        .unwrap();
    e.0.store.upsert_compaction_checkpoint(&s2.id, 3, "checkpoint covering b3").unwrap();
    let split = e.split_session(&s2.id, SplitSessionRequest { message_id: Some("b3".into()), input: None }, None).await.unwrap();
    if let Some(rid) = split.run_id {
        wait_finished(&e, &rid).await;
    }
    assert!(e.0.store.compaction_checkpoint(&s2.id).unwrap().is_none());
    e.0.store.upsert_compaction_checkpoint(&s2.id, 2, "post-split summary").unwrap();
    assert_eq!(e.0.store.compaction_checkpoint(&s2.id).unwrap().unwrap().up_to_seq, 2);
}
