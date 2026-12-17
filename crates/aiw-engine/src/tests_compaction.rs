//! Persistent compaction checkpoints across multi-turn sessions and interrupted runs.

use super::tests::{engine, wait_finished};
use super::*;
use aiw_runtimes::{ChatBackend, ChatDelta, ChatRequest, DeltaStream, ScriptedBackend};
use async_trait::async_trait;
use futures::stream;
use std::sync::atomic::{AtomicUsize, Ordering};

#[tokio::test]
async fn multi_turn_compaction_persists_checkpoint_and_reuses_summary_on_next_turn() {
    let (e, _d, _w) = engine(vec![]).await;
    // Turn 1: summarizer call -> "Riassunto persistente", then main model call -> "Risposta turno 1".
    // Turn 2: main model call -> "Risposta turno 2" (no re-summarization of older messages!).
    let backend = ScriptedBackend::new(vec![
        ScriptedBackend::text_turn("Riassunto persistente"),
        ScriptedBackend::text_turn("Risposta turno 1"),
        ScriptedBackend::text_turn("Risposta turno 2"),
    ]);
    e.register_native_runtime("llama-embedded", Arc::new(backend.clone()));
    let mut p = e.profile("default").unwrap();
    p.params.context = Some(4096);
    e.save_profile(p).unwrap();

    let s = e.create_session("operator", None).unwrap();
    // Seed 8 messages (seq 1..=8) totaling ~12,000 bytes (~4,000 tokens > 0.8 * 4096) so turn 1 compacts in 1 chunk.
    let seeded: Vec<ChatMessage> = (1..=8)
        .map(|i| ChatMessage {
            id: format!("seed_{i}"),
            role: if i % 2 == 1 { "user" } else { "assistant" }.into(),
            content: format!("STORICO_VECCHIO_{i} {}", "parola ".repeat(220)),
            reasoning: None,
            tool_calls: None,
            tool_call_id: None,
            name: None,
            attachments: None,
            error_code: None,
            error_params: None,
            created_at: now_rfc3339(),
        })
        .collect();
    e.0.store.append_messages(&s.id, &seeded).unwrap();

    let run1 = e.start_run(&s.id, "Domanda turno 1".into()).await.unwrap();
    wait_finished(&e, &run1).await;

    // 1. A row was saved in compaction_checkpoints.
    let cp = e.0.store.compaction_checkpoint(&s.id).unwrap().expect("checkpoint persisted after turn 1");
    assert!(cp.up_to_seq > 0, "up_to_seq must advance: {cp:?}");
    assert_eq!(cp.summary, "Riassunto persistente");

    // 2. The `messages` table stays append-only and retains the complete transcript.
    let all_stored = e.0.store.messages(&s.id).unwrap();
    assert_eq!(all_stored.len(), 10, "8 seeded + user1 + assistant1");
    assert!(all_stored[0].content.contains("STORICO_VECCHIO_1"));

    // 3. Turn 2 loads ONLY the summary plus messages with seq > up_to_seq + new user message.
    let run2 = e.start_run(&s.id, "Domanda turno 2".into()).await.unwrap();
    wait_finished(&e, &run2).await;

    let reqs = backend.requests.lock().unwrap();
    assert_eq!(reqs.len(), 3, "turn 2 should not re-summarize: 1 summ + 1 turn1 + 1 turn2");
    let turn2_msgs = &reqs[2].messages;
    assert!(turn2_msgs.iter().any(|m| m.text().contains("Riassunto persistente")), "turn 2 must include the persisted summary");
    assert!(!turn2_msgs.iter().any(|m| m.text().contains("STORICO_VECCHIO_1")), "turn 2 must not reload compacted messages <= up_to_seq");
    assert!(turn2_msgs.iter().any(|m| m.text().contains("Risposta turno 1")), "turn 2 must include messages after up_to_seq");
    assert!(turn2_msgs.iter().any(|m| m.text().contains("Domanda turno 2")), "turn 2 must include the new user message");
}

/// First call (summarizer) succeeds; second call (main model) returns an error, simulating an
/// interrupted/failed run after compaction already succeeded.
struct SummThenFailBackend {
    calls: AtomicUsize,
}

#[async_trait]
impl ChatBackend for SummThenFailBackend {
    async fn list_models(&self) -> Result<Vec<String>> {
        Ok(vec!["scripted".into()])
    }
    async fn chat(&self, _req: ChatRequest, _cancel: tokio_util::sync::CancellationToken) -> Result<DeltaStream> {
        let n = self.calls.fetch_add(1, Ordering::SeqCst);
        if n == 0 {
            Ok(Box::pin(stream::iter(vec![
                Ok(ChatDelta::Text("Riassunto prima dell'interruzione".into())),
                Ok(ChatDelta::Done { finish_reason: Some("stop".into()) }),
            ])))
        } else {
            Err(Error::Runtime("connessione interrotta".into()))
        }
    }
}

#[tokio::test]
async fn interrupted_run_still_persists_its_compaction_checkpoint() {
    let (e, _d, _w) = engine(vec![]).await;
    e.register_native_runtime("llama-embedded", Arc::new(SummThenFailBackend { calls: AtomicUsize::new(0) }));
    let mut p = e.profile("default").unwrap();
    p.params.context = Some(2048);
    e.save_profile(p).unwrap();

    let s = e.create_session("operator", None).unwrap();
    let seeded: Vec<ChatMessage> = (1..=8)
        .map(|i| ChatMessage {
            id: format!("int_{i}"),
            role: if i % 2 == 1 { "user" } else { "assistant" }.into(),
            content: format!("Contenuto {i} {}", "dato ".repeat(150)),
            reasoning: None,
            tool_calls: None,
            tool_call_id: None,
            name: None,
            attachments: None,
            error_code: None,
            error_params: None,
            created_at: now_rfc3339(),
        })
        .collect();
    e.0.store.append_messages(&s.id, &seeded).unwrap();

    let run = e.start_run(&s.id, "Continua".into()).await.unwrap();
    wait_finished(&e, &run).await;

    let cp = e.0.store.compaction_checkpoint(&s.id).unwrap().expect("interrupted run must still persist checkpoint");
    assert_eq!(cp.summary, "Riassunto prima dell'interruzione");
    assert!(cp.up_to_seq > 0);
}
