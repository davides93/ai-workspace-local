//! The engine side of [`aiw_agent::RunHost`] and [`aiw_workflow::WorkflowHost`].

use crate::Engine;
use aiw_agent::{narrow_sandbox, narrow_tools_delegating, AgentRunner, Checkpoint, RunHost, RunInput, Skill};
use aiw_core::api::{ApprovalOutcome, ApprovalRequest, AuditEntry, ChatMessage, InferenceProfile, WorkflowDef, WorkflowRun, WorkflowStep};
use aiw_core::events::AgEvent;
use aiw_core::{ids::new_id, now_rfc3339, Error, Result};
use aiw_runtimes::{ChatBackend, ChatDelta, ChatRequest, Msg};
use aiw_tools::ToolRegistry;
use aiw_workflow::WorkflowState;
use async_trait::async_trait;
use futures::StreamExt;
use serde_json::{json, Map, Value};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

/// Takes a sub-agent out of `Inner::run_parents` when it ends, however it ends.
struct ForgetSubrun(Engine, String);

impl Drop for ForgetSubrun {
    fn drop(&mut self) {
        self.0 .0.run_parents.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.1);
        self.0 .0.runs.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.1);
    }
}

/// Controls which interactive approvals an [`EngineHost`] permits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ApprovalMode {
    /// Normal interactive run: permits tool, cloud routing, and image consent approvals.
    Interactive,
    /// Read-only run (compare/merge): denies all tool approvals and disables memory writes,
    /// while permitting interactive `cloud_escalation` and `cloud_image_consent` prompts.
    CloudOnly,
    /// Headless/background run (evaluation, read-only channel): refuses every confirmation.
    DenyAll,
}

pub struct EngineHost {
    engine: Engine,
    session_id: Option<String>,
    /// For sub-agents: approval events are mirrored to the parent run so the UI sees them.
    parent_run: Option<String>,
    workflow: Option<WorkflowDef>,
    first_update: Mutex<Option<oneshot::Sender<WorkflowRun>>>,
    workflow_session: Mutex<Option<String>>,
    /// Which interactive confirmations this run permits (sub-agents inherit this).
    approval_mode: ApprovalMode,
    /// How long a confirmation waits for an answer, instead of `approvals.timeout_s` (runs started from a channel).
    approval_timeout: Option<Duration>,
    /// The run this host serves and the runtime router's plan for it (`runtime_id: "auto"`).
    run_id: Option<String>,
    route: Option<crate::router::RoutePlan>,
    /// The background task this run is a segment of (see `bgtasks`).
    task: Option<crate::bgtasks::RunCtx>,
    /// Cancels a workflow run (kill switch or explicit user cancel).
    cancel: CancellationToken,
    /// Milliseconds spent waiting for human approval in a workflow (excluded from daily budget).
    approval_waited_ms: AtomicU64,
    /// One-shot `(runtime_id, model)` approvals granted by `backend()` so `approve()` does not re-prompt.
    cloud_approved_for_runner: Mutex<Vec<(String, String)>>,
    /// One-shot `(runtime_id, model)` approvals granted by `approve()` so `backend()` does not re-prompt.
    cloud_approved_for_backend: Mutex<Vec<(String, String)>>,
}

impl EngineHost {
    /// Is the chat this host serves a temporary one (kept in memory only)?
    fn in_temporary_session(&self) -> bool {
        self.session_id.as_deref().is_some_and(|s| self.engine.is_temporary_session(s))
    }

    pub fn new(engine: Engine, session_id: Option<String>, parent_run: Option<String>) -> Self {
        Self {
            engine,
            session_id,
            parent_run,
            workflow: None,
            first_update: Mutex::new(None),
            workflow_session: Mutex::new(None),
            approval_mode: ApprovalMode::Interactive,
            approval_timeout: None,
            run_id: None,
            route: None,
            task: None,
            cancel: CancellationToken::new(),
            approval_waited_ms: AtomicU64::new(0),
            cloud_approved_for_runner: Mutex::new(Vec::new()),
            cloud_approved_for_backend: Mutex::new(Vec::new()),
        }
    }
    /// `first` receives the first state of the run (a resumed run has no one waiting for it).
    pub fn for_workflow(engine: Engine, wf: WorkflowDef, first: Option<oneshot::Sender<WorkflowRun>>) -> Self {
        Self {
            engine,
            session_id: None,
            parent_run: None,
            workflow: Some(wf),
            first_update: Mutex::new(first),
            workflow_session: Mutex::new(None),
            approval_mode: ApprovalMode::Interactive,
            approval_timeout: None,
            run_id: None,
            route: None,
            task: None,
            cancel: CancellationToken::new(),
            approval_waited_ms: AtomicU64::new(0),
            cloud_approved_for_runner: Mutex::new(Vec::new()),
            cloud_approved_for_backend: Mutex::new(Vec::new()),
        }
    }
    pub fn with_cancel(mut self, cancel: CancellationToken) -> Self {
        self.cancel = cancel;
        self
    }
    pub fn approval_waited(&self) -> Duration {
        Duration::from_millis(self.approval_waited_ms.load(Ordering::Relaxed))
    }
    /// The run this host serves and, when its profile runs on `auto`, the router's plan: the
    /// next candidates are tried when the chosen runtime does not start or cannot load the model.
    pub fn with_route(mut self, run_id: String, route: Option<crate::router::RoutePlan>) -> Self {
        self.run_id = Some(run_id);
        self.route = route;
        self
    }
    /// A background task does not count the time its run spent waiting for the person.
    fn waited(&self, d: Duration) {
        if let Some(ctx) = &self.task {
            self.engine.task_waited(ctx, d);
        }
    }

    /// The run is a segment of a background task: it stops, saves and listens at every turn boundary.
    pub(crate) fn with_task(mut self, ctx: crate::bgtasks::RunCtx) -> Self {
        self.task = Some(ctx);
        self
    }
    /// Confirmations expire after `t` (sub-agents inherit this).
    pub fn with_approval_timeout(mut self, t: Duration) -> Self {
        self.approval_timeout = Some(t);
        self
    }
    /// Refuses every confirmation instead of waiting for a person (sub-agents inherit this).
    pub fn denying_approvals(mut self) -> Self {
        self.approval_mode = ApprovalMode::DenyAll;
        self
    }

    /// Denies tool approvals and memory writes while permitting interactive `cloud_escalation`
    /// and `cloud_image_consent` prompts (used by read-only compare and merge turns).
    pub fn denying_tool_approvals(mut self) -> Self {
        self.approval_mode = ApprovalMode::CloudOnly;
        self
    }

    fn permits_cloud_approvals(&self) -> bool {
        !matches!(self.approval_mode, ApprovalMode::DenyAll)
    }

    fn permits_tool_approvals(&self) -> bool {
        matches!(self.approval_mode, ApprovalMode::Interactive)
    }

    fn take_approved(slot: &Mutex<Vec<(String, String)>>, runtime_id: &str, model: &str) -> bool {
        let mut list = slot.lock().unwrap();
        if let Some(pos) = list.iter().position(|(rt, m)| rt == runtime_id && m == model) {
            list.remove(pos);
            true
        } else {
            false
        }
    }

    fn record_approved(slot: &Mutex<Vec<(String, String)>>, runtime_id: &str, model: &str) {
        slot.lock().unwrap().push((runtime_id.to_string(), model.to_string()));
    }

    async fn confirm_remote_call(&self, run_id: &str, args: Value, reason: String) -> Result<()> {
        if !self.permits_cloud_approvals() {
            return Err(Error::Denied("conferma per l'escalation verso il cloud non disponibile in questo run".into()));
        }
        let started = Instant::now();
        let res = self
            .engine
            .confirm_cloud_escalation(run_id, self.session_id.clone(), args, reason, self.approval_timeout, |rid, ev| self.emit(rid, ev))
            .await;
        self.waited(started.elapsed());
        res
    }

    fn narrow_child_hybrid(
        &self,
        parent_hybrid: Option<&aiw_agent::HybridConfig>,
        child_profile: &InferenceProfile,
        policy: crate::router::SessionRoutingPolicy,
    ) -> Option<aiw_agent::HybridConfig> {
        let ph = parent_hybrid?;
        if !ph.allows_cloud() || !policy.allows_remote() {
            return None;
        }
        let parent_mode = aiw_core::config::RoutingMode::parse_strict(&ph.mode)?;
        let mode = parent_mode.min(policy.mode);
        if !mode.allows_remote() {
            return None;
        }
        let child_policy = crate::router::SessionRoutingPolicy { mode, allow_cloud_models: policy.allow_cloud_models };
        let mut child = self.engine.hybrid_config(child_profile, child_policy)?;
        child.cloud_roles.retain(|r| ph.cloud_roles.iter().any(|pr| pr == r));
        if ph.vision_profile.is_none() || !child.cloud_roles.iter().any(|r| r == "vision") {
            child.vision_profile = None;
        }
        if ph.long_context_profile.is_none() || !child.cloud_roles.iter().any(|r| r == "long_context") {
            child.long_context_profile = None;
        }
        Some(child)
    }

    async fn collect_text(backend: Arc<dyn ChatBackend>, req: ChatRequest, cancel: CancellationToken) -> Result<String> {
        let mut s = backend.chat(req, cancel).await?;
        let mut out = String::new();
        while let Some(d) = s.next().await {
            if let ChatDelta::Text(t) = d? {
                out.push_str(&t);
            }
        }
        // Drop inline reasoning blocks.
        let re = regex_lite_think(&out);
        Ok(re.trim().to_string())
    }
}

fn regex_lite_think(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find("<think>") {
        out.push_str(&rest[..i]);
        match rest[i..].find("</think>") {
            Some(j) => rest = &rest[i + j + "</think>".len()..],
            None => {
                rest = "";
                break;
            }
        }
    }
    out.push_str(rest);
    out
}

#[async_trait]
impl RunHost for EngineHost {
    fn emit(&self, run_id: &str, ev: AgEvent) {
        if let (Some(parent), AgEvent::Custom { name, .. }) = (&self.parent_run, &ev) {
            if name.starts_with("aiw.approval") {
                self.engine.emit(parent, ev.clone());
            }
        }
        self.engine.emit(run_id, ev);
    }

    async fn approve(&self, req: ApprovalRequest) -> bool {
        let is_cloud_req = req.tool == "cloud_escalation";
        if is_cloud_req {
            if !self.permits_cloud_approvals() {
                return false;
            }
        } else if !self.permits_tool_approvals() {
            return false;
        }
        let cloud_key = if is_cloud_req {
            match (req.args.get("runtime").and_then(Value::as_str), req.args.get("model").and_then(Value::as_str)) {
                (Some(rt), Some(m)) => Some((rt.to_string(), m.to_string())),
                _ => None,
            }
        } else {
            None
        };
        let pre_backend_escalation = is_cloud_req && req.args.get("role").is_none();
        if let Some((ref rt, ref m)) = cloud_key {
            if Self::take_approved(&self.cloud_approved_for_runner, rt, m) {
                return true;
            }
        }
        if is_cloud_req {
            let started = std::time::Instant::now();
            let answer = self
                .engine
                .confirm_cloud_escalation(&req.run_id, self.session_id.clone(), req.args, req.reason, self.approval_timeout, |rid, ev| {
                    self.emit(rid, ev)
                })
                .await
                .is_ok();
            self.waited(started.elapsed());
            if answer && pre_backend_escalation {
                if let Some((ref rt, ref m)) = cloud_key {
                    Self::record_approved(&self.cloud_approved_for_backend, rt, m);
                }
            }
            return answer;
        }
        let started = std::time::Instant::now();
        let answer = match self.approval_timeout {
            Some(t) => self.engine.wait_approval_outcome(req, self.session_id.clone(), Some(t)).await == ApprovalOutcome::Allowed,
            None => self.engine.wait_approval(req, self.session_id.clone()).await,
        };
        self.waited(started.elapsed());
        answer
    }

    async fn approve_outcome(&self, req: ApprovalRequest) -> ApprovalOutcome {
        // The runner asks through this one: a run nobody can answer (proactive, read-only channel, compare) refuses tool approvals here too.
        if !self.permits_tool_approvals() {
            return ApprovalOutcome::Denied;
        }
        let started = std::time::Instant::now();
        let outcome = self
            .engine
            .wait_approval_outcome(req, self.session_id.clone(), self.approval_timeout.or_else(|| self.engine.approval_timeout()))
            .await;
        self.waited(started.elapsed());
        outcome
    }

    fn audit(&self, mut entry: AuditEntry) {
        // A temporary chat promises that nothing of it reaches the disk: the audit keeps that a tool was called and the
        // decision, not its arguments or output.
        entry.detail = self.engine.audit_detail(self.session_id.as_deref(), entry.run_id.as_deref(), std::mem::take(&mut entry.detail));
        let _ = self.engine.0.store.add_audit(&entry);
    }

    async fn checkpoint(&self, input: &RunInput, new_messages: &[ChatMessage]) -> Checkpoint {
        match &self.task {
            Some(ctx) => self.engine.task_checkpoint(ctx, input, new_messages).await,
            None => Checkpoint::default(),
        }
    }

    fn is_remote_runtime(&self, runtime_id: &str) -> bool {
        self.engine.is_remote_runtime(runtime_id)
    }

    fn supports_grammar(&self, runtime_id: &str) -> bool {
        self.engine.0.runtimes.manifest(runtime_id).is_ok_and(|m| m.capabilities.iter().any(|c| c == "grammar"))
    }

    async fn backend(&self, profile: &InferenceProfile) -> Result<Arc<dyn ChatBackend>> {
        let is_remote = self.engine.is_remote_runtime(&profile.runtime_id);
        let policy = self.engine.session_routing_policy(self.session_id.as_deref());
        if !policy.allow_cloud_models && is_remote {
            return Err(self.engine.cloud_egress_blocked_error(&profile.runtime_id));
        }
        let deny_cloud = !self.permits_cloud_approvals();
        // The model the router chose for this run (not the models of the roles, or of a sub-agent).
        if let (Some(plan), Some(run_id)) = (&self.route, &self.run_id) {
            let first = &plan.steps[0];
            if profile.runtime_id == first.runtime_id && profile.model == first.model {
                self.engine.ensure_runtime_allowed_with_mode(&profile.runtime_id, policy.mode, !deny_cloud)?;
                return self
                    .engine
                    .routed_backend(plan, &profile.params, run_id, self.session_id.clone(), deny_cloud, self.approval_timeout)
                    .await;
            }
        }
        // Remote profiles without a RoutePlan (explicit primary profiles, roles, escalations, or
        // direct calls) obey the effective session routing policy consistently with
        // `router.rs::resolve_runtime_with_mode`: blocked in `local_only`, confirmed in `hybrid_ask`.
        if is_remote {
            if !policy.allows_remote() {
                return Err(self.engine.cloud_egress_blocked_error(&profile.runtime_id));
            }
            if policy.requires_confirmation() && !Self::take_approved(&self.cloud_approved_for_backend, &profile.runtime_id, &profile.model)
            {
                let Some(run_id) = self.run_id.as_deref().or(self.parent_run.as_deref()) else {
                    return Err(self.engine.remote_confirmation_unavailable_error(&profile.runtime_id));
                };
                let privacy = self.engine.0.runtimes.effective_privacy_config(&profile.runtime_id);
                let runtime_name =
                    self.engine.0.runtimes.manifest(&profile.runtime_id).map(|m| m.name).unwrap_or_else(|_| profile.runtime_id.clone());
                self.confirm_remote_call(
                    run_id,
                    json!({
                        "runtime": profile.runtime_id,
                        "runtime_name": runtime_name,
                        "model": profile.model,
                        "privacy_mode": privacy.mode.as_str(),
                        "image_policy": privacy.image_policy.as_str(),
                    }),
                    format!("Invio della richiesta al modello remoto «{}» ({})?", profile.model, profile.runtime_id),
                )
                .await?;
                Self::record_approved(&self.cloud_approved_for_runner, &profile.runtime_id, &profile.model);
            }
        }
        // The profile's context window goes to the runtime (launch argument of a sidecar, or the
        // in-process engine), not only to the compaction threshold of the runner.
        let hooks = match &self.run_id {
            Some(rid) => self.engine.privacy_hooks(rid, self.session_id.clone(), deny_cloud, self.approval_timeout),
            None => aiw_runtimes::PrivacyHooks::default(),
        };
        self.engine
            .open_backend_with_privacy(
                &profile.runtime_id,
                (!profile.model.is_empty()).then_some(profile.model.as_str()),
                aiw_runtimes::BackendOptions {
                    load: aiw_runtimes::LoadOverrides::from_inference_params(&profile.params),
                    adapters: &profile.params.adapters,
                    hooks,
                    restart_policy: aiw_runtimes::RestartPolicy::Normal,
                },
            )
            .await
    }

    fn tools(&self) -> Arc<ToolRegistry> {
        self.engine.tool_registry()
    }

    fn skills(&self) -> Vec<Skill> {
        self.engine.skills()
    }

    fn skills_for(&self, input: &RunInput) -> Vec<Skill> {
        if input.tool_ctx.workspace_root.starts_with(self.engine.0.dirs.agents()) {
            self.engine.global_skills()
        } else {
            self.engine.skills()
        }
    }

    async fn subagent(&self, parent: &RunInput, agent_id: &str, task: &str, run_id: &str) -> Result<String> {
        let session_id = self.session_id.as_deref().or_else(|| (!parent.thread_id.is_empty()).then_some(parent.thread_id.as_str()));
        let policy = self.engine.session_routing_policy(session_id);
        if agent_id.starts_with(crate::REMOTE_PREFIX) {
            let parent_forbids = parent.hybrid.as_ref().is_some_and(|h| !h.allows_cloud());
            if !policy.allows_remote() || parent_forbids {
                return Err(self.engine.cloud_egress_blocked_error(agent_id));
            }
            let needs_confirm = policy.requires_confirmation() || parent.hybrid.as_ref().is_some_and(|h| h.mode == "hybrid_ask");
            if needs_confirm {
                self.confirm_remote_call(
                    &parent.run_id,
                    json!({"agent": agent_id, "task": task}),
                    format!("Delega il lavoro all'agente remoto «{agent_id}»?"),
                )
                .await?;
            }
            return self.engine.delegate_remote(agent_id, task, &parent.tool_ctx.cancel, Some(&parent.run_id)).await;
        }
        let agent = self.engine.with_harness(self.engine.agent(agent_id)?);
        let (profile, child_route) = self.engine.profile_routed_for_session(&agent.inference_profile, session_id)?;
        let cancel = parent.tool_ctx.cancel.child_token();
        // An agent with a folder of its own is a boundary around the whole run, sub-agents and team members included: when
        // the parent or the sub-agent has one, the sub-agent works in the folder of the parent with the folders the parent was
        // given, never in its own. So a parent never reads what a sub-agent keeps apart, and a sub-agent never reaches what its
        // parent cannot (issue #71). With no such agent nothing changes.
        let confined = parent.agent.has_dedicated_workspace() || agent.has_dedicated_workspace();
        let root = confined.then(|| parent.tool_ctx.workspace_root.clone());
        // Register the parent link before `build_input_at` so root-run origin checks (such as
        // owner-only browser tools) and interactive prompts resolve through `run_parents`.
        self.engine.0.run_parents.lock().unwrap().insert(run_id.to_string(), parent.run_id.clone());
        if let Some(session_id) = self.engine.session_of_run(&self.engine.root_run(run_id)) {
            if let Some(entry) = self.engine.0.temporary.lock().unwrap().get_mut(&session_id) {
                entry.sub_runs.push(run_id.to_string());
            }
        }
        let _forget = ForgetSubrun(self.engine.clone(), run_id.to_string());
        let mut input = self.engine.build_input_at(
            run_id,
            &parent.thread_id,
            agent,
            profile,
            vec![],
            task.to_string(),
            cancel,
            parent.depth + 1,
            parent.session_allow.clone(),
            root,
        );
        if confined {
            input.tool_ctx.write_roots = parent.tool_ctx.write_roots.clone();
            input.tool_ctx.outside_hint = parent.tool_ctx.outside_hint.clone();
        }
        // The network of the shell can be closed by a sub-agent, never reopened.
        input.tool_ctx.shell.network &= parent.tool_ctx.shell.network;
        // The credentials are the ones of the parent, the agent that was talking: a sub-agent never uses its own (so a parent
        // that does not hold a credential cannot borrow it by delegating), and only if the tool reached it through the narrowing.
        input.tool_ctx.credentials = parent.tool_ctx.credentials.clone();
        // A sub-agent never gets more freedom than its parent.
        if mode_rank(&input.policy.mode) > mode_rank(&parent.policy.mode) {
            input.policy.mode = parent.policy.mode.clone();
        }
        // The run budget is shared with the parent: delegating does not buy more.
        input.budget = parent.budget.clone();
        // Its MCP servers are served by the same run hooks: same caps, same budget.
        input.tool_ctx.mcp_run = parent.tool_ctx.mcp_run.clone();
        // Same for the sandbox and the tool list.
        input.tool_ctx.sandbox = narrow_sandbox(parent.tool_ctx.sandbox, input.tool_ctx.sandbox);
        // The parent hands out its own tools and the ones it only delegates (`delegate_tools`); a `*`
        // there never covers a tool that needs an explicit grant.
        let registry = self.engine.tool_registry();
        let explicit = |name: &str| registry.get(name).is_some_and(|t| t.explicit_grant());
        let (parent_tools, parent_delegate) = (&parent.agent.tools, &parent.agent.delegate_tools);
        input.agent.tools = narrow_tools_delegating(parent_tools, parent_delegate, &input.agent.tools, explicit);
        input.agent.delegate_tools = narrow_tools_delegating(parent_tools, parent_delegate, &input.agent.delegate_tools, explicit);
        // The management tools (`aiw_*`, `ask_user`) are for the agent the person talks to: a sub-agent never gets one.
        input.agent.tools.retain(|t| !crate::management::is_management(t));
        input.agent.delegate_tools.retain(|t| !crate::management::is_management(t));
        // Controlled-browser tools are strictly owner-only: ensure narrowing/delegation never re-exposes them.
        if !self.engine.run_is_owner(run_id) {
            self.engine.strip_browser_tools(&mut input.agent.tools);
            self.engine.strip_browser_tools(&mut input.agent.delegate_tools);
        }
        if let Some(line) = input.tool_ctx.credentials.as_ref().and_then(|b| Engine::credentials_prompt(b, &input.agent.tools)) {
            input.system_extra.push(line);
        }
        // The members of a team share its state (the tool is harmless: it touches nothing outside the run).
        input.in_team = parent.in_team;
        input.shared = parent.shared.clone();
        input.root_run = parent.root_run.clone();
        // Same reasoning rule as the parent (`auto` is resolved per call inside the sub-agent's own run);
        // a sub-agent whose model cannot reason still gets nothing.
        input.thinking = parent.thinking.and_then(|m| self.engine.thinking_for(&input.profile, Some(m)));
        // Same per-run web search choice as the parent, re-checked fail-closed against session privacy/routing
        // (`off` keeps web_search blocked on subagents too).
        input.web_search = self.engine.effective_web_search(self.session_id.as_deref(), parent.web_search);
        if input.in_team && !input.agent.tools.iter().any(|t| t == "*" || t == aiw_agent::internal::TEAM_STATE) {
            input.agent.tools.push(aiw_agent::internal::TEAM_STATE.into());
        }
        // Narrow child HybridConfig so a subagent never gains broader cloud access than its parent.
        input.hybrid = self.narrow_child_hybrid(parent.hybrid.as_ref(), &input.profile, policy);
        // Propagate the parent's effective knowledge collection allowlist so a sub-agent never
        // widens beyond the parent's agent or per-turn scope.
        input.knowledge_collections = Engine::effective_kb_scope(&parent.agent.knowledge, parent.knowledge_collections.as_deref());
        input.system_extra.extend(self.engine.kb_prompt_scoped(&input.agent, input.knowledge_collections.as_deref()));
        let mut host = EngineHost::new(self.engine.clone(), self.session_id.clone(), Some(parent.run_id.clone()))
            .with_route(run_id.to_string(), child_route);
        host.approval_mode = self.approval_mode;
        host.approval_timeout = self.approval_timeout;
        let host = Arc::new(host);
        let out = AgentRunner::run(input, host).await?;
        Ok(if out.final_text.is_empty() { "(nessuna risposta)".into() } else { out.final_text })
    }

    fn memory_enabled(&self) -> bool {
        // An evaluation or read-only compare run must not leave anything in the person's memory, and neither does a
        // temporary chat: its memory tools are off.
        self.permits_tool_approvals() && self.engine.memory_enabled() && !self.in_temporary_session()
    }

    async fn memory_tool(&self, input: &RunInput, name: &str, args: &Value) -> Result<String> {
        self.engine.memory_tool(&input.thread_id, &input.agent.id, name, args).await
    }

    fn kb_available(&self, input: &RunInput) -> bool {
        self.engine.kb_available_scoped(&input.agent.knowledge, input.knowledge_collections.as_deref())
    }

    async fn kb_tool(&self, input: &RunInput, name: &str, args: &Value) -> Result<aiw_agent::KbToolResult> {
        self.engine.kb_tool_structured_scoped(&input.agent.knowledge, input.knowledge_collections.as_deref(), name, args).await
    }

    fn refuse_tool(&self, run_id: &str, tool: &str) -> Option<String> {
        // The same refusal `Engine::execute_tool` gives a workflow or an MCP client: a management tool
        // outside the chat of the owner is refused before a confirmation nobody could answer.
        // Controlled-browser tools are owner-only too (see SECURITY.md).
        crate::management::refusal(&self.engine, run_id, tool).or_else(|| self.engine.browser_tool_refusal(run_id, tool))
    }

    fn handoff_target(&self, from: &RunInput, agent_id: &str) -> Result<String> {
        if agent_id.starts_with(crate::REMOTE_PREFIX) {
            return Err(Error::Denied("la conversazione non può passare a un agente remoto: delegagli il lavoro".into()));
        }
        let target = self.engine.agent(agent_id)?;
        // The conversation does not cross the boundary of an agent that is kept apart (a folder of its own, credentials of its
        // own), in either direction: its history would carry what one side saw into the folder and the credentials of the other.
        if let Some(isolated) = [&target, &from.agent].into_iter().find(|a| self.engine.kept_apart(a)) {
            return Err(Error::Denied(format!(
                "«{}» è un agente isolato (ha un workspace o delle credenziali sue): la conversazione non passa da o verso di lui. Scrivi direttamente a chi serve.",
                isolated.name
            )));
        }
        // The conversation never moves to an agent with more freedom than the one that started it.
        if mode_rank(&target.mode) > mode_rank(&from.policy.mode) {
            return Err(Error::Denied(format!(
                "«{}» ha una modalità più permissiva ({}) di quella di partenza ({})",
                target.name, target.mode, from.policy.mode
            )));
        }
        Ok(target.name)
    }
}

pub(crate) fn mode_rank(m: &str) -> u8 {
    match m {
        "plan" => 0,
        "ask" => 1,
        "auto-edit" => 2,
        "auto" => 3,
        _ => 4,
    }
}

#[async_trait]
impl aiw_workflow::WorkflowHost for EngineHost {
    async fn call_tool(&self, run_id: &str, tool: &str, args: Value) -> Result<String> {
        let actor = self.workflow.as_ref().map(|w| format!("Workflow \"{}\"", w.name)).unwrap_or_else(|| "Workflow".into());
        let out = self.engine.execute_tool(run_id, "workflow", &actor, tool, args).await?;
        if out.is_error {
            return Err(Error::Runtime(out.content));
        }
        Ok(out.content)
    }

    async fn run_agent(&self, _run_id: &str, agent_id: &str, prompt: &str) -> Result<String> {
        // Each workflow keeps one session per run so the work is inspectable in the Workspace view.
        // A session runs one thing at a time: the session is taken while an agent works in it, so
        // agents that run together (foreach, parallel) each get their own.
        let taken = self.workflow_session.lock().unwrap().take();
        // A step of another agent gets a session of its own when either agent is kept apart (issue #71): the session of the workflow stays
        // for the agent it was made for.
        let (existing, parked) = match taken {
            Some(sid) if self.engine.session_not_for_step(&sid, agent_id) => (None, Some(sid)),
            other => (other, None),
        };
        let name = self.workflow.as_ref().map(|w| w.name.clone()).unwrap_or_else(|| "Workflow".into());
        match self.engine.run_agent_task(agent_id, prompt, existing.as_deref(), &format!("⚙ {name}")).await {
            Ok((text, session_id)) => {
                self.workflow_session.lock().unwrap().get_or_insert(parked.unwrap_or(session_id));
                Ok(text)
            }
            Err(e) => {
                if let Some(s) = existing.or(parked) {
                    self.workflow_session.lock().unwrap().get_or_insert(s);
                }
                Err(e)
            }
        }
    }

    async fn complete(&self, _run_id: &str, profile_id: &str, prompt: &str) -> Result<String> {
        let p = self.engine.profile(profile_id)?;
        self.engine.ensure_runtime_allowed(&p.runtime_id, false)?;
        let backend = self
            .engine
            .open_backend(
                &p.runtime_id,
                (!p.model.is_empty()).then_some(p.model.as_str()),
                aiw_runtimes::LoadOverrides::from_inference_params(&p.params),
                &p.params.adapters,
            )
            .await?;
        let req = ChatRequest {
            model: p.model.clone(),
            messages: vec![Msg::user(prompt)],
            temperature: p.params.temperature,
            max_tokens: p.params.max_tokens,
            ..Default::default()
        };
        Self::collect_text(backend, req, self.cancel.clone()).await
    }

    async fn run_subworkflow(&self, parent_run_id: &str, workflow_id: &str, inputs: Map<String, Value>, depth: u32) -> Result<String> {
        /// A child that stops being waited for (the parent step timed out or was dropped) must not
        /// stay `running` in the list of the runs.
        struct Abandon<'a>(&'a Engine, String, bool);
        impl Drop for Abandon<'_> {
            fn drop(&mut self) {
                if self.2 {
                    self.0.abandon_workflow_run(&self.1, "annullato: il workflow padre non lo aspetta più");
                }
            }
        }
        let wf: WorkflowDef = self
            .engine
            .0
            .store
            .get_doc("workflow", workflow_id)?
            .ok_or_else(|| Error::NotFound(format!("il sotto-workflow {workflow_id} non esiste")))?;
        if !wf.enabled {
            return Err(Error::Denied(format!("il sotto-workflow «{}» è disattivato", wf.name)));
        }
        let state = WorkflowState::new(&wf, inputs).child_of(parent_run_id, depth);
        let _ = self.engine.0.store.add_audit(&AuditEntry {
            id: new_id("aud"),
            ts: now_rfc3339(),
            run_id: Some(state.run.id.clone()),
            actor: "workflow".into(),
            action: "workflow.run".into(),
            tool: None,
            decision: None,
            detail: format!("{} (sotto-workflow di {parent_run_id})", wf.name),
        });
        let mut guard = Abandon(&self.engine, state.run.id.clone(), true);
        let host = EngineHost::for_workflow(self.engine.clone(), wf.clone(), None).with_cancel(self.cancel.clone());
        let done = aiw_workflow::run_state(state, &host).await;
        guard.2 = false;
        match done.run.status.as_str() {
            "succeeded" => {
                // The output of the last step that produced one: a condition only says which way it went.
                let last = done
                    .run
                    .steps
                    .iter()
                    .zip(&wf.steps)
                    .rev()
                    .find(|(r, s)| r.status == "done" && !matches!(s, WorkflowStep::Condition { .. }));
                Ok(last.and_then(|(r, _)| done.outputs.get(&r.id).cloned()).unwrap_or_default())
            }
            "cancelled" => Err(Error::Runtime(format!("il sotto-workflow «{}» è stato annullato", wf.name))),
            _ => {
                let why = done.run.steps.iter().find_map(|s| s.error.clone()).unwrap_or_else(|| "errore sconosciuto".into());
                Err(Error::Runtime(format!("il sotto-workflow «{}» è fallito: {why}", wf.name)))
            }
        }
    }

    async fn approval(&self, run_id: &str, message: &str, timeout_s: Option<u64>) -> ApprovalOutcome {
        let name = self.workflow.as_ref().map(|w| w.name.clone()).unwrap_or_default();
        let req = ApprovalRequest {
            id: new_id("apr"),
            run_id: run_id.into(),
            tool: "workflow".into(),
            args: json!({"workflow": name, "message": message}),
            reason: message.into(),
            risk: "medium".into(),
        };
        let started = Instant::now();
        let outcome = self.engine.wait_approval_outcome(req, None, timeout_s.map(Duration::from_secs)).await;
        self.approval_waited_ms.fetch_add(started.elapsed().as_millis() as u64, Ordering::Relaxed);
        outcome
    }

    fn update(&self, run: &WorkflowRun) {
        let mut to_save = run.clone();
        {
            let mut runs = self.engine.0.workflow_runs.lock().unwrap();
            if let Some(existing) = runs.iter_mut().find(|r| r.id == run.id) {
                if self.cancel.is_cancelled() && existing.status == "cancelled" {
                    // Preserve kill-switch / user-cancel metadata already written by the engine.
                    to_save = existing.clone();
                } else {
                    *existing = run.clone();
                }
            } else {
                runs.insert(0, run.clone());
            }
            runs.truncate(100);
        }
        let _ = self.engine.0.store.save_workflow_run(&to_save);
        if let Some(tx) = self.first_update.lock().unwrap().take() {
            let _ = tx.send(to_save);
        }
    }

    fn save_state(&self, state: &WorkflowState) {
        if self.cancel.is_cancelled() {
            return;
        }
        let _ = self.engine.0.store.save_workflow_state(state);
    }

    fn clear_state(&self, run_id: &str) {
        let _ = self.engine.0.store.clear_workflow_state(run_id);
    }

    fn is_cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }

    async fn cancelled(&self) {
        self.cancel.cancelled().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{engine, wait_finished};
    use aiw_core::api::AgentProfile;
    use aiw_runtimes::ScriptedBackend;

    struct Delegated {
        e: Engine,
        parent_tools: Vec<String>,
        child_tools: Vec<String>,
        run: String,
        _dirs: (tempfile::TempDir, tempfile::TempDir),
    }

    /// `parent` delegates to `child` (a copy of `coder` that lists only `child_tools`), the child
    /// calls `child_turn`; the result has the names of the tools each run was offered.
    async fn delegate(parent: AgentProfile, child_tools: &[&str], child_turn: Vec<ChatDelta>) -> Delegated {
        let backend = ScriptedBackend::new(vec![
            ScriptedBackend::tool_turn("d1", "agent", json!({"agent": "figlio", "task": "fai il lavoro"})),
            child_turn,
            ScriptedBackend::text_turn("fatto dal figlio"),
            ScriptedBackend::text_turn("tutto a posto"),
        ]);
        let (e, data, ws) = engine(vec![]).await;
        e.register_native_runtime("llama-embedded", Arc::new(backend.clone()));
        let mut child = e.agent("coder").unwrap();
        child.id = "figlio".into();
        child.name = "Figlio".into();
        child.tools = child_tools.iter().map(|s| s.to_string()).collect();
        e.save_agent(child).unwrap();
        e.save_agent(parent.clone()).unwrap();
        let s = e.create_session(&parent.id, None).unwrap();
        let run = e.start_run(&s.id, "delega".into()).await.unwrap();
        for _ in 0..200 {
            if let Some(a) = e.approvals().first() {
                e.respond_approval(&a.id.clone(), true, false).unwrap();
            }
            if e.run_done(&run) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        wait_finished(&e, &run).await;
        let names = |i: usize| -> Vec<String> {
            let mut v: Vec<String> = backend.requests.lock().unwrap()[i].tools.iter().map(|t| t.function.name.clone()).collect();
            v.sort();
            v
        };
        Delegated { e, parent_tools: names(0), child_tools: names(1), run, _dirs: (data, ws) }
    }

    fn parent(id: &str, tools: &[&str], delegate: &[&str], mode: &str) -> AgentProfile {
        AgentProfile {
            id: id.into(),
            name: id.into(),
            tools: tools.iter().map(|s| s.to_string()).collect(),
            delegate_tools: delegate.iter().map(|s| s.to_string()).collect(),
            mode: mode.into(),
            ..AgentProfile::clone(&crate::defaults::agents().into_iter().find(|a| a.id == "planner").unwrap())
        }
    }

    #[tokio::test]
    async fn a_sub_agent_gets_its_own_tools_through_delegate_tools_and_never_a_freer_mode() {
        let write = ScriptedBackend::tool_turn("w1", "write_file", json!({"path": "figlio.txt", "content": "ciao"}));
        let Delegated { e, parent_tools, child_tools, run, .. } =
            delegate(parent("capo", &["agent", "todo"], &["*"], "ask"), &["write_file", "channel_send", "todo"], write).await;
        // The parent offers only what it lists; the child gets its own tools, except the one that needs an explicit grant.
        assert_eq!(parent_tools, ["agent", "todo"]);
        assert_eq!(child_tools, ["todo", "write_file"], "channel_send needs an explicit grant the parent never gave");
        // The child is `auto-edit` but its parent is `ask`: the write waits for the person.
        let asked = e.run_events(&run).iter().any(|x| matches!(&x.event.event, AgEvent::Custom { name, value } if name == "aiw.approval_request" && value["tool"] == "write_file"));
        assert!(asked, "the child's write_file must ask: the mode never gets freer than the parent's");
        assert!(e.audit().iter().any(|a| a.tool.as_deref() == Some("write_file") && a.decision.as_deref() == Some("approved")));
    }

    #[tokio::test]
    async fn without_delegate_tools_a_sub_agent_still_only_gets_the_tools_of_its_parent() {
        let Delegated { parent_tools, child_tools, .. } = delegate(
            parent("capo2", &["agent", "todo"], &[], "ask"),
            &["write_file", "channel_send", "todo"],
            ScriptedBackend::text_turn("niente da fare"),
        )
        .await;
        assert_eq!(parent_tools, ["agent", "todo"]);
        assert_eq!(child_tools, ["todo"], "the intersection with the parent, exactly as before delegate_tools existed");
    }

    #[test]
    fn delegate_tools_is_absent_from_the_stored_form_when_empty_and_old_documents_still_load() {
        let a = parent("x", &["todo"], &[], "ask");
        assert!(serde_json::to_value(&a).unwrap().get("delegate_tools").is_none());
        let with = AgentProfile { delegate_tools: vec!["*".into()], ..a.clone() };
        assert_eq!(serde_json::to_value(&with).unwrap()["delegate_tools"], json!(["*"]));
        let mut old = serde_json::to_value(&a).unwrap();
        old.as_object_mut().unwrap().remove("delegate_tools");
        assert_eq!(serde_json::from_value::<AgentProfile>(old).unwrap().delegate_tools, Vec::<String>::new());
    }
}
