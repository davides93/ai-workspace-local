//! Autonomous single-stream inbox router: scores incoming prompts against recent user threads
//! using local embeddings (with a strict timeout budget) or fast keyword similarity, fans out to
//! a parallel thread when a topic shifts or the matched thread is already busy, supports one-click
//! turn splitting, and updates rolling thread summaries asynchronously after turn completion.

use crate::memory::{self, Embedder};
use crate::{Engine, RunOrigin};
use aiw_core::api::{ChatMessage, RouteMessageRequest, RouteMessageResult, Session, SplitSessionRequest, SplitSessionResult};
use aiw_core::{now_rfc3339, Error, Result};
use std::collections::{HashMap, HashSet};
use std::time::Duration;

/// Strict timeout budget for local embedding lookup during routing; falls back to keywords on expiry.
pub const ROUTE_EMBED_TIMEOUT: Duration = Duration::from_millis(500);
/// Minimum cosine similarity to attach a prompt to an existing thread via local embeddings.
const MIN_EMBED_SIMILARITY: f32 = 0.45;
/// Minimum keyword overlap score to attach a prompt to an existing thread without embeddings.
const MIN_KEYWORD_SIMILARITY: f32 = 0.34;
/// Maximum number of recent active user threads considered for routing.
const MAX_CANDIDATE_THREADS: usize = 30;
/// Maximum characters for a rolling thread summary.
const MAX_SUMMARY_CHARS: usize = 96;

/// Deterministic local topic cluster inference from prompt/thread text.
pub fn infer_topic(text: &str) -> (String, String) {
    let tokens: HashSet<String> = memory::tokenize(text).into_iter().collect();
    let has_any = |keys: &[&str]| keys.iter().any(|k| tokens.iter().any(|t| t == k || t.starts_with(k)));

    if has_any(&["preventiv", "fornitor", "offert", "quote", "supplier", "vendor", "fattur", "invoice", "budget", "prezz"]) {
        return ("suppliers-quotes".into(), "Fornitori & Preventivi".into());
    }
    if has_any(&["pdf", "download", "cartell", "file", "document", "contrat", "affitt", "folder", "archivi"]) {
        return ("documents-files".into(), "Documenti & File".into());
    }
    if has_any(&["test", "bug", "fix", "parser", "gguf", "cargo", "rust", "code", "codice", "git", "branch", "build", "compile", "error"]) {
        return ("development".into(), "Sviluppo".into());
    }
    if has_any(&["riunion", "calendari", "meeting", "sala", "appuntament", "agenda", "giovedi", "domani", "schedule"]) {
        return ("calendar-meetings".into(), "Calendario & Riunioni".into());
    }
    if has_any(&["email", "mail", "posta", "bozza", "draft", "messagg", "rispond", "letter"]) {
        return ("mail-comms".into(), "Posta & Comunicazioni".into());
    }
    ("general".into(), "Generale".into())
}

fn keyword_similarity_tokens(q_unique: &HashSet<&str>, candidate_text: &str) -> f32 {
    if q_unique.is_empty() {
        return 0.0;
    }
    let c_words = memory::tokenize(candidate_text);
    if c_words.is_empty() {
        return 0.0;
    }
    let c_unique: HashSet<&str> = c_words.iter().map(String::as_str).collect();

    let hits =
        q_unique.iter().filter(|w| c_unique.iter().any(|t| t.starts_with(**w) || (t.chars().count() >= 4 && w.starts_with(*t)))).count();
    if hits == 0 {
        return 0.0;
    }
    let recall = hits as f32 / q_unique.len() as f32;
    let dice = (2.0 * hits as f32) / (q_unique.len() + c_unique.len()) as f32;
    // Weight recall higher so concise follow-up prompts still match longer thread histories.
    (0.65 * recall + 0.35 * dice).clamp(0.0, 1.0)
}

/// Fast, deterministic keyword similarity in `[0.0, 1.0]` between an incoming prompt and a candidate thread's text.
pub fn keyword_similarity(prompt: &str, candidate_text: &str) -> f32 {
    let q_words = memory::tokenize(prompt);
    if q_words.is_empty() {
        return 0.0;
    }
    let q_unique: HashSet<&str> = q_words.iter().map(String::as_str).collect();
    keyword_similarity_tokens(&q_unique, candidate_text)
}

/// Builds a concise, single-line rolling summary from the latest exchange in a thread.
pub fn compact_summary(messages: &[ChatMessage]) -> Option<String> {
    let source = messages
        .iter()
        .rev()
        .find(|m| m.role == "assistant" && !m.content.trim().is_empty())
        .or_else(|| messages.iter().rev().find(|m| m.role == "user" && !m.content.trim().is_empty()))?;
    let cleaned: String = source.content.replace(['\n', '\r', '#', '*', '`'], " ").split_whitespace().collect::<Vec<_>>().join(" ");
    if cleaned.is_empty() {
        return None;
    }
    let mut chars = cleaned.chars();
    let truncated: String = chars.by_ref().take(MAX_SUMMARY_CHARS).collect();
    if chars.next().is_some() {
        Some(format!("{}…", truncated.trim_end()))
    } else {
        Some(truncated)
    }
}

fn candidate_corpus(session: &Session, messages: &[ChatMessage], summary: Option<&str>) -> String {
    let mut parts = vec![session.title.clone()];
    if let Some(t) = &session.topic {
        parts.push(t.clone());
    }
    if let Some(s) = summary {
        parts.push(s.to_string());
    }
    for m in messages.iter().rev().take(6) {
        if (m.role == "user" || m.role == "assistant") && !m.content.trim().is_empty() {
            parts.push(m.content.chars().take(240).collect());
        }
    }
    parts.join(" ")
}

impl Engine {
    /// Routes an incoming single-stream inbox message to the best matching active user thread,
    /// or creates a new parallel thread when the topic shifts or the matched thread is already running.
    pub async fn route_message(&self, req: RouteMessageRequest, origin: Option<RunOrigin>) -> Result<RouteMessageResult> {
        if req.input.trim().is_empty() && req.attachments.is_empty() {
            return Err(Error::Invalid("messaggio vuoto".into()));
        }
        let default_agent = req
            .agent_id
            .clone()
            .filter(|a| !a.trim().is_empty())
            .or_else(|| self.0.config.get("agent.default").and_then(|v| v.as_str().map(String::from)))
            .unwrap_or_else(|| "operator".into());

        // Only non-internal, non-archived user sessions are routing candidates.
        let mut candidates = self.0.store.sessions()?;
        candidates.truncate(MAX_CANDIDATE_THREADS);

        let mut best_match: Option<(Session, f32)> = None;
        let mut recent_msgs: Option<HashMap<String, Vec<ChatMessage>>> = None;

        if !req.force_new && !candidates.is_empty() && !req.input.trim().is_empty() {
            let candidate_ids: Vec<&str> = candidates.iter().map(|c| c.id.as_str()).collect();
            let summaries = self.0.store.session_summaries(&candidate_ids).unwrap_or_default();
            let batch_msgs = self.0.store.recent_messages_for_sessions(&candidate_ids, 6).ok();

            // 1. Fast keyword similarity across all recent user threads (tokenize prompt once).
            let q_words = memory::tokenize(&req.input);
            let q_unique: HashSet<&str> = q_words.iter().map(String::as_str).collect();
            let mut keyword_scores: HashMap<String, f32> = HashMap::with_capacity(candidates.len());
            for c in &candidates {
                let msgs = batch_msgs.as_ref().and_then(|m| m.get(&c.id)).map(Vec::as_slice).unwrap_or(&[]);
                let summary = summaries.get(&c.id).map(String::as_str);
                let corpus = candidate_corpus(c, msgs, summary);
                let kw = keyword_similarity_tokens(&q_unique, &corpus);
                keyword_scores.insert(c.id.clone(), kw);
            }
            recent_msgs = batch_msgs;

            // 2. Local embedding similarity under a strict timeout budget (optional).
            let embed_scores = self.route_semantic_scores(&req.input, &candidates).await;

            for c in &candidates {
                let kw = keyword_scores.get(&c.id).copied().unwrap_or(0.0);
                let sem = embed_scores.get(&c.id).copied();
                let (qualifies, score) = match sem {
                    Some(s) if s >= MIN_EMBED_SIMILARITY => (true, s.max(kw)),
                    Some(s) if kw >= MIN_KEYWORD_SIMILARITY => (true, (0.5 * s + 0.5 * kw).max(kw)),
                    None if kw >= MIN_KEYWORD_SIMILARITY => (true, kw),
                    _ => (false, sem.unwrap_or(kw)),
                };
                if qualifies && best_match.as_ref().is_none_or(|(_, best)| score > *best) {
                    best_match = Some((c.clone(), score));
                }
            }
        }

        let current_id = req.current_session_id.as_deref().filter(|s| !s.trim().is_empty());
        let current_empty_idle = current_id.and_then(|cid| {
            let s = candidates.iter().find(|c| c.id == cid)?;
            let empty = match &recent_msgs {
                Some(map) => map.get(cid).is_none_or(Vec::is_empty),
                None => !self.0.store.has_messages(cid).unwrap_or(true),
            };
            let idle = self.active_run(cid).is_none();
            (empty && idle).then(|| s.clone())
        });

        let (_topic_id, topic_label) = infer_topic(&req.input);

        let (target_session, created, reason, score) = if req.force_new {
            let s = self.create_routed_thread(&default_agent, &req.input, Some(topic_label), current_id.map(String::from))?;
            (s, true, "forced_new".to_string(), 0.0)
        } else if let Some(mut cur) = current_empty_idle {
            if cur.topic.is_none() {
                let _ = self.0.store.set_session_topic(&cur.id, Some(&topic_label));
                cur.topic = Some(topic_label);
            }
            (cur, false, "current_empty".to_string(), 0.0)
        } else if let Some((matched, sc)) = best_match {
            if self.active_run(&matched.id).is_some() {
                // Matched thread already has an active run: fan out immediately to a parallel thread.
                let label = matched.topic.clone().unwrap_or(topic_label);
                let s = self.create_routed_thread(&matched.agent_id, &req.input, Some(label), Some(matched.id.clone()))?;
                (s, true, "parallel_busy".to_string(), sc)
            } else {
                (matched, false, "matched_topic".to_string(), sc)
            }
        } else if candidates.is_empty() {
            let s = self.create_routed_thread(&default_agent, &req.input, Some(topic_label), None)?;
            (s, true, "first_thread".to_string(), 0.0)
        } else {
            let parent = current_id.filter(|cid| self.active_run(cid).is_some()).map(String::from);
            let s = self.create_routed_thread(&default_agent, &req.input, Some(topic_label), parent)?;
            (s, true, "new_topic".to_string(), 0.0)
        };

        let switched = current_id.is_some_and(|cid| cid != target_session.id);
        let run_id = self.start_run_from(&target_session.id, req.input, req.kind.as_deref(), req.thinking, req.attachments, origin).await?;
        let user_message_id = self.0.store.last_user_message_id(&target_session.id).ok().flatten();
        let fresh_session = self.session(&target_session.id)?;

        Ok(RouteMessageResult { session: fresh_session, run_id, created, switched, reason, score, user_message_id })
    }

    /// One-click routing override ("Move to new thread"): moves the specified (or last) user turn
    /// out of `session_id` into a freshly created thread linked via `parent_id` and starts it.
    pub async fn split_session(&self, session_id: &str, req: SplitSessionRequest, origin: Option<RunOrigin>) -> Result<SplitSessionResult> {
        let source = self.0.store.session(session_id)?;
        let msgs = self.0.store.messages(session_id)?;
        let target_msg = match req.message_id.as_deref() {
            Some(mid) => msgs.iter().find(|m| m.id == mid).cloned(),
            None => msgs.iter().rev().find(|m| m.role == "user").cloned(),
        };
        let prompt = req
            .input
            .filter(|s| !s.trim().is_empty())
            .or_else(|| target_msg.as_ref().map(|m| m.content.clone()))
            .ok_or_else(|| Error::Invalid("nessun messaggio utente da spostare in un nuovo thread".into()))?;

        // Cancel any active run on the source session before removing the turn.
        if let Some(active_rid) = self.active_run(session_id) {
            let _ = self.cancel_run(&active_rid);
        }
        if let Some(m) = &target_msg {
            let _ = self.0.store.remove_messages_from(session_id, &m.id);
        }

        let (_topic_id, topic_label) = infer_topic(&prompt);
        let new_session = self.create_routed_thread(&source.agent_id, &prompt, Some(topic_label), Some(session_id.to_string()))?;
        let run_id = self.start_run_from(&new_session.id, prompt, None, None, vec![], origin).await?;
        let fresh = self.session(&new_session.id)?;
        Ok(SplitSessionResult { session: fresh, run_id: Some(run_id) })
    }

    /// Spawns a non-blocking background update of the thread's rolling summary, topic metadata,
    /// and cached local embedding vector after a turn completes.
    pub(crate) fn schedule_session_summary(&self, session_id: String) {
        let engine = self.clone();
        tokio::spawn(async move {
            let Ok(session) = engine.0.store.session(&session_id) else {
                return;
            };
            if session.kind == "internal" {
                return;
            }
            let Ok(msgs) = engine.0.store.messages(&session_id) else {
                return;
            };
            let summary = compact_summary(&msgs);
            if session.topic.is_none() {
                let text = candidate_corpus(&session, &msgs, summary.as_deref());
                let (_tid, tlabel) = infer_topic(&text);
                let _ = engine.0.store.set_session_topic(&session_id, Some(&tlabel));
            }
            if let Some(summary) = summary.as_deref() {
                let _ = engine.0.store.set_session_summary(&session_id, Some(summary));
            }

            // Best-effort background embedding update for future semantic routing.
            let corpus = candidate_corpus(&session, &msgs, summary.as_deref());
            if corpus.trim().is_empty() {
                return;
            }
            if let Some((backend, model)) = engine.embed_target(Embedder::Auto, |_| true).await {
                if let Ok(Ok(mut vecs)) = tokio::time::timeout(Duration::from_secs(2), backend.embed(&model, &[corpus])).await {
                    if let Some(vec) = vecs.pop() {
                        let _ = engine.0.store.set_session_embedding(&session_id, &model, &vec);
                    }
                }
            }
        });
    }

    fn create_routed_thread(&self, agent_id: &str, prompt: &str, topic: Option<String>, parent_id: Option<String>) -> Result<Session> {
        let title = crate::session_title(prompt);
        let mut s = self.create_session_with(agent_id, Some(title), None)?;
        s.topic = topic;
        s.parent_id = parent_id;
        s.updated_at = now_rfc3339();
        self.0.store.upsert_session(&s)?;
        Ok(s)
    }

    async fn route_semantic_scores(&self, prompt: &str, candidates: &[Session]) -> HashMap<String, f32> {
        let mut scores = HashMap::new();
        if candidates.is_empty() {
            return scores;
        }
        let candidate_ids: Vec<&str> = candidates.iter().map(|c| c.id.as_str()).collect();
        let fut = async {
            let mut cached = None;
            let (backend, model) = self
                .embed_target(Embedder::Auto, |model| {
                    let vecs = self.0.store.session_embeddings_for_ids(model, &candidate_ids).unwrap_or_default();
                    let has_any = !vecs.is_empty();
                    cached = Some((model.to_string(), vecs));
                    has_any
                })
                .await?;
            let stored = match cached {
                Some((cached_model, vecs)) if cached_model == model => vecs,
                _ => self.0.store.session_embeddings_for_ids(&model, &candidate_ids).ok()?,
            };
            if stored.is_empty() {
                return None;
            }
            let query_vec = backend.embed(&model, &[prompt.to_string()]).await.ok()?.into_iter().next()?;
            Some((query_vec, stored))
        };
        if let Ok(Some((qvec, stored))) = tokio::time::timeout(ROUTE_EMBED_TIMEOUT, fut).await {
            for (sid, vec) in stored {
                let sim = memory::cosine(&qvec, &vec);
                if sim.is_finite() {
                    scores.insert(sid, sim);
                }
            }
        }
        scores
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{engine, wait_finished};
    use aiw_runtimes::ChatBackend;
    use async_trait::async_trait;
    use std::sync::Arc;

    #[test]
    fn topic_inference_and_keyword_similarity() {
        assert_eq!(infer_topic("Quanti PDF ci sono in Downloads?").0, "documents-files");
        assert_eq!(infer_topic("Confronta i preventivi dei fornitori").0, "suppliers-quotes");
        assert_eq!(infer_topic("Fix test parser GGUF").0, "development");
        assert_eq!(infer_topic("Prenota la sala riunioni per giovedì").0, "calendar-meetings");

        let high = keyword_similarity("Ordina i PDF in Downloads per anno", "Riordino PDF in Downloads 7 PDF trovati");
        let low = keyword_similarity("Confronta i preventivi dei fornitori", "Riordino PDF in Downloads 7 PDF trovati");
        assert!(high >= MIN_KEYWORD_SIMILARITY, "expected high similarity, got {high}");
        assert!(low < MIN_KEYWORD_SIMILARITY, "expected low similarity, got {low}");
    }

    fn text_turn(text: &str) -> Vec<aiw_runtimes::ChatDelta> {
        vec![aiw_runtimes::ChatDelta::Text(text.into()), aiw_runtimes::ChatDelta::Done { finish_reason: Some("stop".into()) }]
    }

    #[tokio::test]
    async fn routes_same_topic_to_existing_and_unrelated_to_new_thread() {
        let (e, _tmp, _ws) = engine(vec![
            text_turn("Fatto, ci sono 7 PDF in Downloads."),
            text_turn("Ordinati per anno."),
            text_turn("Tabella comparativa dei fornitori pronta."),
        ])
        .await;

        let r1 = e
            .route_message(RouteMessageRequest { input: "Quanti PDF ci sono in Downloads?".into(), ..Default::default() }, None)
            .await
            .unwrap();
        assert!(r1.created);
        assert_eq!(r1.reason, "first_thread");
        assert_eq!(r1.session.topic.as_deref(), Some("Documenti & File"));
        wait_finished(&e, &r1.run_id).await;

        // Follow-up on PDFs attaches to the same thread.
        let r2 = e
            .route_message(
                RouteMessageRequest {
                    input: "Ordina quei PDF in Downloads per anno".into(),
                    current_session_id: Some(r1.session.id.clone()),
                    ..Default::default()
                },
                None,
            )
            .await
            .unwrap();
        assert!(!r2.created);
        assert_eq!(r2.session.id, r1.session.id);
        assert_eq!(r2.reason, "matched_topic");
        wait_finished(&e, &r2.run_id).await;

        // Unrelated prompt about supplier quotes creates a new thread.
        let r3 = e
            .route_message(
                RouteMessageRequest {
                    input: "Confronta i preventivi dei fornitori Rossi e Nordtech".into(),
                    current_session_id: Some(r1.session.id.clone()),
                    ..Default::default()
                },
                None,
            )
            .await
            .unwrap();
        assert!(r3.created);
        assert_ne!(r3.session.id, r1.session.id);
        assert!(r3.switched);
        assert_eq!(r3.reason, "new_topic");
        assert_eq!(r3.session.topic.as_deref(), Some("Fornitori & Preventivi"));
        wait_finished(&e, &r3.run_id).await;
    }

    struct SlowBackend;

    #[async_trait]
    impl ChatBackend for SlowBackend {
        async fn list_models(&self) -> aiw_core::Result<Vec<String>> {
            Ok(vec!["slow".into()])
        }
        async fn chat(
            &self,
            _: aiw_runtimes::ChatRequest,
            cancel: tokio_util::sync::CancellationToken,
        ) -> aiw_core::Result<aiw_runtimes::DeltaStream> {
            let stream = futures::stream::once(async move {
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_millis(800)) => {
                        Ok(aiw_runtimes::ChatDelta::Text("Completato".into()))
                    }
                    _ = cancel.cancelled() => {
                        Ok(aiw_runtimes::ChatDelta::Done { finish_reason: Some("cancelled".into()) })
                    }
                }
            });
            Ok(Box::pin(stream))
        }
        async fn embed(&self, _model: &str, _texts: &[String]) -> aiw_core::Result<Vec<Vec<f32>>> {
            // Deliberately exceeds ROUTE_EMBED_TIMEOUT to verify strict timeout fallback.
            tokio::time::sleep(Duration::from_secs(5)).await;
            Ok(vec![])
        }
    }

    #[tokio::test]
    async fn parallel_fan_out_while_busy_and_embed_timeout_fallback() {
        let (e, _tmp, _ws) = engine(vec![]).await;
        e.register_native_runtime("llama-embedded", Arc::new(SlowBackend));
        e.use_embedder(Some(Arc::new(SlowBackend)), "slow-embed");

        let r1 = e
            .route_message(RouteMessageRequest { input: "Analizza tutti i PDF in Downloads".into(), ..Default::default() }, None)
            .await
            .unwrap();

        // Immediately send a second prompt while r1 is still actively running.
        let started = std::time::Instant::now();
        let r2 = e
            .route_message(
                RouteMessageRequest {
                    input: "Confronta i preventivi dei fornitori".into(),
                    current_session_id: Some(r1.session.id.clone()),
                    ..Default::default()
                },
                None,
            )
            .await
            .unwrap();
        // Must not hang on the slow embedder; timeout + keyword fallback completes quickly.
        assert!(started.elapsed() < Duration::from_secs(2), "routing took {:?}", started.elapsed());
        assert!(r2.created);
        assert_ne!(r1.session.id, r2.session.id);

        // Even a prompt matching the busy thread fans out to a parallel thread instead of Error::Conflict.
        let r3 = e
            .route_message(
                RouteMessageRequest {
                    input: "Ordina i PDF in Downloads per dimensione".into(),
                    current_session_id: Some(r1.session.id.clone()),
                    ..Default::default()
                },
                None,
            )
            .await
            .unwrap();
        assert!(r3.created);
        assert_ne!(r3.session.id, r1.session.id);
        assert_eq!(r3.reason, "parallel_busy");
        assert_eq!(r3.session.parent_id.as_deref(), Some(r1.session.id.as_str()));

        let _ = e.cancel_run(&r1.run_id);
        let _ = e.cancel_run(&r2.run_id);
        let _ = e.cancel_run(&r3.run_id);
    }

    #[tokio::test]
    async fn excludes_proactive_internal_sessions_and_supports_pin_archive_fts_and_split() {
        let (e, _tmp, _ws) =
            engine(vec![text_turn("Ecco la risposta sui preventivi Rossi."), text_turn("Ecco la risposta nel nuovo thread.")]).await;

        // Proactive internal session must not appear in sidebar or routing candidates.
        let internal = e.create_session("proactive:operator", Some("Proposta: preventivi fornitori".into())).unwrap();
        assert_eq!(internal.kind, "internal");
        assert!(e.sessions().unwrap().iter().all(|s| s.id != internal.id));

        // Routing a prompt about preventivi must NOT match the internal proactive session.
        let r1 = e
            .route_message(RouteMessageRequest { input: "Confronta i preventivi fornitori".into(), ..Default::default() }, None)
            .await
            .unwrap();
        assert_ne!(r1.session.id, internal.id);
        wait_finished(&e, &r1.run_id).await;

        // FTS5 message search finds the session by assistant reply text ("Rossi").
        let hits = e.sessions_filtered(Some("Rossi"), false).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, r1.session.id);

        // Pin and archive toggles work cleanly.
        let pinned = e.set_session_pinned(&r1.session.id, true).unwrap();
        assert!(pinned.pinned_at.is_some());
        let archived = e.set_session_archived(&r1.session.id, true).unwrap();
        assert!(archived.archived_at.is_some());
        assert!(e.sessions().unwrap().iter().all(|s| s.id != r1.session.id));
        assert!(e.sessions_filtered(None, true).unwrap().iter().any(|s| s.id == r1.session.id));

        // Unarchive and split the turn into a new thread.
        let _ = e.set_session_archived(&r1.session.id, false).unwrap();
        let split =
            e.split_session(&r1.session.id, SplitSessionRequest { message_id: r1.user_message_id, input: None }, None).await.unwrap();
        assert_ne!(split.session.id, r1.session.id);
        assert_eq!(split.session.parent_id.as_deref(), Some(r1.session.id.as_str()));
        assert!(split.run_id.is_some());
        wait_finished(&e, split.run_id.as_deref().unwrap()).await;
    }

    struct FastEmbedBackend {
        vec: Vec<f32>,
    }

    #[async_trait]
    impl ChatBackend for FastEmbedBackend {
        async fn list_models(&self) -> aiw_core::Result<Vec<String>> {
            Ok(vec!["fast-embed".into()])
        }
        async fn chat(
            &self,
            _: aiw_runtimes::ChatRequest,
            _: tokio_util::sync::CancellationToken,
        ) -> aiw_core::Result<aiw_runtimes::DeltaStream> {
            let stream = futures::stream::once(async { Ok(aiw_runtimes::ChatDelta::Done { finish_reason: Some("stop".into()) }) });
            Ok(Box::pin(stream))
        }
        async fn embed(&self, _model: &str, texts: &[String]) -> aiw_core::Result<Vec<Vec<f32>>> {
            Ok(texts.iter().map(|_| self.vec.clone()).collect())
        }
    }

    fn make_msg(id: &str, role: &str, content: &str) -> ChatMessage {
        ChatMessage {
            id: id.into(),
            role: role.into(),
            content: content.into(),
            reasoning: None,
            tool_calls: None,
            tool_call_id: None,
            name: None,
            attachments: None,
            created_at: "2026-01-01T10:00:00Z".into(),
        }
    }

    #[tokio::test]
    async fn route_message_uses_constant_query_count_across_varying_candidate_counts() {
        let (e, _tmp, _ws) = engine(vec![text_turn("ok"), text_turn("ok")]).await;
        let query_vec = vec![1.0, 0.0, 0.0, 0.0];
        let embedder = Arc::new(FastEmbedBackend { vec: query_vec });
        e.use_embedder(Some(embedder), "test-embed");

        // Empty-slice guards execute zero SQLite queries.
        e.0.store.reset_query_count();
        assert!(e.0.store.session_summaries(&[]).unwrap().is_empty());
        assert!(e.0.store.recent_messages_for_sessions(&[], 6).unwrap().is_empty());
        assert!(e.0.store.recent_messages_for_sessions(&["missing"], 0).unwrap().is_empty());
        assert!(e.0.store.session_embeddings_for_ids("test-embed", &[]).unwrap().is_empty());
        assert_eq!(e.0.store.query_count(), 0);

        let seed_session = |idx: usize, updated_at: &str, msg_count: usize, embed: Vec<f32>| {
            let mut s = e.create_session("operator", Some(format!("Thread {idx}"))).unwrap();
            s.updated_at = updated_at.into();
            e.0.store.upsert_session(&s).unwrap();
            e.0.store.set_session_summary(&s.id, Some(&format!("Riassunto thread {idx}"))).unwrap();
            e.0.store.set_session_embedding(&s.id, "test-embed", &embed).unwrap();
            if msg_count > 0 {
                let msgs: Vec<ChatMessage> = (0..msg_count)
                    .map(|m| make_msg(&format!("m_{idx}_{m}"), if m % 2 == 0 { "user" } else { "assistant" }, &format!("Messaggio {m}")))
                    .collect();
                e.0.store.append_messages(&s.id, &msgs).unwrap();
            }
            s
        };

        // Seed 2 candidates with 100 messages each.
        for i in 0..2 {
            seed_session(i, &format!("2026-02-01T10:{i:02}:00Z"), 100, vec![0.0, 1.0, 0.0, 0.0]);
        }

        e.0.store.reset_query_count();
        let r_small = e
            .route_message(RouteMessageRequest { input: "Confronta i preventivi dei fornitori".into(), ..Default::default() }, None)
            .await
            .unwrap();
        let queries_for_2 = e.0.store.query_count();
        wait_finished(&e, &r_small.run_id).await;
        e.delete_session(&r_small.session.id).unwrap();

        // Add 28 more candidates (30 total) with 100 messages each + 200 older non-candidate embedded sessions.
        for i in 2..30 {
            seed_session(i, &format!("2026-02-01T10:{i:02}:00Z"), 100, vec![0.0, 1.0, 0.0, 0.0]);
        }
        for i in 0..200 {
            seed_session(1_000 + i, &format!("2026-01-01T00:{:02}:{:02}Z", i / 60, i % 60), 0, vec![1.0, 0.0, 0.0, 0.0]);
        }

        e.0.store.reset_query_count();
        let r_large = e
            .route_message(RouteMessageRequest { input: "Confronta i preventivi dei fornitori".into(), ..Default::default() }, None)
            .await
            .unwrap();
        let queries_for_30 = e.0.store.query_count();
        wait_finished(&e, &r_large.run_id).await;

        assert!(queries_for_2 > 0);
        assert_eq!(
            queries_for_30, queries_for_2,
            "Engine::route_message must run a constant number of SQLite queries across 2 vs 30 candidates + 200 non-candidate embedded sessions"
        );
        // Non-candidate embedded sessions (with cosine 1.0) must not be matched.
        assert!(r_large.created);
        assert_eq!(r_large.reason, "new_topic");
    }

    #[tokio::test]
    async fn batched_routing_preserves_scores_corpus_and_edge_cases() {
        let (e, _tmp, _ws) = engine(vec![text_turn("ok"), text_turn("ok"), text_turn("ok")]).await;

        // 1. Score & corpus equivalence with mixed user/assistant/tool messages including trailing tool messages.
        let s = e.create_session("operator", Some("Analisi PDF".into())).unwrap();
        e.0.store.set_session_summary(&s.id, Some("Riepilogo documenti")).unwrap();
        let mixed_msgs = vec![
            make_msg("m1", "user", "Vecchio messaggio utente su fornitori e preventivi"),
            make_msg("m2", "assistant", "Vecchia risposta su fornitori"),
            make_msg("m3", "user", "Elenca i file PDF nella cartella Downloads"),
            make_msg("m4", "assistant", "Trovati 7 PDF in Downloads"),
            make_msg("m5", "tool", "ls /Downloads -> 7 files"),
            make_msg("m6", "tool", "stat file1.pdf"),
            make_msg("m7", "tool", "stat file2.pdf"),
            make_msg("m8", "tool", "stat file3.pdf"),
        ];
        e.0.store.append_messages(&s.id, &mixed_msgs).unwrap();

        let full_msgs = e.0.store.messages(&s.id).unwrap();
        let recent_map = e.0.store.recent_messages_for_sessions(&[s.id.as_str()], 6).unwrap();
        let recent_msgs = recent_map.get(&s.id).unwrap();
        let summary_single = e.0.store.session_summary(&s.id).unwrap();
        let summary_batch = e.0.store.session_summaries(&[s.id.as_str()]).unwrap();

        let corpus_old = candidate_corpus(&s, &full_msgs, summary_single.as_deref());
        let corpus_new = candidate_corpus(&s, recent_msgs, summary_batch.get(&s.id).map(String::as_str));
        assert_eq!(corpus_new, corpus_old, "candidate_corpus must match even with trailing tool messages");
        assert!(!corpus_new.contains("fornitori"), "messages older than the last 6 rows must be excluded");

        let prompt = "Ordina i PDF in Downloads per data";
        let q_words = memory::tokenize(prompt);
        let q_unique: HashSet<&str> = q_words.iter().map(String::as_str).collect();
        assert_eq!(keyword_similarity_tokens(&q_unique, &corpus_new), keyword_similarity(prompt, &corpus_old));

        // last_user_message_id matches full-history reverse scan even with trailing assistant/tool messages.
        let expected_last_user = full_msgs.iter().rev().find(|m| m.role == "user").map(|m| m.id.clone());
        assert_eq!(e.0.store.last_user_message_id(&s.id).unwrap(), expected_last_user);
        assert_eq!(expected_last_user.as_deref(), Some("m3"));

        // 2. Semantic routing via embedder_override (skips has_work) still loads candidate embeddings once.
        let sem_target = e.create_session("operator", Some("Thread semantico".into())).unwrap();
        e.0.store.append_messages(&sem_target.id, &[make_msg("sm1", "user", "Argomento completamente diverso")]).unwrap();
        e.0.store.set_session_embedding(&sem_target.id, "sem-model", &[1.0, 0.0, 0.0]).unwrap();
        e.use_embedder(Some(Arc::new(FastEmbedBackend { vec: vec![1.0, 0.0, 0.0] })), "sem-model");

        let r_sem = e
            .route_message(RouteMessageRequest { input: "Domanda senza parole in comune".into(), ..Default::default() }, None)
            .await
            .unwrap();
        assert!(!r_sem.created);
        assert_eq!(r_sem.session.id, sem_target.id);
        assert_eq!(r_sem.reason, "matched_topic");
        assert!(r_sem.score >= 0.99);
        assert!(r_sem.user_message_id.is_some());
        wait_finished(&e, &r_sem.run_id).await;

        // 3. current_empty fallback via has_messages when input is empty (attachment-only send).
        let empty_sess = e.create_session("operator", Some("Nuova chat".into())).unwrap();
        assert!(!e.0.store.has_messages(&empty_sess.id).unwrap());
        let r_empty = e
            .route_message(
                RouteMessageRequest {
                    input: "".into(),
                    current_session_id: Some(empty_sess.id.clone()),
                    attachments: vec![aiw_core::api::AttachmentUpload {
                        name: "doc.txt".into(),
                        mime: "text/plain".into(),
                        data: "aGVsbG8=".into(),
                    }],
                    ..Default::default()
                },
                None,
            )
            .await
            .unwrap();
        assert!(!r_empty.created);
        assert_eq!(r_empty.session.id, empty_sess.id);
        assert_eq!(r_empty.reason, "current_empty");
        assert!(e.0.store.has_messages(&empty_sess.id).unwrap());
        wait_finished(&e, &r_empty.run_id).await;

        // 4. force_new skips candidate scoring and still returns a valid user_message_id.
        let r_forced = e
            .route_message(
                RouteMessageRequest {
                    input: "Nuovo argomento forzato".into(),
                    current_session_id: Some(empty_sess.id.clone()),
                    force_new: true,
                    ..Default::default()
                },
                None,
            )
            .await
            .unwrap();
        assert!(r_forced.created);
        assert_eq!(r_forced.reason, "forced_new");
        assert!(r_forced.user_message_id.is_some());
        wait_finished(&e, &r_forced.run_id).await;
    }
}
