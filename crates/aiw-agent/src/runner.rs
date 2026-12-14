//! The agent loop (architecture §5.1): stream → tool calls → policy/hooks/approval → tools → repeat,
//! emitting AG-UI events and returning the messages to persist.

use crate::budget::RunBudget;
use crate::fallback::{bare_json_call, extract_text_tool_calls, has_text_tool_call, MarkerNormaliser};
use crate::hooks::{run_hooks, HookConfig};
use crate::policy::{risk_level, Decision, Policy};
use crate::roles::{self, RolePlan, Routing};
use crate::skills::{self, Skill};
use crate::think::{Piece, ThinkSplitter};
use crate::thinking::{self, CallSite};
use aiw_core::api::{
    AgentProfile, ApprovalOutcome, ApprovalRequest, AuditEntry, ChatMessage, InferenceProfile, ModelRole, RunState, ThinkingMode, Todo,
    ToolCall, Usage,
};
use aiw_core::events::AgEvent;
use aiw_core::{ids::new_id, now_rfc3339, Error, Result};
use aiw_runtimes::{ChatBackend, ChatDelta, ChatRequest, ContentPart, ImageUrl, Msg, MsgContent, OaiFunctionCall, OaiToolCall, ToolSpec};
use aiw_tools::{Risk, ToolContext, ToolOutput, ToolRegistry};
use async_trait::async_trait;
use futures::StreamExt;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, Mutex};

pub const MAX_DEPTH: u32 = 2;
const MAX_TOOL_OUTPUT: usize = 24_000;

/// What the host answers at a turn boundary (see [`RunHost::checkpoint`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Checkpoint {
    /// Stop the run here, cleanly: the reason goes to the events (`aiw.stopped`) and the run ends as a finished one,
    /// with what it had produced so far.
    pub stop: Option<String>,
    /// What the person said while the run was going on: each text goes to the model as a user message.
    pub instructions: Vec<String>,
}

/// How a run that did not fail ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RunEnd {
    /// The agent gave its answer.
    #[default]
    Finished,
    /// The agent used the turns it was allowed (`max_turns`) and may have more to do.
    TurnLimit,
    /// The budget of the run ran out.
    Budget,
    /// The host asked for a stop at a turn boundary ([`Checkpoint::stop`]).
    Stopped,
    /// The agent handed the conversation over.
    Handoff,
}

/// `name` of the stored user messages that carry an instruction given while the run was going on.
pub const INSTRUCTION_NAME: &str = "aiw.instruction";

/// Services the loop needs from the engine.
#[async_trait]
pub trait RunHost: Send + Sync {
    fn emit(&self, run_id: &str, ev: AgEvent);
    /// Registers the request, waits for the user's decision (true = allowed).
    async fn approve(&self, req: ApprovalRequest) -> bool;
    /// Like [`RunHost::approve`], but tells a timeout (`approvals.timeout_s`) from a refusal.
    async fn approve_outcome(&self, req: ApprovalRequest) -> ApprovalOutcome {
        if self.approve(req).await {
            ApprovalOutcome::Allowed
        } else {
            ApprovalOutcome::Denied
        }
    }
    fn audit(&self, entry: AuditEntry);
    async fn backend(&self, profile: &InferenceProfile) -> Result<Arc<dyn ChatBackend>>;
    fn tools(&self) -> Arc<ToolRegistry>;
    fn skills(&self) -> Vec<Skill>;
    /// The skills this run may use. By default all of them; a host that keeps agents apart lists the ones the run's own
    /// folder holds instead of those of the shared workspace.
    fn skills_for(&self, _input: &RunInput) -> Vec<Skill> {
        self.skills()
    }
    /// Runs `task` with another agent profile in an isolated context; returns its final answer.
    /// `run_id` is the id the sub-agent's run must use (announced in SUBAGENT_STARTED).
    async fn subagent(&self, parent: &RunInput, agent_id: &str, task: &str, run_id: &str) -> Result<String>;
    /// Checks that the conversation may be handed over to `agent_id` (the `handoff` tool) and
    /// returns the name to show for it.
    fn handoff_target(&self, from: &RunInput, agent_id: &str) -> Result<String> {
        let _ = from;
        Ok(agent_id.to_string())
    }
    /// Is this call one the host already knows cannot work in this run (a management tool outside
    /// a chat of the owner)? The reason goes into the result the model gets back (as «Negato: …», so
    /// the self-check at the end of the run takes the refusal as final) and into the audit. It is asked
    /// before the hooks, the policy and any confirmation, so nobody is asked to confirm what would be
    /// refused anyway. `None` (the default): nothing stands in the way.
    fn refuse_tool(&self, run_id: &str, tool: &str) -> Option<String> {
        let _ = (run_id, tool);
        None
    }
    /// Are the memory tools offered in this run? (The setting, and not an evaluation run.)
    fn memory_enabled(&self) -> bool {
        false
    }
    /// Runs one of the memory tools ([`crate::internal::MEMORY_TOOLS`]) for the run `input`; the
    /// error is a message for the model.
    async fn memory_tool(&self, input: &RunInput, name: &str, args: &Value) -> Result<String> {
        let _ = (input, args);
        Err(Error::Unsupported(format!("lo strumento {name} non è disponibile")))
    }
    /// Asked at the top of every turn of a top-level run (`depth == 0`), when nothing is half done: every tool call of
    /// the turns before has its answer. `new_messages` is what the run has produced so far, the user message first.
    /// The host may ask the run to stop here (a background task paused by the person or by a rule) and may hand over
    /// what the person said meanwhile. The default asks for nothing.
    async fn checkpoint(&self, input: &RunInput, new_messages: &[ChatMessage]) -> Checkpoint {
        let _ = (input, new_messages);
        Checkpoint::default()
    }
    /// Is `kb_search` offered in this run? (At least one document collection the agent can see.)
    fn kb_available(&self, input: &RunInput) -> bool {
        let _ = input;
        false
    }
    /// Runs `kb_search` for the run `input`; the error is a message for the model.
    async fn kb_tool(&self, input: &RunInput, name: &str, args: &Value) -> Result<String> {
        let _ = (input, args);
        Err(Error::Unsupported(format!("lo strumento {name} non è disponibile")))
    }
}

/// What the person attached to the message of this run, ready for the model: the text of the
/// attached files (and notes about the others) and the images as `data:` URLs. The stored message
/// and [`RunInput::user_input`] keep only what was typed; hooks, memory and titles never see this.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct UserExtra {
    /// Appended to the typed text in the message sent to the model.
    pub text: String,
    /// `data:<mime>;base64,…` URLs of the attached images.
    pub images: Vec<String>,
}

/// Configuration for per-turn cloud escalation and cloud token budgeting in a run.
#[derive(Debug, Clone, Default)]
pub struct HybridConfig {
    /// `local_only` | `hybrid_ask` | `hybrid_auto`
    pub mode: String,
    /// Allowed cloud roles/triggers: `plan`, `vision`, `long_context`.
    pub cloud_roles: Vec<String>,
    /// Does the active local base model support vision?
    pub local_supports_vision: bool,
    /// Mapped cloud profile for `vision` escalation (if configured and allowed).
    pub vision_profile: Option<InferenceProfile>,
    /// Mapped cloud profile for `long_context` escalation (if configured and allowed).
    pub long_context_profile: Option<InferenceProfile>,
}

impl HybridConfig {
    pub fn allows_cloud(&self) -> bool {
        matches!(self.mode.as_str(), "hybrid_auto" | "hybrid_ask")
    }

    pub fn allows_role(&self, role: &str) -> bool {
        self.allows_cloud() && self.cloud_roles.iter().any(|r| r == role)
    }
}

pub struct RunInput {
    pub run_id: String,
    pub thread_id: String,
    pub agent: AgentProfile,
    pub profile: InferenceProfile,
    pub history: Vec<Msg>,
    pub user_input: String,
    /// Attachments of the user message, for the model only (empty without attachments).
    pub user_extra: UserExtra,
    /// Extra system sections (environment, AGENTS.md…).
    pub system_extra: Vec<String>,
    pub tool_ctx: ToolContext,
    pub policy: Policy,
    pub hooks: Vec<HookConfig>,
    pub compact_at: f64,
    pub depth: u32,
    /// Tools the user allowed "for this session".
    pub session_allow: Arc<Mutex<HashSet<String>>>,
    /// Other agents that can be delegated to (id → description).
    pub subagents: Vec<(String, String)>,
    /// How many `agent` calls of one turn may run at the same time (at least 1).
    pub max_parallel_subagents: usize,
    /// Tokens, model turns and time of the whole run; sub-agents share the parent's.
    pub budget: Arc<RunBudget>,
    /// Is this run part of a team run (the team's own run, or a member of it)? Only then the
    /// `team_state` tool is offered.
    pub in_team: bool,
    /// State shared with the sub-agents like the budget: the `team_state` tool reads and writes it.
    pub shared: Arc<Mutex<serde_json::Map<String, Value>>>,
    /// The run at the top of the delegation chain: where the state snapshots of the shared state go.
    pub root_run: String,
    /// How much the model reasons in this run: the override of the run, else the profile's
    /// `thinking`, already dropped for a model that cannot reason. Sub-agents get the parent's.
    /// `None` sends nothing to the runtime.
    pub thinking: Option<ThinkingMode>,
    /// Models by role (plan, act, check, summarize), decided by the engine when the agent asks for
    /// them. `None`: every call uses `profile`, as always. Sub-agents never get one.
    pub roles: Option<RolePlan>,
    /// Hybrid cloud escalation policy and mapped cloud profiles for this run (`None` = local only).
    pub hybrid: Option<HybridConfig>,
}

#[derive(Debug, Default)]
pub struct RunOutcome {
    pub final_text: String,
    pub new_messages: Vec<ChatMessage>,
    pub usage: Usage,
    /// The final answer parsed and validated against the agent's `output_schema`.
    pub structured: Option<Value>,
    /// `(agent id, summary)` when the agent handed the conversation over (the `handoff` tool): the
    /// run ended with that request, and the engine starts the next agent.
    pub handoff: Option<(String, String)>,
    /// How the run ended (a run that failed or was cancelled has no outcome of this kind).
    pub ended: RunEnd,
}

const MAX_SELF_CHECKS: u32 = 2;
/// `name` of the stored user messages written by the self-check (the UI shows them as notes).
pub const SELF_CHECK_NAME: &str = "aiw.self_check";
/// `name` of the stored user messages that hand a malformed structured answer back to the model.
pub const FORMAT_CHECK_NAME: &str = "aiw.format_check";

fn self_check_note(failed: &[(String, String)]) -> String {
    let list = failed.iter().map(|(n, e)| format!("- {n}: {e}")).collect::<Vec<_>>().join("\n");
    format!(
        "[Controllo automatico] Prima di concludere: queste azioni sono fallite e non le hai ripetute:\n{list}\nCorreggi la chiamata e riprova; se non è possibile, di' chiaramente all'utente cosa non è stato fatto. Non dichiarare completate azioni fallite."
    )
}

/// A user message with optional images (`data:` URLs) next to its text.
pub fn user_msg(text: String, images: &[String]) -> Msg {
    if images.is_empty() {
        return Msg::user(text);
    }
    let mut parts = vec![ContentPart::Text { text }];
    parts.extend(images.iter().map(|url| ContentPart::ImageUrl { image_url: ImageUrl { url: url.clone() } }));
    Msg { role: "user".into(), content: Some(MsgContent::Parts(parts)), ..Default::default() }
}

impl RunInput {
    /// The typed text plus the attached files' text: what a sub-agent or a scripted team member gets as its task.
    pub fn task_text(&self) -> String {
        format!("{}{}", self.user_input, self.user_extra.text)
    }
}

/// Converts stored chat messages to the OpenAI wire format.
pub fn to_msgs(history: &[ChatMessage]) -> Vec<Msg> {
    history
        .iter()
        .filter(|m| m.role != "system" && m.name.as_deref() != Some(aiw_core::api::BLOCKED_PROMPT_MESSAGE))
        .map(|m| Msg {
            role: m.role.clone(),
            content: if m.content.is_empty() && m.tool_calls.is_some() { None } else { Some(MsgContent::Text(m.content.clone())) },
            tool_calls: m.tool_calls.as_ref().map(|tcs| {
                tcs.iter()
                    .map(|t| OaiToolCall {
                        id: t.id.clone(),
                        kind: "function".into(),
                        function: OaiFunctionCall { name: t.name.clone(), arguments: t.arguments.clone() },
                    })
                    .collect()
            }),
            tool_call_id: m.tool_call_id.clone(),
            name: m.name.clone(),
        })
        .collect()
}

fn internal_specs(input: &RunInput, skills: &[Skill], memory: bool, kb: bool) -> Vec<ToolSpec> {
    let allowed = |n: &str| input.agent.tools.iter().any(|t| t == "*" || t == n);
    let mut v = Vec::new();
    if allowed("todo") {
        v.push(ToolSpec::function(
            "todo",
            "Pubblica o aggiorna il piano di lavoro (lista completa ogni volta). Usalo per i compiti con più passi.",
            json!({"type":"object","properties":{"todos":{"type":"array","items":{"type":"object","properties":{"content":{"type":"string"},"status":{"type":"string","enum":["pending","in_progress","completed"]}},"required":["content","status"]}}},"required":["todos"]}),
        ));
    }
    if allowed("agent") && input.depth < MAX_DEPTH && !input.subagents.is_empty() {
        let names: Vec<Value> = input.subagents.iter().map(|(id, _)| Value::String(id.clone())).collect();
        let desc: Vec<String> = input.subagents.iter().map(|(id, d)| format!("{id}: {d}")).collect();
        v.push(ToolSpec::function(
            "agent",
            format!("Delega un sotto-compito a un altro agente con contesto separato; restituisce solo la sua risposta finale. Puoi chiamarlo più volte nello stesso turno per lavori indipendenti: girano in parallelo. Agenti: {}", desc.join("; ")),
            json!({"type":"object","properties":{"agent":{"type":"string","enum":names},"task":{"type":"string","description":"Istruzioni complete e autosufficienti"}},"required":["agent","task"]}),
        ));
    }
    if allowed(crate::internal::HANDOFF) && input.depth == 0 && !input.subagents.is_empty() {
        v.push(crate::internal::handoff_spec(&input.subagents));
    }
    if input.in_team && allowed(crate::internal::TEAM_STATE) {
        v.push(crate::internal::team_state_spec());
    }
    if allowed(crate::a2ui::TOOL) {
        v.push(crate::a2ui::spec());
    }
    if allowed(crate::code::TOOL) {
        v.push(crate::code::spec());
    }
    if memory {
        v.extend(crate::internal::memory_specs().into_iter().filter(|s| allowed(&s.function.name)));
    }
    if kb && allowed(crate::internal::KB_SEARCH) {
        v.push(crate::internal::kb_search_spec());
    }
    if allowed("skill") && !skills.is_empty() {
        let names: Vec<Value> = skills.iter().map(|s| Value::String(s.name.clone())).collect();
        v.push(ToolSpec::function(
            "skill",
            "Carica le istruzioni complete di una skill elencata nel prompt di sistema.",
            json!({"type":"object","properties":{"name":{"type":"string","enum":names}},"required":["name"]}),
        ));
    }
    v
}

fn system_prompt(input: &RunInput, skills: &[Skill]) -> String {
    let mut s = String::new();
    s.push_str(if input.agent.system_prompt.trim().is_empty() {
        "Sei un assistente operativo che lavora in locale sul dispositivo dell'utente."
    } else {
        input.agent.system_prompt.trim()
    });
    s.push_str("\n\n# Regole di lavoro\n- Usa gli strumenti per verificare invece di indovinare; leggi prima di modificare.\n- Per i compiti con più passi pubblica il piano con il tool `todo` e aggiornalo.\n- Se un'azione viene negata, non riprovarla identica: proponi un'alternativa.\n- Rispondi nella lingua dell'utente, in modo conciso, e riporta cosa hai fatto davvero.\n");
    s.push_str(&format!("- Modalità di approvazione: {}. Sandbox: {:?}.\n", input.policy.mode, input.tool_ctx.sandbox));
    for extra in &input.system_extra {
        if !extra.trim().is_empty() {
            s.push('\n');
            s.push_str(extra.trim());
            s.push('\n');
        }
    }
    if input.agent.tools.iter().any(|t| t == "*" || t == crate::a2ui::TOOL) {
        s.push('\n');
        s.push_str(crate::a2ui::prompt_hint());
    }
    if let Some(schema) = &input.agent.output_schema {
        s.push_str(&format!(
            "\n# Formato della risposta finale\nLa risposta finale deve essere solo un JSON conforme a questo JSON Schema, senza testo prima o dopo:\n{}\n",
            serde_json::to_string_pretty(schema).unwrap_or_default()
        ));
    }
    if !skills.is_empty() {
        s.push_str("\n# Skill disponibili (caricale con il tool `skill` quando servono)\n");
        for sk in skills {
            s.push_str(&format!("- {}: {}\n", sk.name, sk.description));
        }
    }
    s
}

fn estimate_tokens(msgs: &[Msg]) -> u64 {
    msgs.iter()
        .map(|m| {
            m.text().len() as u64 / 3
                + m.tool_calls.as_ref().map(|t| t.iter().map(|c| c.function.arguments.len() as u64 / 3).sum()).unwrap_or(0)
                + 4
        })
        .sum()
}

struct Emitter<'a> {
    host: &'a dyn RunHost,
    run_id: String,
}

impl Emitter<'_> {
    fn emit(&self, e: AgEvent) {
        self.host.emit(&self.run_id, e);
    }
}

#[derive(Default)]
struct PendingCall {
    id: String,
    name: String,
    args: String,
    started: bool,
}

/// How the tool calls of one turn are grouped for execution.
#[derive(Clone, Copy, PartialEq, Eq)]
enum BatchKind {
    /// Runs alone, in order (anything with side effects, and the other internal tools).
    Single,
    /// Consecutive read-only registry tools run concurrently.
    Reads,
    /// Consecutive `agent` calls run concurrently, up to `max_parallel_subagents`.
    Subagents,
}

/// Does a call of this tool change something outside the conversation (files, shell, browser,
/// computer)? What the `check` pass looks at.
fn is_acting_tool(registry: &ToolRegistry, name: &str) -> bool {
    name == crate::code::TOOL || registry.get(name).is_some_and(|t| matches!(t.risk(), Risk::Write | Risk::Exec | Risk::Computer))
}

/// Name of the AG-UI CUSTOM event that says which model handled a call (only in runs with roles or cloud escalation).
pub const MODEL_EVENT: &str = "aiw.model";
/// Name of the AG-UI CUSTOM event emitted once at the start of a run with roles: who does what.
pub const ROLES_EVENT: &str = "aiw.roles";
/// Name of the AG-UI CUSTOM event with the verdict of the `check` pass.
pub const CHECK_EVENT: &str = "aiw.check";
/// Name of the AG-UI CUSTOM event emitted when the cloud token budget is exhausted and a turn stays local.
pub const CLOUD_BUDGET_EVENT: &str = "aiw.cloud_budget";
/// Name of the AG-UI CUSTOM event emitted when a turn escalates to a cloud model (vision or long_context).
pub const ESCALATION_EVENT: &str = "aiw.escalation";

/// Name of the AG-UI CUSTOM event emitted after a memory tool ran (the UI refreshes what it shows).
pub const MEMORY_EVENT: &str = "aiw.memory";

/// Name of the AG-UI CUSTOM event that carries a tool's image (screenshot) to the UI.
pub const IMAGE_EVENT: &str = "aiw.image";

/// `data:image/png;base64,AAAA` → `("image/png", "AAAA")`.
fn split_data_url(url: &str) -> Option<(&str, &str)> {
    let (head, data) = url.strip_prefix("data:")?.split_once(',')?;
    let mime = head.strip_suffix(";base64")?.split(';').next().filter(|m| !m.is_empty())?;
    Some((mime, data))
}

/// Largest image (base64 characters) sent to the UI as an `aiw.image` event: events are kept in
/// memory and in the database for the life of the run, so a huge screenshot must not go in.
const MAX_IMAGE_B64: usize = 1_500_000;
/// Most `aiw.image` events one tool result can produce.
const MAX_IMAGES_PER_RESULT: usize = 4;

/// One `aiw.image` event per image a tool returned, to emit right after its `TOOL_CALL_RESULT`.
/// The model gets the same images as a message (see the loop); the UI shows them in the tool card.
///
/// Images over [`MAX_IMAGE_B64`] are left out, and so is everything past the first
/// [`MAX_IMAGES_PER_RESULT`]; when something is left out the second value is a short note for the
/// tool result text.
fn image_events(tool_call_id: &str, images: &[String]) -> (Vec<AgEvent>, Option<String>) {
    let mut events = Vec::new();
    let mut skipped = 0usize;
    for (mime, data) in images.iter().filter_map(|url| split_data_url(url)) {
        if data.len() > MAX_IMAGE_B64 || events.len() >= MAX_IMAGES_PER_RESULT {
            tracing::warn!(tool_call_id, bytes = data.len(), "image not sent to the UI (too large or over the per-result limit)");
            skipped += 1;
            continue;
        }
        events.push(AgEvent::Custom { name: IMAGE_EVENT.into(), value: json!({"toolCallId": tool_call_id, "mime": mime, "data": data}) });
    }
    let note = (skipped > 0).then(|| {
        format!(
            "(Immagini non mostrate nell'interfaccia: {skipped}, troppo grandi o oltre il limite di {MAX_IMAGES_PER_RESULT} per risultato.)"
        )
    });
    (events, note)
}

/// A run cut short can end between an assistant message with tool calls and the results of some of
/// them. Chat templates reject such a history, so the missing results are filled in.
fn seal_dangling_tool_calls(msgs: &mut Vec<ChatMessage>) {
    let answered: HashSet<String> = msgs.iter().filter_map(|m| m.tool_call_id.clone()).collect();
    let missing: Vec<ChatMessage> = msgs
        .iter()
        .flat_map(|m| m.tool_calls.iter().flatten())
        .filter(|c| !answered.contains(&c.id))
        .map(|c| ChatMessage {
            id: new_id("msg"),
            role: "tool".into(),
            content: "ERRORE: strumento non eseguito, il run è stato interrotto prima.".into(),
            reasoning: None,
            tool_calls: None,
            tool_call_id: Some(c.id.clone()),
            name: Some(c.name.clone()),
            attachments: None,
            created_at: now_rfc3339(),
        })
        .collect();
    msgs.extend(missing);
}

/// Delegates `task` to another agent in an isolated context: SubagentStart/Stop hooks, the
/// SUBAGENT_* events and the audit entry. Used by the `agent` tool and by the team strategies.
pub(crate) async fn delegate(input: &RunInput, host: &Arc<dyn RunHost>, agent_id: &str, task: &str) -> ToolOutput {
    let audit = |decision: &str, detail: String| {
        host.audit(AuditEntry {
            id: new_id("aud"),
            ts: now_rfc3339(),
            run_id: Some(input.run_id.clone()),
            actor: "agent".into(),
            action: "tool".into(),
            tool: Some("agent".into()),
            decision: Some(decision.into()),
            detail,
        });
    };
    let mut task = task.to_string();
    // SubagentStart hooks: the matcher applies to the agent id.
    let start = run_hooks(
        &input.hooks,
        "SubagentStart",
        Some(agent_id),
        &json!({"agent": agent_id, "task": task, "run_id": input.run_id, "depth": input.depth}),
    )
    .await;
    if let Some(reason) = start.block {
        audit("deny", format!("hook: {reason}"));
        return ToolOutput::error(format!("Negato da un hook: {reason}"));
    }
    if let Some(t) = start.updated_input.as_ref().and_then(|u| u.get("task")).and_then(|t| t.as_str()) {
        task = t.to_string();
    }
    for c in start.context {
        task.push_str(&format!("\n\n[contesto aggiunto da un hook]\n{c}"));
    }
    let sub_id = new_id("sub");
    let sub_run = new_id("run");
    host.emit(
        &input.run_id,
        AgEvent::SubagentStarted { subagent_id: sub_id.clone(), name: agent_id.to_string(), run_id: Some(sub_run.clone()) },
    );
    audit("allow", format!("subagente {agent_id}: {}", task.chars().take(120).collect::<String>()));
    let r = host.subagent(input, agent_id, &task, &sub_run).await;
    let (mut out, res) = match r {
        Ok(t) => (ToolOutput::text(t.clone()), Some(t)),
        Err(e) => (ToolOutput::error(format!("subagente fallito: {e}")), None),
    };
    let stop = run_hooks(
        &input.hooks,
        "SubagentStop",
        Some(agent_id),
        &json!({"agent": agent_id, "task": task, "result": out.content, "is_error": out.is_error, "run_id": input.run_id}),
    )
    .await;
    for c in stop.context {
        out.content.push_str(&format!("\n\n[hook] {c}"));
    }
    host.emit(&input.run_id, AgEvent::SubagentFinished { subagent_id: sub_id, result: res.map(|r| r.chars().take(300).collect()) });
    out
}

pub struct AgentRunner;

/// Holds back the visible text of an answer that starts with `{` (or a code fence): it may be a
/// tool call written as bare JSON, which must not flash in the chat.
#[derive(Default)]
struct JsonGate {
    holding: Option<bool>,
    held: String,
}

impl JsonGate {
    fn feed(&mut self, s: String) -> String {
        if self.holding.is_none() {
            match s.trim_start().chars().next() {
                None => return s,
                Some(c) => self.holding = Some(c == '{' || c == '`'),
            }
        }
        if self.holding == Some(true) {
            self.held.push_str(&s);
            String::new()
        } else {
            s
        }
    }

    fn take(&mut self) -> String {
        std::mem::take(&mut self.held)
    }
}

impl AgentRunner {
    pub async fn run(input: RunInput, host: Arc<dyn RunHost>) -> Result<RunOutcome> {
        let (outcome, res) = Self::run_partial(input, host).await;
        res.map(|()| outcome)
    }

    /// Like [`AgentRunner::run`], but what the run produced comes back even when it was cancelled
    /// or failed: the messages, with every tool call answered, so that they can be stored and the
    /// next turn knows what already happened (files were written, commands ran).
    pub async fn run_partial(input: RunInput, host: Arc<dyn RunHost>) -> (RunOutcome, Result<()>) {
        let mut outcome = RunOutcome::default();
        let res = Self::drive(&input, host, &mut outcome).await;
        if res.is_err() {
            seal_dangling_tool_calls(&mut outcome.new_messages);
        }
        (outcome, res)
    }

    async fn drive(input: &RunInput, host: Arc<dyn RunHost>, outcome: &mut RunOutcome) -> Result<()> {
        let ev = Emitter { host: host.as_ref(), run_id: input.run_id.clone() };
        let skills = host.skills_for(input);
        let registry = host.tools();
        let mut specs: Vec<ToolSpec> = registry
            .all()
            .into_iter()
            .filter(|t| {
                registry.is_enabled(t.name())
                    && t.available().is_ok()
                    && input.agent.tools.iter().any(|n| n == t.name() || (n == "*" && !t.explicit_grant()))
            })
            .map(|t| ToolSpec::function(t.name(), t.description(), t.parameters()))
            .collect();
        specs.extend(internal_specs(input, &skills, host.memory_enabled(), host.kb_available(input)));

        let mut state = RunState {
            runtime: Some(input.profile.runtime_id.clone()),
            model: Some(input.profile.model.clone()),
            todos: None,
            usage: None,
            shared: None,
        };
        ev.emit(AgEvent::RunStarted { thread_id: input.thread_id.clone(), run_id: input.run_id.clone() });
        ev.emit(AgEvent::StateSnapshot { snapshot: state.clone() });

        // UserPromptSubmit hooks may block the prompt or add context.
        let hook = run_hooks(&input.hooks, "UserPromptSubmit", None, &json!({"prompt": input.user_input, "run_id": input.run_id})).await;
        if let Some(reason) = hook.block {
            ev.emit(AgEvent::RunError { message: format!("Prompt bloccato da un hook: {reason}"), code: Some("hook_blocked".into()) });
            return Err(Error::Denied(reason));
        }
        // SessionStart hooks run once, when a top-level run opens a conversation. They cannot block.
        let mut start_context = Vec::new();
        if input.depth == 0 && input.history.is_empty() {
            let start = run_hooks(
                &input.hooks,
                "SessionStart",
                None,
                &json!({"session_id": input.thread_id, "run_id": input.run_id, "agent": input.agent.id}),
            )
            .await;
            if let Some(reason) = start.block {
                tracing::info!("SessionStart hook asked to block: {reason} (ignored: a session start cannot be blocked)");
            }
            start_context = start.context;
        }
        let mut system = system_prompt(input, &skills);
        if !start_context.is_empty() {
            system.push_str("\n# Contesto di avvio sessione\n");
            for c in &start_context {
                system.push_str(c.trim());
                system.push('\n');
            }
        }
        let mut messages = vec![Msg::system(system)];
        messages.extend(input.history.iter().cloned());
        let mut user_text = input.task_text();
        for c in hook.context {
            user_text.push_str(&format!("\n\n[contesto aggiunto da un hook]\n{c}"));
        }
        messages.push(user_msg(user_text, &input.user_extra.images));
        outcome.new_messages.push(ChatMessage {
            id: new_id("msg"),
            role: "user".into(),
            content: input.user_input.clone(),
            reasoning: None,
            tool_calls: None,
            tool_call_id: None,
            name: None,
            attachments: None,
            created_at: now_rfc3339(),
        });

        let backend = match host.backend(&input.profile).await {
            Ok(b) => b,
            Err(e) => {
                ev.emit(AgEvent::RunError { message: format!("Runtime non disponibile: {e}"), code: Some("runtime".into()) });
                return Err(e);
            }
        };
        let mut routing = Routing::new(input.profile.clone(), backend, input.roles.clone());
        if let Some(plan) = routing.plan() {
            let label = |r: ModelRole| {
                let m = plan.model(r).map(|m| &m.profile).unwrap_or(&input.profile);
                json!({"model": m.model, "runtime": m.runtime_id})
            };
            ev.emit(AgEvent::Custom {
                name: ROLES_EVENT.into(),
                value: json!({
                    "mode": plan.mode,
                    "plan": label(ModelRole::Plan), "act": label(ModelRole::Act),
                    "check": plan.check_enabled.then(|| label(ModelRole::Check)),
                    "summarize": label(ModelRole::Summarize),
                    "single": plan.distinct_models(&input.profile) == 1,
                    "notes": plan.notes,
                }),
            });
        }
        // Check pass (roles): did the run use a tool that writes or acts, and how many extra rounds were spent.
        let mut acted: Vec<(String, String)> = Vec::new();
        let mut check_rounds = 0u32;
        let mut strip_images = false;
        // Tool errors of the latest batch that the model has not retried yet (self-check, below).
        let mut unresolved: Vec<(String, String)> = Vec::new();
        let mut self_checks = 0u32;
        let mut format_retried = false;
        // Reasoning (`auto`): on for the first model call and for the call after a failure.
        let mut made_call = false;
        let mut after_failure = false;
        // Text of the previous turn, kept for the answer when the budget runs out.
        let mut last_text = String::new();

        for turn in 0..input.agent.max_turns.max(1) {
            if input.tool_ctx.cancel.is_cancelled() {
                ev.emit(AgEvent::RunError { message: "Run annullato".into(), code: Some("cancelled".into()) });
                return Err(Error::Cancelled);
            }
            if let Some(reason) = input.budget.exceeded() {
                ev.emit(AgEvent::Custom { name: "aiw.budget_exceeded".into(), value: json!({"reason": reason}) });
                outcome.final_text =
                    format!("{last_text}\n\n(Budget del run esaurito: {reason}. Dimmi se devo continuare.)").trim().to_string();
                outcome.ended = RunEnd::Budget;
                break;
            }
            if input.depth == 0 {
                let cp = host.checkpoint(input, &outcome.new_messages).await;
                if let Some(reason) = cp.stop {
                    ev.emit(AgEvent::Custom { name: "aiw.stopped".into(), value: json!({"reason": reason}) });
                    outcome.final_text = last_text.clone();
                    outcome.ended = RunEnd::Stopped;
                    break;
                }
                for text in cp.instructions {
                    let note = format!("[Istruzione dell'utente, arrivata mentre lavoravi] {}", text.trim());
                    messages.push(Msg::user(note.clone()));
                    ev.emit(AgEvent::Custom { name: "aiw.instruction".into(), value: json!({"text": text.trim()}) });
                    outcome.new_messages.push(ChatMessage {
                        id: new_id("msg"),
                        role: "user".into(),
                        content: note,
                        reasoning: None,
                        tool_calls: None,
                        tool_call_id: None,
                        name: Some(INSTRUCTION_NAME.into()),
                        attachments: None,
                        created_at: now_rfc3339(),
                    });
                }
            }
            let site = CallSite { first_call: !made_call, after_failure };
            let role = roles::role_for_call(site);
            let mut picked = routing.pick(role, &host).await;
            let mut escalation_reason: Option<&'static str> = None;

            // Pre-turn hybrid escalation & cloud budget enforcement.
            let is_cloud = |p: &roles::Picked| p.profile.runtime_id == "remote-openai";
            let local_ctx_max = effective_context(picked.profile.params.context, picked.backend.served_context());
            let est_prompt_tokens = estimate_tokens(&messages);

            if is_cloud(&picked) {
                let allowed = input.hybrid.as_ref().is_none_or(|h| h.allows_cloud());
                if !allowed {
                    picked = routing.base().clone();
                } else if input.budget.cloud_budget_exceeded() {
                    let used = input.budget.used_cloud_tokens();
                    let limit = input.budget.cloud_budget_limit().unwrap_or(0);
                    ev.emit(AgEvent::Custom {
                        name: CLOUD_BUDGET_EVENT.into(),
                        value: json!({
                            "used": used,
                            "limit": limit,
                            "role": role.as_str(),
                            "fallback": "local",
                            "message": format!("Budget cloud esaurito ({used}/{limit} token): il turno resta sul modello locale."),
                        }),
                    });
                    picked = routing.base().clone();
                } else if picked.role.is_some() && input.hybrid.as_ref().is_some_and(|h| h.mode == "hybrid_ask") {
                    let req = ApprovalRequest {
                        id: new_id("apr"),
                        run_id: input.run_id.clone(),
                        tool: "cloud_escalation".into(),
                        args: json!({"role": role.as_str(), "model": picked.profile.model, "runtime": picked.profile.runtime_id}),
                        risk: "medium".into(),
                        reason: format!("Invia il turno {} al modello cloud `{}`?", role.as_str(), picked.profile.model),
                    };
                    if !host.approve(req).await {
                        picked = routing.base().clone();
                    }
                }
            } else if let Some(hybrid) = &input.hybrid {
                if hybrid.allows_cloud() {
                    let want_vision = !strip_images
                        && needs_vision(&messages)
                        && !hybrid.local_supports_vision
                        && hybrid.allows_role("vision")
                        && hybrid.vision_profile.is_some();
                    let want_long_ctx = est_prompt_tokens > local_ctx_max as u64
                        && hybrid.allows_role("long_context")
                        && hybrid.long_context_profile.is_some();
                    let target = if want_vision {
                        hybrid.vision_profile.as_ref().map(|p| (p, "vision"))
                    } else if want_long_ctx {
                        hybrid.long_context_profile.as_ref().map(|p| (p, "long_context"))
                    } else {
                        None
                    };
                    if let Some((cloud_prof, reason)) = target {
                        if input.budget.cloud_budget_exceeded() {
                            let used = input.budget.used_cloud_tokens();
                            let limit = input.budget.cloud_budget_limit().unwrap_or(0);
                            ev.emit(AgEvent::Custom {
                                name: CLOUD_BUDGET_EVENT.into(),
                                value: json!({
                                    "used": used,
                                    "limit": limit,
                                    "role": reason,
                                    "fallback": "local",
                                    "message": format!("Budget cloud esaurito ({used}/{limit} token): il turno {reason} resta sul modello locale."),
                                }),
                            });
                        } else {
                            let approved = if hybrid.mode == "hybrid_ask" {
                                let req = ApprovalRequest {
                                    id: new_id("apr"),
                                    run_id: input.run_id.clone(),
                                    tool: "cloud_escalation".into(),
                                    args: json!({"reason": reason, "model": cloud_prof.model, "runtime": cloud_prof.runtime_id, "estimated_tokens": est_prompt_tokens}),
                                    risk: "medium".into(),
                                    reason: format!("Escalation al modello cloud `{}` per `{reason}`?", cloud_prof.model),
                                };
                                host.approve(req).await
                            } else {
                                true
                            };
                            if approved {
                                match host.backend(cloud_prof).await {
                                    Ok(cloud_backend) => {
                                        picked = roles::Picked {
                                            profile: cloud_prof.clone(),
                                            backend: cloud_backend,
                                            can_reason: false,
                                            role: Some(role),
                                        };
                                        escalation_reason = Some(reason);
                                        ev.emit(AgEvent::Custom {
                                            name: ESCALATION_EVENT.into(),
                                            value: json!({
                                                "reason": reason,
                                                "model": cloud_prof.model,
                                                "runtime": cloud_prof.runtime_id,
                                                "estimated_tokens": est_prompt_tokens,
                                                "local_context": local_ctx_max,
                                            }),
                                        });
                                    }
                                    Err(e) => {
                                        tracing::warn!("cloud escalation ({reason}) unavailable, staying local: {e}");
                                    }
                                }
                            }
                        }
                    }
                }
            }

            let ctx_max = effective_context(picked.profile.params.context, picked.backend.served_context());
            // Context compaction (P10).
            if estimate_tokens(&messages) as f64 > input.compact_at * ctx_max as f64 && messages.len() > 6 {
                let pre = run_hooks(
                    &input.hooks,
                    "PreCompact",
                    None,
                    &json!({"run_id": input.run_id, "messages": messages.len(), "estimated_tokens": estimate_tokens(&messages)}),
                )
                .await;
                if let Some(reason) = pre.block {
                    tracing::info!("PreCompact hook blocked the compaction for this turn: {reason}");
                } else {
                    let summ = routing.pick(ModelRole::Summarize, &host).await;
                    if routing.active() {
                        Self::announce(&ev, &summ, None, None);
                    }
                    if let Some(n) = compact(&mut messages, summ.backend.as_ref(), &summ.profile.model, input).await {
                        ev.emit(AgEvent::Custom { name: "aiw.compacted".into(), value: json!({"removed_messages": n}) });
                    }
                }
            }
            let strip_for_turn = strip_images
                || (!is_cloud(&picked)
                    && input.hybrid.as_ref().is_some_and(|h| !h.local_supports_vision)
                    && has_images(&messages)
                    && !needs_vision(&messages));
            let req_messages = if strip_for_turn { without_images(&messages) } else { messages.clone() };
            let req = ChatRequest {
                model: picked.profile.model.clone(),
                messages: req_messages,
                tools: specs.clone(),
                temperature: picked.profile.params.temperature,
                top_p: picked.profile.params.top_p,
                max_tokens: picked.profile.params.max_tokens,
                stop: vec![],
                thinking: if routing.active() {
                    roles::role_thinking(role, picked.can_reason, input.thinking, picked.profile.params.thinking_budget)
                } else {
                    thinking::resolve(input.thinking, input.profile.params.thinking_budget, site)
                },
            };
            let turn_is_cloud = is_cloud(&picked);
            let stream = match picked.backend.chat(req, input.tool_ctx.cancel.clone()).await {
                Ok(s) => s,
                Err(e) if !strip_images && has_images(&messages) && looks_like_vision_error(&e.to_string()) => {
                    strip_images = true;
                    tracing::info!("backend rejected images; retrying without them: {e}");
                    continue;
                }
                Err(Error::Cancelled) => {
                    ev.emit(AgEvent::RunError { message: "Run annullato".into(), code: Some("cancelled".into()) });
                    return Err(Error::Cancelled);
                }
                Err(e) => {
                    ev.emit(AgEvent::RunError { message: format!("Errore del runtime: {e}"), code: Some("runtime".into()) });
                    return Err(e);
                }
            };
            input.budget.record_turn();
            made_call = true;
            // The stored message keeps the id its live events carry, so that clients can refer to it (feedback).
            let msg_id = new_id("msg");
            if routing.active() || escalation_reason.is_some() {
                Self::announce(&ev, &picked, Some(&msg_id), escalation_reason);
            }
            let (text, reasoning, mut calls, usage, stream_error) = Self::consume(stream, &ev, turn, &msg_id).await;
            if let Some(e) = stream_error {
                // Keep what the model had said before the stream broke (cancellation included);
                // tool calls that were still being written are dropped.
                if !text.trim().is_empty() {
                    outcome.new_messages.push(ChatMessage {
                        id: msg_id.clone(),
                        role: "assistant".into(),
                        content: text,
                        reasoning: (!reasoning.is_empty()).then_some(reasoning),
                        tool_calls: None,
                        tool_call_id: None,
                        name: None,
                        attachments: None,
                        created_at: now_rfc3339(),
                    });
                }
                let (message, code) = match &e {
                    Error::Cancelled => ("Run annullato".to_string(), "cancelled"),
                    e => (format!("Errore del runtime: {e}"), "runtime"),
                };
                ev.emit(AgEvent::RunError { message, code: Some(code.into()) });
                return Err(e);
            }
            if let Some(u) = usage {
                let total_turn = u.prompt_tokens + u.completion_tokens;
                input.budget.record_tokens(total_turn);
                if turn_is_cloud {
                    input.budget.record_cloud_tokens(total_turn);
                }
                let mut acc = outcome.usage.clone();
                acc.prompt_tokens = u.prompt_tokens.max(acc.prompt_tokens);
                acc.completion_tokens += u.completion_tokens;
                acc.tokens_per_s = u.tokens_per_s.or(acc.tokens_per_s);
                acc.context_used = Some(total_turn);
                acc.context_max = Some(ctx_max);
                outcome.usage = acc;
                state.usage = Some(outcome.usage.clone());
                ev.emit(AgEvent::StateSnapshot { snapshot: state.clone() });
            } else if turn_is_cloud {
                // Fallback accounting when a remote provider omits usage in its stream.
                let est = est_prompt_tokens + (text.len() as u64 / 3);
                input.budget.record_cloud_tokens(est);
            }
            // Fallback: tool calls written as text.
            let mut text = text;
            if calls.is_empty() && has_text_tool_call(&text) {
                let (clean, mut parsed) = extract_text_tool_calls(&text);
                text = clean;
                if parsed.is_empty() {
                    if let Some(c) = bare_json_call(&text) {
                        parsed.push(c);
                        text = String::new();
                    }
                }
                for (i, (name, args)) in parsed.into_iter().enumerate() {
                    let id = format!("call_{}_{i}", new_id("t"));
                    ev.emit(AgEvent::ToolCallStart { tool_call_id: id.clone(), tool_call_name: name.clone(), parent_message_id: None });
                    ev.emit(AgEvent::ToolCallArgs { tool_call_id: id.clone(), delta: args.to_string() });
                    ev.emit(AgEvent::ToolCallEnd { tool_call_id: id.clone() });
                    calls.push(PendingCall { id, name, args: args.to_string(), started: true });
                }
            }
            last_text.clone_from(&text);
            let tool_calls: Vec<ToolCall> = calls
                .iter()
                .map(|c| ToolCall {
                    id: c.id.clone(),
                    name: c.name.clone(),
                    arguments: if c.args.trim().is_empty() { "{}".into() } else { c.args.clone() },
                })
                .collect();
            messages.push(Msg {
                role: "assistant".into(),
                content: if text.is_empty() && !tool_calls.is_empty() { None } else { Some(MsgContent::Text(text.clone())) },
                tool_calls: (!tool_calls.is_empty()).then(|| {
                    tool_calls
                        .iter()
                        .map(|t| OaiToolCall {
                            id: t.id.clone(),
                            kind: "function".into(),
                            function: OaiFunctionCall { name: t.name.clone(), arguments: t.arguments.clone() },
                        })
                        .collect()
                }),
                ..Default::default()
            });
            outcome.new_messages.push(ChatMessage {
                id: msg_id,
                role: "assistant".into(),
                content: text.clone(),
                reasoning: (!reasoning.is_empty()).then_some(reasoning),
                tool_calls: (!tool_calls.is_empty()).then(|| tool_calls.clone()),
                tool_call_id: None,
                name: None,
                attachments: None,
                created_at: now_rfc3339(),
            });
            if tool_calls.is_empty() {
                // A `<tool_call>` block that could not be parsed is a failed call, not an answer.
                if text.contains("<tool_call>") {
                    unresolved.push((
                        "tool_call".into(),
                        "il blocco <tool_call> non è JSON valido (controlla parentesi e virgolette) o non indica \"name\" e \"arguments\": riscrivilo".into(),
                    ));
                }
                // Small local models often report success right after a failed tool call. Before
                // accepting the final answer, hand the errors back once (at most twice per run).
                if !unresolved.is_empty() && self_checks < MAX_SELF_CHECKS && turn + 1 < input.agent.max_turns {
                    self_checks += 1;
                    let note = self_check_note(&unresolved);
                    ev.emit(AgEvent::Custom {
                        name: "aiw.self_check".into(),
                        value: json!({"failed": unresolved.iter().map(|(n, _)| n).collect::<Vec<_>>()}),
                    });
                    messages.push(Msg::user(note.clone()));
                    outcome.new_messages.push(ChatMessage {
                        id: new_id("msg"),
                        role: "user".into(),
                        content: note,
                        reasoning: None,
                        tool_calls: None,
                        tool_call_id: None,
                        name: Some(SELF_CHECK_NAME.into()),
                        attachments: None,
                        created_at: now_rfc3339(),
                    });
                    unresolved.clear();
                    after_failure = true;
                    continue;
                }
                // Structured output: the answer must be JSON that conforms to the schema. The model
                // gets one chance to fix it; after that the text is kept as it is.
                if let Some(schema) = &input.agent.output_schema {
                    let checked = crate::schema::extract_json(&text)
                        .ok_or_else(|| vec!["la risposta non contiene un JSON valido".to_string()])
                        .and_then(|v| crate::schema::validate(schema, &v).map(|()| v));
                    match checked {
                        Ok(v) => {
                            if let Some(note) =
                                Self::maybe_check(&mut routing, &host, input, &ev, &acted, &mut check_rounds, turn, &text).await
                            {
                                Self::push_check_feedback(&mut messages, outcome, note);
                                after_failure = true;
                                continue;
                            }
                            outcome.final_text = v.to_string();
                            outcome.structured = Some(v);
                            break;
                        }
                        Err(errors) if !format_retried && turn + 1 < input.agent.max_turns => {
                            format_retried = true;
                            after_failure = true;
                            let note = format!(
                                "[Controllo del formato] La risposta non rispetta lo schema richiesto:\n{}\nRispondi di nuovo solo con il JSON corretto.",
                                errors.iter().map(|e| format!("- {e}")).collect::<Vec<_>>().join("\n")
                            );
                            ev.emit(AgEvent::Custom { name: FORMAT_CHECK_NAME.into(), value: json!({"errors": errors}) });
                            messages.push(Msg::user(note.clone()));
                            outcome.new_messages.push(ChatMessage {
                                id: new_id("msg"),
                                role: "user".into(),
                                content: note,
                                reasoning: None,
                                tool_calls: None,
                                tool_call_id: None,
                                name: Some(FORMAT_CHECK_NAME.into()),
                                attachments: None,
                                created_at: now_rfc3339(),
                            });
                            continue;
                        }
                        Err(errors) => ev.emit(AgEvent::Custom { name: "aiw.format_error".into(), value: json!({"errors": errors}) }),
                    }
                }
                if let Some(note) = Self::maybe_check(&mut routing, &host, input, &ev, &acted, &mut check_rounds, turn, &text).await {
                    Self::push_check_feedback(&mut messages, outcome, note);
                    after_failure = true;
                    continue;
                }
                outcome.final_text = text;
                break;
            }
            unresolved.clear();
            // Execute in the order the model asked for: consecutive read-only registry tools
            // run concurrently as one batch; anything with side effects (and internal tools such
            // as todo/agent/skill) runs alone, so a later read sees the effect of an earlier write.
            let mut results: BTreeMap<usize, (ToolCall, ToolOutput)> = BTreeMap::new();
            // Consecutive `agent` calls form a batch of their own (independent jobs), run with
            // limited concurrency.
            let mut batches: Vec<(BatchKind, Vec<(usize, ToolCall)>)> = Vec::new();
            for (i, tc) in tool_calls.iter().enumerate() {
                let kind = if tc.name == "agent" {
                    BatchKind::Subagents
                } else if registry.get(&tc.name).map(|t| t.risk() == Risk::Read).unwrap_or(false) {
                    BatchKind::Reads
                } else {
                    BatchKind::Single
                };
                match batches.last_mut() {
                    Some((k, b)) if kind != BatchKind::Single && *k == kind => b.push((i, tc.clone())),
                    _ => batches.push((kind, vec![(i, tc.clone())])),
                }
            }
            'batches: for (kind, batch) in batches {
                let futs = batch.into_iter().map(|(i, tc)| {
                    let host = host.clone();
                    let skills = &skills;
                    let state = &state;
                    async move {
                        let out = Self::exec_tool(&tc, input, host, skills, state).await;
                        (i, tc, out)
                    }
                });
                let done: Vec<_> = if kind == BatchKind::Subagents {
                    futures::stream::iter(futs).buffer_unordered(input.max_parallel_subagents.max(1)).collect().await
                } else {
                    futures::future::join_all(futs).await
                };
                for (i, tc, (out, new_todos)) in done {
                    if let Some(t) = new_todos {
                        state.todos = Some(t);
                        ev.emit(AgEvent::StateSnapshot { snapshot: state.clone() });
                    }
                    results.insert(i, (tc, out));
                }
                if input.tool_ctx.cancel.is_cancelled() {
                    break 'batches;
                }
            }
            let mut images = Vec::new();
            let mut handoff: Option<(String, String)> = None;
            let mut batch_failed = false;
            for (_, (tc, out)) in results {
                batch_failed |= out.is_error;
                if tc.name == crate::internal::HANDOFF && !out.is_error && handoff.is_none() {
                    let a: Value = serde_json::from_str(&tc.arguments).unwrap_or_default();
                    let to = a["agent"].as_str().unwrap_or_default().to_string();
                    handoff = Some((to, a["summary"].as_str().unwrap_or_default().trim().to_string()));
                }
                let content = aiw_tools::truncate_middle(&out.content, MAX_TOOL_OUTPUT);
                if !out.is_error && is_acting_tool(&registry, &tc.name) {
                    acted.push((tc.name.clone(), content.chars().take(300).collect()));
                }
                // User/policy denials are final: they are not handed back by the self-check.
                if out.is_error && !content.starts_with("Negato") && content != "annullato" {
                    unresolved.push((tc.name.clone(), content.chars().take(300).collect()));
                }
                let content = if out.is_error { format!("ERRORE: {content}") } else { content };
                let (img_events, img_note) = image_events(&tc.id, &out.images);
                let content = match img_note {
                    Some(note) => format!("{content}\n{note}"),
                    None => content,
                };
                ev.emit(AgEvent::ToolCallResult { message_id: new_id("msg"), tool_call_id: tc.id.clone(), content: content.clone() });
                messages.push(Msg::tool(&tc.id, &tc.name, &content));
                outcome.new_messages.push(ChatMessage {
                    id: new_id("msg"),
                    role: "tool".into(),
                    content,
                    reasoning: None,
                    tool_calls: None,
                    tool_call_id: Some(tc.id.clone()),
                    name: Some(tc.name.clone()),
                    attachments: None,
                    created_at: now_rfc3339(),
                });
                for e in img_events {
                    ev.emit(e);
                }
                for img in out.images {
                    images.push((tc.name.clone(), img));
                }
            }
            after_failure = batch_failed;
            // A handoff ends the run: the answer says who continues, the engine starts that agent.
            if let Some((to, summary)) = handoff {
                let name = host.handoff_target(input, &to).unwrap_or_else(|_| to.clone());
                let note = format!("Passo la conversazione a {name}: {summary}");
                let msg_id = new_id("msg");
                ev.emit(AgEvent::TextMessageStart { message_id: msg_id.clone(), role: "assistant".into() });
                ev.emit(AgEvent::TextMessageContent { message_id: msg_id.clone(), delta: note.clone() });
                ev.emit(AgEvent::TextMessageEnd { message_id: msg_id });
                ev.emit(AgEvent::Custom {
                    name: "aiw.handoff".into(),
                    value: json!({"from": input.agent.id, "to": to, "to_name": name, "summary": summary}),
                });
                outcome.new_messages.push(ChatMessage {
                    id: new_id("msg"),
                    role: "assistant".into(),
                    content: note.clone(),
                    reasoning: None,
                    tool_calls: None,
                    tool_call_id: None,
                    name: None,
                    attachments: None,
                    created_at: now_rfc3339(),
                });
                outcome.final_text = note;
                outcome.handoff = Some((to, summary));
                outcome.ended = RunEnd::Handoff;
                break;
            }
            if !images.is_empty() {
                let mut parts = vec![ContentPart::Text {
                    text: format!(
                        "Immagini restituite dagli strumenti: {}",
                        images.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>().join(", ")
                    ),
                }];
                parts.extend(images.into_iter().map(|(_, url)| ContentPart::ImageUrl { image_url: ImageUrl { url } }));
                messages.push(Msg { role: "user".into(), content: Some(MsgContent::Parts(parts)), ..Default::default() });
            }
            if turn + 1 == input.agent.max_turns {
                outcome.final_text = format!("{text}\n\n(Limite di {} turni raggiunto: dimmi se devo continuare.)", input.agent.max_turns)
                    .trim()
                    .to_string();
                outcome.ended = RunEnd::TurnLimit;
            }
        }
        let stop = run_hooks(&input.hooks, "Stop", None, &json!({"run_id": input.run_id, "final": outcome.final_text})).await;
        if let Some(r) = stop.block {
            tracing::info!("stop hook asked to continue: {r} (not supported in v0.1, recorded only)");
        }
        ev.emit(AgEvent::RunFinished {
            thread_id: input.thread_id.clone(),
            run_id: input.run_id.clone(),
            result: Some(match &outcome.structured {
                Some(j) => json!({"text": outcome.final_text, "json": j}),
                None => json!({"text": outcome.final_text}),
            }),
        });
        Ok(())
    }

    /// The small label of the inspector: which model handles this call, and in which role.
    fn announce(ev: &Emitter<'_>, picked: &roles::Picked, message_id: Option<&str>, escalation: Option<&str>) {
        let remote = matches!(picked.profile.runtime_id.as_str(), "remote-openai" | "aiw-peer");
        let mut val = json!({
            "role": picked.role.map(|r| r.as_str()),
            "model": picked.profile.model,
            "runtime": picked.profile.runtime_id,
            "messageId": message_id,
            "remote": remote,
        });
        if let Some(reason) = escalation {
            val["escalation"] = json!(reason);
        }
        ev.emit(AgEvent::Custom { name: MODEL_EVENT.into(), value: val });
    }

    /// Runs the `check` pass when it applies: roles with a check, a tool that acted, at most
    /// [`roles::MAX_CHECK_ROUNDS`] extra round per run, a turn left for the correction and budget left.
    #[allow(clippy::too_many_arguments)]
    async fn maybe_check(
        routing: &mut Routing,
        host: &Arc<dyn RunHost>,
        input: &RunInput,
        ev: &Emitter<'_>,
        acted: &[(String, String)],
        rounds: &mut u32,
        turn: u32,
        answer: &str,
    ) -> Option<String> {
        if !routing.check_enabled()
            || acted.is_empty()
            || *rounds >= roles::MAX_CHECK_ROUNDS
            || turn + 1 >= input.agent.max_turns
            || input.budget.exceeded().is_some()
            || input.tool_ctx.cancel.is_cancelled()
        {
            return None;
        }
        *rounds += 1;
        Self::final_check(routing, host, input, ev, acted, answer).await
    }

    fn push_check_feedback(messages: &mut Vec<Msg>, outcome: &mut RunOutcome, sentence: String) {
        let note = roles::feedback_note(&sentence);
        messages.push(Msg::user(note.clone()));
        outcome.new_messages.push(ChatMessage {
            id: new_id("msg"),
            role: "user".into(),
            content: note,
            reasoning: None,
            tool_calls: None,
            tool_call_id: None,
            name: Some(roles::CHECK_NAME.into()),
            attachments: None,
            created_at: now_rfc3339(),
        });
    }

    /// The `check` pass: a short review of what the run did before it declares itself finished.
    /// Returns the objection (one sentence) when the reviewer found a problem. Costs one model
    /// call, counted in the run budget; an error or an unreadable answer counts as a pass.
    async fn final_check(
        routing: &mut Routing,
        host: &Arc<dyn RunHost>,
        input: &RunInput,
        ev: &Emitter<'_>,
        actions: &[(String, String)],
        answer: &str,
    ) -> Option<String> {
        let mut picked = routing.pick(ModelRole::Check, host).await;
        if picked.profile.runtime_id == "remote-openai" && input.budget.cloud_budget_exceeded() {
            picked = routing.base().clone();
        }
        let check_is_cloud = picked.profile.runtime_id == "remote-openai";
        Self::announce(ev, &picked, None, None);
        let req = ChatRequest {
            model: picked.profile.model.clone(),
            messages: roles::check_messages(&input.user_input, actions, answer),
            temperature: Some(0.0),
            max_tokens: Some(200),
            thinking: roles::role_thinking(ModelRole::Check, picked.can_reason, input.thinking, None),
            ..Default::default()
        };
        let mut stream = match picked.backend.chat(req, input.tool_ctx.cancel.clone()).await {
            Ok(s) => s,
            Err(e) => {
                tracing::info!("check pass skipped: {e}");
                return None;
            }
        };
        input.budget.record_turn();
        let mut splitter = ThinkSplitter::default();
        let mut text = String::new();
        let collect = |pieces: Vec<Piece>, text: &mut String| {
            for p in pieces {
                if let Piece::Text(t) = p {
                    text.push_str(&t);
                }
            }
        };
        while let Some(d) = stream.next().await {
            match d {
                Ok(ChatDelta::Text(t)) => collect(splitter.push(&t), &mut text),
                Ok(ChatDelta::Usage(u)) => {
                    let total = u.prompt_tokens + u.completion_tokens;
                    input.budget.record_tokens(total);
                    if check_is_cloud {
                        input.budget.record_cloud_tokens(total);
                    }
                }
                Ok(_) => {}
                Err(e) => {
                    tracing::info!("check pass interrupted: {e}");
                    return None;
                }
            }
        }
        collect(splitter.finish(), &mut text);
        let objection = roles::parse_check(&text);
        ev.emit(AgEvent::Custom { name: CHECK_EVENT.into(), value: json!({"passed": objection.is_none(), "note": objection}) });
        objection
    }

    /// Streams one model turn, emitting text/reasoning/tool-call events. When the stream breaks
    /// (error or cancellation) what arrived so far is returned together with the error.
    async fn consume(
        mut stream: aiw_runtimes::DeltaStream,
        ev: &Emitter<'_>,
        turn: u32,
        msg_id: &str,
    ) -> (String, String, Vec<PendingCall>, Option<aiw_runtimes::TokenUsage>, Option<Error>) {
        let msg_id = msg_id.to_string();
        let reason_id = format!("{msg_id}_r");
        let (mut text, mut reasoning) = (String::new(), String::new());
        let (mut text_open, mut reason_open) = (false, false);
        let mut calls: BTreeMap<usize, PendingCall> = BTreeMap::new();
        let mut usage = None;
        let mut splitter = ThinkSplitter::default();
        // Text tool calls are parsed from `raw` at the end but never streamed as visible text.
        let mut tool_filter = crate::think::TagSplitter::new("<tool_call>", "</tool_call>");
        let mut raw = String::new();
        // Call tags written in other forms (`{tool_call}`) are rewritten before they are filtered.
        let mut markers = MarkerNormaliser::default();
        // An answer that starts with `{` may be a bare JSON call: held back until it is known.
        let mut gate = JsonGate::default();
        let pieces = |p: Piece, text: &mut String, reasoning: &mut String, text_open: &mut bool, reason_open: &mut bool| match p {
            Piece::Text(t) => {
                if t.is_empty() || (!*text_open && t.trim().is_empty()) {
                    return;
                }
                if *reason_open {
                    ev.emit(AgEvent::ReasoningEnd { message_id: reason_id.clone() });
                    *reason_open = false;
                }
                if !*text_open {
                    ev.emit(AgEvent::TextMessageStart { message_id: msg_id.clone(), role: "assistant".into() });
                    *text_open = true;
                }
                let t = if text.is_empty() { t.trim_start().to_string() } else { t };
                text.push_str(&t);
                ev.emit(AgEvent::TextMessageContent { message_id: msg_id.clone(), delta: t });
            }
            Piece::Reasoning(r) => {
                if r.is_empty() {
                    return;
                }
                if !*reason_open {
                    ev.emit(AgEvent::ReasoningStart { message_id: reason_id.clone() });
                    *reason_open = true;
                }
                reasoning.push_str(&r);
                ev.emit(AgEvent::ReasoningMessageContent { message_id: reason_id.clone(), delta: r });
            }
        };
        let mut stream_error = None;
        while let Some(d) = stream.next().await {
            let d = match d {
                Ok(d) => d,
                Err(e) => {
                    stream_error = Some(e);
                    break;
                }
            };
            match d {
                ChatDelta::Text(t) => {
                    let t = markers.push(&t);
                    for p in splitter.push(&t) {
                        match p {
                            Piece::Text(visible) => {
                                raw.push_str(&visible);
                                for (inside, s) in tool_filter.push(&visible) {
                                    if !inside {
                                        pieces(Piece::Text(gate.feed(s)), &mut text, &mut reasoning, &mut text_open, &mut reason_open);
                                    }
                                }
                            }
                            other => pieces(other, &mut text, &mut reasoning, &mut text_open, &mut reason_open),
                        }
                    }
                }
                ChatDelta::Reasoning(r) => pieces(Piece::Reasoning(r), &mut text, &mut reasoning, &mut text_open, &mut reason_open),
                ChatDelta::ToolCall { index, id, name, arguments } => {
                    let c = calls.entry(index).or_default();
                    if let Some(id) = id {
                        if c.id.is_empty() {
                            c.id = id;
                        }
                    }
                    if let Some(n) = name {
                        c.name.push_str(&n);
                    }
                    if !c.started && !c.name.is_empty() {
                        if c.id.is_empty() {
                            c.id = format!("call_{turn}_{index}_{}", new_id("c"));
                        }
                        ev.emit(AgEvent::ToolCallStart {
                            tool_call_id: c.id.clone(),
                            tool_call_name: c.name.clone(),
                            parent_message_id: Some(msg_id.clone()),
                        });
                        c.started = true;
                        if !c.args.is_empty() {
                            ev.emit(AgEvent::ToolCallArgs { tool_call_id: c.id.clone(), delta: c.args.clone() });
                        }
                    }
                    if !arguments.is_empty() {
                        c.args.push_str(&arguments);
                        if c.started {
                            ev.emit(AgEvent::ToolCallArgs { tool_call_id: c.id.clone(), delta: arguments });
                        }
                    }
                }
                ChatDelta::Usage(u) => usage = Some(u),
                ChatDelta::Done { .. } => {}
            }
        }
        let tail = markers.finish();
        let mut last = splitter.push(&tail);
        last.extend(splitter.finish());
        for p in last {
            match p {
                Piece::Text(visible) => {
                    raw.push_str(&visible);
                    for (inside, s) in tool_filter.push(&visible) {
                        if !inside {
                            pieces(Piece::Text(gate.feed(s)), &mut text, &mut reasoning, &mut text_open, &mut reason_open);
                        }
                    }
                }
                other => pieces(other, &mut text, &mut reasoning, &mut text_open, &mut reason_open),
            }
        }
        for (inside, s) in tool_filter.finish() {
            if !inside {
                pieces(Piece::Text(gate.feed(s)), &mut text, &mut reasoning, &mut text_open, &mut reason_open);
            }
        }
        // Held JSON that is not a call is ordinary text after all.
        let held = gate.take();
        if !held.is_empty() && !(calls.is_empty() && bare_json_call(&held).is_some()) {
            pieces(Piece::Text(held), &mut text, &mut reasoning, &mut text_open, &mut reason_open);
        }
        if reason_open {
            ev.emit(AgEvent::ReasoningEnd { message_id: reason_id.clone() });
        }
        if text_open {
            ev.emit(AgEvent::TextMessageEnd { message_id: msg_id.clone() });
        }
        let calls: Vec<PendingCall> = calls.into_values().filter(|c| !c.name.is_empty()).collect();
        for c in &calls {
            ev.emit(AgEvent::ToolCallEnd { tool_call_id: c.id.clone() });
        }
        // When the model wrote tool calls as text, hand the raw text to the caller for parsing.
        let text_out = if stream_error.is_none() && calls.is_empty() && (raw.contains("<tool_call>") || bare_json_call(&raw).is_some()) {
            raw
        } else {
            text
        };
        (text_out.trim_end().to_string(), reasoning, calls, usage, stream_error)
    }

    /// Policy → hooks → approval → execution for one call. Returns the output and, for the
    /// `todo` tool, the new plan.
    async fn exec_tool(
        tc: &ToolCall,
        input: &RunInput,
        host: Arc<dyn RunHost>,
        skills: &[Skill],
        state: &RunState,
    ) -> (ToolOutput, Option<Vec<Todo>>) {
        let _ = state;
        let mut args: Value = match serde_json::from_str(if tc.arguments.trim().is_empty() { "{}" } else { &tc.arguments }) {
            Ok(v) => v,
            Err(e) => return (ToolOutput::error(format!("Argomenti JSON non validi ({e}). Riprova con JSON valido.")), None),
        };
        let audit = |decision: &str, detail: String| {
            host.audit(AuditEntry {
                id: new_id("aud"),
                ts: now_rfc3339(),
                run_id: Some(input.run_id.clone()),
                actor: "agent".into(),
                action: "tool".into(),
                tool: Some(tc.name.clone()),
                decision: Some(decision.into()),
                detail,
            });
        };
        // Internal tools.
        match tc.name.as_str() {
            "todo" => {
                let todos: Vec<Todo> =
                    serde_json::from_value(args.get("todos").cloned().unwrap_or(Value::Array(vec![]))).unwrap_or_default();
                let summary = todos.iter().map(|t| format!("[{}] {}", t.status, t.content)).collect::<Vec<_>>().join("\n");
                return (ToolOutput::text(format!("Piano aggiornato:\n{summary}")), Some(todos));
            }
            crate::code::TOOL => {
                let Some(script) = args.get("script").and_then(|v| v.as_str()).map(String::from) else {
                    return (ToolOutput::error("`script` mancante"), None);
                };
                audit("allow", format!("code mode ({} caratteri)", script.len()));
                let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<crate::code::Request>();
                let cancel = input.tool_ctx.cancel.clone();
                let worker = std::thread::Builder::new()
                    .name("aiw-code".into())
                    .spawn(move || crate::code::run(&script, tx, cancel, std::time::Duration::from_secs(120)));
                let worker = match worker {
                    Ok(w) => w,
                    Err(e) => return (ToolOutput::error(e.to_string()), None),
                };
                // Every call the script makes is a normal tool call: policy, approvals, hooks,
                // audit, and its own card in the UI.
                while let Some(req) = rx.recv().await {
                    if req.name == crate::code::TOOL {
                        let _ = req.reply.send(Err("uno script non può avviare altri script".into()));
                        continue;
                    }
                    let nested = ToolCall { id: new_id("call"), name: req.name.clone(), arguments: req.args.to_string() };
                    host.emit(
                        &input.run_id,
                        AgEvent::ToolCallStart {
                            tool_call_id: nested.id.clone(),
                            tool_call_name: nested.name.clone(),
                            parent_message_id: None,
                        },
                    );
                    host.emit(&input.run_id, AgEvent::ToolCallArgs { tool_call_id: nested.id.clone(), delta: nested.arguments.clone() });
                    host.emit(&input.run_id, AgEvent::ToolCallEnd { tool_call_id: nested.id.clone() });
                    let (out, _) = Box::pin(Self::exec_tool(&nested, input, host.clone(), skills, state)).await;
                    let shown = if out.is_error { format!("ERRORE: {}", out.content) } else { out.content.clone() };
                    let (img_events, img_note) = image_events(&nested.id, &out.images);
                    let shown = match img_note {
                        Some(note) => format!("{shown}\n{note}"),
                        None => shown,
                    };
                    host.emit(
                        &input.run_id,
                        AgEvent::ToolCallResult {
                            message_id: new_id("msg"),
                            tool_call_id: nested.id.clone(),
                            content: aiw_tools::truncate_middle(&shown, MAX_TOOL_OUTPUT),
                        },
                    );
                    for e in img_events {
                        host.emit(&input.run_id, e);
                    }
                    let _ = req.reply.send(if out.is_error { Err(out.content) } else { Ok(out.content) });
                }
                let joined = tokio::task::spawn_blocking(move || worker.join()).await;
                return match joined {
                    Ok(Ok(Ok(text))) => (ToolOutput::text(text), None),
                    Ok(Ok(Err(e))) => (ToolOutput::error(format!("script fallito: {e}")), None),
                    _ => (ToolOutput::error("script interrotto in modo anomalo"), None),
                };
            }
            crate::a2ui::TOOL => {
                return match crate::a2ui::build(&args) {
                    Ok((surface, messages)) => {
                        let n = messages.iter().find_map(|m| m["updateComponents"]["components"].as_array().map(|c| c.len())).unwrap_or(0);
                        host.emit(
                            &input.run_id,
                            AgEvent::Custom { name: crate::a2ui::EVENT.into(), value: json!({"surfaceId": surface, "messages": messages}) },
                        );
                        audit("allow", format!("interfaccia A2UI `{surface}` ({n} componenti)"));
                        (
                            ToolOutput::text(format!(
                                "Interfaccia `{surface}` mostrata all'utente ({n} componenti). Quando l'utente interagisce ricevi un messaggio che inizia con {}: aspettalo invece di inventare i valori.",
                                crate::a2ui::ACTION_PREFIX
                            )),
                            None,
                        )
                    }
                    Err(e) => (ToolOutput::error(e), None),
                };
            }
            "skill" => {
                let name = args["name"].as_str().unwrap_or_default();
                return match skills.iter().find(|s| s.name == name) {
                    Some(s) => {
                        audit("allow", format!("skill {name}"));
                        (ToolOutput::text(skills::load(s)), None)
                    }
                    None => (ToolOutput::error(format!("skill `{name}` non trovata")), None),
                };
            }
            n if crate::internal::is_memory_tool(n) => {
                if !host.memory_enabled() || !input.agent.tools.iter().any(|t| t == "*" || t == n) {
                    audit("deny", "memoria non disponibile per questo agente".into());
                    return (ToolOutput::error(format!("Lo strumento `{n}` non è disponibile.")), None);
                }
                // The plan mode is read-only: nothing is written, not even a memory.
                if input.policy.mode == "plan" && n != crate::internal::MEMORY_SEARCH {
                    audit("deny", format!("{n}: modalità piano"));
                    return (ToolOutput::error("In modalità piano non posso modificare i ricordi: li posso solo cercare."), None);
                }
                // No approval prompt: saving is reversible (the person can forget it), the agent's
                // guesses are only proposals, and every call goes to the activity log.
                let detail = |what: &str| {
                    let text = args["text"].as_str().or(args["query"].as_str()).or(args["id"].as_str()).unwrap_or_default();
                    format!("{what}: {}", text.chars().take(120).collect::<String>())
                };
                return match host.memory_tool(input, n, &args).await {
                    Ok(text) => {
                        audit("allow", detail(n));
                        host.emit(&input.run_id, AgEvent::Custom { name: MEMORY_EVENT.into(), value: json!({"tool": n}) });
                        (ToolOutput::text(text), None)
                    }
                    Err(e) => {
                        audit("error", detail(n));
                        (ToolOutput::error(e.to_string()), None)
                    }
                };
            }
            crate::internal::KB_SEARCH => {
                if !host.kb_available(input) || !input.agent.tools.iter().any(|t| t == "*" || t == crate::internal::KB_SEARCH) {
                    audit("deny", "documenti non disponibili per questo agente".into());
                    return (ToolOutput::error("Lo strumento `kb_search` non è disponibile."), None);
                }
                // Reading only, like `memory_search`: no approval prompt, every call is in the activity log.
                let detail = || format!("kb_search: {}", args["query"].as_str().unwrap_or_default().chars().take(120).collect::<String>());
                return match host.kb_tool(input, crate::internal::KB_SEARCH, &args).await {
                    Ok(text) => {
                        audit("allow", detail());
                        (ToolOutput::text(text), None)
                    }
                    Err(e) => {
                        audit("error", detail());
                        (ToolOutput::error(e.to_string()), None)
                    }
                };
            }
            crate::internal::TEAM_STATE => {
                if !input.in_team {
                    return (ToolOutput::error("lo stato condiviso esiste solo nei run di un team"), None);
                }
                let (res, snapshot) = {
                    let mut map = input.shared.lock().unwrap();
                    let res = crate::team::apply_state_op(&mut map, &args);
                    let changed = matches!(res, Ok((_, true)));
                    (res, changed.then(|| Value::Object(map.clone())))
                };
                return match res {
                    Ok((text, _)) => {
                        if let Some(shared) = snapshot {
                            // The root run carries its own state; a member only adds the shared object.
                            let base = if input.root_run == input.run_id { state.clone() } else { RunState::default() };
                            host.emit(&input.root_run, AgEvent::StateSnapshot { snapshot: RunState { shared: Some(shared), ..base } });
                        }
                        (ToolOutput::text(text), None)
                    }
                    Err(e) => (ToolOutput::error(e), None),
                };
            }
            crate::internal::HANDOFF => {
                let to = args["agent"].as_str().unwrap_or_default();
                let summary = args["summary"].as_str().unwrap_or_default().trim();
                if input.depth > 0 {
                    return (ToolOutput::error("il passaggio di conversazione è possibile solo dall'agente della sessione"), None);
                }
                if summary.is_empty() {
                    return (ToolOutput::error("`summary` mancante: riassumi all'agente successivo cosa serve"), None);
                }
                if !input.subagents.iter().any(|(id, _)| id == to) {
                    return (ToolOutput::error(format!("agente `{to}` sconosciuto: scegli tra quelli elencati")), None);
                }
                return match host.handoff_target(input, to) {
                    Ok(name) => {
                        audit("allow", format!("passaggio a {name} ({to})"));
                        (ToolOutput::text(format!("Passaggio a {name} richiesto: la conversazione continua con lui.")), None)
                    }
                    Err(e) => {
                        audit("deny", format!("passaggio a {to}: {e}"));
                        (ToolOutput::error(format!("Passaggio rifiutato: {e}")), None)
                    }
                };
            }
            "agent" => {
                let agent_id = args["agent"].as_str().unwrap_or_default().to_string();
                let task = args["task"].as_str().unwrap_or_default().to_string();
                if input.depth >= MAX_DEPTH {
                    return (ToolOutput::error("profondità massima dei subagenti raggiunta"), None);
                }
                return (delegate(input, &host, &agent_id, &task).await, None);
            }
            _ => {}
        }
        let registry = host.tools();
        let Some(tool) = registry.get(&tc.name) else {
            return (ToolOutput::error(format!("Tool sconosciuto `{}`. Usa solo gli strumenti elencati.", tc.name)), None);
        };
        if !input.agent.tools.iter().any(|t| t == &tc.name || (t == "*" && !tool.explicit_grant())) || !registry.is_enabled(&tc.name) {
            audit("deny", "tool non abilitato per questo agente".into());
            return (ToolOutput::error(format!("Il tool `{}` non è abilitato per questo agente.", tc.name)), None);
        }
        // A call the host knows cannot work here is refused before the hooks, the policy and any
        // confirmation: a question nobody can answer (or whose answer changes nothing) is never asked.
        if let Some(why) = host.refuse_tool(&input.run_id, &tc.name) {
            audit("deny", why.clone());
            // «Negato…» is what marks a refusal as final: the self-check at the end of the run does not hand it back.
            return (ToolOutput::error(format!("Negato: {why}")), None);
        }
        // PreToolUse hooks.
        let pre =
            run_hooks(&input.hooks, "PreToolUse", Some(&tc.name), &json!({"tool": tc.name, "args": args, "run_id": input.run_id})).await;
        if let Some(reason) = pre.block {
            audit("deny", format!("hook: {reason}"));
            return (ToolOutput::error(format!("Negato da un hook: {reason}")), None);
        }
        if let Some(u) = pre.updated_input {
            args = u;
        }
        let subject = tool.subject(&args);
        let session_ok = input.session_allow.lock().unwrap().contains(&tc.name);
        match input.policy.evaluate(&tc.name, tool.risk(), subject.as_deref(), session_ok) {
            Decision::Allow => audit("allow", subject.clone().unwrap_or_default()),
            Decision::Deny(reason) => {
                audit("deny", format!("{reason} · {}", subject.unwrap_or_default()));
                return (ToolOutput::error(format!("Negato dalla policy: {reason}")), None);
            }
            Decision::Ask(reason) => {
                let req = ApprovalRequest {
                    id: new_id("apr"),
                    run_id: input.run_id.clone(),
                    tool: tc.name.clone(),
                    args: args.clone(),
                    reason: format!("{} · {}", reason_text(&tc.name, &reason, tool.risk()), subject.clone().unwrap_or_default())
                        .trim_end_matches(" · ")
                        .to_string(),
                    risk: risk_level(tool.risk()).into(),
                };
                host.emit(&input.run_id, AgEvent::approval_request(&req));
                let outcome = tokio::select! {
                    o = host.approve_outcome(req.clone()) => o,
                    _ = input.tool_ctx.cancel.cancelled() => ApprovalOutcome::Denied,
                };
                let ok = outcome == ApprovalOutcome::Allowed;
                host.emit(&input.run_id, AgEvent::approval_resolved(&req.id, ok));
                if !ok && input.tool_ctx.cancel.is_cancelled() {
                    // Stopped while waiting: nobody refused, the run is over.
                    audit("cancelled", subject.unwrap_or_default());
                    return (ToolOutput::error("Annullato: il run è stato fermato prima della conferma."), None);
                }
                if outcome == ApprovalOutcome::TimedOut {
                    audit("timeout", subject.unwrap_or_default());
                    return (
                        ToolOutput::error(
                            "Nessuna risposta alla richiesta entro il tempo limite (impostazione approvals.timeout_s): l'azione è stata negata. \
                             Non ripeterla senza prima chiedere all'utente come procedere.",
                        ),
                        None,
                    );
                }
                if !ok {
                    audit("rejected", subject.unwrap_or_default());
                    return (
                        ToolOutput::error(
                            "Negato dall'utente. Non ripetere la stessa azione: chiedi come procedere o proponi un'alternativa.",
                        ),
                        None,
                    );
                }
                audit("approved", subject.unwrap_or_default());
            }
        }
        let out = match tool.call(args.clone(), &input.tool_ctx).await {
            Ok(o) => o,
            Err(Error::Cancelled) => ToolOutput::error("annullato"),
            // A refusal of the tool itself (outside the workspace, a read-only sandbox, a hidden place) is final,
            // like a refusal of the policy: «Negato» keeps the self-check at the end of the run from handing it
            // back as an action to correct («Controllo automatico…»), and the interface shows it as refused.
            Err(Error::Denied(why)) => ToolOutput::error(format!("Negato: {why}")),
            Err(e) => ToolOutput::error(e.to_string()),
        };
        let post = run_hooks(
            &input.hooks,
            "PostToolUse",
            Some(&tc.name),
            &json!({"tool": tc.name, "args": args, "output": out.content, "is_error": out.is_error, "run_id": input.run_id}),
        )
        .await;
        let mut out = out;
        for c in post.context {
            out.content.push_str(&format!("\n\n[hook] {c}"));
        }
        (out, None)
    }
}

/// The sentence on the confirmation card. The management tools of the Assistant (`aiw_*`: the engine
/// owns them, this crate cannot see them) change the app, not files or a shell, so their card says so.
fn reason_text(tool: &str, reason: &str, risk: Risk) -> String {
    let management = tool.starts_with("aiw_");
    let base = match risk {
        Risk::Write if management => "L'Assistente vuole cambiare la configurazione dell'app (modelli, impostazioni, assistenti o ricordi)",
        Risk::Exec if management => {
            "L'Assistente vuole eseguire un'azione delicata sull'app (installare, eliminare, collegare un servizio o cambiare impostazioni di macchina)"
        }
        // Not files: a draft that waits for the person's review, and that this tool cannot send.
        Risk::Write if tool == "email_draft" => "L'agente vuole salvare la bozza di un'email (non la invia: la rivedi e la approvi tu)",
        Risk::Write => "L'agente vuole modificare dei file",
        Risk::Exec => "L'agente vuole eseguire un comando",
        Risk::Computer => "L'agente vuole usare mouse e tastiera",
        Risk::Network => "L'agente vuole accedere alla rete",
        Risk::Read => "L'agente vuole leggere dei dati",
    };
    if reason.is_empty() {
        base.to_string()
    } else {
        format!("{base} ({reason})")
    }
}

fn has_images(msgs: &[Msg]) -> bool {
    msgs.iter().any(|m| matches!(&m.content, Some(MsgContent::Parts(p)) if p.iter().any(|x| matches!(x, ContentPart::ImageUrl { .. }))))
}

/// True when an image appears after the last assistant message (i.e. this turn has an unprocessed
/// image that needs vision; once an assistant turn has handled it, follow-up text/tool turns can
/// resume locally).
fn needs_vision(msgs: &[Msg]) -> bool {
    let start = msgs.iter().rposition(|m| m.role == "assistant").map(|i| i + 1).unwrap_or(0);
    has_images(&msgs[start..])
}

fn without_images(msgs: &[Msg]) -> Vec<Msg> {
    msgs.iter()
        .map(|m| match &m.content {
            Some(MsgContent::Parts(p)) => {
                let text = p
                    .iter()
                    .filter_map(|x| if let ContentPart::Text { text } = x { Some(text.clone()) } else { None })
                    .collect::<Vec<_>>()
                    .join("\n");
                Msg {
                    content: Some(MsgContent::Text(format!("{text}\n(Immagini omesse: il modello attivo non supporta la visione.)"))),
                    ..m.clone()
                }
            }
            _ => m.clone(),
        })
        .collect()
}

fn looks_like_vision_error(e: &str) -> bool {
    let e = e.to_lowercase();
    e.contains("image") || e.contains("vision") || e.contains("multimodal") || e.contains("mmproj")
}

/// Summarises the oldest part of the conversation in place; returns how many messages were removed.
/// Context window the compaction budget is computed on: the profile's, but never more than the
/// server was launched with when that is known (a sidecar that was not restarted for a larger
/// profile context would otherwise overflow before compaction kicks in).
fn effective_context(profile: Option<u32>, served: Option<u32>) -> u64 {
    let profile = profile.unwrap_or(8192);
    served.map_or(profile, |s| s.min(profile)) as u64
}

async fn compact(messages: &mut Vec<Msg>, backend: &dyn ChatBackend, model: &str, input: &RunInput) -> Option<usize> {
    let keep_tail = 4;
    let mut cut = messages.len().saturating_sub(keep_tail);
    while cut > 1 && messages[cut].role == "tool" {
        cut -= 1; // never separate tool results from the assistant call
    }
    if cut <= 2 {
        return None;
    }
    let old = &messages[1..cut];
    let transcript: String = old
        .iter()
        .map(|m| {
            format!(
                "[{}] {}{}",
                m.role,
                m.text(),
                m.tool_calls
                    .as_ref()
                    .map(|t| format!(" (tool: {})", t.iter().map(|c| c.function.name.clone()).collect::<Vec<_>>().join(", ")))
                    .unwrap_or_default()
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    let req = ChatRequest {
        model: model.to_string(),
        messages: vec![
            Msg::system("Riassumi la conversazione tra utente e agente per poterla continuare: obiettivo, decisioni, file e risorse toccati, risultati dei tool, passi rimanenti. Massimo 300 parole."),
            Msg::user(transcript.chars().take(60_000).collect::<String>()),
        ],
        temperature: Some(0.2),
        max_tokens: Some(800),
        ..Default::default()
    };
    let mut summary = String::new();
    let mut stream = backend.chat(req, input.tool_ctx.cancel.clone()).await.ok()?;
    while let Some(Ok(d)) = stream.next().await {
        if let ChatDelta::Text(t) = d {
            summary.push_str(&t);
        }
    }
    let summary = extract_text_tool_calls(&summary).0;
    let removed = cut - 1;
    let tail: Vec<Msg> = messages.drain(cut..).collect();
    messages.truncate(1);
    messages.push(Msg::user(format!("[Riassunto automatico del contesto precedente]\n{}", summary.trim())));
    messages.push(Msg::assistant("Ok, riprendo dal riassunto."));
    messages.extend(tail);
    Some(removed)
}

#[cfg(test)]
mod reason_text_tests {
    use super::*;

    #[test]
    fn management_tools_say_what_they_change_in_the_app() {
        let write = reason_text("aiw_model_use", "", Risk::Write);
        assert_eq!(write, "L'Assistente vuole cambiare la configurazione dell'app (modelli, impostazioni, assistenti o ricordi)");
        let exec = reason_text("aiw_runtime_install", "", Risk::Exec);
        assert_eq!(
            exec,
            "L'Assistente vuole eseguire un'azione delicata sull'app (installare, eliminare, collegare un servizio o cambiare impostazioni di macchina)"
        );
        // The rule that made the tool ask still shows after the sentence.
        assert_eq!(reason_text("aiw_setting_set", "regola incorporata", Risk::Write), format!("{write} (regola incorporata)"));
    }

    #[test]
    fn every_other_tool_keeps_its_sentence() {
        assert_eq!(reason_text("write_file", "", Risk::Write), "L'agente vuole modificare dei file");
        // A draft of an email is not a file, and the card says it is not sent.
        let draft = reason_text("email_draft", "", Risk::Write);
        assert!(draft.contains("bozza") && draft.contains("non la invia") && !draft.contains("file"), "{draft}");
        assert_eq!(reason_text("bash", "", Risk::Exec), "L'agente vuole eseguire un comando");
        assert_eq!(reason_text("computer", "", Risk::Computer), "L'agente vuole usare mouse e tastiera");
        assert_eq!(reason_text("web_fetch", "", Risk::Network), "L'agente vuole accedere alla rete");
        assert_eq!(reason_text("read_file", "", Risk::Read), "L'agente vuole leggere dei dati");
        assert_eq!(reason_text("bash", "ask", Risk::Exec), "L'agente vuole eseguire un comando (ask)");
        // The prefix is `aiw_`, not any name that merely contains it, and only the two risks that change the app.
        assert_eq!(reason_text("my_aiw_tool", "", Risk::Write), "L'agente vuole modificare dei file");
        assert_eq!(reason_text("aiw_inspect", "", Risk::Read), "L'agente vuole leggere dei dati");
        assert_eq!(reason_text("aiw_other", "", Risk::Network), "L'agente vuole accedere alla rete");
    }
}

#[cfg(test)]
mod context_budget_tests {
    use super::effective_context;

    #[test]
    fn compaction_budget_is_the_smaller_of_profile_and_served_context() {
        assert_eq!(effective_context(Some(32768), Some(8192)), 8192);
        assert_eq!(effective_context(Some(8192), Some(32768)), 8192);
        assert_eq!(effective_context(Some(16384), None), 16384);
        assert_eq!(effective_context(None, None), 8192);
        assert_eq!(effective_context(None, Some(4096)), 4096);
    }
}

#[cfg(test)]
mod image_event_tests {
    use super::*;

    fn png(n: usize) -> String {
        format!("data:image/png;base64,{}", "A".repeat(n))
    }

    #[test]
    fn small_images_all_become_events_without_a_note() {
        let (events, note) = image_events("c1", &[png(10), "https://example.org/x.png".into(), png(20)]);
        assert_eq!(events.len(), 2);
        assert!(note.is_none());
    }

    #[test]
    fn an_oversized_image_is_skipped_and_the_result_says_so() {
        let (events, note) = image_events("c1", &[png(MAX_IMAGE_B64 + 1), png(MAX_IMAGE_B64), png(5)]);
        // Exactly at the limit still goes; one character over does not.
        assert_eq!(events.len(), 2);
        let note = note.expect("a note for the skipped image");
        assert!(note.contains('1') && note.contains("non mostrate"), "{note}");
    }

    #[test]
    fn at_most_four_images_per_tool_result() {
        let images: Vec<String> = (0..7).map(|_| png(100)).collect();
        let (events, note) = image_events("c1", &images);
        assert_eq!(events.len(), MAX_IMAGES_PER_RESULT);
        assert!(note.unwrap().contains('3'));
        // The cap counts what was sent, not what was skipped for size.
        let mut mixed = vec![png(MAX_IMAGE_B64 + 1)];
        mixed.extend((0..4).map(|_| png(100)));
        let (events, note) = image_events("c1", &mixed);
        assert_eq!(events.len(), 4);
        assert!(note.unwrap().contains('1'));
    }
}
