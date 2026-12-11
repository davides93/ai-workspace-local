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

/// Fast, deterministic keyword similarity in `[0.0, 1.0]` between an incoming prompt and a candidate thread's text.
pub fn keyword_similarity(prompt: &str, candidate_text: &str) -> f32 {
    let q_words = memory::tokenize(prompt);
    if q_words.is_empty() {
        return 0.0;
    }
    let c_words = memory::tokenize(candidate_text);
    if c_words.is_empty() {
        return 0.0;
    }
    let q_unique: HashSet<&str> = q_words.iter().map(String::as_str).collect();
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

fn candidate_corpus(session: &Session, messages: &[ChatMessage]) -> String {
    let mut parts = vec![session.title.clone()];
    if let Some(t) = &session.topic_label {
        parts.push(t.clone());
    }
    if let Some(s) = &session.summary {
        parts.push(s.clone());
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
        let mut candidates = self.0.store.sessions_query(false, false, false, None)?;
        candidates.truncate(MAX_CANDIDATE_THREADS);

        let mut best_match: Option<(Session, f32)> = None;

        if !req.force_new && !candidates.is_empty() && !req.input.trim().is_empty() {
            // 1. Fast keyword similarity across all recent user threads.
            let mut keyword_scores: HashMap<String, f32> = HashMap::with_capacity(candidates.len());
            for c in &candidates {
                let msgs = self.0.store.messages(&c.id).unwrap_or_default();
                let corpus = candidate_corpus(c, &msgs);
                let kw = keyword_similarity(&req.input, &corpus);
                keyword_scores.insert(c.id.clone(), kw);
            }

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
            let empty = self.0.store.messages(cid).map(|m| m.is_empty()).unwrap_or(false);
            let idle = self.active_run(cid).is_none();
            (empty && idle).then(|| s.clone())
        });

        let (topic_id, topic_label) = infer_topic(&req.input);

        let (target_session, created, reason, score) = if req.force_new {
            let s =
                self.create_routed_thread(&default_agent, &req.input, Some(topic_id), Some(topic_label), current_id.map(String::from))?;
            (s, true, "forced_new".to_string(), 0.0)
        } else if let Some((matched, sc)) = best_match {
            if self.active_run(&matched.id).is_some() {
                // Matched thread already has an active run: fan out immediately to a parallel thread!
                let tid = matched.topic_id.clone().or(Some(topic_id));
                let tlabel = matched.topic_label.clone().or(Some(topic_label));
                let s = self.create_routed_thread(&matched.agent_id, &req.input, tid, tlabel, Some(matched.id.clone()))?;
                (s, true, "parallel_busy".to_string(), sc)
            } else {
                (matched, false, "matched_topic".to_string(), sc)
            }
        } else if let Some(mut cur) = current_empty_idle {
            if cur.topic_id.is_none() {
                let _ = self.0.store.update_session_meta(&cur.id, Some(Some(&topic_id)), Some(Some(&topic_label)), None, None, None);
                cur.topic_id = Some(topic_id);
                cur.topic_label = Some(topic_label);
            }
            (cur, false, "current_empty".to_string(), 0.0)
        } else if candidates.is_empty() {
            let s = self.create_routed_thread(&default_agent, &req.input, Some(topic_id), Some(topic_label), None)?;
            (s, true, "first_thread".to_string(), 0.0)
        } else {
            let parent = current_id.filter(|cid| self.active_run(cid).is_some()).map(String::from);
            let s = self.create_routed_thread(&default_agent, &req.input, Some(topic_id), Some(topic_label), parent)?;
            (s, true, "new_topic".to_string(), 0.0)
        };

        let switched = current_id.is_some_and(|cid| cid != target_session.id);
        let run_id = self.start_run_from(&target_session.id, req.input, req.kind.as_deref(), req.thinking, req.attachments, origin).await?;
        let user_message_id =
            self.0.store.messages(&target_session.id).ok().and_then(|msgs| msgs.into_iter().rev().find(|m| m.role == "user").map(|m| m.id));
        let fresh_session = self.session(&target_session.id)?;

        Ok(RouteMessageResult { session: fresh_session, run_id, created, switched, reason, score, user_message_id })
    }

    /// One-click routing override ("Move to new thread"): moves the specified (or last) user turn
    /// out of `session_id` into a freshly created thread linked via `parent_session_id` and starts it.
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

        let (topic_id, topic_label) = infer_topic(&prompt);
        let new_session =
            self.create_routed_thread(&source.agent_id, &prompt, Some(topic_id), Some(topic_label), Some(session_id.to_string()))?;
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
            if session.kind.as_deref() == Some("internal") {
                return;
            }
            let Ok(msgs) = engine.0.store.messages(&session_id) else {
                return;
            };
            let summary = compact_summary(&msgs);
            let (topic_id, topic_label) = if session.topic_id.is_none() {
                let text = candidate_corpus(&session, &msgs);
                let (tid, tlabel) = infer_topic(&text);
                (Some(Some(tid)), Some(Some(tlabel)))
            } else {
                (None, None)
            };
            let _ = engine.0.store.update_session_meta(
                &session_id,
                topic_id.as_ref().map(|o| o.as_deref()),
                topic_label.as_ref().map(|o| o.as_deref()),
                summary.as_deref().map(Some),
                None,
                None,
            );

            // Best-effort background embedding update for future semantic routing.
            let corpus = candidate_corpus(&session, &msgs);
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

    fn create_routed_thread(
        &self,
        agent_id: &str,
        prompt: &str,
        topic_id: Option<String>,
        topic_label: Option<String>,
        parent_session_id: Option<String>,
    ) -> Result<Session> {
        let title = crate::session_title(prompt);
        let mut s = self.create_session_with(agent_id, Some(title), None)?;
        s.topic_id = topic_id;
        s.topic_label = topic_label;
        s.parent_session_id = parent_session_id;
        s.updated_at = now_rfc3339();
        self.0.store.upsert_session(&s)?;
        Ok(s)
    }

    async fn route_semantic_scores(&self, prompt: &str, candidates: &[Session]) -> HashMap<String, f32> {
        let mut scores = HashMap::new();
        let candidate_ids: HashSet<&str> = candidates.iter().map(|c| c.id.as_str()).collect();
        let fut = async {
            let (backend, model) = self
                .embed_target(Embedder::Auto, |model| self.0.store.session_embeddings(model).map(|v| !v.is_empty()).unwrap_or(false))
                .await?;
            let stored = self.0.store.session_embeddings(&model).ok()?;
            if stored.is_empty() {
                return None;
            }
            let query_vec = backend.embed(&model, &[prompt.to_string()]).await.ok()?.into_iter().next()?;
            Some((query_vec, stored))
        };
        if let Ok(Some((qvec, stored))) = tokio::time::timeout(ROUTE_EMBED_TIMEOUT, fut).await {
            for (sid, vec) in stored {
                if candidate_ids.contains(sid.as_str()) {
                    let sim = memory::cosine(&qvec, &vec);
                    if sim.is_finite() {
                        scores.insert(sid, sim);
                    }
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
        assert_eq!(r1.session.topic_id.as_deref(), Some("documents-files"));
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
        assert_eq!(r3.session.topic_id.as_deref(), Some("suppliers-quotes"));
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
        assert_eq!(r3.session.parent_session_id.as_deref(), Some(r1.session.id.as_str()));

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
        assert_eq!(internal.kind.as_deref(), Some("internal"));
        assert!(e.sessions().unwrap().iter().all(|s| s.id != internal.id));

        // Routing a prompt about preventivi must NOT match the internal proactive session.
        let r1 = e
            .route_message(RouteMessageRequest { input: "Confronta i preventivi fornitori".into(), ..Default::default() }, None)
            .await
            .unwrap();
        assert_ne!(r1.session.id, internal.id);
        wait_finished(&e, &r1.run_id).await;

        // FTS5 message search finds the session by assistant reply text ("Rossi").
        let hits = e.sessions_filtered(false, false, false, Some("Rossi")).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, r1.session.id);

        // Pin and archive toggles work cleanly.
        let pinned = e.patch_session_meta(&r1.session.id, Some(true), None, None, None, None).unwrap();
        assert!(pinned.pinned_at.is_some());
        let archived = e.patch_session_meta(&r1.session.id, None, Some(true), None, None, None).unwrap();
        assert!(archived.archived_at.is_some());
        assert!(e.sessions().unwrap().is_empty());
        assert_eq!(e.sessions_filtered(true, true, false, None).unwrap().len(), 1);

        // Unarchive and split the turn into a new thread.
        let _ = e.patch_session_meta(&r1.session.id, None, Some(false), None, None, None).unwrap();
        let split =
            e.split_session(&r1.session.id, SplitSessionRequest { message_id: r1.user_message_id, input: None }, None).await.unwrap();
        assert_ne!(split.session.id, r1.session.id);
        assert_eq!(split.session.parent_session_id.as_deref(), Some(r1.session.id.as_str()));
        assert!(split.run_id.is_some());
        wait_finished(&e, split.run_id.as_deref().unwrap()).await;
    }
}
