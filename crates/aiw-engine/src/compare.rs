//! Multi-model compare turns: parallel/queued slot execution, SQLite candidate persistence,
//! canonical selection with `turn_versions` archiving, and response merging.

use crate::store::{CompareResolution, COMPARE_ANCHOR_ANSWERED, COMPARE_ANCHOR_GONE};
use crate::{attachments, Engine, EngineHost, RunCleanupGuard, RunHandle, RunOrigin, TEAM_PREFIX};
use aiw_agent::runner::AgentRunner;
use aiw_core::api::{
    AttachmentUpload, ChatMessage, CompareCandidate, CompareGroup, CompareResolveResponse, CompareStats, ThinkingMode, WebSearchMode,
};
use aiw_core::events::AgEvent;
use aiw_core::ids::new_id;
use aiw_core::{now_rfc3339, Error, Result};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

pub const MIN_COMPARE_PROFILES: usize = 2;
pub const MAX_COMPARE_PROFILES: usize = 3;

/// How long a resolution waits for a run that has ended to finish saving its answer.
const SAVING_WAIT: Duration = Duration::from_secs(5);

pub(crate) struct ActiveCompare {
    pub(crate) session_id: String,
    pub(crate) run_ids: Vec<String>,
    pub(crate) cancels: Vec<CancellationToken>,
}

/// Owns one entry of `Inner::active_compares` and removes it on drop, so that no exit of a start or of a
/// resolution (error, dropped future, panic) leaves the session blocked. Never drop it while holding that lock.
struct CompareRegistration {
    engine: Engine,
    key: String,
}

impl Drop for CompareRegistration {
    fn drop(&mut self) {
        self.engine.0.active_compares.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.key);
    }
}

fn extract_compare_stats(events: &[aiw_core::events::SeqEvent]) -> Option<CompareStats> {
    let mut out = None;
    for msg in events {
        if let AgEvent::Custom { name, value } = &msg.event.event {
            if name == "aiw.message_stats" {
                let stats = CompareStats {
                    prompt_tokens: value.get("prompt_tokens").and_then(Value::as_u64),
                    completion_tokens: value.get("completion_tokens").and_then(Value::as_u64),
                    tokens_per_s: value.get("tokens_per_s").and_then(Value::as_f64).filter(|v| v.is_finite() && *v > 0.0),
                    ttft_ms: value.get("ttft_ms").and_then(Value::as_u64),
                    finish_reason: value.get("finish_reason").and_then(Value::as_str).map(str::to_string),
                };
                if stats.prompt_tokens.is_some()
                    || stats.completion_tokens.is_some()
                    || stats.tokens_per_s.is_some()
                    || stats.ttft_ms.is_some()
                    || stats.finish_reason.is_some()
                {
                    out = Some(stats);
                }
            }
        }
    }
    out
}

fn first_assistant_content(msgs: &[ChatMessage]) -> (String, Option<String>) {
    let mut text = String::new();
    let mut reasoning: Option<String> = None;
    for m in msgs {
        if m.role == "assistant" {
            if !m.content.is_empty() {
                if !text.is_empty() {
                    text.push_str("\n\n");
                }
                text.push_str(&m.content);
            }
            if let Some(r) = &m.reasoning {
                if !r.trim().is_empty() {
                    match &mut reasoning {
                        Some(existing) => {
                            existing.push('\n');
                            existing.push_str(r);
                        }
                        None => reasoning = Some(r.clone()),
                    }
                }
            }
        }
    }
    (text, reasoning)
}

impl Engine {
    pub(crate) fn active_compare_for_session(&self, session_id: &str) -> Option<String> {
        self.0.active_compares.lock().unwrap().iter().find(|(_, c)| c.session_id == session_id).map(|(id, _)| id.clone())
    }

    /// Takes the session to resolve one comparison: refused while anything else runs on it, and held until the
    /// returned registration is dropped, so that no turn can slip in while the merge model answers.
    /// A run that has ended but is still saving its answer is waited for, at most [`SAVING_WAIT`].
    async fn reserve_compare_resolution(&self, session_id: &str, group_id: &str) -> Result<CompareRegistration> {
        // Not the group id: `cancel_active_compare` of a concurrent resolution must not release this entry.
        let key = format!("resolve:{group_id}");
        let deadline = tokio::time::Instant::now() + SAVING_WAIT;
        loop {
            // The locks are released before waiting.
            {
                let runs = self.0.runs.lock().unwrap();
                let mut compares = self.0.active_compares.lock().unwrap();
                if runs.values().any(|h| !h.done && h.session_id.as_deref() == Some(session_id))
                    || compares.values().any(|c| c.session_id == session_id)
                {
                    return Err(Error::Conflict("in questa sessione c'è già un run in corso: aspetta che finisca o fermalo".into()));
                }
                if !self.is_saving_a_run(session_id) {
                    compares.insert(key.clone(), ActiveCompare { session_id: session_id.into(), run_ids: vec![], cancels: vec![] });
                    return Ok(CompareRegistration { engine: self.clone(), key });
                }
                if tokio::time::Instant::now() >= deadline {
                    return Err(Error::Conflict("la risposta precedente si sta ancora salvando: riprova tra un momento".into()));
                }
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// The user message of a comparison, which must still be the last one of the history: messages can only be
    /// appended, so after a later turn (or another answer to the same message) the reply would land out of place.
    fn unanswered_compare_anchor(&self, session_id: &str, anchor_message_id: &str) -> Result<ChatMessage> {
        let mut msgs = self.0.store.messages_with_seq(session_id, 0)?;
        if !msgs.iter().any(|(_, m)| m.id == anchor_message_id) {
            return Err(Error::Conflict(COMPARE_ANCHOR_GONE.into()));
        }
        let anchor_idx = Self::resolve_turn_anchor(&msgs, anchor_message_id)?;
        if anchor_idx + 1 != msgs.len() {
            return Err(Error::Conflict(COMPARE_ANCHOR_ANSWERED.into()));
        }
        Ok(msgs.swap_remove(anchor_idx).1)
    }

    fn classify_compare_routing(&self, runtime_id: &str) -> String {
        if !self.0.runtimes.is_external_runtime(runtime_id) {
            return "local".into();
        }
        let privacy = self.0.runtimes.effective_privacy_config(runtime_id);
        if privacy.mode == aiw_runtimes::PrivacyMode::Off {
            "cloud".into()
        } else {
            "cloud_masked".into()
        }
    }

    /// Returns a per-runtime semaphore for local runtimes to prevent local GPU OOM when multiple
    /// compare slots target the same local runtime. External/cloud runtimes return `None` and run
    /// in parallel immediately.
    fn local_runtime_gate(&self, runtime_id: &str) -> Option<Arc<Semaphore>> {
        if self.0.runtimes.is_external_runtime(runtime_id) {
            return None;
        }
        let limit = self
            .0
            .runtimes
            .settings(runtime_id)
            .ok()
            .and_then(|s| s.get("max_concurrent").or_else(|| s.get("parallel")).and_then(Value::as_u64))
            .map(|n| (n as usize).clamp(1, MAX_COMPARE_PROFILES))
            .unwrap_or(1);
        let mut gates = self.0.runtime_gates.lock().unwrap();
        Some(gates.entry(runtime_id.to_string()).or_insert_with(|| Arc::new(Semaphore::new(limit))).clone())
    }

    /// Lists persisted compare groups for a session (oldest first).
    pub fn session_compares(&self, session_id: &str) -> Result<Vec<CompareGroup>> {
        let session = self.session(session_id)?;
        if session.ephemeral {
            return Ok(Vec::new());
        }
        self.0.store.compare_groups(session_id)
    }

    /// Starts a multi-model compare turn on `session_id` for 2 or 3 distinct inference profiles.
    ///
    /// Runs each slot in text-only / read-only mode (no workspace or worktree mutations).
    /// Distinct runtimes execute in parallel; slots sharing a local GPU runtime queue safely
    /// behind a per-runtime semaphore.
    #[allow(clippy::too_many_arguments)]
    pub async fn start_compare(
        &self,
        session_id: &str,
        input: String,
        profile_ids: Vec<String>,
        thinking: Option<ThinkingMode>,
        web_search: Option<WebSearchMode>,
        attachments: Vec<AttachmentUpload>,
        origin: Option<RunOrigin>,
        knowledge_collections: Vec<String>,
    ) -> Result<CompareGroup> {
        let session = self.session(session_id)?;
        if session.ephemeral {
            return Err(Error::Invalid("il confronto tra modelli non è supportato nelle chat temporanee".into()));
        }
        if session.agent_id.starts_with(TEAM_PREFIX) {
            return Err(Error::Invalid("il confronto tra modelli non è disponibile nelle sessioni di team".into()));
        }
        let mut unique_profiles: Vec<String> = Vec::new();
        let mut seen = HashSet::new();
        for raw in profile_ids {
            let trimmed = raw.trim();
            if !trimmed.is_empty() && seen.insert(trimmed.to_string()) {
                unique_profiles.push(trimmed.to_string());
            }
        }
        if unique_profiles.len() < MIN_COMPARE_PROFILES || unique_profiles.len() > MAX_COMPARE_PROFILES {
            return Err(Error::Invalid(format!(
                "seleziona da {MIN_COMPARE_PROFILES} a {MAX_COMPARE_PROFILES} profili distinti per il confronto"
            )));
        }

        let prepared = attachments::prepare(attachments)?;
        if input.trim().is_empty() && prepared.is_empty() {
            return Err(Error::Invalid("scrivi un messaggio o allega un file per avviare il confronto".into()));
        }

        let gone = |what: &str, e: Error| match e {
            Error::NotFound(m) => Error::Conflict(format!("{m}: {what} di questa sessione non esiste più")),
            other => other,
        };
        let (mut agent, team) = self.session_agent(&session.agent_id).map_err(|e| gone("l'agente", e))?;
        if team.is_some() {
            return Err(Error::Invalid("il confronto tra modelli non è disponibile nelle sessioni di team".into()));
        }
        if let Some(sp) = session.system_prompt.as_deref().filter(|s| !s.trim().is_empty()) {
            agent.system_prompt = sp.to_string();
        }
        agent.mode = "plan".into();

        let require_vision = prepared.iter().any(|f| f.kind == aiw_core::api::AttachmentKind::Image);
        let mut resolved_slots = Vec::with_capacity(unique_profiles.len());
        for pid in &unique_profiles {
            let (profile, route_plan) =
                self.profile_routed_for_session_with_vision(pid, Some(session_id), require_vision).map_err(|e| gone("il profilo", e))?;
            resolved_slots.push((profile, route_plan));
        }

        let group_id = new_id("cmp");
        let now = now_rfc3339();
        let mut run_ids = Vec::with_capacity(resolved_slots.len());
        let mut cancels = Vec::with_capacity(resolved_slots.len());
        let mut candidates = Vec::with_capacity(resolved_slots.len());
        let mut local_runtime_seen = HashSet::new();

        for (slot_index, (profile, _)) in resolved_slots.iter().enumerate() {
            let run_id = new_id("run");
            let cancel = CancellationToken::new();
            let routing = self.classify_compare_routing(&profile.runtime_id);
            let is_local = routing == "local";
            let initial_status = if is_local && !local_runtime_seen.insert(profile.runtime_id.clone()) { "queued" } else { "running" };
            candidates.push(CompareCandidate {
                id: new_id("cand"),
                group_id: group_id.clone(),
                slot_index,
                profile_id: profile.id.clone(),
                profile_name: profile.name.clone(),
                model: (!profile.model.is_empty()).then(|| profile.model.clone()),
                runtime_id: profile.runtime_id.clone(),
                routing,
                run_id: run_id.clone(),
                status: initial_status.into(),
                content: String::new(),
                reasoning: None,
                stats: None,
                error: None,
                created_at: now.clone(),
                finished_at: None,
            });
            run_ids.push(run_id);
            cancels.push(cancel);
        }

        // Reserve session under single-active-run + compare coordinator atomically.
        {
            let mut runs = self.0.runs.lock().unwrap();
            let mut compares = self.0.active_compares.lock().unwrap();
            if runs.values().any(|h| !h.done && h.session_id.as_deref() == Some(session_id))
                || compares.values().any(|c| c.session_id == session_id)
            {
                return Err(Error::Conflict("in questa sessione c'è già un run in corso: aspetta che finisca o fermalo".into()));
            }
            for (rid, cancel) in run_ids.iter().zip(cancels.iter()) {
                runs.insert(
                    rid.clone(),
                    RunHandle {
                        session_id: Some(session_id.into()),
                        cancel: cancel.clone(),
                        events: vec![],
                        images: vec![],
                        done: false,
                        persisted: false,
                        origin,
                        ephemeral: false,
                        user_msg_seq: None,
                    },
                );
            }
            compares.insert(
                group_id.clone(),
                ActiveCompare { session_id: session_id.into(), run_ids: run_ids.clone(), cancels: cancels.clone() },
            );
        }
        let registration = CompareRegistration { engine: self.clone(), key: group_id.clone() };

        let guards: Vec<RunCleanupGuard> = run_ids.iter().map(|rid| RunCleanupGuard::new(self.clone(), rid.clone())).collect();
        let any_vision = resolved_slots.iter().any(|(p, _)| self.vision_support(p).unwrap_or(true));
        let (attached, attached_files) = self.save_attachments(session_id, prepared, any_vision).await?;

        let cp = self.0.store.compaction_checkpoint(session_id)?;
        let after_seq = cp.as_ref().map_or(0, |c| c.up_to_seq);
        let stored_after = self.0.store.messages_with_seq(session_id, after_seq)?;
        let (mut base_history, mut base_history_seqs) = (Vec::new(), Vec::new());
        if let Some(cp) = &cp {
            let [sum_user, sum_asst] = aiw_agent::summary_history_msgs(&cp.summary);
            base_history.push(sum_user);
            base_history_seqs.push(cp.up_to_seq);
            base_history.push(sum_asst);
            base_history_seqs.push(cp.up_to_seq);
        }
        let (recent_msgs, recent_seqs, _) = self.history_with_attachments_seqs(session_id, stored_after, any_vision).await?;
        base_history.extend(recent_msgs);
        base_history_seqs.extend(recent_seqs);

        let turn_knowledge: Vec<String> = {
            let mut seen_kb = HashSet::new();
            knowledge_collections
                .iter()
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .filter(|s| seen_kb.insert(*s))
                .map(str::to_string)
                .collect()
        };
        let memory = self.memory_prompt(&agent.id, &input).await;
        let kb_extra = self.kb_prompt_scoped(&agent, (!turn_knowledge.is_empty()).then_some(turn_knowledge.as_slice()));
        let effective_web = self.effective_web_search(Some(session_id), web_search);

        // No `.await` from here to the spawn: a request dropped by the client cannot leave a half-written turn.
        let user_msg = ChatMessage {
            id: new_id("msg"),
            role: "user".into(),
            content: input.clone(),
            reasoning: None,
            tool_calls: None,
            tool_call_id: None,
            name: None,
            attachments: (!attached.is_empty()).then(|| attached.clone()),
            error_code: None,
            error_params: None,
            created_at: now.clone(),
        };
        self.0.store.append_messages(session_id, std::slice::from_ref(&user_msg))?;
        if let Some(t) = thinking {
            self.0.turn_thinking.lock().unwrap().insert(user_msg.id.clone(), t);
        }
        let automatic_title = match attached.first() {
            Some(first) if input.trim().is_empty() => crate::session_title(&first.name),
            _ => crate::session_title(&input),
        };
        let started_at = now.clone();

        let group = CompareGroup {
            id: group_id.clone(),
            session_id: session_id.into(),
            anchor_message_id: user_msg.id.clone(),
            status: "running".into(),
            selected_candidate_id: None,
            merged_message_id: None,
            created_at: now,
            resolved_at: None,
            candidates: candidates.clone(),
        };
        let persisted = (|| -> Result<i64> {
            let user_msg_seq = self.0.store.max_message_seq(session_id)?;
            self.0.store.set_session_turn_started(session_id, &automatic_title, &started_at)?;
            for rid in &run_ids {
                self.0.store.start_run(rid, Some(session_id))?;
                if let Some(h) = self.0.runs.lock().unwrap().get_mut(rid) {
                    h.user_msg_seq = Some(user_msg_seq);
                }
            }
            self.0.store.insert_compare_group(&group)?;
            Ok(user_msg_seq)
        })();
        let user_msg_seq = match persisted {
            Ok(seq) => seq,
            Err(e) => {
                // The message stays, as for a normal run that fails; nothing else may look in progress.
                for rid in &run_ids {
                    let _ = self.0.store.finish_run(rid, "failed");
                }
                let _ = self.0.store.set_session_status(session_id, "failed", &now_rfc3339());
                return Err(e);
            }
        };

        // Spawn coordinator task that runs slots in parallel across distinct runtimes and
        // serializes slots sharing a local GPU runtime.
        let engine = self.clone();
        let session_id_owned = session_id.to_string();
        let group_id_owned = group_id.clone();
        tokio::spawn(async move {
            let registration = registration;
            let mut handles = Vec::with_capacity(resolved_slots.len());
            for ((((profile, route_plan), mut cand), cancel), run_guard) in
                resolved_slots.into_iter().zip(candidates).zip(cancels).zip(guards)
            {
                let engine = engine.clone();
                let session_id = session_id_owned.clone();
                let agent = agent.clone();
                let input = input.clone();
                let base_history = base_history.clone();
                let base_history_seqs = base_history_seqs.clone();
                let attached_files = attached_files.clone();
                let memory = memory.clone();
                let kb_extra = kb_extra.clone();
                let turn_knowledge = turn_knowledge.clone();
                handles.push(tokio::spawn(async move {
                    let _guard = run_guard;
                    let rid = cand.run_id.clone();
                    if cand.status == "queued" {
                        engine.emit(&rid, AgEvent::Custom { name: "aiw.compare_status".into(), value: json!({"status": "queued"}) });
                    }
                    let _permit = if let Some(gate) = engine.local_runtime_gate(&profile.runtime_id) {
                        tokio::select! {
                            _ = cancel.cancelled() => {
                                cand.status = "cancelled".into();
                                cand.finished_at = Some(now_rfc3339());
                                let _ = engine.0.store.update_compare_candidate(&cand);
                                let _ = engine.0.store.finish_run(&rid, "cancelled");
                                engine.emit(&rid, AgEvent::RunError { message: "Confronto annullato".into(), code: Some("cancelled".into()), params: None });
                                return cand.status;
                            }
                            permit = gate.acquire_owned() => permit.ok(),
                        }
                    } else {
                        None
                    };

                    if cand.status == "queued" {
                        cand.status = "running".into();
                        let _ = engine.0.store.update_compare_candidate(&cand);
                        engine.emit(&rid, AgEvent::Custom { name: "aiw.compare_status".into(), value: json!({"status": "running"}) });
                    }

                    let vision = engine.vision_support(&profile).unwrap_or(true);
                    let mode = engine.thinking_for(&profile, thinking);
                    let mut run_input = engine.build_input(
                        &rid,
                        &session_id,
                        agent,
                        profile,
                        base_history,
                        input,
                        cancel.clone(),
                        0,
                        Default::default(),
                    );
                    // Compare turns are strictly text-only / read-only: never mutate workspace files or git worktrees.
                    run_input.agent.tools.clear();
                    run_input.policy.mode = "plan".into();
                    run_input.policy.retain_rules(|r| r.action == "deny");
                    run_input.history_seqs = base_history_seqs;
                    run_input.user_msg_seq = user_msg_seq;
                    run_input.thinking = mode;
                    run_input.web_search = effective_web;
                    if !turn_knowledge.is_empty() {
                        run_input.knowledge_collections = Some(turn_knowledge);
                    }
                    if !attached_files.is_empty() {
                        let (extra, _) = attachments::user_extra(&attached_files, vision);
                        run_input.user_extra = extra;
                    }
                    run_input.system_extra.extend(memory);
                    run_input.system_extra.extend(kb_extra);

                    let host = Arc::new(
                        EngineHost::new(engine.clone(), Some(session_id.clone()), None)
                            .with_cancel(cancel.clone())
                            .with_route(rid.clone(), route_plan)
                            .denying_tool_approvals(),
                    );
                    let (out, res) = AgentRunner::run_partial(run_input, host).await;
                    let status = match &res {
                        Ok(()) => "succeeded",
                        Err(Error::Cancelled) => "cancelled",
                        Err(_) => "failed",
                    };
                    if let Err(e) = &res {
                        if !engine.run_done(&rid) {
                            let code = matches!(e, Error::Cancelled).then(|| "cancelled".into());
                            engine.emit(&rid, AgEvent::RunError { message: e.to_string(), code, params: None });
                        }
                    }
                    let (content, reasoning) = first_assistant_content(out.new_messages.get(1..).unwrap_or(&[]));
                    let stats = extract_compare_stats(&engine.run_events(&rid));
                    cand.status = status.into();
                    cand.content = content;
                    cand.reasoning = reasoning;
                    cand.stats = stats;
                    cand.error = res.err().filter(|e| !matches!(e, Error::Cancelled)).map(|e| e.to_string());
                    cand.finished_at = Some(now_rfc3339());
                    let _ = engine.0.store.update_compare_candidate(&cand);
                    let _ = engine.0.store.finish_run(&rid, status);
                    cand.status
                }));
            }

            let mut statuses = Vec::with_capacity(handles.len());
            for h in handles {
                if let Ok(st) = h.await {
                    statuses.push(st);
                }
            }
            let group_status = if statuses.iter().all(|s| s == "cancelled") { "cancelled" } else { "completed" };
            let chat_status = if group_status == "cancelled" { "cancelled" } else { "succeeded" };
            let now = now_rfc3339();
            let _ = engine.0.store.finish_compare_group(&session_id_owned, &group_id_owned, group_status, chat_status, &now);
            // Released only now, so that a run cannot start and then have its state written over here.
            drop(registration);
        });

        Ok(group)
    }

    async fn cancel_active_compare(&self, group_id: &str) {
        let (run_ids, cancels) = {
            let guard = self.0.active_compares.lock().unwrap();
            match guard.get(group_id) {
                Some(active) => (active.run_ids.clone(), active.cancels.clone()),
                None => return,
            }
        };
        for c in cancels {
            c.cancel();
        }
        for _ in 0..100 {
            let all_done = run_ids.iter().all(|rid| self.run_done(rid));
            if all_done {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        self.0.active_compares.lock().unwrap().remove(group_id);
    }

    /// Promotes a chosen compare candidate into linear chat history and collapses all completed
    /// siblings into inspectable `turn_versions` snapshots under the anchor user message.
    pub async fn select_compare_candidate(&self, session_id: &str, group_id: &str, candidate_id: &str) -> Result<CompareResolveResponse> {
        self.session(session_id)?;
        let group = self.0.store.compare_group(session_id, group_id)?;
        if group.status == "selected" || group.status == "merged" {
            return Err(Error::Conflict("questo confronto è già stato risolto".into()));
        }
        self.cancel_active_compare(group_id).await;
        let _reservation = self.reserve_compare_resolution(session_id, group_id).await?;
        // Reload after cancelling any lingering siblings so persisted candidate content is up to date.
        let group = self.0.store.compare_group(session_id, group_id)?;
        if group.status == "selected" || group.status == "merged" {
            return Err(Error::Conflict("questo confronto è già stato risolto".into()));
        }
        self.unanswered_compare_anchor(session_id, &group.anchor_message_id)?;
        let selected = group
            .candidates
            .iter()
            .find(|c| c.id == candidate_id)
            .ok_or_else(|| Error::NotFound(format!("candidato {candidate_id} non trovato")))?;
        if selected.content.trim().is_empty() {
            return Err(Error::Invalid("la risposta selezionata è vuota o non ancora pronta".into()));
        }

        let now = now_rfc3339();
        let mut selected_msg: Option<ChatMessage> = None;
        let mut archived = Vec::with_capacity(group.candidates.len());
        for cand in &group.candidates {
            if cand.content.trim().is_empty() {
                continue;
            }
            let assistant_msg = ChatMessage {
                id: new_id("msg"),
                role: "assistant".into(),
                content: cand.content.clone(),
                reasoning: cand.reasoning.clone(),
                tool_calls: None,
                tool_call_id: None,
                name: None,
                attachments: None,
                error_code: None,
                error_params: None,
                created_at: cand.finished_at.clone().unwrap_or_else(|| now.clone()),
            };
            if cand.id == candidate_id {
                selected_msg = Some(assistant_msg.clone());
            }
            archived.push(assistant_msg);
        }
        let chosen_msg = selected_msg.ok_or_else(|| Error::Invalid("la risposta selezionata non è disponibile".into()))?;
        let mut audit_messages: Vec<ChatMessage> = Vec::new();
        for cand in &group.candidates {
            audit_messages.extend(self.run_audit_messages(&cand.run_id).into_iter().map(|(_, m)| m));
        }
        let anchor_msg = self.0.store.resolve_compare(&CompareResolution {
            session_id,
            group_id,
            anchor_message_id: &group.anchor_message_id,
            status: "selected",
            selected_candidate_id: Some(candidate_id),
            merged_message_id: None,
            archived: &archived,
            audit_messages: &audit_messages,
            reply: &chosen_msg,
            resolved_at: &now,
        })?;
        // The turn just written is the whole live tail: nothing to read again that could have changed meanwhile.
        let versions = self.build_turn_versions(session_id, false, &[(0, anchor_msg), (1, chosen_msg.clone())], 0)?;
        let updated_group = self.0.store.compare_group(session_id, group_id)?;
        Ok(CompareResolveResponse { group: updated_group, message: chosen_msg, versions })
    }

    /// Synthesizes one combined assistant reply from the completed compare candidates using the
    /// session's active profile, promotes it into linear history, and archives all sibling replies
    /// into inspectable `turn_versions`.
    ///
    /// The work has its own task: it may wait for the user to approve a remote model, and a caller that stops
    /// waiting (a request timeout, a closed page) must not leave the run half done.
    pub async fn merge_compare_responses(&self, session_id: &str, group_id: &str) -> Result<CompareResolveResponse> {
        let merge_run_id = new_id("run");
        let (engine, sid, gid, rid) = (self.clone(), session_id.to_string(), group_id.to_string(), merge_run_id.clone());
        let merge = tokio::spawn(async move { engine.run_compare_merge(&sid, &gid, rid).await });
        match merge.await {
            Ok(res) => res,
            Err(e) => {
                let _ = self.0.store.finish_run(&merge_run_id, "failed");
                Err(Error::other(e))
            }
        }
    }

    async fn run_compare_merge(&self, session_id: &str, group_id: &str, merge_run_id: String) -> Result<CompareResolveResponse> {
        let session = self.session(session_id)?;
        let group = self.0.store.compare_group(session_id, group_id)?;
        if group.status == "selected" || group.status == "merged" {
            return Err(Error::Conflict("questo confronto è già stato risolto".into()));
        }
        self.cancel_active_compare(group_id).await;
        let _reservation = self.reserve_compare_resolution(session_id, group_id).await?;
        let group = self.0.store.compare_group(session_id, group_id)?;
        if group.status == "selected" || group.status == "merged" {
            return Err(Error::Conflict("questo confronto è già stato risolto".into()));
        }
        let completed: Vec<&CompareCandidate> =
            group.candidates.iter().filter(|c| c.status == "succeeded" && !c.content.trim().is_empty()).collect();
        if completed.len() < MIN_COMPARE_PROFILES {
            return Err(Error::Invalid("servono almeno due risposte completate per unirle".into()));
        }

        let anchor_msg = self.unanswered_compare_anchor(session_id, &group.anchor_message_id)?;

        let (mut agent, _) = self.session_agent(&session.agent_id)?;
        let active_profile_id = session.profile.clone().unwrap_or_else(|| agent.inference_profile.clone());
        let (profile, route_plan) = self.profile_routed_for_session_with_vision(&active_profile_id, Some(session_id), false)?;
        agent.mode = "plan".into();

        let mut merge_prompt = String::from(
            "Synthesize a single, accurate, well-structured answer to the user's prompt by combining the strongest details from the candidate model responses below. Reply directly in the same language as the user's prompt without mentioning that you merged multiple models.\n\n",
        );
        merge_prompt.push_str("## User prompt\n");
        merge_prompt.push_str(&anchor_msg.content);
        merge_prompt.push_str("\n\n");
        for (idx, cand) in completed.iter().enumerate() {
            let label = cand.model.as_deref().unwrap_or(&cand.profile_name);
            merge_prompt.push_str(&format!("## Candidate {} ({})\n{}\n\n", idx + 1, label, cand.content));
        }

        let cancel = CancellationToken::new();
        {
            let mut runs = self.0.runs.lock().unwrap();
            runs.insert(
                merge_run_id.clone(),
                RunHandle {
                    session_id: Some(session_id.into()),
                    cancel: cancel.clone(),
                    events: vec![],
                    images: vec![],
                    done: false,
                    persisted: false,
                    origin: None,
                    ephemeral: false,
                    user_msg_seq: None,
                },
            );
        }
        let _ = self.0.store.start_run(&merge_run_id, Some(session_id));
        let _guard = RunCleanupGuard::new(self.clone(), merge_run_id.clone());
        let mut run_input =
            self.build_input(&merge_run_id, session_id, agent, profile, Vec::new(), merge_prompt, cancel.clone(), 0, Default::default());
        run_input.agent.tools.clear();
        run_input.policy.mode = "plan".into();
        run_input.policy.retain_rules(|r| r.action == "deny");

        let host = Arc::new(
            EngineHost::new(self.clone(), Some(session_id.into()), None)
                .with_cancel(cancel)
                .with_route(merge_run_id.clone(), route_plan)
                .denying_tool_approvals(),
        );
        let (out, res) = AgentRunner::run_partial(run_input, host).await;
        let merge_status = match &res {
            Ok(()) => "succeeded",
            Err(Error::Cancelled) => "cancelled",
            Err(_) => "failed",
        };
        let _ = self.0.store.finish_run(&merge_run_id, merge_status);
        res?;
        let (merged_content, merged_reasoning) = first_assistant_content(out.new_messages.get(1..).unwrap_or(&[]));
        if merged_content.trim().is_empty() {
            return Err(Error::other("il modello non ha prodotto alcuna risposta unita"));
        }

        let now = now_rfc3339();
        let mut archived = Vec::with_capacity(completed.len() + 1);
        for cand in &completed {
            let sibling_msg = ChatMessage {
                id: new_id("msg"),
                role: "assistant".into(),
                content: cand.content.clone(),
                reasoning: cand.reasoning.clone(),
                tool_calls: None,
                tool_call_id: None,
                name: None,
                attachments: None,
                error_code: None,
                error_params: None,
                created_at: cand.finished_at.clone().unwrap_or_else(|| now.clone()),
            };
            archived.push(sibling_msg);
        }
        let merged_msg = ChatMessage {
            id: new_id("msg"),
            role: "assistant".into(),
            content: merged_content,
            reasoning: merged_reasoning,
            tool_calls: None,
            tool_call_id: None,
            name: None,
            attachments: None,
            error_code: None,
            error_params: None,
            created_at: now.clone(),
        };
        archived.push(merged_msg.clone());
        let mut audit_messages: Vec<ChatMessage> = Vec::new();
        for cand in &group.candidates {
            audit_messages.extend(self.run_audit_messages(&cand.run_id).into_iter().map(|(_, m)| m));
        }
        audit_messages.extend(self.run_audit_messages(&merge_run_id).into_iter().map(|(_, m)| m));
        // The model took its time: the chat may have been split or deleted, which this checks while writing.
        let anchor_msg = self.0.store.resolve_compare(&CompareResolution {
            session_id,
            group_id,
            anchor_message_id: &group.anchor_message_id,
            status: "merged",
            selected_candidate_id: None,
            merged_message_id: Some(&merged_msg.id),
            archived: &archived,
            audit_messages: &audit_messages,
            reply: &merged_msg,
            resolved_at: &now,
        })?;
        let versions = self.build_turn_versions(session_id, false, &[(0, anchor_msg), (1, merged_msg.clone())], 0)?;
        let updated_group = self.0.store.compare_group(session_id, group_id)?;
        Ok(CompareResolveResponse { group: updated_group, message: merged_msg, versions })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EngineOptions, SavingGuard};
    use aiw_core::api::InferenceProfile;
    use aiw_runtimes::{ChatBackend, ChatDelta, ChatRequest, DeltaStream, ScriptedBackend, TokenUsage};
    use async_trait::async_trait;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct CountingSlowBackend {
        reply: String,
        delay: Duration,
        in_flight: Arc<AtomicUsize>,
        max_in_flight: Arc<AtomicUsize>,
    }

    #[async_trait]
    impl ChatBackend for CountingSlowBackend {
        async fn chat(&self, _req: ChatRequest, _cancel: CancellationToken) -> Result<DeltaStream> {
            let cur = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
            self.max_in_flight.fetch_max(cur, Ordering::SeqCst);
            let reply = self.reply.clone();
            let delay = self.delay;
            let in_flight = self.in_flight.clone();
            tokio::time::sleep(delay).await;
            in_flight.fetch_sub(1, Ordering::SeqCst);
            let items = vec![
                Ok(ChatDelta::Text(reply)),
                Ok(ChatDelta::Usage(TokenUsage { prompt_tokens: 12, completion_tokens: 24, tokens_per_s: Some(48.5), ttft_ms: Some(120) })),
                Ok(ChatDelta::Done { finish_reason: Some("stop".into()) }),
            ];
            Ok(Box::pin(futures::stream::iter(items)))
        }

        async fn list_models(&self) -> Result<Vec<String>> {
            Ok(vec!["qwen-14b-q4".into(), "qwen-14b-q8".into()])
        }
    }

    async fn test_engine() -> (Engine, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let e = Engine::new(EngineOptions {
            data_dir: Some(dir.path().join("data")),
            workspace_root: Some(dir.path().join("ws")),
            offline: true,
            ..Default::default()
        })
        .await
        .unwrap();
        (e, dir)
    }

    fn save_profile(e: &Engine, id: &str, name: &str, runtime_id: &str, model: &str) {
        e.save_profile(InferenceProfile {
            id: id.into(),
            name: name.into(),
            description: None,
            runtime_id: runtime_id.into(),
            model: model.into(),
            params: Default::default(),
        })
        .unwrap();
    }

    /// Waits until the group is over and the session is free again: its registration goes away just after the status.
    async fn wait_compare_done(e: &Engine, sid: &str, gid: &str) -> CompareGroup {
        for _ in 0..200 {
            let g = e.0.store.compare_group(sid, gid).unwrap();
            if g.status != "running" && e.active_compare_for_session(sid).is_none() {
                return g;
            }
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
        panic!("compare group {gid} did not finish in time");
    }

    #[tokio::test]
    async fn shared_local_runtime_serializes_while_distinct_runtimes_run_in_parallel() {
        let (e, _dir) = test_engine().await;
        let in_flight_shared = Arc::new(AtomicUsize::new(0));
        let max_shared = Arc::new(AtomicUsize::new(0));
        e.register_native_runtime(
            "llama-embedded",
            Arc::new(CountingSlowBackend {
                reply: "Risposta locale".into(),
                delay: Duration::from_millis(80),
                in_flight: in_flight_shared.clone(),
                max_in_flight: max_shared.clone(),
            }),
        );
        save_profile(&e, "local_a", "Local A", "llama-embedded", "qwen-14b-q4");
        save_profile(&e, "local_b", "Local B", "llama-embedded", "qwen-14b-q8");
        let s = e.create_session("operator", Some("Compare serial".into())).unwrap();

        let group = e
            .start_compare(&s.id, "Confronta due quant".into(), vec!["local_a".into(), "local_b".into()], None, None, vec![], None, vec![])
            .await
            .unwrap();
        assert_eq!(group.candidates.len(), 2);
        assert_eq!(group.candidates[0].status, "running");
        assert_eq!(group.candidates[1].status, "queued");

        // While a compare turn is running, a standard run on the same session is rejected with Conflict.
        let conflict = e.start_run(&s.id, "Altro messaggio".into()).await;
        assert!(matches!(conflict, Err(Error::Conflict(_))), "expected conflict during active compare: {conflict:?}");

        let finished = wait_compare_done(&e, &s.id, &group.id).await;
        assert_eq!(finished.status, "completed");
        assert_eq!(max_shared.load(Ordering::SeqCst), 1, "shared local runtime must serialize to avoid GPU OOM");
        assert!(finished.candidates.iter().all(|c| c.status == "succeeded" && c.content == "Risposta locale"));
        assert!(finished.candidates[0].stats.as_ref().and_then(|s| s.tokens_per_s).is_some());
    }

    #[tokio::test]
    async fn select_promotes_winner_and_archives_siblings_into_turn_versions() {
        let (e, _dir) = test_engine().await;
        e.register_native_runtime(
            "llama-embedded",
            Arc::new(ScriptedBackend::new(vec![ScriptedBackend::text_turn("Risposta dal modello A")])),
        );
        e.register_native_runtime("ollama", Arc::new(ScriptedBackend::new(vec![ScriptedBackend::text_turn("Risposta dal modello B")])));
        save_profile(&e, "prof_a", "Modello A", "llama-embedded", "model-a");
        save_profile(&e, "prof_b", "Modello B", "ollama", "model-b");
        let s = e.create_session("operator", Some("Compare select".into())).unwrap();

        let group = e
            .start_compare(&s.id, "Quale risponde meglio?".into(), vec!["prof_a".into(), "prof_b".into()], None, None, vec![], None, vec![])
            .await
            .unwrap();
        let finished = wait_compare_done(&e, &s.id, &group.id).await;
        assert_eq!(finished.candidates.len(), 2);

        // Before selection, only the user message is in linear history.
        let before_msgs = e.messages(&s.id).unwrap();
        assert_eq!(before_msgs.len(), 1);
        assert_eq!(before_msgs[0].role, "user");

        // Promote candidate B.
        let res = e.select_compare_candidate(&s.id, &group.id, &finished.candidates[1].id).await.unwrap();
        assert_eq!(res.group.status, "selected");
        assert_eq!(res.message.content, "Risposta dal modello B");
        assert_eq!(res.versions.total, 2);
        assert_eq!(res.versions.active_index, 2);

        let after_msgs = e.messages(&s.id).unwrap();
        assert_eq!(after_msgs.len(), 2);
        assert_eq!(after_msgs[1].content, "Risposta dal modello B");

        // Switching to version 1 restores sibling A.
        let v1_id = res.versions.versions[0].id.clone();
        let switched = e.activate_message_version(&s.id, &after_msgs[1].id, &v1_id).unwrap();
        assert_eq!(switched.active_index, 1);
        let switched_msgs = e.messages(&s.id).unwrap();
        assert_eq!(switched_msgs[1].content, "Risposta dal modello A");
    }

    #[tokio::test]
    async fn merge_synthesizes_combined_reply_and_preserves_siblings() {
        let (e, _dir) = test_engine().await;
        e.register_native_runtime(
            "llama-embedded",
            Arc::new(ScriptedBackend::new(vec![
                ScriptedBackend::text_turn("Dettaglio A"),
                ScriptedBackend::text_turn("Sintesi combinata A + B"),
            ])),
        );
        e.register_native_runtime("ollama", Arc::new(ScriptedBackend::new(vec![ScriptedBackend::text_turn("Dettaglio B")])));
        save_profile(&e, "prof_a", "Modello A", "llama-embedded", "model-a");
        save_profile(&e, "prof_b", "Modello B", "ollama", "model-b");
        let s = e.create_session("operator", Some("Compare merge".into())).unwrap();
        e.set_session_profile(&s.id, Some("prof_a")).unwrap();

        let group = e
            .start_compare(&s.id, "Unisci le risposte".into(), vec!["prof_a".into(), "prof_b".into()], None, None, vec![], None, vec![])
            .await
            .unwrap();
        let _ = wait_compare_done(&e, &s.id, &group.id).await;

        let res = e.merge_compare_responses(&s.id, &group.id).await.unwrap();
        assert_eq!(res.group.status, "merged");
        assert_eq!(res.message.content, "Sintesi combinata A + B");
        assert_eq!(res.versions.total, 3, "2 sibling replies + 1 merged reply in turn_versions");
        assert_eq!(res.versions.active_index, 3);
    }

    /// Answers every request and counts the merge ones, so a refused merge can prove no model was asked.
    /// `on_merge` runs once while the merge model "answers": what a user can do to the chat in the meantime.
    #[derive(Default)]
    struct RecordingBackend {
        merge_calls: AtomicUsize,
        on_merge: std::sync::Mutex<Option<Box<dyn FnOnce() + Send>>>,
    }

    impl RecordingBackend {
        fn during_merge(&self, action: impl FnOnce() + Send + 'static) {
            *self.on_merge.lock().unwrap() = Some(Box::new(action));
        }
    }

    #[async_trait]
    impl ChatBackend for RecordingBackend {
        async fn chat(&self, req: ChatRequest, _cancel: CancellationToken) -> Result<DeltaStream> {
            if serde_json::to_string(&req.messages).unwrap_or_default().contains("Synthesize a single") {
                self.merge_calls.fetch_add(1, Ordering::SeqCst);
                let action = self.on_merge.lock().unwrap().take();
                if let Some(action) = action {
                    action();
                }
            }
            let items = vec![Ok(ChatDelta::Text("Risposta di prova".into())), Ok(ChatDelta::Done { finish_reason: Some("stop".into()) })];
            Ok(Box::pin(futures::stream::iter(items)))
        }

        async fn list_models(&self) -> Result<Vec<String>> {
            Ok(vec!["model-a".into(), "model-b".into()])
        }
    }

    /// A session with a finished, still unresolved comparison between two profiles.
    async fn unresolved_compare(e: &Engine) -> (Arc<RecordingBackend>, String, CompareGroup) {
        let backend = Arc::new(RecordingBackend::default());
        e.register_native_runtime("llama-embedded", backend.clone());
        e.register_native_runtime("ollama", backend.clone());
        save_profile(e, "prof_a", "Modello A", "llama-embedded", "model-a");
        save_profile(e, "prof_b", "Modello B", "ollama", "model-b");
        let s = e.create_session("operator", Some("Compare ordering".into())).unwrap();
        e.set_session_profile(&s.id, Some("prof_a")).unwrap();
        let group = e
            .start_compare(&s.id, "Prima domanda".into(), vec!["prof_a".into(), "prof_b".into()], None, None, vec![], None, vec![])
            .await
            .unwrap();
        let group = wait_compare_done(e, &s.id, &group.id).await;
        (backend, s.id, group)
    }

    async fn wait_run_done(e: &Engine, sid: &str) {
        for _ in 0..200 {
            if e.active_run(sid).is_none() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
        panic!("run of session {sid} did not finish in time");
    }

    fn history(e: &Engine, sid: &str) -> Vec<(String, String)> {
        e.messages(sid).unwrap().into_iter().map(|m| (m.role, m.content)).collect()
    }

    /// Both ways of resolving `group` must be refused without writing or asking anything.
    async fn assert_resolution_refused(e: &Engine, backend: &RecordingBackend, sid: &str, group: &CompareGroup) {
        let before = history(e, sid);
        let versions = e.0.store.session_turn_version_anchors(sid).unwrap();

        let selected = e.select_compare_candidate(sid, &group.id, &group.candidates[0].id).await;
        assert!(matches!(selected, Err(Error::Conflict(_))), "select must be refused, got {selected:?}; history: {:?}", history(e, sid));
        let merged = e.merge_compare_responses(sid, &group.id).await;
        assert!(matches!(merged, Err(Error::Conflict(_))), "merge must be refused, got {merged:?}; history: {:?}", history(e, sid));

        assert_eq!(history(e, sid), before);
        assert_eq!(e.0.store.session_turn_version_anchors(sid).unwrap(), versions);
        assert_eq!(e.0.store.compare_group(sid, &group.id).unwrap().status, group.status);
        assert_eq!(backend.merge_calls.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn select_is_refused_after_a_later_turn() {
        let (e, _dir) = test_engine().await;
        let (_backend, sid, group) = unresolved_compare(&e).await;
        e.start_run(&sid, "Seconda domanda".into()).await.unwrap();
        wait_run_done(&e, &sid).await;
        let before = history(&e, &sid);

        let selected = e.select_compare_candidate(&sid, &group.id, &group.candidates[0].id).await;
        assert!(matches!(selected, Err(Error::Conflict(_))), "got {selected:?}; history: {:?}", history(&e, &sid));
        assert_eq!(history(&e, &sid), before);
    }

    #[tokio::test]
    async fn merge_is_refused_after_a_later_turn() {
        let (e, _dir) = test_engine().await;
        let (backend, sid, group) = unresolved_compare(&e).await;
        e.start_run(&sid, "Seconda domanda".into()).await.unwrap();
        wait_run_done(&e, &sid).await;
        let before = history(&e, &sid);

        let merged = e.merge_compare_responses(&sid, &group.id).await;
        assert!(matches!(merged, Err(Error::Conflict(_))), "got {merged:?}; history: {:?}", history(&e, &sid));
        assert_eq!(history(&e, &sid), before);
        assert_eq!(backend.merge_calls.load(Ordering::SeqCst), 0);
    }

    /// A retry of the compare turn answers it without adding a later user message.
    #[tokio::test]
    async fn resolution_is_refused_once_the_compare_turn_has_an_answer() {
        let (e, _dir) = test_engine().await;
        let (backend, sid, group) = unresolved_compare(&e).await;
        e.retry_run(&sid, None, None, vec![], None).await.unwrap();
        wait_run_done(&e, &sid).await;
        assert_eq!(history(&e, &sid).len(), 2, "one user message and the retried answer");

        assert_resolution_refused(&e, &backend, &sid, &group).await;
    }

    /// While a retry is in flight the history still ends at the compare turn.
    #[tokio::test]
    async fn resolution_is_refused_while_a_run_is_active() {
        let (e, _dir) = test_engine().await;
        let (backend, sid, group) = unresolved_compare(&e).await;
        e.insert_test_active_run(&sid);

        assert_resolution_refused(&e, &backend, &sid, &group).await;
    }

    async fn start_two_way_compare(e: &Engine, sid: &str) -> Result<CompareGroup> {
        e.start_compare(sid, "Domanda".into(), vec!["prof_a".into(), "prof_b".into()], None, None, vec![], None, vec![]).await
    }

    fn register_two_profiles(e: &Engine) -> String {
        let backend = Arc::new(RecordingBackend::default());
        e.register_native_runtime("llama-embedded", backend.clone());
        e.register_native_runtime("ollama", backend);
        save_profile(e, "prof_a", "Modello A", "llama-embedded", "model-a");
        save_profile(e, "prof_b", "Modello B", "ollama", "model-b");
        e.create_session("operator", Some("Compare start".into())).unwrap().id
    }

    #[tokio::test]
    async fn failed_start_leaves_the_session_usable() {
        let (e, _dir) = test_engine().await;
        let sid = register_two_profiles(&e);
        let db = rusqlite::Connection::open(e.0.dirs.db_file()).unwrap();
        db.execute_batch("CREATE TRIGGER fail_start BEFORE INSERT ON compare_groups BEGIN SELECT RAISE(ABORT, 'errore di prova'); END;")
            .unwrap();

        let failed = start_two_way_compare(&e, &sid).await;
        assert!(failed.is_err(), "the injected failure must surface: {failed:?}");
        assert_eq!(e.active_compare_for_session(&sid), None, "a failed start must not stay registered");
        assert_eq!(e.active_run(&sid), None);
        assert_ne!(e.session(&sid).unwrap().last_status.as_deref(), Some("running"));

        db.execute_batch("DROP TRIGGER fail_start;").unwrap();
        let group = start_two_way_compare(&e, &sid).await.expect("the session accepts a new compare");
        wait_compare_done(&e, &sid, &group.id).await;
    }

    /// A single blocking thread kept busy holds the start at its attachment write, after registration.
    #[test]
    fn cancelled_start_leaves_the_session_usable() {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().max_blocking_threads(1).build().unwrap();
        runtime.block_on(async {
            let (e, _dir) = test_engine().await;
            let sid = register_two_profiles(&e);
            let attachment =
                aiw_core::api::AttachmentUpload { name: "nota.txt".into(), mime: "text/plain".into(), data: "cHJvdmE=".into() };

            let (release, held) = std::sync::mpsc::channel::<()>();
            let blocker = tokio::task::spawn_blocking(move || held.recv());
            {
                let start = std::pin::pin!(e.start_compare(
                    &sid,
                    "Domanda".into(),
                    vec!["prof_a".into(), "prof_b".into()],
                    None,
                    None,
                    vec![attachment],
                    None,
                    vec![],
                ));
                assert!(futures::poll!(start).is_pending(), "the start must still be in progress");
                assert!(e.active_compare_for_session(&sid).is_some(), "cancellation must hit a registered compare");
            } // the start future is dropped here, as when the client goes away
            drop(release);
            let _ = blocker.await;

            assert_eq!(e.active_compare_for_session(&sid), None, "a cancelled start must not stay registered");
            assert_eq!(e.active_run(&sid), None);
            assert!(e.messages(&sid).unwrap().is_empty());
            let group = start_two_way_compare(&e, &sid).await.expect("the session accepts a new compare");
            wait_compare_done(&e, &sid, &group.id).await;
        });
    }

    /// Renames, pins, archives and labels a chat, as a user can do while a compare is working on it.
    fn change_chat(e: &Engine, sid: &str) {
        e.0.store.rename_session(sid, "Titolo scelto a mano").unwrap();
        e.0.store.set_session_pinned(sid, Some("2026-01-02T03:04:05Z")).unwrap();
        e.0.store.set_session_archived(sid, Some("2026-01-03T03:04:05Z")).unwrap();
        e.0.store.set_session_topic(sid, Some("argomento scelto")).unwrap();
    }

    fn assert_chat_changes_kept(e: &Engine, sid: &str) {
        let s = e.0.store.session(sid).unwrap();
        assert_eq!(
            (s.title.as_str(), s.pinned_at.as_deref(), s.archived_at.as_deref(), s.topic.as_deref()),
            ("Titolo scelto a mano", Some("2026-01-02T03:04:05Z"), Some("2026-01-03T03:04:05Z"), Some("argomento scelto")),
        );
    }

    /// Every row a comparison can touch, to prove that a refused resolution wrote nothing.
    fn chat_rows(e: &Engine) -> Vec<String> {
        let db = rusqlite::Connection::open(e.0.dirs.db_file()).unwrap();
        let mut out = Vec::new();
        for table in ["sessions", "messages", "turn_versions", "compare_groups", "compare_candidates"] {
            let mut st = db.prepare(&format!("SELECT * FROM {table} ORDER BY rowid")).unwrap();
            let columns = st.column_count();
            let mut rows = st.query([]).unwrap();
            while let Some(row) = rows.next().unwrap() {
                let values: Vec<rusqlite::types::Value> = (0..columns).map(|i| row.get(i).unwrap()).collect();
                out.push(format!("{table}: {values:?}"));
            }
        }
        out
    }

    #[tokio::test]
    async fn merge_keeps_chat_changes_made_while_the_model_answers() {
        let (e, _dir) = test_engine().await;
        let (backend, sid, group) = unresolved_compare(&e).await;
        let (engine, chat) = (e.clone(), sid.clone());
        backend.during_merge(move || change_chat(&engine, &chat));

        e.merge_compare_responses(&sid, &group.id).await.unwrap();

        assert_chat_changes_kept(&e, &sid);
        assert_eq!(e.session(&sid).unwrap().last_status.as_deref(), Some("succeeded"));
    }

    /// The single blocking thread is kept busy, so the start waits at its attachment write while the chat changes.
    #[test]
    fn start_keeps_chat_changes_made_while_it_prepares() {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().max_blocking_threads(1).build().unwrap();
        runtime.block_on(async {
            let (e, _dir) = test_engine().await;
            register_two_profiles(&e);
            let sid = e.create_session("operator", None).unwrap().id;
            let attachment =
                aiw_core::api::AttachmentUpload { name: "nota.txt".into(), mime: "text/plain".into(), data: "cHJvdmE=".into() };

            let (release, held) = std::sync::mpsc::channel::<()>();
            let blocker = tokio::task::spawn_blocking(move || held.recv());
            let mut start = std::pin::pin!(e.start_compare(
                &sid,
                "Domanda".into(),
                vec!["prof_a".into(), "prof_b".into()],
                None,
                None,
                vec![attachment],
                None,
                vec![],
            ));
            assert!(futures::poll!(start.as_mut()).is_pending(), "the start must still be in progress");
            change_chat(&e, &sid);
            release.send(()).unwrap();
            blocker.await.unwrap().unwrap();
            let group = start.await.unwrap();

            assert_chat_changes_kept(&e, &sid);
            wait_compare_done(&e, &sid, &group.id).await;
        });
    }

    async fn wait_status_settled(e: &Engine, sid: &str) {
        for _ in 0..400 {
            if e.session(sid).unwrap().last_status.as_deref() != Some("running") {
                return;
            }
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
        panic!("session {sid} is still marked as running");
    }

    /// An insert-or-update of the chat row would bring back a chat deleted meanwhile and undo renames: no step
    /// of a comparison may write it. The trigger records every such attempt, even the ones that end as updates.
    #[tokio::test]
    async fn no_step_of_a_compare_inserts_the_chat_row_again() {
        let (e, _dir) = test_engine().await;
        let selected_chat = register_two_profiles(&e);
        let merged_chat = e.create_session("operator", None).unwrap().id;
        e.set_session_profile(&merged_chat, Some("prof_a")).unwrap();
        let failing_chat = e.create_session("operator", None).unwrap().id;
        let db = rusqlite::Connection::open(e.0.dirs.db_file()).unwrap();
        db.execute_batch(
            "CREATE TABLE chat_writes (step TEXT);
             CREATE TABLE step (name TEXT);
             INSERT INTO step VALUES ('avvio e chiusura');
             CREATE TRIGGER chat_insert BEFORE INSERT ON sessions BEGIN INSERT INTO chat_writes SELECT name FROM step; END;",
        )
        .unwrap();
        let step = |name: &str| db.execute("UPDATE step SET name = ?1", [name]).unwrap();

        let group = start_two_way_compare(&e, &selected_chat).await.unwrap();
        let group = wait_compare_done(&e, &selected_chat, &group.id).await;
        wait_status_settled(&e, &selected_chat).await;
        step("scelta");
        e.select_compare_candidate(&selected_chat, &group.id, &group.candidates[0].id).await.unwrap();

        step("avvio e chiusura");
        let group = start_two_way_compare(&e, &merged_chat).await.unwrap();
        wait_compare_done(&e, &merged_chat, &group.id).await;
        wait_status_settled(&e, &merged_chat).await;
        assert_eq!(e.session(&merged_chat).unwrap().title, "Domanda", "the automatic title is still set");
        step("fusione");
        e.merge_compare_responses(&merged_chat, &group.id).await.unwrap();

        step("errore di avvio");
        db.execute_batch("CREATE TRIGGER fail_start BEFORE INSERT ON compare_groups BEGIN SELECT RAISE(ABORT, 'errore di prova'); END;")
            .unwrap();
        start_two_way_compare(&e, &failing_chat).await.unwrap_err();
        assert_eq!(e.session(&failing_chat).unwrap().last_status.as_deref(), Some("failed"));

        let mut st = db.prepare("SELECT step FROM chat_writes").unwrap();
        let writes: Vec<String> = st.query_map([], |r| r.get(0)).unwrap().map(|r| r.unwrap()).collect();
        assert_eq!(writes, Vec::<String>::new());
    }

    /// "Dividi chat" moves the compare message away while the merge model is still answering.
    #[tokio::test]
    async fn merge_writes_nothing_once_the_compare_message_left_the_chat() {
        let (e, _dir) = test_engine().await;
        let (backend, sid, group) = unresolved_compare(&e).await;
        let after_split = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (engine, chat, anchor, rows) = (e.clone(), sid.clone(), group.anchor_message_id.clone(), after_split.clone());
        backend.during_merge(move || {
            engine.0.store.remove_messages_from(&chat, &anchor).unwrap();
            *rows.lock().unwrap() = chat_rows(&engine);
        });

        let merged = e.merge_compare_responses(&sid, &group.id).await;

        assert!(
            matches!(&merged, Err(Error::Conflict(m)) if m.contains("non è più in questa chat")),
            "a clear refusal is expected, got {merged:?}"
        );
        assert_eq!(chat_rows(&e), *after_split.lock().unwrap());
    }

    #[tokio::test]
    async fn a_resolution_that_cannot_be_saved_whole_leaves_no_trace() {
        let (e, _dir) = test_engine().await;
        let (_backend, sid, group) = unresolved_compare(&e).await;
        let db = rusqlite::Connection::open(e.0.dirs.db_file()).unwrap();
        db.execute_batch(
            "CREATE TRIGGER fail_resolution BEFORE UPDATE ON compare_groups WHEN NEW.status IN ('selected', 'merged')
             BEGIN SELECT RAISE(ABORT, 'errore di prova'); END;",
        )
        .unwrap();
        let before = chat_rows(&e);

        e.select_compare_candidate(&sid, &group.id, &group.candidates[0].id).await.unwrap_err();
        assert_eq!(chat_rows(&e), before, "after a failed choice");
        e.merge_compare_responses(&sid, &group.id).await.unwrap_err();
        assert_eq!(chat_rows(&e), before, "after a failed merge");

        db.execute_batch("DROP TRIGGER fail_resolution;").unwrap();
        e.merge_compare_responses(&sid, &group.id).await.expect("the comparison can still be resolved");
    }

    /// The end of a comparison is written after its models stop, possibly once the user has already chosen:
    /// it must not then put its own outcome over the chat's.
    #[tokio::test]
    async fn the_late_end_of_a_compare_leaves_a_resolved_chat_alone() {
        let (e, _dir) = test_engine().await;
        let (_backend, sid, group) = unresolved_compare(&e).await;
        e.select_compare_candidate(&sid, &group.id, &group.candidates[0].id).await.unwrap();
        // The chat has moved on since, with a new run.
        e.0.store.set_session_status(&sid, "running", &now_rfc3339()).unwrap();

        e.0.store.finish_compare_group(&sid, &group.id, "cancelled", "cancelled", &now_rfc3339()).unwrap();

        assert_eq!(e.session(&sid).unwrap().last_status.as_deref(), Some("running"));
        assert_eq!(e.0.store.compare_group(&sid, &group.id).unwrap().status, "selected");
    }

    /// The end event of a run reaches the client before its answer is in the history. A long reply makes
    /// the save slow enough to be caught by a choice or a merge sent right on that event.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn resolving_right_on_the_end_of_a_run_waits_for_its_answer() {
        for merge in [false, true] {
            let (e, _dir) = test_engine().await;
            let (_backend, sid, group) = unresolved_compare(&e).await;
            let mut reply = vec![ChatDelta::Text("parola ".into()); 4000];
            reply.push(ChatDelta::Done { finish_reason: Some("stop".into()) });
            e.register_native_runtime("llama-embedded", Arc::new(ScriptedBackend::new(vec![reply])));

            let mut events = e.subscribe();
            let run = e.retry_run(&sid, None, None, vec![], None).await.unwrap();
            loop {
                match events.recv().await {
                    Ok(msg) if msg.run_id == run && msg.event.event.is_terminal() => break,
                    Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                    Err(other) => panic!("event stream closed: {other}"),
                }
            }
            let resolved = if merge {
                e.merge_compare_responses(&sid, &group.id).await.map(|_| ())
            } else {
                e.select_compare_candidate(&sid, &group.id, &group.candidates[0].id).await.map(|_| ())
            };

            assert!(matches!(resolved, Err(Error::Conflict(_))), "merge={merge}: got {resolved:?}");
            let roles: Vec<String> = history(&e, &sid).into_iter().map(|(role, _)| role).collect();
            assert_eq!(roles, ["user", "assistant"], "merge={merge}: one answer only");
        }
    }

    /// Never answers: records that it was asked and that its cancellation arrived.
    #[derive(Default)]
    struct WaitsForCancel {
        asked: AtomicUsize,
        cancelled: Arc<AtomicUsize>,
    }

    #[async_trait]
    impl ChatBackend for WaitsForCancel {
        async fn chat(&self, _req: ChatRequest, cancel: CancellationToken) -> Result<DeltaStream> {
            // A task of its own: the runner may drop this call as soon as it sees the cancellation.
            let (watched, cancelled) = (cancel.clone(), self.cancelled.clone());
            tokio::spawn(async move {
                watched.cancelled().await;
                cancelled.fetch_add(1, Ordering::SeqCst);
            });
            self.asked.fetch_add(1, Ordering::SeqCst);
            cancel.cancelled().await;
            Err(Error::Cancelled)
        }

        async fn list_models(&self) -> Result<Vec<String>> {
            Ok(vec!["model-a".into(), "model-b".into()])
        }
    }

    /// Generous: only there so that a broken implementation fails instead of hanging.
    async fn wait_count(counter: &AtomicUsize, expected: usize, what: &str) {
        for _ in 0..1000 {
            if counter.load(Ordering::SeqCst) >= expected {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("{what}: {} of {expected}", counter.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn a_resolution_waits_for_a_run_that_is_saving_and_no_longer() {
        let (e, _dir) = test_engine().await;
        let (_backend, sid, group) = unresolved_compare(&e).await;

        let saving = SavingGuard::new(e.clone(), "run_in_salvataggio".into(), &sid);
        let (engine, chat, gid, candidate) = (e.clone(), sid.clone(), group.id.clone(), group.candidates[0].id.clone());
        let choice = tokio::spawn(async move { engine.select_compare_candidate(&chat, &gid, &candidate).await });
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!choice.is_finished(), "the choice waits for the answer being saved");
        assert_eq!(e.active_compare_for_session(&sid), None, "nothing is reserved while waiting");

        // A save that never ends is given up on, without touching the chat.
        let before = chat_rows(&e);
        let refused = choice.await.unwrap();
        assert!(matches!(&refused, Err(Error::Conflict(m)) if m.contains("si sta ancora salvando")), "got {refused:?}");
        assert_eq!(chat_rows(&e), before);

        drop(saving);
        e.select_compare_candidate(&sid, &group.id, &group.candidates[0].id).await.unwrap();
    }

    #[tokio::test]
    async fn the_saving_mark_is_released_by_a_panic_and_by_an_aborted_task() {
        let (e, _dir) = test_engine().await;
        let engine = e.clone();
        let panicked = tokio::spawn(async move {
            let _saving = SavingGuard::new(engine, "run_a".into(), "ses_a");
            panic!("errore di prova");
        });
        assert!(panicked.await.unwrap_err().is_panic());
        assert!(!e.is_saving_a_run("ses_a"));

        let saving = SavingGuard::new(e.clone(), "run_b".into(), "ses_b");
        let aborted = tokio::spawn(async move {
            let _saving = saving;
            std::future::pending::<()>().await;
        });
        tokio::task::yield_now().await;
        assert!(e.is_saving_a_run("ses_b"));
        aborted.abort();
        assert!(aborted.await.unwrap_err().is_cancelled());
        assert!(!e.is_saving_a_run("ses_b"));
    }

    #[tokio::test]
    async fn deleting_the_chat_stops_every_model_of_a_running_compare() {
        let (e, _dir) = test_engine().await;
        let sid = register_two_profiles(&e);
        let backend = Arc::new(WaitsForCancel::default());
        e.register_native_runtime("llama-embedded", backend.clone());
        e.register_native_runtime("ollama", backend.clone());
        start_two_way_compare(&e, &sid).await.unwrap();
        wait_count(&backend.asked, 2, "models asked").await;

        e.delete_session(&sid).unwrap();

        wait_count(&backend.cancelled, 2, "model calls stopped").await;
    }

    /// Minimal valid 1x1 PNG bytes for image attachment tests.
    const PNG_1X1: &[u8] = &[
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00,
        0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x0a, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63,
        0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0d, 0x0a, 0x2d, 0xb4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60,
        0x82,
    ];

    struct CapturingBackend {
        reply: String,
        requests: Arc<std::sync::Mutex<Vec<ChatRequest>>>,
    }

    #[async_trait]
    impl ChatBackend for CapturingBackend {
        async fn chat(&self, req: ChatRequest, _cancel: CancellationToken) -> Result<DeltaStream> {
            self.requests.lock().unwrap().push(req);
            let items = vec![Ok(ChatDelta::Text(self.reply.clone())), Ok(ChatDelta::Done { finish_reason: Some("stop".into()) })];
            Ok(Box::pin(futures::stream::iter(items)))
        }

        async fn list_models(&self) -> Result<Vec<String>> {
            Ok(vec!["gpt-4o-mini".into(), "claude-3-5-sonnet".into()])
        }
    }

    async fn wait_for_approval(e: &Engine, tool: &str) -> aiw_core::api::ApprovalRequest {
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if let Some(a) = e.approvals().into_iter().find(|a| a.tool == tool) {
                    return a;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("expected pending `{tool}` approval"))
    }

    #[tokio::test]
    async fn classify_compare_routing_uses_effective_per_runtime_privacy_mode() {
        let (e, _dir) = test_engine().await;
        assert_eq!(e.classify_compare_routing("llama-embedded"), "local");
        // Default global privacy.cloud_masking_mode = "mask" -> external remote runtime is cloud_masked.
        assert_eq!(e.classify_compare_routing("remote-openai"), "cloud_masked");
        // aiw-peer manifest defaults privacy_mode = "off" -> must be "cloud", never "cloud_masked".
        assert_eq!(e.classify_compare_routing("aiw-peer"), "cloud");

        // Per-runtime override privacy_mode = "off" on remote-openai -> "cloud" even when global is "mask".
        e.update_runtime_settings("remote-openai", serde_json::from_value(json!({"privacy_mode": "off"})).unwrap()).unwrap();
        assert_eq!(e.classify_compare_routing("remote-openai"), "cloud");

        // Explicit per-runtime override privacy_mode = "mask" on aiw-peer -> "cloud_masked".
        e.update_runtime_settings("aiw-peer", serde_json::from_value(json!({"privacy_mode": "mask"})).unwrap()).unwrap();
        assert_eq!(e.classify_compare_routing("aiw-peer"), "cloud_masked");
    }

    #[tokio::test]
    async fn compare_and_merge_under_hybrid_ask_prompt_and_reuse_session_approval() {
        let (e, _dir) = test_engine().await;
        e.set_config("global", "routing.mode", json!("hybrid_ask")).unwrap();
        e.set_config("global", "privacy.allow_cloud_models", json!(true)).unwrap();
        e.register_native_runtime(
            "llama-embedded",
            Arc::new(ScriptedBackend::new(vec![
                ScriptedBackend::text_turn("Risposta locale 1"),
                ScriptedBackend::text_turn("Risposta locale 2"),
            ])),
        );
        e.register_native_runtime(
            "remote-openai",
            Arc::new(ScriptedBackend::new(vec![
                ScriptedBackend::text_turn("Risposta cloud 1"),
                ScriptedBackend::text_turn("Sintesi cloud unita"),
                ScriptedBackend::text_turn("Risposta cloud 2"),
            ])),
        );
        save_profile(&e, "prof_local", "Locale", "llama-embedded", "qwen-7b");
        save_profile(&e, "prof_cloud", "Cloud", "remote-openai", "gpt-4o-mini");

        let s = e.create_session("operator", Some("Hybrid ask compare".into())).unwrap();
        e.set_session_profile(&s.id, Some("prof_cloud")).unwrap();

        let group = e
            .start_compare(
                &s.id,
                "Confronta locale e cloud".into(),
                vec!["prof_local".into(), "prof_cloud".into()],
                None,
                None,
                vec![],
                None,
                vec![],
            )
            .await
            .unwrap();
        assert_eq!(group.candidates[0].routing, "local");
        assert_eq!(group.candidates[1].routing, "cloud_masked");

        // Cloud slot prompts for cloud_escalation; approving with remember=true unlocks this slot and future turns.
        let req = wait_for_approval(&e, "cloud_escalation").await;
        e.respond_approval_as(&req.id, true, true, true).unwrap();

        let finished = wait_compare_done(&e, &s.id, &group.id).await;
        assert_eq!(finished.status, "completed");
        assert_eq!(finished.candidates[0].status, "succeeded");
        assert_eq!(finished.candidates[1].status, "succeeded");
        assert_eq!(finished.candidates[1].content, "Risposta cloud 1");

        // Merge with the cloud profile reuses session-level cloud_escalation without prompting again.
        let merged = e.merge_compare_responses(&s.id, &group.id).await.unwrap();
        assert_eq!(merged.group.status, "merged");
        assert_eq!(merged.message.content, "Sintesi cloud unita");
        assert!(e.approvals().is_empty());

        // Follow-up compare in the same session also reuses session approval without prompting.
        let group2 = e
            .start_compare(
                &s.id,
                "Secondo confronto".into(),
                vec!["prof_local".into(), "prof_cloud".into()],
                None,
                None,
                vec![],
                None,
                vec![],
            )
            .await
            .unwrap();
        let finished2 = wait_compare_done(&e, &s.id, &group2.id).await;
        assert!(finished2.candidates.iter().all(|c| c.status == "succeeded"));
        assert!(e.approvals().is_empty());
    }

    /// The page may give up waiting (a timeout, a reload) while the user still has to approve the remote model.
    #[tokio::test]
    async fn a_merge_goes_on_when_its_caller_stops_waiting() {
        let (e, _dir) = test_engine().await;
        let (_backend, sid, group) = unresolved_compare(&e).await;
        e.set_config("global", "routing.mode", json!("hybrid_ask")).unwrap();
        e.set_config("global", "privacy.allow_cloud_models", json!(true)).unwrap();
        e.register_native_runtime(
            "remote-openai",
            Arc::new(ScriptedBackend::new(vec![ScriptedBackend::text_turn("Sintesi arrivata dopo")])),
        );
        save_profile(&e, "prof_cloud", "Cloud", "remote-openai", "gpt-4o-mini");
        e.set_session_profile(&sid, Some("prof_cloud")).unwrap();

        let caller = tokio::spawn({
            let (e, sid, gid) = (e.clone(), sid.clone(), group.id.clone());
            async move { e.merge_compare_responses(&sid, &gid).await }
        });
        let req = wait_for_approval(&e, "cloud_escalation").await;
        caller.abort();
        assert!(caller.await.unwrap_err().is_cancelled());

        e.respond_approval_as(&req.id, true, false, true).expect("the request is still open");
        for _ in 0..200 {
            if e.0.store.compare_group(&sid, &group.id).unwrap().status == "merged" {
                break;
            }
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
        assert_eq!(history(&e, &sid).last().unwrap().1, "Sintesi arrivata dopo");
        let runs = e.0.store.session_runs(&sid).unwrap();
        assert!(runs.iter().all(|r| r.status != "running"), "no run is left open");
    }

    #[tokio::test]
    async fn a_compare_interrupted_by_a_restart_is_closed() {
        let (e, _dir) = test_engine().await;
        let (_backend, sid, group) = unresolved_compare(&e).await;
        let db = rusqlite::Connection::open(e.0.dirs.db_file()).unwrap();
        db.execute("UPDATE compare_groups SET status='running'", []).unwrap();
        db.execute("UPDATE compare_candidates SET status='queued', content='', finished_at=NULL WHERE slot_index=1", []).unwrap();

        e.0.store.fail_interrupted_runs().unwrap();

        let after = e.0.store.compare_group(&sid, &group.id).unwrap();
        assert_eq!(after.status, "completed");
        assert_eq!(after.candidates[0].status, "succeeded", "a finished answer stays usable");
        assert_eq!(after.candidates[1].status, "failed");
        assert!(after.candidates[1].finished_at.is_some());
        e.select_compare_candidate(&sid, &group.id, &group.candidates[0].id).await.unwrap();
    }

    #[tokio::test]
    async fn image_consent_is_never_remembered_for_the_whole_session_and_gates_go_with_the_chat() {
        let (e, _dir) = test_engine().await;
        let s = e.create_session("operator", Some("Consenso immagini".into())).unwrap();
        let waiting = tokio::spawn({
            let (e, sid) = (e.clone(), s.id.clone());
            async move {
                let req = aiw_core::api::ApprovalRequest {
                    id: new_id("apr"),
                    run_id: new_id("run"),
                    tool: "cloud_image_consent".into(),
                    args: json!({}),
                    reason: "una immagine".into(),
                    risk: "medium".into(),
                };
                e.wait_approval(req, Some(sid)).await
            }
        });
        let req = wait_for_approval(&e, "cloud_image_consent").await;
        e.respond_approval_as(&req.id, true, true, true).unwrap();
        assert!(waiting.await.unwrap(), "this image is allowed");
        assert!(!e.session_allow(&s.id).lock().unwrap().contains("cloud_image_consent"), "the next one must be asked about");

        e.session_approval_gate(&s.id, "cloud_image_consent");
        e.session_approval_gate(&s.id, "cloud_escalation");
        e.delete_session(&s.id).unwrap();
        assert!(e.0.session_approval_gates.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn parallel_cloud_compare_deduplicates_cloud_escalation_prompts() {
        let (e, _dir) = test_engine().await;
        e.set_config("global", "routing.mode", json!("hybrid_ask")).unwrap();
        e.set_config("global", "privacy.allow_cloud_models", json!(true)).unwrap();
        e.register_native_runtime("remote-openai", Arc::new(ScriptedBackend::new(vec![ScriptedBackend::text_turn("OpenAI reply")])));
        e.register_native_runtime("aiw-peer", Arc::new(ScriptedBackend::new(vec![ScriptedBackend::text_turn("Peer reply")])));
        save_profile(&e, "prof_oai", "OpenAI", "remote-openai", "gpt-4o-mini");
        save_profile(&e, "prof_peer", "Peer", "aiw-peer", "llama3-70b");

        let s = e.create_session("operator", Some("Parallel cloud compare".into())).unwrap();
        let group = e
            .start_compare(
                &s.id,
                "Confronta due cloud".into(),
                vec!["prof_oai".into(), "prof_peer".into()],
                None,
                None,
                vec![],
                None,
                vec![],
            )
            .await
            .unwrap();

        let req = wait_for_approval(&e, "cloud_escalation").await;
        // Wait briefly to confirm the second parallel slot does not enqueue a duplicate approval card.
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert_eq!(e.approvals().len(), 1, "parallel cloud slots must not create duplicate approval prompts");

        // Granting session-wide allow resolves both slots without any second prompt.
        e.respond_approval_as(&req.id, true, true, true).unwrap();
        let finished = wait_compare_done(&e, &s.id, &group.id).await;
        assert_eq!(finished.candidates[0].status, "succeeded");
        assert_eq!(finished.candidates[1].status, "succeeded");
        assert!(e.approvals().is_empty());
    }

    #[tokio::test]
    async fn cloud_image_consent_prompts_in_compare_allowing_or_stripping_images() {
        let (e, _dir) = test_engine().await;
        e.set_config("global", "routing.mode", json!("hybrid_auto")).unwrap();
        e.set_config("global", "privacy.allow_cloud_models", json!(true)).unwrap();
        e.set_config("global", "privacy.cloud_image_policy", json!("ask")).unwrap();

        let captured = Arc::new(std::sync::Mutex::new(Vec::new()));
        e.register_native_runtime(
            "llama-embedded",
            Arc::new(ScriptedBackend::new(vec![ScriptedBackend::text_turn("Locale 1"), ScriptedBackend::text_turn("Locale 2")])),
        );
        e.register_native_runtime("remote-openai", Arc::new(CapturingBackend { reply: "Cloud img".into(), requests: captured.clone() }));
        save_profile(&e, "prof_local", "Locale", "llama-embedded", "qwen-7b");
        save_profile(&e, "prof_cloud", "Cloud", "remote-openai", "gpt-4o-mini");

        let img = || AttachmentUpload {
            name: "shot.png".into(),
            mime: "image/png".into(),
            data: base64::Engine::encode(&base64::engine::general_purpose::STANDARD, PNG_1X1),
        };
        let has_image = |req: &ChatRequest| {
            req.messages.iter().any(|m| {
                matches!(&m.content, Some(aiw_runtimes::MsgContent::Parts(parts)) if parts.iter().any(|p| matches!(p, aiw_runtimes::ContentPart::ImageUrl { .. })))
            })
        };

        // 1. Allow image -> image reaches the cloud backend.
        let s1 = e.create_session("operator", Some("Img allow".into())).unwrap();
        let g1 = e
            .start_compare(
                &s1.id,
                "Descrivi immagine".into(),
                vec!["prof_local".into(), "prof_cloud".into()],
                None,
                None,
                vec![img()],
                None,
                vec![],
            )
            .await
            .unwrap();
        let req1 = wait_for_approval(&e, "cloud_image_consent").await;
        e.respond_approval_as(&req1.id, true, false, true).unwrap();
        let done1 = wait_compare_done(&e, &s1.id, &g1.id).await;
        assert!(done1.candidates.iter().all(|c| c.status == "succeeded"));
        let sent1 = captured.lock().unwrap().pop().expect("cloud request recorded");
        assert!(has_image(&sent1), "image must be sent when cloud_image_consent is allowed");

        // 2. Deny image -> image is stripped before reaching the cloud backend.
        let s2 = e.create_session("operator", Some("Img deny".into())).unwrap();
        let g2 = e
            .start_compare(
                &s2.id,
                "Descrivi immagine".into(),
                vec!["prof_local".into(), "prof_cloud".into()],
                None,
                None,
                vec![img()],
                None,
                vec![],
            )
            .await
            .unwrap();
        let req2 = wait_for_approval(&e, "cloud_image_consent").await;
        e.respond_approval_as(&req2.id, false, false, true).unwrap();
        let done2 = wait_compare_done(&e, &s2.id, &g2.id).await;
        assert!(done2.candidates.iter().all(|c| c.status == "succeeded"));
        let sent2 = captured.lock().unwrap().pop().expect("cloud request recorded");
        assert!(!has_image(&sent2), "image must be stripped when cloud_image_consent is denied");
    }

    #[tokio::test]
    async fn local_only_and_cloud_disabled_block_remote_compare() {
        let (e, _dir) = test_engine().await;
        e.register_native_runtime("llama-embedded", Arc::new(ScriptedBackend::new(vec![])));
        e.register_native_runtime("remote-openai", Arc::new(ScriptedBackend::new(vec![])));
        save_profile(&e, "prof_local", "Locale", "llama-embedded", "qwen-7b");
        save_profile(&e, "prof_cloud", "Cloud", "remote-openai", "gpt-4o-mini");
        let s = e.create_session("operator", Some("Local only".into())).unwrap();

        e.set_config("global", "routing.mode", json!("local_only")).unwrap();
        e.set_config("global", "privacy.allow_cloud_models", json!(true)).unwrap();
        let err1 = e
            .start_compare(&s.id, "Ciao".into(), vec!["prof_local".into(), "prof_cloud".into()], None, None, vec![], None, vec![])
            .await
            .unwrap_err();
        assert_eq!(err1.code(), Some("cloud_egress_blocked"), "local_only must block remote compare: {err1:?}");

        e.set_config("global", "routing.mode", json!("hybrid_ask")).unwrap();
        e.set_config("global", "privacy.allow_cloud_models", json!(false)).unwrap();
        let err2 = e
            .start_compare(&s.id, "Ciao".into(), vec!["prof_local".into(), "prof_cloud".into()], None, None, vec![], None, vec![])
            .await
            .unwrap_err();
        assert_eq!(err2.code(), Some("cloud_egress_blocked"), "allow_cloud_models=false must block remote compare: {err2:?}");
    }

    #[tokio::test]
    async fn selecting_candidate_cancels_pending_sibling_cloud_approval() {
        let (e, _dir) = test_engine().await;
        e.set_config("global", "routing.mode", json!("hybrid_ask")).unwrap();
        e.set_config("global", "privacy.allow_cloud_models", json!(true)).unwrap();
        e.register_native_runtime(
            "llama-embedded",
            Arc::new(ScriptedBackend::new(vec![ScriptedBackend::text_turn("Risposta locale pronta")])),
        );
        e.register_native_runtime(
            "remote-openai",
            Arc::new(ScriptedBackend::new(vec![ScriptedBackend::text_turn("Non dovrebbe arrivare")])),
        );
        save_profile(&e, "prof_local", "Locale", "llama-embedded", "qwen-7b");
        save_profile(&e, "prof_cloud", "Cloud", "remote-openai", "gpt-4o-mini");

        let s = e.create_session("operator", Some("Cancel sibling approval".into())).unwrap();
        let group = e
            .start_compare(&s.id, "Domanda".into(), vec!["prof_local".into(), "prof_cloud".into()], None, None, vec![], None, vec![])
            .await
            .unwrap();

        // Wait until the cloud slot is waiting on approval AND the local slot has persisted its reply.
        let _req = wait_for_approval(&e, "cloud_escalation").await;
        for _ in 0..100 {
            let g = e.0.store.compare_group(&s.id, &group.id).unwrap();
            if g.candidates[0].status == "succeeded" {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }

        let res = e.select_compare_candidate(&s.id, &group.id, &group.candidates[0].id).await.unwrap();
        assert_eq!(res.group.status, "selected");
        assert_eq!(res.message.content, "Risposta locale pronta");
        assert!(e.approvals().is_empty(), "selecting a candidate must withdraw pending sibling approvals");
    }

    #[tokio::test]
    async fn select_and_merge_persist_count_only_privacy_audit_messages() {
        let (e, _dir) = test_engine().await;
        e.set_config("global", "routing.mode", json!("hybrid_auto")).unwrap();
        e.set_config("global", "privacy.allow_cloud_models", json!(true)).unwrap();
        e.set_config("global", "privacy.cloud_masking_mode", json!("mask")).unwrap();

        e.register_native_runtime(
            "llama-embedded",
            Arc::new(ScriptedBackend::new(vec![ScriptedBackend::text_turn("Locale A"), ScriptedBackend::text_turn("Locale B")])),
        );
        e.register_native_runtime(
            "remote-openai",
            Arc::new(ScriptedBackend::new(vec![
                ScriptedBackend::text_turn("Cloud A"),
                ScriptedBackend::text_turn("Cloud B"),
                ScriptedBackend::text_turn("Merged Cloud"),
            ])),
        );
        save_profile(&e, "prof_local", "Locale", "llama-embedded", "qwen-7b");
        save_profile(&e, "prof_cloud", "Cloud", "remote-openai", "gpt-4o-mini");

        // 1. Select persists count-only aiw.privacy system message before the promoted reply.
        let s1 = e.create_session("operator", Some("Audit select".into())).unwrap();
        let g1 = e
            .start_compare(
                &s1.id,
                "Contatta alice@example.com per favore".into(),
                vec!["prof_local".into(), "prof_cloud".into()],
                None,
                None,
                vec![],
                None,
                vec![],
            )
            .await
            .unwrap();
        let done1 = wait_compare_done(&e, &s1.id, &g1.id).await;
        e.select_compare_candidate(&s1.id, &g1.id, &done1.candidates[1].id).await.unwrap();

        let msgs1 = e.messages(&s1.id).unwrap();
        let priv_idx = msgs1
            .iter()
            .position(|m| m.role == "system" && m.name.as_deref() == Some(aiw_core::api::PRIVACY_NOTICE_MESSAGE))
            .expect("expected persisted aiw.privacy audit message after select");
        let asst_idx = msgs1.iter().position(|m| m.role == "assistant").expect("expected promoted assistant message");
        assert!(priv_idx < asst_idx, "audit message must precede promoted reply");
        assert!(!msgs1[priv_idx].content.contains("alice@example.com"), "audit message must stay count-only");
        let payload: Value = serde_json::from_str(&msgs1[priv_idx].content).unwrap();
        assert!(payload["masked_pii"].as_u64().unwrap_or(0) >= 1, "expected masked_pii >= 1: {payload}");

        // 2. Merge persists count-only aiw.privacy system messages from candidates and merge run.
        let s2 = e.create_session("operator", Some("Audit merge".into())).unwrap();
        e.set_session_profile(&s2.id, Some("prof_cloud")).unwrap();
        let g2 = e
            .start_compare(
                &s2.id,
                "Scrivi a bob@example.com".into(),
                vec!["prof_local".into(), "prof_cloud".into()],
                None,
                None,
                vec![],
                None,
                vec![],
            )
            .await
            .unwrap();
        let _done2 = wait_compare_done(&e, &s2.id, &g2.id).await;
        e.merge_compare_responses(&s2.id, &g2.id).await.unwrap();

        let msgs2 = e.messages(&s2.id).unwrap();
        let priv_msgs: Vec<&ChatMessage> =
            msgs2.iter().filter(|m| m.role == "system" && m.name.as_deref() == Some(aiw_core::api::PRIVACY_NOTICE_MESSAGE)).collect();
        assert!(priv_msgs.len() >= 2, "expected privacy audit messages from candidate and merge runs: {msgs2:?}");
        for pm in priv_msgs {
            assert!(!pm.content.contains("bob@example.com"), "audit message must never store raw PII");
        }
    }

    #[tokio::test]
    async fn cloud_only_host_denies_tool_approvals_and_disables_memory() {
        use aiw_agent::RunHost;
        let (e, _dir) = test_engine().await;
        let s = e.create_session("operator", None).unwrap();
        let host = EngineHost::new(e.clone(), Some(s.id.clone()), None).denying_tool_approvals();
        assert!(!host.memory_enabled(), "read-only cloud host must disable memory writes");
        let tool_req = aiw_core::api::ApprovalRequest {
            id: new_id("apr"),
            run_id: "run_test".into(),
            tool: "shell".into(),
            args: json!({"cmd": "ls"}),
            reason: "test".into(),
            risk: "high".into(),
        };
        assert!(!host.approve(tool_req.clone()).await, "read-only cloud host must deny tool approve()");
        assert_eq!(host.approve_outcome(tool_req).await, aiw_core::api::ApprovalOutcome::Denied);
    }
}
