//! The agent loop (architecture §5.1): stream → tool calls → policy/hooks/approval → tools → repeat,
//! emitting AG-UI events and returning the messages to persist.

use crate::budget::RunBudget;
use crate::fallback::{bare_json_call, extract_text_tool_calls, has_text_tool_call, MarkerNormaliser};
use crate::hooks::{CompiledHooks, HookConfig};
use crate::policy::{risk_level, Decision, Policy};
use crate::roles::{self, RolePlan, Routing};
use crate::skills::{self, Skill};
use crate::think::{Piece, ThinkSplitter};
use crate::thinking::{self, CallSite};
use aiw_core::api::{
    AgentProfile, ApprovalOutcome, ApprovalRequest, AuditEntry, ChatMessage, InferenceProfile, KbHit, ModelRole, RunState, ThinkingMode,
    Todo, ToolCall, Usage, WebSearchMode,
};
use aiw_core::events::AgEvent;
use aiw_core::{ids::new_id, now_rfc3339, Error, Result};
use aiw_runtimes::{
    ChatBackend, ChatDelta, ChatRequest, ContentPart, ImageUrl, JsonSchemaFormat, Lease, Msg, MsgContent, OaiFunctionCall, OaiToolCall,
    ResponseFormat, ToolSpec,
};
use aiw_tools::{Risk, Tool, ToolContext, ToolOutput, ToolRegistry};
use async_trait::async_trait;
use futures::StreamExt;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, Mutex};

/// A later snapshot of a run: everything but `runtime` and `model`, which are sent only when the runner picks another
/// one. The model router may have moved to another backend meanwhile (a cloud fallback) and announced it: repeating the
/// runner's own choice would undo that in the clients, which merge the snapshots.
fn progress(state: &RunState) -> RunState {
    RunState { runtime: None, model: None, ..state.clone() }
}

pub const MAX_DEPTH: u32 = 2;
pub const MESSAGE_STATS_EVENT: &str = "aiw.message_stats";
const MAX_TOOL_OUTPUT: usize = 24_000;

/// The servers a run has used, each kept running until the run ends.
#[derive(Default)]
struct Leases(Vec<(Arc<dyn ChatBackend>, Option<Lease>)>);

impl Leases {
    /// Takes a new lease each time: after a restart, the same backend wraps a new process.
    fn keep(&mut self, backend: &Arc<dyn ChatBackend>) {
        let lease = backend.lease();
        match self.0.iter_mut().find(|(b, _)| Arc::ptr_eq(b, backend)) {
            Some(slot) => slot.1 = lease,
            None => self.0.push((backend.clone(), lease)),
        }
    }
}

struct ConsumeOutcome {
    text: String,
    reasoning: String,
    calls: Vec<PendingCall>,
    usage: Option<aiw_runtimes::TokenUsage>,
    first_token_ms: Option<u64>,
    finish_reason: Option<String>,
    stream_error: Option<Error>,
}

/// Latest compaction checkpoint produced during a run (summary text and the highest stored
/// message sequence number folded into that summary).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompactionResult {
    pub up_to_seq: i64,
    pub summary: String,
}

/// Synthetic history pair representing a persisted compaction summary.
pub fn summary_history_msgs(summary: &str) -> [Msg; 2] {
    [
        Msg::user(format!("[Riassunto automatico del contesto precedente]\n{}", summary.trim())),
        Msg::assistant("Ok, riprendo dal riassunto."),
    ]
}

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

/// Output of `kb_search`: the formatted text for the model plus structured hits for UI citations.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct KbToolResult {
    pub text: String,
    pub hits: Vec<KbHit>,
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
    /// True when `runtime_id` sends prompts off the local device (a remote cloud runtime,
    /// a paired peer, or a sidecar configured with a non-loopback endpoint).
    fn is_remote_runtime(&self, runtime_id: &str) -> bool {
        matches!(runtime_id, "remote-openai" | "aiw-peer")
    }
    /// True when `runtime_id` advertises native grammar-constrained decoding (`"grammar"` in its manifest).
    fn supports_grammar(&self, _runtime_id: &str) -> bool {
        false
    }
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
    async fn kb_tool(&self, input: &RunInput, name: &str, args: &Value) -> Result<KbToolResult> {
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
    /// Sequence numbers in the session store parallel to `history` (empty when not backed by a session store).
    pub history_seqs: Vec<i64>,
    /// Sequence number of the current user message in the session store (`0` when not backed by a session store).
    pub user_msg_seq: i64,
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
    /// Per-run web search override (`auto` | `on` | `off`). Propagated to delegated subagents.
    /// `None` behaves like `auto`.
    pub web_search: Option<WebSearchMode>,
    /// Models by role (plan, act, check, summarize), decided by the engine when the agent asks for
    /// them. `None`: every call uses `profile`, as always. Sub-agents never get one.
    pub roles: Option<RolePlan>,
    /// Hybrid cloud escalation policy and mapped cloud profiles for this run (`None` = local only).
    pub hybrid: Option<HybridConfig>,
    /// Per-turn knowledge base collection ID allowlist (`None` = no per-turn narrowing;
    /// `Some(vec![])` = empty effective scope, never falling back to all collections).
    pub knowledge_collections: Option<Vec<String>>,
    /// Per-session or per-run structured output override (`RunBody` > `Session` > `agent.output_schema`).
    pub response_format: Option<ResponseFormat>,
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
    /// Latest compaction checkpoint produced during this run, if any.
    pub compaction: Option<CompactionResult>,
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

const WEB_SEARCH_TOOL: &str = "web_search";

fn tool_allowed_for_run(input: &RunInput, tool: &dyn Tool) -> bool {
    let name = tool.name();
    if name == WEB_SEARCH_TOOL {
        match input.web_search {
            Some(WebSearchMode::Off) => return false,
            // `on` never widens the allowlist: the agent (or subagent) must already list `web_search`.
            Some(WebSearchMode::On) | Some(WebSearchMode::Auto) | None => {}
        }
    }
    input.agent.tools.iter().any(|n| n == name || (n == "*" && !tool.explicit_grant()))
}

/// Resolves the effective structured output constraint for a run: an explicit session/run
/// `response_format` wins over `agent.output_schema`; `ResponseFormat::Text` disables structured output.
fn effective_response_format(input: &RunInput) -> Option<ResponseFormat> {
    match &input.response_format {
        Some(ResponseFormat::Text) => None,
        Some(rf) => Some(rf.clone()),
        None => input.agent.output_schema.as_ref().map(|schema| ResponseFormat::JsonSchema {
            json_schema: JsonSchemaFormat { name: "answer".into(), description: None, schema: schema.clone(), strict: Some(true) },
        }),
    }
}

fn system_prompt(input: &RunInput, skills: &[Skill], web_search_ready: bool) -> String {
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
    match effective_response_format(input) {
        Some(ResponseFormat::JsonSchema { json_schema }) => {
            s.push_str(&format!(
                "\n# Formato della risposta finale\nLa risposta finale deve essere solo un JSON conforme a questo JSON Schema, senza testo prima o dopo:\n{}\n",
                serde_json::to_string_pretty(&json_schema.schema).unwrap_or_default()
            ));
        }
        Some(ResponseFormat::JsonObject) => {
            s.push_str("\n# Formato della risposta finale\nLa risposta finale deve essere solo un oggetto JSON valido, senza testo prima o dopo.\n");
        }
        Some(ResponseFormat::Text) | None => {}
    }
    if web_search_ready {
        s.push_str("\n# Ricerca web\nLa ricerca web è attiva per questa risposta: usa lo strumento `web_search` per verificare informazioni aggiornate o fatti esterni e cita sempre le fonti.\n");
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

/// Name of the AG-UI CUSTOM event emitted when `kb_search` returns hits so the UI can render clickable citations.
pub const CITATIONS_EVENT: &str = "aiw.citations";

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
            error_code: None,
            error_params: None,
            created_at: now_rfc3339(),
        })
        .collect();
    msgs.extend(missing);
}

/// Delegates `task` to another agent in an isolated context: SubagentStart/Stop hooks, the
/// SUBAGENT_* events and the audit entry. Used by the `agent` tool and by the team strategies.
pub(crate) async fn delegate(input: &RunInput, hooks: &CompiledHooks, host: &Arc<dyn RunHost>, agent_id: &str, task: &str) -> ToolOutput {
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
    let start = hooks
        .run("SubagentStart", Some(agent_id), &json!({"agent": agent_id, "task": task, "run_id": input.run_id, "depth": input.depth}))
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
    let stop = hooks
        .run(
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
            .filter(|t| registry.is_enabled(t.name()) && t.available().is_ok() && tool_allowed_for_run(input, t.as_ref()))
            .map(|t| ToolSpec::function(t.name(), t.description(), t.parameters()))
            .collect();
        let web_search_ready = input.web_search == Some(WebSearchMode::On) && specs.iter().any(|s| s.function.name == WEB_SEARCH_TOOL);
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

        let hooks = CompiledHooks::new(&input.hooks);
        // UserPromptSubmit hooks may block the prompt or add context.
        let hook = hooks.run("UserPromptSubmit", None, &json!({"prompt": input.user_input, "run_id": input.run_id})).await;
        if let Some(reason) = hook.block {
            ev.emit(AgEvent::RunError {
                message: format!("Prompt bloccato da un hook: {reason}"),
                code: Some("hook_blocked".into()),
                params: Some(json!({ "reason": reason })),
            });
            return Err(Error::Denied(reason));
        }
        // SessionStart hooks run once, when a top-level run opens a conversation. They cannot block.
        let mut start_context = Vec::new();
        if input.depth == 0 && input.history.is_empty() {
            let start = hooks
                .run("SessionStart", None, &json!({"session_id": input.thread_id, "run_id": input.run_id, "agent": input.agent.id}))
                .await;
            if let Some(reason) = start.block {
                tracing::info!("SessionStart hook asked to block: {reason} (ignored: a session start cannot be blocked)");
            }
            start_context = start.context;
        }
        let mut system = system_prompt(input, &skills, web_search_ready);
        if !start_context.is_empty() {
            system.push_str("\n# Contesto di avvio sessione\n");
            for c in &start_context {
                system.push_str(c.trim());
                system.push('\n');
            }
        }
        let mut messages = vec![Msg::system(system)];
        let mut msg_seqs: Vec<i64> = vec![0];
        messages.extend(input.history.iter().cloned());
        if input.history_seqs.len() == input.history.len() {
            msg_seqs.extend(input.history_seqs.iter().copied());
        } else {
            msg_seqs.extend(std::iter::repeat_n(0, input.history.len()));
        }
        let mut next_seq = input.user_msg_seq;
        let alloc_seq = |seq: &mut i64| -> i64 {
            if *seq > 0 {
                let s = *seq;
                *seq += 1;
                s
            } else {
                0
            }
        };
        let mut user_text = input.task_text();
        for c in hook.context {
            user_text.push_str(&format!("\n\n[contesto aggiunto da un hook]\n{c}"));
        }
        messages.push(user_msg(user_text, &input.user_extra.images));
        msg_seqs.push(alloc_seq(&mut next_seq));
        outcome.new_messages.push(ChatMessage {
            id: new_id("msg"),
            role: "user".into(),
            content: input.user_input.clone(),
            reasoning: None,
            tool_calls: None,
            tool_call_id: None,
            name: None,
            attachments: None,
            error_code: None,
            error_params: None,
            created_at: now_rfc3339(),
        });

        let backend = match host.backend(&input.profile).await {
            Ok(b) => b,
            Err(e) => {
                ev.emit(AgEvent::RunError {
                    message: format!("Runtime non disponibile: {e}"),
                    code: Some("runtime".into()),
                    params: Some(json!({ "detail": e.to_string(), "kind": "unavailable" })),
                });
                return Err(e);
            }
        };
        // Held until the run ends: the servers it uses stay up while it waits for tools and approvals.
        let mut leases = Leases::default();
        leases.keep(&backend);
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
        let effective_rf = effective_response_format(input);
        let mut grammar_disabled = false;
        // Reasoning (`auto`): on for the first model call and for the call after a failure.
        let mut made_call = false;
        let mut after_failure = false;
        // Text of the previous turn, kept for the answer when the budget runs out.
        let mut last_text = String::new();

        for turn in 0..input.agent.max_turns.max(1) {
            if input.tool_ctx.cancel.is_cancelled() {
                ev.emit(AgEvent::RunError { message: "Run annullato".into(), code: Some("cancelled".into()), params: None });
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
                    msg_seqs.push(alloc_seq(&mut next_seq));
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
                        error_code: None,
                        error_params: None,
                        created_at: now_rfc3339(),
                    });
                }
            }
            let site = CallSite { first_call: !made_call, after_failure };
            let role = roles::role_for_call(site);
            let mut picked = match Self::gate_cloud_pick(role, &mut routing, &host, input, &ev, false).await {
                CloudGate::Use(p) => *p,
                CloudGate::Blocked => routing.base().clone(),
            };
            let mut escalation_reason: Option<&'static str> = None;

            // Pre-turn hybrid escalation & cloud budget enforcement.
            let is_cloud = |p: &roles::Picked| host.is_remote_runtime(&p.profile.runtime_id);
            let local_ctx_max = effective_context(picked.profile.params.context, picked.backend.served_context());
            let est_prompt_tokens = estimate_tokens(&messages);

            if !is_cloud(&picked) {
                if let Some(hybrid) = &input.hybrid {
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
                                            state.runtime = Some(cloud_prof.runtime_id.clone());
                                            state.model = Some(cloud_prof.model.clone());
                                            ev.emit(AgEvent::StateSnapshot { snapshot: state.clone() });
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
            }

            if state.runtime.as_deref() != Some(picked.profile.runtime_id.as_str())
                || state.model.as_deref() != Some(picked.profile.model.as_str())
            {
                state.runtime = Some(picked.profile.runtime_id.clone());
                state.model = Some(picked.profile.model.clone());
                ev.emit(AgEvent::StateSnapshot { snapshot: state.clone() });
            }

            let ctx_max = effective_context(picked.profile.params.context, picked.backend.served_context());
            // Context compaction (P10).
            if estimate_tokens(&messages) as f64 > input.compact_at * ctx_max as f64 {
                let pre = hooks
                    .run(
                        "PreCompact",
                        None,
                        &json!({"run_id": input.run_id, "messages": messages.len(), "estimated_tokens": estimate_tokens(&messages)}),
                    )
                    .await;
                if let Some(reason) = pre.block {
                    tracing::info!("PreCompact hook blocked the compaction for this turn: {reason}");
                } else {
                    let stats = match Self::gate_cloud_pick(ModelRole::Summarize, &mut routing, &host, input, &ev, true).await {
                        CloudGate::Use(summ) => {
                            if routing.active() {
                                Self::announce(&ev, host.as_ref(), &summ, None, None);
                            }
                            let summ_ctx = effective_context(summ.profile.params.context, summ.backend.served_context());
                            let summ_is_cloud = host.is_remote_runtime(&summ.profile.runtime_id);
                            compact_context(
                                &mut messages,
                                &mut msg_seqs,
                                Some((summ.backend.as_ref(), &summ.profile.model, summ_ctx, summ_is_cloud)),
                                ctx_max,
                                input,
                            )
                            .await
                        }
                        CloudGate::Blocked => {
                            tracing::info!("compaction summarizer skipped: cloud summarization is not allowed, using deterministic trim");
                            compact_context(&mut messages, &mut msg_seqs, None, ctx_max, input).await
                        }
                    };
                    if let Some(cp) = stats.checkpoint {
                        outcome.compaction = Some(cp);
                    }
                    if stats.removed > 0 || stats.truncated > 0 {
                        ev.emit(AgEvent::Custom {
                            name: "aiw.compacted".into(),
                            value: json!({"removed_messages": stats.removed, "truncated_messages": stats.truncated}),
                        });
                    }
                }
            }
            let strip_for_turn = strip_images
                || (!is_cloud(&picked)
                    && input.hybrid.as_ref().is_some_and(|h| !h.local_supports_vision)
                    && has_images(&messages)
                    && !needs_vision(&messages));
            let req_messages = if strip_for_turn { without_images(&messages) } else { messages.clone() };
            // Never attach a JSON Schema grammar during turns where tool calls may be emitted;
            // on a post-hoc format repair turn (`format_retried`), strip tools so grammar can enforce JSON.
            let turn_tools = if format_retried { vec![] } else { specs.clone() };
            let turn_response_format = if !grammar_disabled && turn_tools.is_empty() && host.supports_grammar(&picked.profile.runtime_id) {
                effective_rf.clone()
            } else {
                None
            };
            let sent_response_format = turn_response_format.is_some();
            let req = ChatRequest {
                model: picked.profile.model.clone(),
                messages: req_messages,
                tools: turn_tools,
                temperature: picked.profile.params.temperature,
                top_p: picked.profile.params.top_p,
                max_tokens: picked.profile.params.max_tokens,
                stop: vec![],
                thinking: if routing.active() {
                    roles::role_thinking(role, picked.can_reason, input.thinking, picked.profile.params.thinking_budget)
                } else {
                    thinking::resolve(input.thinking, input.profile.params.thinking_budget, site)
                },
                response_format: turn_response_format,
            };
            let turn_is_cloud = is_cloud(&picked);
            let turn_started = std::time::Instant::now();
            let stream = match picked.backend.chat(req, input.tool_ctx.cancel.clone()).await {
                Ok(s) => s,
                Err(e) if !strip_images && has_images(&messages) && looks_like_vision_error(&e.to_string()) => {
                    strip_images = true;
                    tracing::info!("backend rejected images; retrying without them: {e}");
                    continue;
                }
                Err(Error::Cancelled) => {
                    ev.emit(AgEvent::RunError { message: "Run annullato".into(), code: Some("cancelled".into()), params: None });
                    return Err(Error::Cancelled);
                }
                Err(e) if sent_response_format && !grammar_disabled => {
                    grammar_disabled = true;
                    tracing::warn!("backend rejected response_format; falling back to prompt validation: {e}");
                    continue;
                }
                Err(e) => {
                    ev.emit(AgEvent::RunError {
                        message: format!("Errore del runtime: {e}"),
                        code: Some("runtime".into()),
                        params: Some(json!({ "detail": e.to_string() })),
                    });
                    return Err(e);
                }
            };
            // After the request: a server restarted for this turn has its new backend by now.
            leases.keep(&picked.backend);
            input.budget.record_turn();
            made_call = true;
            // The stored message keeps the id its live events carry, so that clients can refer to it (feedback).
            let msg_id = new_id("msg");
            if routing.active() || escalation_reason.is_some() {
                Self::announce(&ev, host.as_ref(), &picked, Some(&msg_id), escalation_reason);
            }
            let ConsumeOutcome { text, reasoning, mut calls, usage, first_token_ms, finish_reason, stream_error } =
                Self::consume(stream, &ev, turn, &msg_id, turn_started).await;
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
                        error_code: None,
                        error_params: None,
                        created_at: now_rfc3339(),
                    });
                }
                let (message, code, params) = match &e {
                    Error::Cancelled => ("Run annullato".to_string(), "cancelled", None),
                    e => (format!("Errore del runtime: {e}"), "runtime", Some(json!({ "detail": e.to_string() }))),
                };
                ev.emit(AgEvent::RunError { message, code: Some(code.into()), params });
                return Err(e);
            }
            if let Some(u) = &usage {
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
                ev.emit(AgEvent::StateSnapshot { snapshot: progress(&state) });
            } else if turn_is_cloud {
                // Fallback accounting when a remote provider omits usage in its stream.
                let est = est_prompt_tokens + (text.len() as u64 / 3);
                input.budget.record_cloud_tokens(est);
            }
            let ttft_ms = usage.as_ref().and_then(|u| u.ttft_ms).or(first_token_ms);
            if usage.is_some() || ttft_ms.is_some() || finish_reason.is_some() {
                let mut stats = serde_json::Map::new();
                stats.insert("message_id".into(), json!(msg_id));
                if let Some(u) = &usage {
                    stats.insert("prompt_tokens".into(), json!(u.prompt_tokens));
                    stats.insert("completion_tokens".into(), json!(u.completion_tokens));
                    if let Some(tps) = u.tokens_per_s {
                        stats.insert("tokens_per_s".into(), json!(tps));
                    }
                }
                if let Some(ms) = ttft_ms {
                    stats.insert("ttft_ms".into(), json!(ms));
                }
                if let Some(fr) = &finish_reason {
                    stats.insert("finish_reason".into(), json!(fr));
                }
                ev.emit(AgEvent::Custom { name: MESSAGE_STATS_EVENT.into(), value: Value::Object(stats) });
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
            msg_seqs.push(alloc_seq(&mut next_seq));
            outcome.new_messages.push(ChatMessage {
                id: msg_id,
                role: "assistant".into(),
                content: text.clone(),
                reasoning: (!reasoning.is_empty()).then_some(reasoning),
                tool_calls: (!tool_calls.is_empty()).then(|| tool_calls.clone()),
                tool_call_id: None,
                name: None,
                attachments: None,
                error_code: None,
                error_params: None,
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
                    msg_seqs.push(alloc_seq(&mut next_seq));
                    outcome.new_messages.push(ChatMessage {
                        id: new_id("msg"),
                        role: "user".into(),
                        content: note,
                        reasoning: None,
                        tool_calls: None,
                        tool_call_id: None,
                        name: Some(SELF_CHECK_NAME.into()),
                        attachments: None,
                        error_code: None,
                        error_params: None,
                        created_at: now_rfc3339(),
                    });
                    unresolved.clear();
                    after_failure = true;
                    continue;
                }
                // Structured output: the answer must be JSON that conforms to the requested format. The model
                // gets one chance to fix it; after that the text is kept as it is.
                if let Some(rf) = &effective_rf {
                    let checked = match rf {
                        ResponseFormat::JsonSchema { json_schema } => crate::schema::extract_json(&text)
                            .ok_or_else(|| vec!["la risposta non contiene un JSON valido".to_string()])
                            .and_then(|v| crate::schema::validate(&json_schema.schema, &v).map(|()| v)),
                        ResponseFormat::JsonObject => crate::schema::extract_json(&text)
                            .ok_or_else(|| vec!["la risposta non contiene un JSON valido".to_string()])
                            .and_then(|v| if v.is_object() { Ok(v) } else { Err(vec!["$: atteso object".to_string()]) }),
                        ResponseFormat::Text => Ok(Value::Null),
                    };
                    match checked {
                        Ok(v) => {
                            if let Some(note) =
                                Self::maybe_check(&mut routing, &host, input, &ev, &acted, &mut check_rounds, turn, &text).await
                            {
                                Self::push_check_feedback(&mut messages, &mut msg_seqs, alloc_seq(&mut next_seq), outcome, note);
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
                            msg_seqs.push(alloc_seq(&mut next_seq));
                            outcome.new_messages.push(ChatMessage {
                                id: new_id("msg"),
                                role: "user".into(),
                                content: note,
                                reasoning: None,
                                tool_calls: None,
                                tool_call_id: None,
                                name: Some(FORMAT_CHECK_NAME.into()),
                                attachments: None,
                                error_code: None,
                                error_params: None,
                                created_at: now_rfc3339(),
                            });
                            continue;
                        }
                        Err(errors) => ev.emit(AgEvent::Custom { name: "aiw.format_error".into(), value: json!({"errors": errors}) }),
                    }
                }
                if let Some(note) = Self::maybe_check(&mut routing, &host, input, &ev, &acted, &mut check_rounds, turn, &text).await {
                    Self::push_check_feedback(&mut messages, &mut msg_seqs, alloc_seq(&mut next_seq), outcome, note);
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
                    let hooks = &hooks;
                    let skills = &skills;
                    let state = &state;
                    async move {
                        let out = Self::exec_tool(&tc, input, hooks, host, skills, state).await;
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
                        ev.emit(AgEvent::StateSnapshot { snapshot: progress(&state) });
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
                msg_seqs.push(alloc_seq(&mut next_seq));
                outcome.new_messages.push(ChatMessage {
                    id: new_id("msg"),
                    role: "tool".into(),
                    content,
                    reasoning: None,
                    tool_calls: None,
                    tool_call_id: Some(tc.id.clone()),
                    name: Some(tc.name.clone()),
                    attachments: None,
                    error_code: None,
                    error_params: None,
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
                    error_code: None,
                    error_params: None,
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
                msg_seqs.push(0);
            }
            if turn + 1 == input.agent.max_turns {
                outcome.final_text = format!("{text}\n\n(Limite di {} turni raggiunto: dimmi se devo continuare.)", input.agent.max_turns)
                    .trim()
                    .to_string();
                outcome.ended = RunEnd::TurnLimit;
            }
        }
        let stop = hooks.run("Stop", None, &json!({"run_id": input.run_id, "final": outcome.final_text})).await;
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
    fn announce(ev: &Emitter<'_>, host: &dyn RunHost, picked: &roles::Picked, message_id: Option<&str>, escalation: Option<&str>) {
        let remote = host.is_remote_runtime(&picked.profile.runtime_id);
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

    fn push_check_feedback(messages: &mut Vec<Msg>, msg_seqs: &mut Vec<i64>, seq: i64, outcome: &mut RunOutcome, sentence: String) {
        let note = roles::feedback_note(&sentence);
        messages.push(Msg::user(note.clone()));
        msg_seqs.push(seq);
        outcome.new_messages.push(ChatMessage {
            id: new_id("msg"),
            role: "user".into(),
            content: note,
            reasoning: None,
            tool_calls: None,
            tool_call_id: None,
            name: Some(roles::CHECK_NAME.into()),
            attachments: None,
            error_code: None,
            error_params: None,
            created_at: now_rfc3339(),
        });
    }

    /// Shared cloud gate applied to main turns, `final_check`, and `ModelRole::Summarize`
    /// compaction. Enforces fail-closed `HybridConfig`, `cloud_budget_exceeded()`, and
    /// `hybrid_ask` approval before using any cloud/peer runtime. Falls back to `routing.base()`
    /// when local, or returns [`CloudGate::Blocked`] when no local model is available.
    async fn gate_cloud_pick(
        role: ModelRole,
        routing: &mut Routing,
        host: &Arc<dyn RunHost>,
        input: &RunInput,
        ev: &Emitter<'_>,
        confirm_when_base: bool,
    ) -> CloudGate {
        let allowed = input.hybrid.as_ref().is_some_and(|h| h.allows_cloud());
        let over_budget = input.budget.cloud_budget_exceeded();
        let fallback_local = |routing: &Routing| {
            let local = routing.base().clone();
            if host.is_remote_runtime(&local.profile.runtime_id) {
                CloudGate::Blocked
            } else {
                CloudGate::Use(Box::new(local))
            }
        };
        let emit_budget = || {
            let used = input.budget.used_cloud_tokens();
            let limit = input.budget.cloud_budget_limit().unwrap_or(0);
            ev.emit(AgEvent::Custom {
                name: CLOUD_BUDGET_EVENT.into(),
                value: json!({
                    "used": used,
                    "limit": limit,
                    "role": role.as_str(),
                    "fallback": "local",
                    "message": format!("Budget cloud esaurito ({used}/{limit} token): il turno {} resta sul modello locale.", role.as_str()),
                }),
            });
        };

        // Check planned cloud profile before initializing its backend so disallowed or over-budget
        // turns never start a remote backend or prompt the user.
        if let Some(planned) = routing.plan().and_then(|p| p.model(role)) {
            if host.is_remote_runtime(&planned.profile.runtime_id) {
                if !allowed {
                    return fallback_local(routing);
                }
                if over_budget {
                    emit_budget();
                    return fallback_local(routing);
                }
            }
        }

        let picked = routing.pick(role, host).await;
        if !host.is_remote_runtime(&picked.profile.runtime_id) {
            return CloudGate::Use(Box::new(picked));
        }
        if !allowed {
            return fallback_local(routing);
        }
        if over_budget {
            emit_budget();
            return fallback_local(routing);
        }
        if (confirm_when_base || picked.role.is_some()) && input.hybrid.as_ref().is_some_and(|h| h.mode == "hybrid_ask") {
            let req = ApprovalRequest {
                id: new_id("apr"),
                run_id: input.run_id.clone(),
                tool: "cloud_escalation".into(),
                args: json!({"role": role.as_str(), "model": picked.profile.model, "runtime": picked.profile.runtime_id}),
                risk: "medium".into(),
                reason: format!("Invia il turno {} al modello cloud `{}`?", role.as_str(), picked.profile.model),
            };
            if !host.approve(req).await {
                return fallback_local(routing);
            }
        }
        CloudGate::Use(Box::new(picked))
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
        let picked = match Self::gate_cloud_pick(ModelRole::Check, routing, host, input, ev, true).await {
            CloudGate::Use(p) => *p,
            CloudGate::Blocked => {
                tracing::info!("check pass skipped: cloud review is not allowed");
                return None;
            }
        };
        let check_is_cloud = host.is_remote_runtime(&picked.profile.runtime_id);
        Self::announce(ev, host.as_ref(), &picked, None, None);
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
        turn_started: std::time::Instant,
    ) -> ConsumeOutcome {
        let msg_id = msg_id.to_string();
        let reason_id = format!("{msg_id}_r");
        let (mut text, mut reasoning) = (String::new(), String::new());
        let (mut text_open, mut reason_open) = (false, false);
        let mut calls: BTreeMap<usize, PendingCall> = BTreeMap::new();
        let mut usage = None;
        let mut first_token_ms: Option<u64> = None;
        let mut finish_reason: Option<String> = None;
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
                    if !t.is_empty() && first_token_ms.is_none() {
                        first_token_ms = Some(turn_started.elapsed().as_millis() as u64);
                    }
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
                ChatDelta::Reasoning(r) => {
                    if !r.is_empty() && first_token_ms.is_none() {
                        first_token_ms = Some(turn_started.elapsed().as_millis() as u64);
                    }
                    pieces(Piece::Reasoning(r), &mut text, &mut reasoning, &mut text_open, &mut reason_open);
                }
                ChatDelta::ToolCall { index, id, name, arguments } => {
                    if first_token_ms.is_none() && (id.is_some() || name.is_some() || !arguments.is_empty()) {
                        first_token_ms = Some(turn_started.elapsed().as_millis() as u64);
                    }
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
                ChatDelta::Done { finish_reason: fr } => {
                    if let Some(fr) = fr.filter(|s| !s.is_empty()) {
                        finish_reason = Some(fr);
                    }
                }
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
        ConsumeOutcome { text: text_out.trim_end().to_string(), reasoning, calls, usage, first_token_ms, finish_reason, stream_error }
    }

    /// Policy → hooks → approval → execution for one call. Returns the output and, for the
    /// `todo` tool, the new plan.
    async fn exec_tool(
        tc: &ToolCall,
        input: &RunInput,
        hooks: &CompiledHooks,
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
                    let (out, _) = Box::pin(Self::exec_tool(&nested, input, hooks, host.clone(), skills, state)).await;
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
                    Ok(res) => {
                        audit("allow", detail());
                        if !res.hits.is_empty() {
                            let citations: Vec<Value> = res
                                .hits
                                .iter()
                                .enumerate()
                                .map(|(i, h)| {
                                    json!({
                                        "index": i + 1,
                                        "chunk_id": h.chunk_id,
                                        "document_id": h.document_id,
                                        "document_name": h.document_name,
                                        "collection_id": h.collection_id,
                                        "collection_name": h.collection_name,
                                        "part": h.part,
                                        "score": h.score,
                                        "text": h.text,
                                    })
                                })
                                .collect();
                            host.emit(
                                &input.run_id,
                                AgEvent::Custom {
                                    name: CITATIONS_EVENT.into(),
                                    value: json!({
                                        "toolCallId": tc.id,
                                        "query": args["query"].as_str().unwrap_or_default(),
                                        "citations": citations,
                                    }),
                                },
                            );
                        }
                        (ToolOutput::text(res.text), None)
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
                            let base = if input.root_run == input.run_id { progress(state) } else { RunState::default() };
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
                return (delegate(input, hooks, &host, &agent_id, &task).await, None);
            }
            _ => {}
        }
        let registry = host.tools();
        let Some(tool) = registry.get(&tc.name) else {
            return (ToolOutput::error(format!("Tool sconosciuto `{}`. Usa solo gli strumenti elencati.", tc.name)), None);
        };
        if !tool_allowed_for_run(input, tool.as_ref()) || !registry.is_enabled(&tc.name) {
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
        let pre = hooks.run("PreToolUse", Some(&tc.name), &json!({"tool": tc.name, "args": args, "run_id": input.run_id})).await;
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
        let post = hooks
            .run(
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

const SUMMARY_SYSTEM_INITIAL: &str = "Riassumi la conversazione tra utente e agente per poterla continuare: obiettivo, decisioni, file e risorse toccati, risultati dei tool, passi rimanenti. Massimo 300 parole.";
const SUMMARY_SYSTEM_ROLLING: &str = "Aggiorna il riassunto precedente integrando i nuovi messaggi della conversazione: mantieni obiettivo, decisioni, file e risorse toccati, risultati dei tool e passi rimanenti. Massimo 300 parole.";
const TRUNCATION_MARKER: &str = "\n[... contenuto troncato per limiti di contesto ...]";

/// Output token cap and total input token budget for a single summarizer call, derived from the
/// summarizer's effective context window.
pub(crate) fn summarizer_budgets(summ_ctx: u64) -> (u32, u64) {
    let max_tokens = (summ_ctx / 4).clamp(128, 800).min(summ_ctx.saturating_sub(256).max(64)) as u32;
    let available = summ_ctx.saturating_sub(max_tokens as u64);
    let input_budget = available.saturating_sub((available / 10).max(64));
    (max_tokens, input_budget)
}

fn floor_char_boundary(s: &str, max_bytes: usize) -> usize {
    if max_bytes >= s.len() {
        return s.len();
    }
    let mut i = max_bytes;
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn truncate_str_bytes(s: &str, max_bytes: usize) -> &str {
    &s[..floor_char_boundary(s, max_bytes)]
}

fn truncate_msg_content(msg: &mut Msg, max_bytes: usize) -> bool {
    let cur = msg.text().len();
    if cur <= max_bytes {
        return false;
    }
    let body_budget = max_bytes.saturating_sub(TRUNCATION_MARKER.len());
    match &mut msg.content {
        Some(MsgContent::Text(t)) => {
            let cut = floor_char_boundary(t, body_budget);
            t.truncate(cut);
            t.push_str(TRUNCATION_MARKER);
            true
        }
        Some(MsgContent::Parts(parts)) => {
            let mut remaining = body_budget;
            let mut truncated = false;
            for part in parts.iter_mut() {
                if let ContentPart::Text { text } = part {
                    if text.len() > remaining {
                        let cut = floor_char_boundary(text, remaining);
                        text.truncate(cut);
                        if !truncated {
                            text.push_str(TRUNCATION_MARKER);
                            truncated = true;
                        }
                        remaining = 0;
                    } else {
                        remaining -= text.len();
                    }
                }
            }
            truncated
        }
        None => false,
    }
}

fn format_transcript(msgs: &[Msg]) -> String {
    msgs.iter()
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
        .join("\n")
}

async fn summarize_chunked(
    old: &[Msg],
    backend: &dyn ChatBackend,
    model: &str,
    summ_ctx: u64,
    is_cloud: bool,
    budget: &RunBudget,
    cancel: tokio_util::sync::CancellationToken,
) -> Result<String> {
    let (max_tokens, input_budget) = summarizer_budgets(summ_ctx);
    let transcript = format_transcript(old);
    if transcript.trim().is_empty() {
        return Err(Error::Runtime("trascrizione vuota da riassumere".into()));
    }

    let mut rolling = String::new();
    let mut pos = 0usize;
    while pos < transcript.len() {
        if is_cloud && budget.cloud_budget_exceeded() {
            return Err(Error::Denied("budget cloud esaurito durante il riassunto".into()));
        }
        let sys_text = if rolling.is_empty() { SUMMARY_SYSTEM_INITIAL } else { SUMMARY_SYSTEM_ROLLING };
        let sys_msg = Msg::system(sys_text);
        let sys_tokens = estimate_tokens(std::slice::from_ref(&sys_msg));
        let max_user_tokens = input_budget.saturating_sub(sys_tokens + 4);
        let max_user_bytes = (max_user_tokens as usize).saturating_mul(3);
        if max_user_bytes < 128 {
            return Err(Error::Runtime(format!("finestra di contesto del modello di riassunto insufficiente ({summ_ctx} token)")));
        }

        let prefix = if rolling.is_empty() {
            String::new()
        } else {
            let capped_prev = truncate_str_bytes(&rolling, max_user_bytes / 2);
            format!("[Riassunto precedente]\n{capped_prev}\n\n[Nuovi messaggi]\n")
        };
        let chunk_budget = max_user_bytes.saturating_sub(prefix.len()).max(64);
        let remaining = &transcript[pos..];
        let mut end_rel = floor_char_boundary(remaining, chunk_budget);
        if end_rel == 0 {
            end_rel = remaining.chars().next().map_or(0, char::len_utf8);
        } else if end_rel < remaining.len() {
            if let Some(nl) = remaining[..end_rel].rfind('\n') {
                if nl >= end_rel / 2 {
                    end_rel = nl + 1;
                }
            }
        }
        let chunk = &remaining[..end_rel];
        let mut user_content = format!("{prefix}{chunk}");
        // Final guard against integer-division rounding in `estimate_tokens`.
        while estimate_tokens(&[sys_msg.clone(), Msg::user(user_content.clone())]) > input_budget && user_content.len() > 32 {
            let next = floor_char_boundary(&user_content, user_content.len().saturating_sub(16));
            if next == 0 {
                break;
            }
            user_content.truncate(next);
        }

        let req = ChatRequest {
            model: model.to_string(),
            messages: vec![sys_msg, Msg::user(user_content)],
            temperature: Some(0.2),
            max_tokens: Some(max_tokens),
            ..Default::default()
        };
        let mut stream = backend.chat(req, cancel.clone()).await?;
        let mut summary_piece = String::new();
        while let Some(item) = stream.next().await {
            match item {
                Ok(ChatDelta::Text(t)) => summary_piece.push_str(&t),
                Ok(ChatDelta::Usage(u)) => {
                    let total = u.prompt_tokens + u.completion_tokens;
                    budget.record_tokens(total);
                    if is_cloud {
                        budget.record_cloud_tokens(total);
                    }
                }
                Ok(_) => {}
                Err(e) => return Err(e),
            }
        }
        let cleaned = extract_text_tool_calls(&summary_piece).0.trim().to_string();
        if cleaned.is_empty() {
            return Err(Error::Runtime("il modello di riassunto ha restituito una risposta vuota".into()));
        }
        rolling = cleaned;
        pos += end_rel;
    }

    Ok(rolling)
}

/// Returns the exclusive end index of the atomic message group starting at `start`.
/// An assistant message with tool calls and all immediately following `role == "tool"` messages
/// stay together so tool results are never separated from their tool calls.
fn atomic_group_end(messages: &[Msg], start: usize) -> usize {
    let mut end = (start + 1).min(messages.len());
    while end < messages.len() && messages[end].role == "tool" {
        end += 1;
    }
    end
}

/// Deterministically trims `messages` (and parallel `msg_seqs`) to fit `target_tokens` without
/// ever removing `messages[0]` (system prompt) or splitting a tool result from its assistant
/// tool-call message. Returns `(removed_messages, truncated_messages)`.
fn deterministic_trim(messages: &mut Vec<Msg>, msg_seqs: &mut Vec<i64>, target_tokens: u64) -> (usize, usize) {
    let mut removed = 0usize;
    let mut truncated_ids: HashSet<usize> = HashSet::new();

    // 1. First shrink any individual message that alone consumes more than half the budget
    //    (e.g., a 24 KB tool output or huge attachment in a short thread), so we do not drop
    //    the user's question just because a single payload is oversized.
    let single_msg_cap_bytes = ((target_tokens / 2).max(128) as usize).saturating_mul(3);
    if estimate_tokens(messages) > target_tokens {
        for (idx, msg) in messages.iter_mut().enumerate().skip(1) {
            if msg.text().len() > single_msg_cap_bytes && truncate_msg_content(msg, single_msg_cap_bytes) {
                truncated_ids.insert(idx);
            }
        }
    }

    // 2. Drop oldest atomic groups from `messages[1..]` while keeping at least the most recent group.
    while estimate_tokens(messages) > target_tokens && messages.len() > 2 {
        let group_end = atomic_group_end(messages, 1);
        if group_end >= messages.len() {
            break;
        }
        messages.drain(1..group_end);
        if msg_seqs.len() >= group_end {
            msg_seqs.drain(1..group_end);
        }
        removed += group_end - 1;
        // Shift tracked indices down after draining.
        truncated_ids = truncated_ids.into_iter().filter(|&i| i >= group_end).map(|i| i - (group_end - 1)).collect();
    }

    // 3. If still above budget (e.g., few remaining messages with large payloads), iteratively
    //    truncate the largest non-system message until within budget.
    while estimate_tokens(messages) > target_tokens {
        let Some((idx, cur_len)) = messages.iter().enumerate().skip(1).map(|(i, m)| (i, m.text().len())).max_by_key(|&(_, len)| len) else {
            break;
        };
        if cur_len <= 128 {
            break;
        }
        let excess_tokens = estimate_tokens(messages).saturating_sub(target_tokens);
        let shrink_by = ((excess_tokens as usize).saturating_mul(3)).max(cur_len / 4);
        let mut new_len = cur_len.saturating_sub(shrink_by).max(128);
        if new_len >= cur_len {
            new_len = cur_len / 2;
        }
        if !truncate_msg_content(&mut messages[idx], new_len) {
            break;
        }
        truncated_ids.insert(idx);
    }

    (removed, truncated_ids.len())
}

enum CloudGate {
    Use(Box<roles::Picked>),
    Blocked,
}

#[derive(Default)]
struct CompactStats {
    removed: usize,
    truncated: usize,
    checkpoint: Option<CompactionResult>,
}

async fn compact_context(
    messages: &mut Vec<Msg>,
    msg_seqs: &mut Vec<i64>,
    summarizer: Option<(&dyn ChatBackend, &str, u64, bool)>,
    ctx_max: u64,
    input: &RunInput,
) -> CompactStats {
    let target_tokens = ((input.compact_at * ctx_max as f64) as u64).max(256);
    let mut stats = CompactStats::default();

    let mut cut = if messages.len() > 5 {
        messages.len() - 4
    } else if messages.len() > 2 {
        messages.len() - 1
    } else {
        1
    };
    while cut > 1 && messages[cut].role == "tool" {
        cut -= 1; // never separate tool results from the assistant call
    }

    if let Some((backend, model, summ_ctx, is_cloud)) = summarizer {
        if cut > 1 && (cut >= 3 || estimate_tokens(&messages[1..cut]) >= 256) {
            match summarize_chunked(&messages[1..cut], backend, model, summ_ctx, is_cloud, &input.budget, input.tool_ctx.cancel.clone())
                .await
            {
                Ok(summary) => {
                    let up_to_seq = msg_seqs.get(1..cut).and_then(|s| s.iter().copied().max()).unwrap_or(0);
                    let removed = cut - 1;
                    let tail: Vec<Msg> = messages.drain(cut..).collect();
                    messages.truncate(1);
                    let [sum_user, sum_asst] = summary_history_msgs(&summary);
                    messages.push(sum_user);
                    messages.push(sum_asst);
                    messages.extend(tail);

                    if msg_seqs.len() >= cut {
                        let tail_seqs: Vec<i64> = msg_seqs.drain(cut..).collect();
                        msg_seqs.truncate(1);
                        msg_seqs.push(up_to_seq);
                        msg_seqs.push(up_to_seq);
                        msg_seqs.extend(tail_seqs);
                    }

                    stats.removed += removed;
                    if up_to_seq > 0 {
                        stats.checkpoint = Some(CompactionResult { up_to_seq, summary });
                    }
                }
                Err(Error::Cancelled) if input.tool_ctx.cancel.is_cancelled() => {
                    return stats;
                }
                Err(e) => {
                    tracing::warn!(model, "compaction summarizer failed, falling back to deterministic trimming: {e}");
                }
            }
        }
    }

    if estimate_tokens(messages) > target_tokens {
        let (removed, truncated) = deterministic_trim(messages, msg_seqs, target_tokens);
        stats.removed += removed;
        stats.truncated += truncated;
    }

    stats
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

#[cfg(test)]
mod compaction_tests {
    use super::*;
    use aiw_core::api::{ApprovalRequest, AuditEntry, InferenceParams, InferenceProfile};
    use aiw_runtimes::{DeltaStream, ScriptedBackend};
    use aiw_tools::ToolRegistry;
    use futures::stream;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct MockSummarizer {
        served: Option<u32>,
        fail: bool,
        requests: Arc<Mutex<Vec<ChatRequest>>>,
        calls: AtomicUsize,
    }

    #[async_trait]
    impl ChatBackend for MockSummarizer {
        async fn list_models(&self) -> Result<Vec<String>> {
            Ok(vec!["tiny-summ".into()])
        }
        fn served_context(&self) -> Option<u32> {
            self.served
        }
        async fn chat(&self, req: ChatRequest, _cancel: tokio_util::sync::CancellationToken) -> Result<DeltaStream> {
            self.requests.lock().unwrap().push(req);
            if self.fail {
                return Err(Error::Runtime("summarizer backend unavailable".into()));
            }
            let n = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
            let text = format!("Riassunto parziale #{n}");
            Ok(Box::pin(stream::iter(vec![Ok(ChatDelta::Text(text)), Ok(ChatDelta::Done { finish_reason: Some("stop".into()) })])))
        }
    }

    struct SplitHost {
        main: Arc<dyn ChatBackend>,
        summarizer: Arc<dyn ChatBackend>,
        events: Mutex<Vec<AgEvent>>,
    }

    #[async_trait]
    impl RunHost for SplitHost {
        fn emit(&self, _run_id: &str, ev: AgEvent) {
            self.events.lock().unwrap().push(ev);
        }
        async fn approve(&self, _req: ApprovalRequest) -> bool {
            true
        }
        fn audit(&self, _e: AuditEntry) {}
        async fn backend(&self, p: &InferenceProfile) -> Result<Arc<dyn ChatBackend>> {
            if p.model == "tiny-summ" {
                Ok(self.summarizer.clone())
            } else {
                Ok(self.main.clone())
            }
        }
        fn tools(&self) -> Arc<ToolRegistry> {
            Arc::new(ToolRegistry::default())
        }
        fn skills(&self) -> Vec<Skill> {
            vec![]
        }
        async fn subagent(&self, _p: &RunInput, _a: &str, _t: &str, _r: &str) -> Result<String> {
            Ok(String::new())
        }
    }

    fn summ_profile(model: &str, context: Option<u32>) -> InferenceProfile {
        InferenceProfile {
            id: model.into(),
            name: model.into(),
            description: None,
            runtime_id: "mock".into(),
            model: model.into(),
            params: InferenceParams { context, ..Default::default() },
        }
    }

    #[tokio::test]
    async fn chunked_summarizer_stays_within_2048_served_context() {
        let dir = tempfile::tempdir().unwrap();
        let main = ScriptedBackend::new(vec![ScriptedBackend::text_turn("Fatto.")]);
        let summ_reqs = Arc::new(Mutex::new(Vec::new()));
        let summarizer =
            Arc::new(MockSummarizer { served: Some(2048), fail: false, requests: summ_reqs.clone(), calls: AtomicUsize::new(0) });
        let host = Arc::new(SplitHost { main: Arc::new(main.clone()), summarizer, events: Mutex::new(vec![]) });

        let mut inp = crate::tests_support::input(dir.path(), "auto");
        inp.profile.params.context = Some(4096);
        inp.compact_at = 0.7;
        // Dedicated summarizer role with a 2,048-token served_context (profile claims 16,384).
        inp.roles = Some(RolePlan {
            mode: "auto".into(),
            plan: None,
            act: None,
            check: None,
            summarize: Some(roles::RoleModel { profile: summ_profile("tiny-summ", Some(16384)), can_reason: false }),
            base_can_reason: false,
            check_enabled: false,
            notes: vec![],
        });
        // 10 long messages (~18,000 bytes -> ~6,000 tokens > 0.7 * 4096) with seqs 1..=10.
        for i in 1..=10i64 {
            let role = if i % 2 == 1 { "user" } else { "assistant" };
            inp.history.push(Msg {
                role: role.into(),
                content: Some(MsgContent::Text(format!("Messaggio {i}: {}", "dettaglio ".repeat(180)))),
                ..Default::default()
            });
            inp.history_seqs.push(i);
        }
        inp.user_msg_seq = 11;

        let out = AgentRunner::run(inp, host.clone()).await.unwrap();
        assert_eq!(out.final_text, "Fatto.");

        let (expected_max_tokens, input_budget) = summarizer_budgets(2048);
        let reqs = summ_reqs.lock().unwrap();
        assert!(reqs.len() >= 2, "expected multiple chunked requests, got {}", reqs.len());
        for (idx, req) in reqs.iter().enumerate() {
            let est = estimate_tokens(&req.messages);
            assert!(est <= input_budget, "chunk {idx} exceeded summarizer input budget: {est} > {input_budget}");
            assert_eq!(req.max_tokens, Some(expected_max_tokens));
            if idx > 0 {
                assert!(req.messages[1].text().contains("[Riassunto precedente]"), "chunk {idx} should fold the rolling summary");
            }
        }
        let cp = out.compaction.expect("compaction checkpoint should be recorded");
        assert_eq!(cp.up_to_seq, 7);
        assert!(cp.summary.contains("Riassunto parziale #"));
        assert!(
            host.events.lock().unwrap().iter().any(|e| matches!(e, AgEvent::Custom { name, .. } if name == "aiw.compacted")),
            "aiw.compacted event must be emitted"
        );
    }

    #[tokio::test]
    async fn summarizer_error_falls_back_to_deterministic_trim_without_run_error() {
        let dir = tempfile::tempdir().unwrap();
        let main = ScriptedBackend::new(vec![ScriptedBackend::text_turn("Completato comunque.")]);
        let summ_reqs = Arc::new(Mutex::new(Vec::new()));
        let summarizer =
            Arc::new(MockSummarizer { served: Some(4096), fail: true, requests: summ_reqs.clone(), calls: AtomicUsize::new(0) });
        let host = Arc::new(SplitHost { main: Arc::new(main.clone()), summarizer, events: Mutex::new(vec![]) });

        let mut inp = crate::tests_support::input(dir.path(), "auto");
        inp.profile.params.context = Some(2048);
        inp.compact_at = 0.75;
        inp.roles = Some(RolePlan {
            mode: "auto".into(),
            plan: None,
            act: None,
            check: None,
            summarize: Some(roles::RoleModel { profile: summ_profile("tiny-summ", Some(4096)), can_reason: false }),
            base_can_reason: false,
            check_enabled: false,
            notes: vec![],
        });
        // Include an assistant tool_call + tool result pair inside the history to ensure trimming never splits them.
        inp.history.push(Msg::user("primo ".repeat(300)));
        inp.history.push(Msg {
            role: "assistant".into(),
            content: None,
            tool_calls: Some(vec![OaiToolCall {
                id: "call_1".into(),
                kind: "function".into(),
                function: OaiFunctionCall { name: "read_file".into(), arguments: "{}".into() },
            }]),
            ..Default::default()
        });
        inp.history.push(Msg::tool("call_1", "read_file", "contenuto ".repeat(300)));
        inp.history.push(Msg::assistant("secondo ".repeat(300)));
        inp.history.push(Msg::user("terzo ".repeat(300)));
        inp.history.push(Msg::assistant("quarto ".repeat(300)));
        inp.history_seqs = (1..=6).collect();
        inp.user_msg_seq = 7;

        let out = AgentRunner::run(inp, host.clone()).await.unwrap();
        assert_eq!(out.final_text, "Completato comunque.");
        assert!(out.compaction.is_none(), "failed summarizer must not save a checkpoint");
        assert!(
            !host.events.lock().unwrap().iter().any(|e| matches!(e, AgEvent::RunError { .. })),
            "summarizer failure must not emit RunError"
        );

        let sent = &main.requests.lock().unwrap()[0].messages;
        assert!(estimate_tokens(sent) <= 2048, "trimmed messages must fit ctx_max (got {})", estimate_tokens(sent));
        // Verify no orphaned tool result exists.
        for (i, m) in sent.iter().enumerate() {
            if m.role == "tool" {
                assert!(i > 0 && (sent[i - 1].role == "tool" || sent[i - 1].tool_calls.is_some()));
            }
        }
    }

    #[tokio::test]
    async fn four_message_thread_with_24kb_tool_output_trims_before_chat() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("big.log"), "X".repeat(MAX_TOOL_OUTPUT + 1000)).unwrap();
        let (host, _) = crate::tests_support::setup(
            vec![
                ScriptedBackend::tool_turn("tc_big", "read_file", json!({"path": "big.log"})),
                ScriptedBackend::text_turn("Ho analizzato il file."),
            ],
            true,
        );

        let mut inp = crate::tests_support::input(dir.path(), "auto");
        inp.profile.params.context = Some(4096);
        inp.compact_at = 0.8;
        inp.user_input = "Leggi big.log".into();

        let out = AgentRunner::run(inp, host.clone()).await.unwrap();
        assert_eq!(out.final_text, "Ho analizzato il file.");

        let reqs = host.backend.requests.lock().unwrap();
        assert_eq!(reqs.len(), 2, "turn 0 tool call + turn 1 final answer");
        // Before turn 1's chat(), messages had 4 items: [system, user, assistant(tc), tool(24KB)].
        let sent = &reqs[1].messages;
        assert_eq!(sent.len(), 4);
        let est = estimate_tokens(sent);
        assert!(est <= (0.8 * 4096.0) as u64, "expected trimmed prompt <= 3276 tokens, got {est}");
        assert_eq!(sent[3].role, "tool");
        assert!(sent[2].tool_calls.is_some(), "tool result stays paired with assistant call");
        assert!(sent[3].text().contains(TRUNCATION_MARKER));
        assert!(
            host.events.lock().unwrap().iter().any(|e| matches!(e, AgEvent::Custom { name, .. } if name == "aiw.compacted")),
            "aiw.compacted event must be emitted"
        );
    }

    #[tokio::test]
    async fn emits_message_stats_with_backend_ttft_and_finish_reason() {
        let dir = tempfile::tempdir().unwrap();
        let turn = vec![
            ChatDelta::Text("Risposta pronta.".into()),
            ChatDelta::Usage(aiw_runtimes::TokenUsage {
                prompt_tokens: 120,
                completion_tokens: 42,
                tokens_per_s: Some(64.5),
                ttft_ms: Some(312),
            }),
            ChatDelta::Done { finish_reason: Some("stop".into()) },
        ];
        let (host, _) = crate::tests_support::setup(vec![turn], true);
        let inp = crate::tests_support::input(dir.path(), "auto");

        let out = AgentRunner::run(inp, host.clone()).await.unwrap();
        assert_eq!(out.final_text, "Risposta pronta.");

        let events = host.events.lock().unwrap();
        let started_id = events
            .iter()
            .find_map(|e| match e {
                AgEvent::TextMessageStart { message_id, .. } => Some(message_id.clone()),
                _ => None,
            })
            .expect("TextMessageStart emitted");
        let stats = events
            .iter()
            .find_map(|e| match e {
                AgEvent::Custom { name, value } if name == MESSAGE_STATS_EVENT => Some(value.clone()),
                _ => None,
            })
            .expect("aiw.message_stats emitted");

        assert_eq!(stats["message_id"], started_id);
        assert_eq!(stats["prompt_tokens"], 120);
        assert_eq!(stats["completion_tokens"], 42);
        assert_eq!(stats["tokens_per_s"], 64.5);
        assert_eq!(stats["ttft_ms"], 312);
        assert_eq!(stats["finish_reason"], "stop");
    }

    #[tokio::test]
    async fn emits_message_stats_with_wall_clock_ttft_fallback_when_usage_omitted() {
        let dir = tempfile::tempdir().unwrap();
        let turn = vec![ChatDelta::Text("Senza usage.".into()), ChatDelta::Done { finish_reason: Some("length".into()) }];
        let (host, _) = crate::tests_support::setup(vec![turn], true);
        let inp = crate::tests_support::input(dir.path(), "auto");

        let out = AgentRunner::run(inp, host.clone()).await.unwrap();
        assert_eq!(out.final_text, "Senza usage.");

        let events = host.events.lock().unwrap();
        let stats = events
            .iter()
            .find_map(|e| match e {
                AgEvent::Custom { name, value } if name == MESSAGE_STATS_EVENT => Some(value.clone()),
                _ => None,
            })
            .expect("aiw.message_stats emitted");

        assert!(stats["message_id"].as_str().is_some_and(|s| !s.is_empty()));
        assert!(stats["ttft_ms"].as_u64().is_some(), "wall-clock ttft_ms fallback should be present");
        assert_eq!(stats["finish_reason"], "length");
        assert!(stats.get("prompt_tokens").is_none());
        assert!(stats.get("completion_tokens").is_none());
        assert!(stats.get("tokens_per_s").is_none());
    }
}
