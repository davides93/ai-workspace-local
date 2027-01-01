//! `Engine` — the single facade used by the HTTP server, the CLI and the Tauri shells (ADR 0002).

pub mod a2a_client;
mod access;
pub mod adviser;
mod agent_computer;
mod agent_credentials;
pub mod agui_threads;
pub mod attachments;
mod automation_gate;
pub mod background;
pub mod backup;
mod bgtasks;
mod browser_live;
mod browser_view;
pub use browser_live::{Frame as BrowserFrame, HumanInput as BrowserInput, LiveState as BrowserState};
pub use browser_view::{ViewRequest as BrowserViewRequest, ViewStatus as BrowserViewStatus};
pub mod channels;
pub mod chat_io;
mod client_limiter;
pub mod compare;
mod dataset;
pub mod defaults;
pub mod diagnostics;
pub mod eval;
mod harness;
mod host;
pub mod inbox_router;
mod isolation;
pub mod kb;
mod learning;
mod mail_accounts;
pub mod management;
mod mcp_host;
mod mcp_oauth;
pub mod memory;
mod models;
pub mod notices;
pub mod oai_responses;
pub mod optimize;
pub mod pairing;
pub mod peers;
pub mod proactive;
pub mod prompts;
pub mod reward;
mod roles;
pub mod router;
pub mod routing;
mod secrets;
pub mod store;
mod temporary;

/// What the audit log keeps of a tool call or an approval in a temporary chat: that it happened, never its content.
pub(crate) const TEMPORARY_AUDIT_DETAIL: &str = "(chat temporanea: contenuto non registrato)";
pub mod tls;
pub mod tokens;
pub mod topics;
pub mod traces;
pub mod train;
pub mod train_jobs;
mod training_tool;
pub mod tts;
pub mod update;
pub mod vault;
pub mod voice;
pub mod webhook;
pub mod worktree;

pub use host::EngineHost;
pub use pairing::PairOutcome;

use aiw_agent::{AgentRunner, HookConfig, Policy, PolicyRule, RunBudget, RunInput};
use aiw_core::api::*;
use aiw_core::config::{app_schema, Layer, LayeredConfig};
use aiw_core::Locale;

tokio::task_local! {
    static REQUEST_LOCALE: Locale;
}

/// Runs `fut` with `locale` bound as the active request locale for error localization.
pub async fn with_request_locale<F: std::future::Future>(locale: Locale, fut: F) -> F::Output {
    REQUEST_LOCALE.scope(locale, fut).await
}

pub(crate) fn current_request_locale() -> Option<Locale> {
    REQUEST_LOCALE.try_with(|l| *l).ok()
}
use aiw_core::events::{AgEvent, SeqEvent, TimedEvent};
use aiw_core::paths::DataDirs;
use aiw_core::{ids::new_id, now_rfc3339, Error, Result};
use aiw_models::{DownloadManager, DownloadOptions, ExternalRoots, Hub, HubConfig};
use aiw_runtimes::{ChatBackend, RuntimeRegistry};
use aiw_tools::browser::BrowserManager;
use aiw_tools::mcp::McpClient;
use aiw_tools::{SandboxMode, ToolContext, ToolRegistry};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};
use store::Store;
use tokio::sync::{broadcast, oneshot};
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Default)]
pub struct EngineOptions {
    pub data_dir: Option<PathBuf>,
    pub workspace_root: Option<PathBuf>,
    /// embedded | daemon
    pub mode: String,
    /// Mobile shells pass the profile reported by the platform plugin.
    pub device: Option<DeviceProfile>,
    pub extra_bin_dirs: Vec<PathBuf>,
    /// Skip network probes and background tasks (tests).
    pub offline: bool,
    /// Base URL of the GitHub API used to look for updates (tests point it at a fake server).
    pub update_api_base: Option<String>,
    /// Version to compare releases against (default: this build's; tests set their own).
    pub current_version: Option<String>,
    /// Mac App Store build (App Sandbox): no external programs are installed or launched, and the
    /// agents' folder is the one the shell passes (the `workspace.root` setting is ignored).
    pub sandboxed: bool,
    /// A one-shot command next to the running app (the CLI): this process neither recovers nor resumes background tasks, which
    /// the app that owns them does (see `bgtasks`).
    pub no_tasks: bool,
    /// Which keychain holds the key of the secrets at rest (see [`vault`]). The default is none: secrets stay as they are
    /// and the state says so, which is what the tests and the short-lived background worker want. The app and the daemon
    /// ask for [`vault::Keychain::System`].
    pub keychain: vault::Keychain,
    /// The vault is only read, never made, migrated or changed (see [`vault::start`]): for a one-shot command that may run while
    /// the app or the daemon has the same data open. The app and the daemon leave it false.
    pub secrets_read_only: bool,
    /// Tests only: allow direct model URLs on loopback addresses (never set in production).
    #[doc(hidden)]
    pub allow_loopback_model_urls: bool,
}

/// One event on the global bus (Tauri forwards these as `aiw://run-event`).
#[derive(Debug, Clone, Serialize)]
pub struct RunEventMsg {
    pub run_id: String,
    pub seq: u64,
    pub event: TimedEvent,
}

pub(crate) struct RunHandle {
    session_id: Option<String>,
    cancel: CancellationToken,
    events: Vec<SeqEvent>,
    images: Vec<SessionImage>,
    done: bool,
    persisted: bool,
    /// Who started the run, for the runs the server starts for a person (see [`RunOrigin`]).
    origin: Option<RunOrigin>,
    /// True when this run belongs to an in-memory temporary session (events are never persisted to SQLite).
    ephemeral: bool,
    /// Store `seq` of the in-flight user message persisted by `start_run_body`, if any.
    user_msg_seq: Option<i64>,
}

/// How [`Engine::fork_session`] selects messages from the parent session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BranchMode {
    /// Copy messages up to `fork_message_id` (or all completed messages when omitted).
    #[default]
    Prefix,
    /// Extract messages from `fork_message_id` onward into the child and remove them from the parent.
    SuffixExtract,
}

/// Options for [`Engine::fork_session`].
#[derive(Debug, Clone, Default)]
pub struct BranchOptions<'a> {
    pub fork_message_id: Option<&'a str>,
    pub title: Option<String>,
    pub mode: BranchMode,
    pub topic: Option<String>,
}

/// Removes a run handle from `Inner::runs` when dropped, ensuring early startup errors or
/// abnormal task exits without a terminal event never leave orphaned entries behind.
pub(crate) struct RunCleanupGuard {
    engine: Engine,
    run_id: String,
}

impl RunCleanupGuard {
    pub(crate) fn new(engine: Engine, run_id: String) -> Self {
        Self { engine, run_id }
    }
}

impl Drop for RunCleanupGuard {
    fn drop(&mut self) {
        self.engine.0.runs.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.run_id);
    }
}

/// Marks a run whose answer is not saved yet: its end event, and the removal of its handle, come first.
/// Released on drop, so also by a panic or an aborted task.
pub(crate) struct SavingGuard {
    engine: Engine,
    run_id: String,
}

impl SavingGuard {
    pub(crate) fn new(engine: Engine, run_id: String, session_id: &str) -> Self {
        engine.0.saving_runs.lock().unwrap_or_else(|e| e.into_inner()).insert(run_id.clone(), session_id.into());
        Self { engine, run_id }
    }
}

impl Drop for SavingGuard {
    fn drop(&mut self) {
        self.engine.0.saving_runs.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.run_id);
    }
}

/// Where a top-level run came from and what that caller may do through the agent. Only the
/// handlers of the server set it (a chat message, an AG-UI request); a run started any other way
/// (channels, the proactive assistant, workflows, the MCP server, sub-agents) has none, and the
/// management tools (`aiw_*`, `ask_user`) refuse to work in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RunOrigin {
    /// The caller has full access to this computer: it may approve the changes the agent asks for.
    pub owner: bool,
    /// The client shows the questions of `ask_user` and sends the answer back.
    pub questions: bool,
    /// The client shows the requests for a secret and sends the value to the secrets endpoint.
    pub secrets: bool,
}

/// Input payload for enqueueing a follow-up message on a session.
#[derive(Debug, Clone, Default)]
pub struct EnqueueMessageInput {
    pub input: String,
    pub uploads: Vec<aiw_core::api::AttachmentUpload>,
    pub knowledge_collections: Vec<String>,
    pub thinking: Option<ThinkingMode>,
    pub web_search: Option<WebSearchMode>,
    pub origin: Option<RunOrigin>,
}

/// Partial update payload for an existing queued message.
#[derive(Debug, Clone, Default)]
pub struct UpdateQueuedMessageInput {
    pub input: String,
    pub uploads: Option<Vec<aiw_core::api::AttachmentUpload>>,
    pub knowledge_collections: Option<Vec<String>>,
    pub thinking: Option<Option<ThinkingMode>>,
    pub web_search: Option<Option<WebSearchMode>>,
    /// The edit comes from the owner. An edit from anyone else takes the owner's rights away from
    /// the message, which would otherwise run with them a text the owner never wrote.
    pub by_owner: bool,
}

/// What a caller that is not the owner is told when it answers the request of a management or browser tool.
const NOT_OWNER_MESSAGE: &str =
    "Questa richiesta può essere decisa solo dal proprietario, dall'app su questo computer: da qui non è consentito.";

/// Is this a controlled-browser tool? Every tool driving or inspecting the owner's browser starts
/// with `browser_`. Shared by tool filtering, runtime refusal, and approval checks.
pub fn is_browser_tool(name: &str) -> bool {
    name.starts_with("browser_")
}

fn extract_session_image(run_id: &str, ev: &AgEvent) -> Option<SessionImage> {
    let AgEvent::Custom { name, value } = ev else { return None };
    if name != aiw_agent::runner::IMAGE_EVENT {
        return None;
    }
    let field = |k: &str| value.get(k).and_then(Value::as_str);
    let (Some(tool_call_id), Some(mime), Some(data)) = (field("toolCallId"), field("mime"), field("data")) else {
        return None;
    };
    if !mime.starts_with("image/") || data.is_empty() {
        return None;
    }
    Some(SessionImage { run_id: run_id.into(), tool_call_id: tool_call_id.into(), mime: mime.into(), data: data.into() })
}

pub(crate) struct PendingApproval {
    req: ApprovalRequest,
    tx: oneshot::Sender<bool>,
    session_id: Option<String>,
}

/// A question of `ask_user` waiting for the person (see `management::interaction`).
pub(crate) struct PendingQuestion {
    question: Question,
    tx: oneshot::Sender<(QuestionOutcome, Option<QuestionAnswer>)>,
}

/// A request for a secret waiting for the person. It never holds a value: the value is written to its
/// destination the moment it arrives (see `management::interaction`).
pub(crate) struct PendingSecret {
    request: SecretRequest,
    /// How the wait ends, and what else the model is told (a `hint`) when the outcome alone would mislead.
    tx: oneshot::Sender<(SecretOutcome, Option<&'static str>)>,
    /// The destination as it was resolved when the request was made (raw, never shown or sent anywhere):
    /// the value is written only if the destination is still the same one.
    identity: String,
    /// A value is being written to the destination: no second answer meanwhile.
    busy: bool,
    /// The time of the request ran out while a value was being written: the request is closed with
    /// `timeout` as soon as that write ends without storing the value.
    expired: bool,
}

/// Body and stored form of the policy. `rules` is required: a body without it must not be read
/// as "no rules" and wipe the existing ones.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PolicyDoc {
    pub rules: Vec<PolicyRule>,
}

/// Body and stored form of the hooks. `hooks` is required, for the same reason as [`PolicyDoc::rules`].
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HooksDoc {
    pub hooks: Vec<HookConfig>,
}

/// How long a live `available_memory_mb` probe result is cached on [`Engine::device`].
const MEMORY_REFRESH_TTL: Duration = Duration::from_secs(2);

/// How long a live host RAM + GPU VRAM telemetry sample is cached on [`Engine::telemetry`].
const TELEMETRY_REFRESH_TTL: Duration = Duration::from_secs(2);

type VramProbeFn = Arc<dyn Fn(&DeviceProfile, u64) -> Vec<aiw_core::api::AcceleratorMemory> + Send + Sync>;

pub(crate) struct DeviceState {
    profile: DeviceProfile,
    /// `true` when the profile was probed from the host (`EngineOptions::device` was `None` and
    /// `Engine::set_device` has not replaced it); `false` for synthetic/injected profiles so tests
    /// and platform overrides remain deterministic and never read host RAM.
    live_memory: bool,
    memory_refreshed_at: Instant,
    memory_ttl: Duration,
    memory_probe: Arc<dyn Fn() -> u64 + Send + Sync>,
    telemetry_cache: Option<(Instant, aiw_core::api::SystemTelemetry)>,
    telemetry_ttl: Duration,
    vram_probe: VramProbeFn,
}

impl DeviceState {
    fn new(profile: DeviceProfile, live_memory: bool) -> Self {
        Self {
            profile,
            live_memory,
            memory_refreshed_at: Instant::now(),
            memory_ttl: MEMORY_REFRESH_TTL,
            memory_probe: Arc::new(aiw_hw::available_memory_mb),
            telemetry_cache: None,
            telemetry_ttl: TELEMETRY_REFRESH_TTL,
            vram_probe: Arc::new(aiw_hw::sample_vram_usage),
        }
    }

    fn synthetic_telemetry(&self) -> aiw_core::api::SystemTelemetry {
        aiw_core::api::SystemTelemetry {
            memory_mb: self.profile.memory_mb,
            available_memory_mb: self.profile.available_memory_mb,
            accelerators: self
                .profile
                .accelerators
                .iter()
                .filter(|a| a.kind != "cpu")
                .map(|a| aiw_core::api::AcceleratorMemory {
                    kind: a.kind.clone(),
                    name: a.name.clone(),
                    memory_mb: a.memory_mb,
                    memory_used_mb: a.memory_used_mb,
                    memory_free_mb: a.memory_free_mb,
                })
                .collect(),
        }
    }
}

/// Lightweight topic identifier emitted on the workspace invalidation stream.
/// Events carry only the topic name and timestamp — never secret values, approval payloads,
/// or browser page titles.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceTopic {
    Approvals,
    Questions,
    SecretRequests,
    McpElicitations,
    Browser,
    BrowserView,
    EmailDrafts,
    Channels,
    Lessons,
    System,
    Proposals,
    Tasks,
    Update,
    Audit,
    Contexts,
    Mesh,
    Memories,
    Kb,
    Train,
}

impl WorkspaceTopic {
    /// Topics that require owner (`FULL`) access and must be filtered out for `DEVICE`-scoped streams.
    pub fn is_owner_only(self) -> bool {
        matches!(self, Self::Browser | Self::BrowserView | Self::Channels | Self::Contexts | Self::Mesh)
    }
}

/// Minimum interval between emitted [`WorkspaceTopic::Audit`] notifications during tool bursts.
const AUDIT_NOTIFY_MIN_INTERVAL: Duration = Duration::from_secs(5);

pub(crate) struct AuditNotifyState {
    min_interval: Duration,
    last_sent: Option<Instant>,
    trailing_scheduled: bool,
}

impl Default for AuditNotifyState {
    fn default() -> Self {
        Self { min_interval: AUDIT_NOTIFY_MIN_INTERVAL, last_sent: None, trailing_scheduled: false }
    }
}

/// Lightweight invalidation event broadcast whenever workspace state changes.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkspaceEvent {
    pub topic: WorkspaceTopic,
    pub ts: u64,
}

type SessionApprovalGates = HashMap<(String, String), Arc<tokio::sync::Mutex<()>>>;

pub(crate) struct Inner {
    pub mode: String,
    pub started: Instant,
    pub dirs: DataDirs,
    pub config: LayeredConfig,
    pub workspace_root: RwLock<PathBuf>,
    pub device: RwLock<DeviceState>,
    pub runtimes: RuntimeRegistry,
    pub downloads: DownloadManager,
    /// Multi-provider model hub (search, variants, download plans).
    pub hub: Hub,
    /// `DownloadManager::completed()` at the last `downloads()` poll: rescan only on a change.
    pub downloads_seen: std::sync::atomic::AtomicU64,
    /// Where the other apps keep their models (Ollama, LM Studio, Hugging Face cache).
    pub external_roots: RwLock<ExternalRoots>,
    pub models: Arc<RwLock<Vec<LocalModel>>>,
    /// Model id/name (or path) → file or folder, shared by the in-process engines.
    pub resolver: aiw_runtimes::ModelResolver,
    pub models_dir: PathBuf,
    pub tools: Arc<ToolRegistry>,
    /// What the settings say about the calendar and mail connectors (read by their tools).
    pub connectors: aiw_tools::connectors::Shared,
    /// What the settings say about the web search (read by `web_search`).
    pub search: aiw_tools::search::Shared,
    pub browser: Arc<BrowserManager>,
    /// The yes of the computer to a phone that wants to look at the browser (memory only, see [`browser_view`]).
    pub(crate) view_grants: std::sync::Mutex<browser_view::ViewGrants>,
    pub native_stt: RwLock<Option<Arc<dyn voice::NativeStt>>>,
    /// One speech synthesis at a time (see [`tts`]).
    pub tts_gate: tokio::sync::Mutex<()>,
    /// Runtime candidates that failed to run a model a moment ago (see [`router::FailureMemory`]).
    pub route_failures: Arc<router::FailureMemory>,
    pub mcp: Mutex<HashMap<String, Arc<McpClient>>>,
    /// Questions an MCP server asked the person (`elicitation/create`), waiting for an answer.
    pub elicitations: Mutex<HashMap<String, (McpElicitation, oneshot::Sender<aiw_tools::mcp::Elicited>)>>,
    /// Questions of `ask_user` waiting for the person, by id.
    pub questions: Mutex<HashMap<String, PendingQuestion>>,
    /// The running sub-agents: sub-run id → the run that delegated to it (see [`Engine::root_run`]).
    pub run_parents: Mutex<HashMap<String, String>>,
    /// Requests for a secret of `aiw_secret_request` waiting for the person, by id.
    pub secret_requests: Mutex<HashMap<String, PendingSecret>>,
    /// OAuth sign-ins in progress, by `state` (see `mcp_oauth`).
    pub oauth_pending: Mutex<HashMap<String, mcp_oauth::PendingAuth>>,
    pub store: Store,
    /// In-memory temporary chat sessions (never written to SQLite until explicitly saved).
    pub(crate) temporary: Mutex<temporary::TemporaryStore>,
    /// The key of the secrets at rest and what it says about them (see [`vault`]).
    pub vault: Arc<vault::Vault>,
    pub runs: Mutex<HashMap<String, RunHandle>>,
    /// Active multi-model compare groups keyed by `group_id`.
    pub(crate) active_compares: Mutex<HashMap<String, compare::ActiveCompare>>,
    /// Runs (`run_id` -> `session_id`) still saving what they produced (see [`SavingGuard`]).
    pub(crate) saving_runs: Mutex<HashMap<String, String>>,
    /// Sessions currently executing a `send_queued_message_now` transition (blocks auto-drain from racing).
    pub(crate) queue_send_now: Mutex<HashSet<String>>,
    /// Per-local-runtime concurrency semaphores used by compare turns to avoid GPU OOM.
    pub(crate) runtime_gates: Mutex<HashMap<String, Arc<tokio::sync::Semaphore>>>,
    /// Thinking mode chosen for a user message, reused on regenerate/retry when not overridden.
    pub turn_thinking: Mutex<HashMap<String, ThinkingMode>>,
    /// Web search mode chosen for a user message, reused on edit/regenerate/retry when not overridden.
    pub turn_web_search: Mutex<HashMap<String, WebSearchMode>>,
    /// Knowledge base collection IDs chosen for a user message, reused on edit/regenerate/retry when not overridden.
    pub turn_knowledge: Mutex<HashMap<String, Vec<String>>>,
    pub approvals: Mutex<HashMap<String, PendingApproval>>,
    pub session_allow: Mutex<HashMap<String, Arc<Mutex<HashSet<String>>>>>,
    /// Per-(session, approval tool) async mutexes serializing concurrent cloud approval prompts
    /// (e.g., parallel compare slots) so a session-wide allow resolves waiting slots without duplicates.
    pub(crate) session_approval_gates: Mutex<SessionApprovalGates>,
    /// Bounded per-session cache of cloud image consent decisions, keyed by `(runtime_id, image_fingerprint) -> allowed`.
    pub(crate) session_image_consent: Mutex<HashMap<String, Arc<Mutex<SessionImageConsentCache>>>>,
    /// Sessions a reflection is being made for (see `learning`).
    pub reflecting: Mutex<HashSet<String>>,
    /// A background pass that computes memory embeddings is running (see `memory`).
    pub embedding_busy: std::sync::atomic::AtomicBool,
    /// Set when new or edited rows arrive while an embedding pass is already running, so the active
    /// pass restarts from cursor 0 before exiting (see `memory`).
    pub embedding_dirty: std::sync::atomic::AtomicBool,
    /// An embedding provider that replaces the adviser's choice (see `Engine::use_embedder`).
    pub embedder_override: RwLock<Option<memory::EmbedTarget>>,
    /// Indexing jobs of the knowledge base (see `kb`).
    pub kb_jobs: Mutex<kb::Jobs>,
    pub bus: broadcast::Sender<RunEventMsg>,
    pub workspace_bus: broadcast::Sender<WorkspaceEvent>,
    pub(crate) audit_notify: Mutex<AuditNotifyState>,
    pub workflow_runs: Mutex<Vec<WorkflowRun>>,
    pub workflow_cancels: Mutex<HashMap<String, CancellationToken>>,
    pub scheduler: Mutex<aiw_workflow::Scheduler>,
    /// The proactive assistant's heartbeat (see `proactive`).
    pub proactive: proactive::ProactiveRuntime,
    /// Background tasks: pausable, instructable work of the assistant (see `bgtasks`).
    pub(crate) tasks: bgtasks::TaskRuntime,
    /// Telegram, Slack and email channels (see `channels`).
    pub channels: channels::Runtime,
    /// Folders of the computer the person handed to the agents (see `access`).
    pub(crate) folders: Mutex<access::FolderState>,
    pub token: String,
    /// Per-device and per-app tokens: limiter, throttles and revocation notices (see `tokens`).
    pub(crate) tokens: tokens::TokenRuntime,
    /// The listener of this process: LAN exposure and TLS (see `tls`).
    pub(crate) net: tls::NetState,
    pub pairing: Mutex<(String, Instant)>,
    /// Failed-attempt limiter of the pairing endpoint.
    pub pair_guard: Mutex<pairing::PairGuard>,
    pub updater: update::Updater,
    pub current_version: semver::Version,
    /// Running fine-tuning jobs.
    pub train: train_jobs::TrainState,
    /// Cached snapshot of [`Engine::known_secrets`], keyed by `(doc_revision, ttl)`.
    pub(crate) secrets_cache: Mutex<Option<diagnostics::CachedSecrets>>,
}

/// Maximum number of `(runtime_id, image_fingerprint)` consent decisions cached per session.
pub(crate) const MAX_SESSION_IMAGE_CONSENT: usize = 128;

/// Bounded FIFO in-memory cache of per-image cloud consent decisions for a session (or run).
#[derive(Default)]
pub(crate) struct SessionImageConsentCache {
    entries: HashMap<(String, String), bool>,
    order: std::collections::VecDeque<(String, String)>,
}

impl SessionImageConsentCache {
    pub(crate) fn get(&self, runtime_id: &str, fingerprint: &str) -> Option<bool> {
        self.entries.get(&(runtime_id.to_string(), fingerprint.to_string())).copied()
    }

    pub(crate) fn insert(&mut self, runtime_id: String, fingerprint: String, allowed: bool) {
        let key = (runtime_id, fingerprint);
        if let Some(existing) = self.entries.get_mut(&key) {
            *existing = allowed;
            return;
        }
        while self.entries.len() >= MAX_SESSION_IMAGE_CONSENT {
            if let Some(oldest) = self.order.pop_front() {
                self.entries.remove(&oldest);
            } else {
                break;
            }
        }
        self.order.push_back(key.clone());
        self.entries.insert(key, allowed);
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }
}

#[derive(Clone)]
pub struct Engine(pub(crate) Arc<Inner>);

/// Longest session title accepted by [`Engine::rename_session`].
pub const MAX_TITLE_CHARS: usize = 200;
/// Most base64 characters of screenshots [`Engine::session_images`] returns (same budget as the UI cache).
pub const MAX_SESSION_IMAGE_CHARS: usize = 24_000_000;
/// Prefix of the ids of remote agents (`remote:<id>`) in teams and sub-agent lists.
pub const REMOTE_PREFIX: &str = "remote:";
/// Prefix of a session's agent id that points at a team (`team:<id>`).
pub const TEAM_PREFIX: &str = aiw_core::api::TEAM_AGENT_PREFIX;

fn random_digits(n: usize) -> String {
    let u = uuid::Uuid::new_v4().as_u128();
    format!("{:0width$}", u % 10u128.pow(n as u32), width = n)
}

/// Paths hidden from workspace reads/writes and sandboxed commands: the app's data folder plus `sandbox.deny_read`.
fn hidden_paths(dirs: &DataDirs, cfg: &LayeredConfig, bridge_home: Option<&Path>) -> Vec<PathBuf> {
    let mut hidden = vec![aiw_core::paths::normalize(&dirs.root)];
    let deny: Vec<String> = cfg.get("sandbox.deny_read").and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default();
    hidden.extend(aiw_tools::sandbox::expand_hidden(&deny));
    // A sandboxed app's `~` is its container: the secret locations also have to be hidden at the real home,
    // which a folder granted by the person can reach.
    if let Some(home) = bridge_home {
        hidden.extend(deny.iter().filter_map(|e| e.trim().strip_prefix("~/")).map(|rest| aiw_core::paths::normalize(&home.join(rest))));
    }
    hidden
}

/// Batched session patch applied by [`Engine::patch_session`] with a single final hydration.
#[derive(Debug, Default, Clone)]
pub struct SessionPatch {
    pub title: Option<String>,
    /// `Some(Some(id))` sets the profile override; `Some(None)` clears it.
    pub profile: Option<Option<String>>,
    /// `Some(Some(mode))` sets the approval mode override; `Some(None)` clears it.
    pub mode: Option<Option<String>>,
    /// `Some(Some(mode))` sets the hybrid routing override; `Some(None)` clears it.
    pub routing_mode: Option<Option<String>>,
    /// `Some(Some(ov))` sets sampling/context overrides; `Some(None)` clears them.
    pub inference_overrides: Option<Option<aiw_core::api::InferenceOverrides>>,
    /// `Some(Some(prompt))` sets the system prompt override; `Some(None)` clears it.
    pub system_prompt: Option<Option<String>>,
    pub pinned: Option<bool>,
    pub archived: Option<bool>,
    /// `Some(Some(topic))` sets the topic; `Some(None)` clears it.
    pub topic: Option<Option<String>>,
    pub dismiss_topic_suggestion: Option<bool>,
}

impl SessionPatch {
    pub fn is_empty(&self) -> bool {
        self.title.is_none()
            && self.profile.is_none()
            && self.mode.is_none()
            && self.routing_mode.is_none()
            && self.inference_overrides.is_none()
            && self.system_prompt.is_none()
            && self.pinned.is_none()
            && self.archived.is_none()
            && self.topic.is_none()
            && self.dismiss_topic_suggestion.is_none()
    }
}

struct ValidatedSessionFields {
    routing_mode: Option<Option<String>>,
    inference_overrides: Option<Option<aiw_core::api::InferenceOverrides>>,
    system_prompt: Option<Option<String>>,
}

const SESSION_META_DOC_KINDS: [&str; 7] = [
    "worktree",
    "session_profile",
    "session_mode",
    "session_routing_mode",
    "session_inference_overrides",
    "session_system_prompt",
    "session_topic_suggestion",
];

fn apply_session_meta_doc(s: &mut Session, kind: &str, value: serde_json::Value) {
    match kind {
        "worktree" => {
            if let Ok(wt) = serde_json::from_value::<WorktreeInfo>(value) {
                s.worktree = Some(wt);
            }
        }
        "session_profile" => {
            if let Ok(p) = serde_json::from_value::<String>(value) {
                s.profile = Some(p);
            }
        }
        "session_mode" => {
            if let Ok(m) = serde_json::from_value::<String>(value) {
                s.mode = Some(m);
            }
        }
        "session_routing_mode" => {
            if let Ok(rm) = serde_json::from_value::<String>(value) {
                s.routing_mode = Some(rm);
            }
        }
        "session_inference_overrides" => {
            if let Ok(ov) = serde_json::from_value::<aiw_core::api::InferenceOverrides>(value) {
                s.inference_overrides = Some(ov);
            }
        }
        "session_system_prompt" => {
            if let Ok(sp) = serde_json::from_value::<String>(value) {
                s.system_prompt = Some(sp);
            }
        }
        "session_topic_suggestion" => {
            if let Ok(ts) = serde_json::from_value::<TopicSuggestion>(value) {
                s.topic_suggestion = Some(ts);
            }
        }
        _ => {}
    }
}

impl Engine {
    pub async fn new(opts: EngineOptions) -> Result<Self> {
        let dirs = opts.data_dir.clone().map(DataDirs::at).unwrap_or_else(DataDirs::resolve);
        // Before anything is created: does this data folder already belong to an installation?
        let existing_install = dirs.db_file().exists() || dirs.config_file().exists();
        dirs.ensure()?;
        // The shell's network is closed by default now: installations that already exist keep it open
        // (written explicitly), with a notice for the interface; see `migrate_shell_network`.
        if let Err(e) =
            aiw_core::config::migrate_shell_network(&dirs.config_file(), existing_install, &dirs.root.join(".shell-network-migrated"))
        {
            tracing::warn!("migration of sandbox.shell_network failed: {e}");
        }
        let (device, live_memory) = match opts.device.clone() {
            Some(d) => (d, false),
            None => (tokio::task::spawn_blocking(aiw_hw::probe).await.map_err(Error::other)?, true),
        };
        let config = LayeredConfig::load(app_schema(), dirs.config_file(), dirs.device_config(&device.name), None);
        let workspace_root = opts
            .workspace_root
            .clone()
            .or_else(|| config.get_str("workspace.root").filter(|_| !opts.sandboxed).map(|s| aiw_core::paths::expand_home(&s)))
            .unwrap_or_else(|| dirs::home_dir().unwrap_or_else(|| PathBuf::from(".")).join("AIW-Workspace"));
        std::fs::create_dir_all(&workspace_root)?;
        let workspace_root = workspace_root.canonicalize().unwrap_or(workspace_root);
        let hidden = hidden_paths(&dirs, &config, None);
        config.set_workspace_root_with_hidden(Some(&workspace_root), hidden);
        let models_dir = config.get_str("models.dir").map(|s| aiw_core::paths::expand_home(&s)).unwrap_or_else(|| dirs.models());
        std::fs::create_dir_all(&models_dir)?;
        let mut bin_dirs = vec![dirs.root.join("bin")];
        bin_dirs.extend(opts.extra_bin_dirs.clone());
        let runtimes = RuntimeRegistry::new(device.os.clone(), Some(&dirs.runtimes()), bin_dirs, models_dir.clone());
        runtimes.set_arch(&device.arch); // MLX needs Apple Silicon, not just macOS
        runtimes.set_sandboxed(opts.sandboxed);
        runtimes.set_pyenv_dir(dirs.root.join("pyenv")); // pip-installed runtimes (MLX…) live here
        let store = Store::open(&dirs.db_file())?;
        // Before anything reads a secret: documents and settings are sealed and opened from here on, and what was stored plain
        // is migrated (or, where there is no keychain, left as it is with the state declared). It never fails the start.
        let vault = vault::start(&store, &config, &opts.keychain, !opts.secrets_read_only);
        mcp_host::migrate_mcp_approvals(&store);
        let overrides: Vec<Value> = store.list_docs("runtime_settings")?;
        runtimes.load_overrides(
            overrides.into_iter().filter_map(|v| Some((v["id"].as_str()?.to_string(), v["settings"].as_object()?.clone()))).collect(),
        );

        let tools = Arc::new(ToolRegistry::default());
        let browser = Arc::new(BrowserManager::new(dirs.root.join("browser-profile")));
        let connectors = aiw_tools::connectors::ConnectorSettings::new(Default::default());
        let search = aiw_tools::search::SearchSettings::new(Default::default());
        aiw_tools::register_builtins(&tools, browser.clone(), connectors.clone(), search.clone());
        if let Some(d) = store.get_doc::<Vec<String>>("tool_settings", "disabled")? {
            tools.set_disabled(d);
        }
        // Tests (`offline`) never look into the real home of the developer.
        let external_roots = if opts.offline { ExternalRoots::none() } else { ExternalRoots::detect() };
        let mut hub_cfg = HubConfig::from_env();
        hub_cfg.allow_loopback_urls = opts.allow_loopback_model_urls;
        let hub = Hub::new(hub_cfg);
        Engine::load_provider_settings(&hub, &store);
        let models = Arc::new(RwLock::new(aiw_models::scan_all(&models_dir, &external_roots)));
        let m2 = models.clone();
        let resolver: aiw_runtimes::ModelResolver = Arc::new(move |id: &str| {
            let list = m2.read().unwrap();
            list.iter().find(|m| m.id == id || m.name == id).and_then(|m| m.path.clone()).map(PathBuf::from).or_else(|| {
                let p = PathBuf::from(id);
                p.exists().then_some(p)
            })
        });
        runtimes.set_model_resolver(resolver.clone());
        let m3 = models.clone();
        let mmproj_resolver: aiw_runtimes::MmprojResolver = Arc::new(move |id: &str| {
            let list = m3.read().unwrap();
            list.iter()
                .find(|m| m.id == id || m.name == id || m.path.as_deref() == Some(id))
                .and_then(|m| m.mmproj_path.clone())
                .map(PathBuf::from)
        });
        runtimes.set_mmproj_resolver(mmproj_resolver);
        #[cfg(feature = "llama-embedded")]
        register_embedded(&runtimes, resolver.clone());
        #[cfg(not(target_os = "ios"))]
        register_ort_genai(&runtimes, resolver.clone());
        let token = {
            let p = dirs.root.join("token");
            match std::fs::read_to_string(&p) {
                Ok(t) if t.trim().len() >= 24 => t.trim().to_string(),
                _ => {
                    let t = tokens::generate_token();
                    std::fs::write(&p, &t)?;
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600));
                    }
                    t
                }
            }
        };
        let (bus, _) = broadcast::channel(8192);
        let (workspace_bus, _) = broadcast::channel(1024);
        let (updater_os, updater_arch) = (device.os.clone(), device.arch.clone());
        let updates_dir = dirs.root.join("updates");
        let engine = Engine(Arc::new(Inner {
            mode: if opts.mode.is_empty() { "embedded".into() } else { opts.mode.clone() },
            started: Instant::now(),
            downloads: DownloadManager::with_options(
                models_dir.clone(),
                DownloadOptions { allow_loopback: opts.allow_loopback_model_urls, ..Default::default() },
            ),
            hub,
            downloads_seen: Default::default(),
            external_roots: RwLock::new(external_roots),
            resolver,
            models_dir,
            dirs,
            config,
            workspace_root: RwLock::new(workspace_root),
            device: RwLock::new(DeviceState::new(device, live_memory)),
            runtimes,
            models,
            tools,
            connectors,
            search,
            browser,
            view_grants: Default::default(),
            native_stt: Default::default(),
            tts_gate: Default::default(),
            route_failures: Default::default(),
            mcp: Default::default(),
            elicitations: Default::default(),
            questions: Default::default(),
            run_parents: Default::default(),
            secret_requests: Default::default(),
            oauth_pending: Default::default(),
            store,
            temporary: Default::default(),
            vault,
            runs: Default::default(),
            active_compares: Default::default(),
            saving_runs: Default::default(),
            queue_send_now: Default::default(),
            runtime_gates: Default::default(),
            approvals: Default::default(),
            session_allow: Default::default(),
            session_approval_gates: Default::default(),
            session_image_consent: Default::default(),
            reflecting: Default::default(),
            embedding_busy: Default::default(),
            embedding_dirty: Default::default(),
            embedder_override: Default::default(),
            kb_jobs: Default::default(),
            bus,
            workspace_bus,
            audit_notify: Default::default(),
            workflow_runs: Default::default(),
            workflow_cancels: Default::default(),
            scheduler: Default::default(),
            proactive: Default::default(),
            tasks: bgtasks::TaskRuntime::new(!opts.no_tasks),
            channels: Default::default(),
            folders: Default::default(),
            token,
            tokens: Default::default(),
            net: Default::default(),
            pairing: Mutex::new((random_digits(6), Instant::now())),
            pair_guard: Default::default(),
            updater: update::Updater::new(opts.update_api_base.clone(), &updater_os, &updater_arch, updates_dir),
            train: Default::default(),
            turn_thinking: Default::default(),
            turn_web_search: Default::default(),
            turn_knowledge: Default::default(),
            secrets_cache: Default::default(),
            current_version: semver::Version::parse(opts.current_version.as_deref().unwrap_or(aiw_core::VERSION))
                .map_err(|e| Error::Invalid(format!("versione non valida: {e}")))?,
        }));
        let weak_engine = Arc::downgrade(&engine.0);
        engine
            .0
            .runtimes
            .set_secrets_provider(Arc::new(move || weak_engine.upgrade().map(|inner| Engine(inner).known_secrets()).unwrap_or_default()));
        let weak_egress = Arc::downgrade(&engine.0);
        engine.0.runtimes.set_egress_guard(Arc::new(move |runtime_id| {
            if let Some(inner) = weak_egress.upgrade() {
                let eng = Engine(inner);
                if !eng.allow_cloud_models() {
                    return Err(eng.cloud_egress_blocked_error(runtime_id));
                }
            }
            Ok(())
        }));
        let weak_browser_engine = Arc::downgrade(&engine.0);
        engine.0.browser.set_on_change(Arc::new(move || {
            if let Some(inner) = weak_browser_engine.upgrade() {
                Engine(inner).notify(WorkspaceTopic::Browser);
            }
        }));
        let weak_engine_privacy = Arc::downgrade(&engine.0);
        engine.0.runtimes.set_privacy_defaults_provider(Arc::new(move || {
            weak_engine_privacy.upgrade().map(|inner| Engine(inner).privacy_defaults()).unwrap_or_default()
        }));
        if !opts.offline {
            engine.0.runtimes.refresh().await;
        }
        // The single token that always existed becomes the `owner` token (idempotent).
        engine.sync_owner_token()?;
        // Paired devices served over TLS are verified against the fingerprint saved at pairing.
        engine.register_peer_pins();
        engine.sync_connectors();
        engine.sync_search();
        engine.sync_browser();
        training_tool::register(&engine);
        engine.register_channel_tool();
        management::register(&engine);
        browser_live::register(&engine);
        engine.seed()?;
        engine.prune_oai_responses();
        engine.tasks_recover();
        engine.resume_workflows();
        if !opts.offline {
            engine.start_background();
            engine.start_temporary_eviction();
            engine.start_update_checks();
            // Channels connect only in a process that stays up (the daemon; the app shell asks for it): a one-shot
            // command of the CLI must not start a second connection next to the one of the running app.
            if opts.mode == "daemon" {
                engine.channels_start();
            }
        }
        Ok(engine)
    }

    fn seed(&self) -> Result<()> {
        let s = &self.0.store;
        self.fail_interrupted_train_jobs()?;
        // Tasks served to other agents expire after a day.
        let _ = s.a2a_cleanup(&aiw_core::datetime::format_rfc3339_utc(
            jiff::Timestamp::now() - jiff::SignedDuration::from_hours(24),
            aiw_core::datetime::SecondsFormat::Millis,
            true,
        ));
        // Nothing can be running yet: whatever says so was interrupted by a crash or a kill.
        if s.fail_interrupted_runs()? > 0 {
            for mut session in s.all_sessions()?.into_iter().filter(|x| x.last_status.as_deref() == Some("running")) {
                session.last_status = Some("failed".into());
                s.upsert_session(&session)?;
            }
        }
        if s.list_docs::<AgentProfile>("agent")?.is_empty() {
            for a in defaults::agents() {
                s.put_doc("agent", &a.id, &a)?;
            }
        }
        for a in defaults::agents().into_iter().filter(|a| defaults::LATE_AGENTS.contains(&a.id.as_str())) {
            if s.get_doc::<AgentProfile>("agent", &a.id)?.is_none() {
                s.put_doc("agent", &a.id, &a)?;
            }
        }
        // The Navigatore stored before the live view gets its two new tools if nobody had edited its list.
        if let Some(mut b) = s.get_doc::<AgentProfile>("agent", "browser")? {
            if defaults::upgrade_browser_agent(&mut b) {
                s.put_doc("agent", &b.id, &b)?;
            }
        }
        if s.get_doc::<InferenceProfile>("profile", "default")?.is_none() {
            // Runtime and model are chosen for this device: what is installed/registered (phones
            // have no sidecars, so the in-process engine wins there) and what fits in memory.
            let avail = defaults::Availability::from_runtimes(&self.0.runtimes.list());
            let p = defaults::default_profile(&self.0.models.read().unwrap(), &self.device(), &avail);
            s.put_doc("profile", &p.id, &p)?;
        }
        if s.list_docs::<WorkflowDef>("workflow")?.is_empty() {
            for w in defaults::workflows() {
                s.put_doc("workflow", &w.id, &w)?;
            }
        }
        self.fail_interrupted_eval_reports()?;
        self.fail_interrupted_optimizations()?;
        if s.list_docs::<aiw_eval::Suite>("eval_suite")?.is_empty() {
            for suite in defaults::eval_suites() {
                s.put_doc("eval_suite", &suite.id, &suite)?;
            }
        }
        // Evaluation suites dropped in ~/.aiw/evals. Only that folder, the user's own: a suite can run
        // commands (`command` graders), so one that comes with a checked-out project is never picked up.
        if let Ok(rd) = std::fs::read_dir(self.0.dirs.evals()) {
            for e in rd.flatten().filter(|e| matches!(e.path().extension().and_then(|x| x.to_str()), Some("yaml" | "yml" | "json"))) {
                match aiw_eval::Suite::load_file(&e.path()) {
                    Ok(suite) => s.put_doc("eval_suite", &suite.id, &suite)?,
                    Err(err) => tracing::warn!("suite di valutazione {}: {err}", e.path().display()),
                }
            }
        }
        // Workflows dropped in ~/.aiw/workflows (the user's own folder) or
        // <workspace>/.aiw/workflows (YAML/JSON).
        if let Ok(rd) = std::fs::read_dir(self.0.dirs.workflows()) {
            for e in rd.flatten() {
                if let Ok(wf) = aiw_workflow::load_file(&e.path()) {
                    s.put_doc("workflow", &wf.id, &wf)?;
                }
            }
        }
        let workspace = self.workspace_root();
        let hidden = self.shell_sandbox().hidden;
        let wf_dir = workspace.join(".aiw").join("workflows");
        if let Some(resolved_dir) = aiw_core::confined::resolve_within(&workspace, &hidden, &wf_dir) {
            if let Ok(rd) = std::fs::read_dir(&resolved_dir) {
                for e in rd.flatten() {
                    let path = e.path();
                    // Read one character past the limit so oversized workflow files are cleanly rejected
                    // instead of silently truncated into partial YAML/JSON.
                    let Some(text) = aiw_core::confined::read_text_within(&workspace, &hidden, &path, MAX_WORKSPACE_WORKFLOW_CHARS + 1)
                    else {
                        continue;
                    };
                    if text.chars().count() > MAX_WORKSPACE_WORKFLOW_CHARS {
                        tracing::warn!("workflow del workspace {} ignorato: supera il limite di dimensione", path.display());
                        continue;
                    }
                    let ext = path.extension().and_then(|x| x.to_str()).unwrap_or("");
                    if let Ok(wf) = aiw_workflow::parse_str(&text, ext, &path.display().to_string()) {
                        let stored: Option<WorkflowDef> = s.get_doc("workflow", &wf.id)?;
                        let wf = workspace_workflow(wf, stored.as_ref());
                        s.put_doc("workflow", &wf.id, &wf)?;
                    }
                }
            }
        }
        Ok(())
    }

    fn start_background(&self) {
        // MCP servers.
        let e = self.clone();
        tokio::spawn(async move {
            for cfg in e.0.store.list_docs::<McpServerConfig>("mcp").unwrap_or_default().into_iter().filter(|c| c.enabled) {
                let _ = e.connect_mcp(cfg).await;
            }
        });
        // Idle local model reaper: checks every 30 s against `runtimes.idle_ttl_minutes`.
        let e_reaper = self.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(30));
            interval.tick().await;
            loop {
                interval.tick().await;
                let mins = e_reaper.0.config.get("runtimes.idle_ttl_minutes").and_then(|v| v.as_u64()).unwrap_or(60);
                if mins == 0 {
                    continue;
                }
                let unloaded = e_reaper.0.runtimes.reap_idle(Duration::from_secs(mins.saturating_mul(60))).await;
                if !unloaded.is_empty() {
                    e_reaper.notify(WorkspaceTopic::System);
                }
            }
        });
        // Workflow scheduler + periodic runtime detection.
        let e = self.clone();
        tokio::spawn(async move {
            let mut tick = 0u64;
            loop {
                tokio::time::sleep(Duration::from_secs(20)).await;
                tick += 1;
                e.scheduled_workflows_pass(jiff::Zoned::now()).await;
                e.proactive_pass();
                e.tasks_pass();
                if tick % 3 == 0 {
                    e.0.runtimes.refresh().await;
                }
            }
        });
        // Knowledge Base watched folders polling loop (every 30 seconds).
        let e = self.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(crate::kb::WATCH_POLL_INTERVAL).await;
                let _ = e.kb_sync_due_folders().await;
            }
        });
    }

    // ------------------------------------------------------------------ system
    pub fn workspace_root(&self) -> PathBuf {
        self.0.workspace_root.read().unwrap().clone()
    }

    /// Network, hidden locations and environment of sandboxed commands, from `sandbox.*`: the data
    /// folder of the app is always hidden, the rest is `sandbox.deny_read`.
    pub(crate) fn shell_sandbox(&self) -> aiw_tools::ShellSandbox {
        let cfg = &self.0.config;
        let list = |key: &str| -> Vec<String> { cfg.get(key).and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default() };
        let hidden = hidden_paths(&self.0.dirs, cfg, self.folder_bridge_home().as_deref());
        aiw_tools::ShellSandbox {
            network: cfg.get_str("sandbox.shell_network").as_deref() == Some("on"),
            hidden,
            env_allow: list("sandbox.env_allow"),
        }
    }
    pub fn token(&self) -> &str {
        &self.0.token
    }
    /// The address this process serves the API on (set by the server when it starts): where a trainer
    /// reaches the reward endpoint.
    pub fn local_url(&self) -> Option<String> {
        self.0.train.local_url.lock().unwrap().clone()
    }
    pub fn set_local_url(&self, url: String) {
        *self.0.train.local_url.lock().unwrap() = Some(url);
    }
    pub fn subscribe(&self) -> broadcast::Receiver<RunEventMsg> {
        self.0.bus.subscribe()
    }
    pub fn subscribe_workspace(&self) -> broadcast::Receiver<WorkspaceEvent> {
        self.0.workspace_bus.subscribe()
    }
    pub fn notify(&self, topic: WorkspaceTopic) {
        if topic == WorkspaceTopic::Audit {
            self.notify_audit();
            return;
        }
        Self::emit_workspace_event(&self.0, topic);
    }

    fn emit_workspace_event(inner: &Inner, topic: WorkspaceTopic) {
        let ts = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
        let _ = inner.workspace_bus.send(WorkspaceEvent { topic, ts });
    }

    /// Leading-edge + trailing-edge rate-limiter for [`WorkspaceTopic::Audit`]: emits immediately
    /// when idle, and coalesces high-frequency bursts into at most one notification per interval.
    fn notify_audit(&self) {
        if self.0.workspace_bus.receiver_count() == 0 {
            return;
        }
        let delay = {
            let mut state = self.0.audit_notify.lock().unwrap();
            let now = Instant::now();
            match state.last_sent {
                Some(prev) if now.saturating_duration_since(prev) < state.min_interval => {
                    if state.trailing_scheduled {
                        return;
                    }
                    state.trailing_scheduled = true;
                    state.min_interval.saturating_sub(now.saturating_duration_since(prev))
                }
                _ => {
                    state.last_sent = Some(now);
                    state.trailing_scheduled = false;
                    Duration::ZERO
                }
            }
        };
        if delay.is_zero() {
            Self::emit_workspace_event(&self.0, WorkspaceTopic::Audit);
            return;
        }
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            self.0.audit_notify.lock().unwrap().trailing_scheduled = false;
            return;
        };
        let weak = Arc::downgrade(&self.0);
        handle.spawn(async move {
            tokio::time::sleep(delay).await;
            let Some(inner) = weak.upgrade() else { return };
            {
                let mut state = inner.audit_notify.lock().unwrap();
                state.last_sent = Some(Instant::now());
                state.trailing_scheduled = false;
            }
            Self::emit_workspace_event(&inner, WorkspaceTopic::Audit);
        });
    }

    #[cfg(test)]
    pub(crate) fn set_audit_notify_interval(&self, interval: Duration) {
        let mut state = self.0.audit_notify.lock().unwrap();
        state.min_interval = interval;
        state.last_sent = None;
        state.trailing_scheduled = false;
    }

    pub(crate) fn record_audit(&self, entry: &AuditEntry) {
        if self.0.store.add_audit(entry).is_ok() {
            self.notify(WorkspaceTopic::Audit);
        }
    }
    /// Docker/Podman on this computer: installed, running, with compose. Read-only (nothing is installed, started or
    /// pulled); the probe launches the engines' command line with timeouts, so it runs off the async threads.
    pub async fn containers_status(&self) -> aiw_core::api::ContainerStatus {
        tokio::task::spawn_blocking(aiw_hw::probe_containers).await.unwrap_or_else(|_| aiw_core::api::ContainerStatus {
            state: "not_installed".into(),
            hint: "install_docker".into(),
            os: aiw_hw::normalized_os(),
            ..Default::default()
        })
    }
    pub fn device(&self) -> DeviceProfile {
        {
            let guard = self.0.device.read().unwrap();
            if !guard.live_memory || guard.memory_refreshed_at.elapsed() < guard.memory_ttl {
                return guard.profile.clone();
            }
        }
        let mut guard = self.0.device.write().unwrap();
        if guard.live_memory && guard.memory_refreshed_at.elapsed() >= guard.memory_ttl {
            guard.profile.available_memory_mb = (guard.memory_probe)();
            guard.memory_refreshed_at = Instant::now();
        }
        guard.profile.clone()
    }
    /// Lightweight live host RAM and GPU VRAM telemetry, cached for [`TELEMETRY_REFRESH_TTL`].
    /// Refreshes off async worker threads so external GPU probes never block the Tokio runtime.
    pub async fn telemetry(&self) -> aiw_core::api::SystemTelemetry {
        let (profile, memory_probe, vram_probe) = {
            let guard = self.0.device.read().unwrap();
            if !guard.live_memory {
                return guard.synthetic_telemetry();
            }
            if let Some((refreshed_at, cached)) = &guard.telemetry_cache {
                if refreshed_at.elapsed() < guard.telemetry_ttl {
                    return cached.clone();
                }
            }
            (guard.profile.clone(), guard.memory_probe.clone(), guard.vram_probe.clone())
        };
        let fallback_avail = profile.available_memory_mb;
        let memory_mb = profile.memory_mb;
        let sampled = tokio::task::spawn_blocking(move || {
            let available_memory_mb = (memory_probe)();
            let accelerators = (vram_probe)(&profile, available_memory_mb);
            aiw_core::api::SystemTelemetry { memory_mb, available_memory_mb, accelerators }
        })
        .await
        .unwrap_or_else(|_| aiw_core::api::SystemTelemetry {
            memory_mb,
            available_memory_mb: fallback_avail,
            accelerators: vec![],
        });
        let mut guard = self.0.device.write().unwrap();
        if !guard.live_memory {
            return guard.synthetic_telemetry();
        }
        let now = Instant::now();
        guard.profile.available_memory_mb = sampled.available_memory_mb;
        guard.memory_refreshed_at = now;
        guard.telemetry_cache = Some((now, sampled.clone()));
        sampled
    }
    /// Lets platform plugins add accelerators (NNAPI/QNN/ANE…) discovered natively.
    pub fn set_device(&self, d: DeviceProfile) {
        let mut guard = self.0.device.write().unwrap();
        guard.profile = d;
        guard.live_memory = false;
        guard.telemetry_cache = None;
    }
    #[cfg(test)]
    pub(crate) fn set_live_memory_probe(&self, probe: Arc<dyn Fn() -> u64 + Send + Sync>, ttl: Duration) {
        let mut guard = self.0.device.write().unwrap();
        guard.memory_probe = probe;
        guard.memory_ttl = ttl;
        guard.live_memory = true;
        guard.memory_refreshed_at = Instant::now() - ttl;
        guard.telemetry_cache = None;
    }
    #[cfg(test)]
    pub(crate) fn set_live_telemetry_probes(
        &self,
        memory_probe: Arc<dyn Fn() -> u64 + Send + Sync>,
        vram_probe: VramProbeFn,
        ttl: Duration,
    ) {
        let mut guard = self.0.device.write().unwrap();
        guard.memory_probe = memory_probe;
        guard.vram_probe = vram_probe;
        guard.telemetry_ttl = ttl;
        guard.live_memory = true;
        guard.telemetry_cache = None;
    }
    /// Registers an in-process backend (native plugin or embedded engine) for a runtime id.
    pub fn register_native_runtime(&self, id: &str, backend: Arc<dyn ChatBackend>) {
        self.0.runtimes.register_bridge(id, backend);
    }

    /// The controlled browser (Chrome on desktop, the in-app WebView on mobile).
    pub fn browser(&self) -> Arc<BrowserManager> {
        self.0.browser.clone()
    }

    /// Like [`Engine::register_native_runtime`] for a platform system model (Apple Foundation
    /// Models): if the system model fails before answering, the request continues on the
    /// smallest chat model downloaded on this device (see [`Engine::local_fallback_model`]).
    pub fn register_system_runtime(&self, id: &str, backend: Arc<dyn ChatBackend>) {
        let weak = Arc::downgrade(&self.0);
        let resolver: aiw_runtimes::FallbackResolver = Arc::new(move |attempt| {
            let weak = weak.clone();
            Box::pin(async move {
                let engine = Engine(weak.upgrade()?);
                let local = engine.local_fallback_model()?;
                let (backend, model) = engine.gateway_backend(&local).await.ok()?;
                Some(aiw_runtimes::Fallback {
                    backend,
                    model,
                    prefix: Some(format!("[Modello di sistema non disponibile ({}): risposta di un modello locale]\n\n", attempt.error)),
                    in_place: false,
                    on_success: None,
                })
            })
        });
        self.register_native_runtime(id, Arc::new(aiw_runtimes::FallbackBackend::new(backend, resolver)));
    }

    /// Smallest downloaded GGUF chat model (not embeddings, not speech): what a system model
    /// falls back to.
    pub fn local_fallback_model(&self) -> Option<String> {
        self.models()
            .into_iter()
            .filter(|m| m.format == "gguf" && m.origin != "system")
            .filter(|m| !m.capabilities.iter().any(|c| c == "embeddings" || c == "voce"))
            .filter(|m| !m.id.to_lowercase().contains("embed"))
            .min_by_key(|m| m.size_bytes)
            .map(|m| m.id)
    }

    /// Current 6-digit pairing code (rotates every 10 minutes).
    pub fn pairing_code(&self) -> String {
        let mut p = self.0.pairing.lock().unwrap();
        if p.1.elapsed() > Duration::from_secs(600) {
            *p = (random_digits(6), Instant::now());
        }
        p.0.clone()
    }
    /// Exchanges a pairing code for the API token of a new device (LAN devices). `None` when the
    /// code is wrong or pairing is locked; use [`Engine::pair_attempt`] to tell the two apart.
    pub fn pair(&self, code: &str) -> Option<String> {
        match self.pair_attempt(code, None) {
            PairOutcome::Paired(token) => Some(token),
            _ => None,
        }
    }

    /// One pairing attempt from `client` (its address, when known). Failures are rate limited
    /// across all clients and per client: after too many the code is rotated and every attempt,
    /// even with the right code, is refused with a retry hint (see [`pairing`]). A right code
    /// issues the device its own token (see [`tokens`]), never the owner token.
    pub fn pair_attempt(&self, code: &str, client: Option<&str>) -> PairOutcome {
        self.pair_attempt_as(code, client, None, None).0
    }

    /// Like [`Engine::pair_attempt`], for a device that says who it is (`device_id`, `name`); also
    /// returns the id the token is bound to.
    pub fn pair_attempt_as(
        &self,
        code: &str,
        client: Option<&str>,
        device_id: Option<&str>,
        name: Option<&str>,
    ) -> (PairOutcome, Option<String>) {
        let now = Instant::now();
        if let Some(retry_after) = self.0.pair_guard.lock().unwrap().check(client, now) {
            return (PairOutcome::Locked { retry_after }, None);
        }
        let given = code.replace(' ', "");
        if pairing::constant_time_eq(&given, &self.pairing_code()) {
            let issued = match self.issue_device_token(device_id, name) {
                Ok(t) => t,
                Err(e) => {
                    tracing::warn!("pairing: token non emesso: {e}");
                    return (PairOutcome::Invalid, None);
                }
            };
            self.0.pair_guard.lock().unwrap().record_success(client);
            *self.0.pairing.lock().unwrap() = (random_digits(6), Instant::now());
            self.audit_system("pair", &format!("nuovo dispositivo accoppiato: «{}» ({})", issued.info.name, issued.info.id));
            (PairOutcome::Paired(issued.token), issued.info.device_id)
        } else {
            let tripped = self.0.pair_guard.lock().unwrap().record_failure(client, now);
            if tripped {
                // The guesses made so far are void: whoever was trying now faces a new code.
                *self.0.pairing.lock().unwrap() = (random_digits(6), Instant::now());
                self.audit_system(
                    "pair_lockout",
                    &format!("{} tentativi di pairing falliti: codice rinnovato, nuovi tentativi sospesi", pairing::MAX_FAILURES),
                );
            }
            (PairOutcome::Invalid, None)
        }
    }

    pub fn system(&self, include_pairing: bool) -> SystemInfo {
        let peers: Vec<PeerDevice> = self.0.store.list_docs("peer").unwrap_or_default();
        SystemInfo {
            version: aiw_core::VERSION.into(),
            mode: self.0.mode.clone(),
            data_dir: self.0.dirs.root.display().to_string(),
            workspace_root: self.workspace_root().display().to_string(),
            sandboxed: self.0.runtimes.sandboxed(),
            folder_access: self.folders_supported(),
            shell_sandbox: aiw_tools::shell::sandbox_backend().map(String::from),
            mcp_sandbox: aiw_tools::sandbox::can_wrap_process(),
            uptime_s: self.0.started.elapsed().as_secs(),
            pairing_code: include_pairing.then(|| self.pairing_code()),
            device: self.device(),
            peers,
        }
    }

    pub(crate) fn audit_system(&self, action: &str, detail: &str) {
        self.record_audit(&AuditEntry {
            id: new_id("aud"),
            ts: now_rfc3339(),
            run_id: None,
            actor: "system".into(),
            action: action.into(),
            tool: None,
            decision: None,
            detail: detail.into(),
        });
    }
    fn audit_user(&self, action: &str, detail: &str) {
        self.record_audit(&AuditEntry {
            id: new_id("aud"),
            ts: now_rfc3339(),
            run_id: None,
            actor: "user".into(),
            action: action.into(),
            tool: None,
            decision: None,
            detail: detail.into(),
        });
    }

    /// Kill switch: cancels runs, rejects approvals, closes the questions and the requests for a
    /// secret that wait for the person, stops AIW-started sidecars and the browser.
    pub async fn kill(&self) -> Value {
        // The questions and the requests for a secret close first, each with its own outcome: the tool
        // that waits for one wakes up with `cancelled` and writes the closing event itself, before the run ends.
        let (n_questions, n_secrets) = self.close_interactions();
        // Background tasks and active workflows stop first so that runs/approvals cancelled next do not turn them into generic failures.
        self.tasks_killed();
        let n_workflows = self.workflows_killed();
        let runs: Vec<CancellationToken> = self.0.runs.lock().unwrap().values().filter(|r| !r.done).map(|r| r.cancel.clone()).collect();
        for c in &runs {
            c.cancel();
        }
        let approvals: Vec<PendingApproval> = self.0.approvals.lock().unwrap().drain().map(|(_, v)| v).collect();
        let n_appr = approvals.len();
        for a in approvals {
            let _ = a.tx.send(false);
        }
        if n_appr > 0 {
            self.notify(WorkspaceTopic::Approvals);
        }
        let training = self.0.train.running.lock().unwrap().values().cloned().collect::<Vec<_>>();
        for token in &training {
            token.cancel();
        }
        self.proactive_killed();
        let channels_stopped = self.channels_killed();
        let sidecars = self.0.runtimes.stop_all().await;
        self.browser_view_revoke_all();
        let browser = self.0.browser.close().await;
        let detail = format!(
            "{} run, {} workflow, {} conferme, {} domande, {} richieste di segreti, {} addestramenti, {} canali, {} sidecar fermati{}",
            runs.len(),
            n_workflows,
            n_appr,
            n_questions,
            n_secrets,
            training.len(),
            channels_stopped,
            sidecars,
            if browser { ", browser chiuso" } else { "" }
        );
        self.audit_system("kill", &detail);
        self.notify(WorkspaceTopic::System);
        json!({"runs": runs.len(), "workflows": n_workflows, "approvals": n_appr, "questions": n_questions, "secret_requests": n_secrets, "training": training.len(), "channels": channels_stopped, "sidecars": sidecars, "browser": browser})
    }

    // ------------------------------------------------------------------ runtimes
    pub fn runtime_registry(&self) -> &RuntimeRegistry {
        &self.0.runtimes
    }
    pub fn runtimes(&self) -> Vec<RuntimeInfo> {
        self.runtimes_for(Locale::It)
    }
    pub fn runtimes_for(&self, locale: Locale) -> Vec<RuntimeInfo> {
        self.0.runtimes.list_for(locale)
    }
    pub async fn refresh_runtimes(&self) -> Vec<RuntimeInfo> {
        self.refresh_runtimes_for(Locale::It).await
    }
    pub async fn refresh_runtimes_for(&self, locale: Locale) -> Vec<RuntimeInfo> {
        self.0.runtimes.refresh().await;
        self.runtimes_for(locale)
    }
    pub async fn runtime_action(&self, id: &str, action: &str, model: Option<String>) -> Result<RuntimeInfo> {
        self.runtime_action_for(id, action, model, Locale::It).await
    }
    pub async fn runtime_action_for(&self, id: &str, action: &str, model: Option<String>, locale: Locale) -> Result<RuntimeInfo> {
        let r = match action {
            "start" => {
                // The profile that uses this runtime (and the requested model, if any) supplies
                // the model and its context window, which overrides the runtime's `ctx_size`.
                let profile = self.profiles().ok().and_then(|ps| {
                    ps.into_iter().find(|p| p.runtime_id == id && !p.model.is_empty() && model.as_deref().is_none_or(|m| m == p.model))
                });
                let ctx = profile.as_ref().and_then(|p| p.params.context);
                let adapters = profile.as_ref().map(|p| p.params.adapters.clone()).unwrap_or_default();
                let model = model.or_else(|| profile.map(|p| p.model));
                self.0.runtimes.start_for(id, model, ctx, &adapters).await
            }
            "stop" => self.0.runtimes.stop(id).await,
            "unload" => self.0.runtimes.unload(id).await,
            "refresh" => self.0.runtimes.refresh_one(id).await,
            other => Err(Error::Invalid(format!("azione sconosciuta: {other}"))),
        }?;
        self.audit_user(&format!("runtime.{action}"), &r.name);
        if locale == Locale::It {
            Ok(r)
        } else {
            self.0.runtimes.info_for(id, locale).or(Ok(r))
        }
    }
    /// What installing the runtime takes on this machine (steps, missing prerequisites).
    pub async fn runtime_install_plan(&self, id: &str) -> Result<aiw_runtimes::install::InstallPlan> {
        self.0.runtimes.install_plan(id).await
    }

    /// Installs the runtime in the background (one click, no further questions) and returns the
    /// job to follow with [`runtime_install_status`](Self::runtime_install_status). When it
    /// ends the runtimes are detected again, so the UI sees the new state.
    pub async fn runtime_install_start(&self, id: &str, start: bool) -> Result<aiw_runtimes::install::InstallJob> {
        if start && id != "localai" {
            return Err(Error::Invalid("L’avvio dopo l’installazione è disponibile per LocalAI.".into()));
        }
        let (cmds, job) = self.0.runtimes.begin_install(id).await?;
        let name = self.0.runtimes.manifest(id).map(|m| m.name).unwrap_or_else(|_| id.to_string());
        self.audit_user("runtime.install", &format!("{name}: {}", cmds.iter().map(|c| c.display()).collect::<Vec<_>>().join(" && ")));
        let initial = job.lock().unwrap().clone();
        let engine = self.clone();
        let id = id.to_string();
        tokio::spawn(async move {
            use aiw_runtimes::install::InstallState;
            aiw_runtimes::install::run(cmds, job.clone(), start).await;
            if start && job.lock().unwrap().state == InstallState::Running {
                match engine.runtime_action(&id, "start", None).await {
                    Ok(_) => job.lock().unwrap().state = InstallState::Done,
                    Err(error) => {
                        let mut job = job.lock().unwrap();
                        job.state = InstallState::Failed;
                        job.error = Some(error.to_string());
                    }
                }
            }
            engine.0.runtimes.refresh().await;
        });
        Ok(initial)
    }

    pub fn runtime_install_status(&self, id: &str) -> Option<aiw_runtimes::install::InstallJob> {
        self.0.runtimes.install_job(id)
    }

    pub async fn runtime_logs(&self, id: &str) -> Vec<String> {
        self.0.runtimes.logs(id).await
    }
    pub fn update_runtime_settings(&self, id: &str, settings: Map<String, Value>) -> Result<RuntimeInfo> {
        self.update_runtime_settings_for(id, settings, Locale::It)
    }
    pub fn update_runtime_settings_for(&self, id: &str, settings: Map<String, Value>, locale: Locale) -> Result<RuntimeInfo> {
        let info = self.update_runtime_settings_inner(id, settings)?;
        // In-process engines read their settings when they are created: recreate them.
        #[cfg(feature = "llama-embedded")]
        if id == "llama-embedded" {
            register_embedded(&self.0.runtimes, self.0.resolver.clone());
        }
        #[cfg(not(target_os = "ios"))]
        if id == "ort-genai" {
            register_ort_genai(&self.0.runtimes, self.0.resolver.clone());
        }
        if locale == Locale::It {
            Ok(info)
        } else {
            self.0.runtimes.info_for(id, locale).or(Ok(info))
        }
    }

    fn update_runtime_settings_inner(&self, id: &str, settings: Map<String, Value>) -> Result<RuntimeInfo> {
        let m = self.0.runtimes.manifest(id)?;
        // A redacted secret coming back from the UI keeps the stored value.
        let settings: Map<String, Value> = settings
            .into_iter()
            .filter(|(k, v)| !(m.settings.properties.get(k).map(|f| f.secret).unwrap_or(false) && v.as_str() == Some(SECRET_MASK)))
            .collect();
        let saved = self.0.runtimes.update_settings(id, settings)?;
        self.0.store.put_doc("runtime_settings", id, &json!({"id": id, "settings": saved}))?;
        self.0.runtimes.info(id)
    }

    // Models, providers and downloads: see models.rs.

    // ------------------------------------------------------------------ profiles & agents
    pub fn profiles(&self) -> Result<Vec<InferenceProfile>> {
        self.0.store.list_docs("profile")
    }
    /// An inference profile by id. `auto:<task>` (chat, agent, reasoning, vision) is not stored:
    /// the model adviser resolves it to what is installed now (see [`Engine::resolve_auto_profile`]).
    pub fn profile(&self, id: &str) -> Result<InferenceProfile> {
        Ok(self.profile_routed(id)?.0)
    }
    /// Like [`Engine::profile`], with the plan of the runtime router when the profile's runtime is
    /// `auto` (the returned profile always names a real runtime).
    ///
    /// For `auto:<task>` profiles, tries ranked fitting installed candidates in order before
    /// falling back to `default` or returning `Error::Conflict`.
    pub(crate) fn profile_routed(&self, id: &str) -> Result<(InferenceProfile, Option<router::RoutePlan>)> {
        self.profile_routed_for_session(id, None)
    }
    /// Like [`Engine::profile_routed`], applying any per-session routing override.
    /// The override can only tighten the effective mode, so `local_only` is never loosened.
    pub(crate) fn profile_routed_for_session(
        &self,
        id: &str,
        session_id: Option<&str>,
    ) -> Result<(InferenceProfile, Option<router::RoutePlan>)> {
        self.profile_routed_for_session_with_vision(id, session_id, false)
    }

    /// Like [`Engine::profile_routed_for_session`], additionally taking whether the turn requires
    /// vision support so vision-capable runtimes rank ahead of text-only ones.
    pub(crate) fn profile_routed_for_session_with_vision(
        &self,
        id: &str,
        session_id: Option<&str>,
        require_vision: bool,
    ) -> Result<(InferenceProfile, Option<router::RoutePlan>)> {
        let mode = self.routing_mode_for_session(session_id);
        let Some(task) = adviser::parse_auto_profile(id) else {
            let p = self.0.store.get_doc("profile", id)?.ok_or_else(|| Error::NotFound(format!("profilo {id} non trovato")))?;
            return self.resolve_runtime_with_options(p, mode, require_vision);
        };
        let want_vision = require_vision || task == aiw_core::api::AdviserTask::Vision;
        let allow_remote = mode.allows_remote() && self.allow_cloud_models();
        let device = self.device();
        let local = self.live_local_models();
        let avail = defaults::Availability::from_runtimes(&self.0.runtimes.list());
        let candidates = adviser::ranked_installed_profiles(task, &device, &local, &self.catalog_entries(), &avail, allow_remote);
        let mut last_err: Option<Error> = None;
        for mut p in candidates {
            self.apply_saved_context(&mut p);
            match self.resolve_runtime_with_options(p, mode, want_vision) {
                Ok(routed) => return Ok(routed),
                Err(e) => {
                    tracing::debug!(profile = id, error = %e, "auto profile candidate could not be routed; trying next");
                    last_err = Some(e);
                }
            }
        }
        if task != aiw_core::api::AdviserTask::Vision {
            if let Some(p) = self.0.store.get_doc::<InferenceProfile>("profile", "default")?.filter(|p| !p.model.is_empty()) {
                match self.resolve_runtime_with_options(p, mode, want_vision) {
                    Ok(routed) => return Ok(routed),
                    Err(e) if last_err.is_none() => last_err = Some(e),
                    Err(_) => {}
                }
            }
        }
        if allow_remote {
            if let Some(fallback) = self.cloud_fallback_profile()? {
                match self.resolve_runtime_with_options(fallback, mode, want_vision) {
                    Ok(routed) => return Ok(routed),
                    Err(e) if last_err.is_none() => last_err = Some(e),
                    Err(_) => {}
                }
            }
            if let Some(p) = self.cloud_escalation_profile(task) {
                match self.resolve_runtime_with_options(p, mode, want_vision) {
                    Ok(routed) => return Ok(routed),
                    Err(e) if last_err.is_none() => last_err = Some(e),
                    Err(_) => {}
                }
            }
        }
        Err(last_err.unwrap_or_else(|| {
            Error::Conflict(match task {
                aiw_core::api::AdviserTask::Vision => "Nessun modello installato sa leggere le immagini: scaricane uno da Modelli (cerca «vision») o scegli un altro profilo in Agenti.".into(),
                _ => "Non c'è ancora un modello adatto a questo dispositivo: scaricane uno da Modelli e riprova.".into(),
            })
        }))
    }
    fn cloud_escalation_profile(&self, task: aiw_core::api::AdviserTask) -> Option<InferenceProfile> {
        use aiw_core::api::AdviserTask;
        let role_ok = match task {
            AdviserTask::Vision => self.routing_cloud_roles().iter().any(|r| r == "vision"),
            AdviserTask::Reasoning => self.routing_cloud_roles().iter().any(|r| r == "plan"),
            _ => true,
        };
        if !role_ok || !self.allow_cloud_models() {
            return None;
        }
        let empty_spec = router::ModelSpec::default();
        let (cloud_model, ctx) = self
            .0
            .runtimes
            .list()
            .iter()
            .find(|r| r.id == "remote-openai" && matches!(r.status.as_str(), "running" | "available" | "starting"))
            .and_then(|r| {
                let model = router::resolve_remote_openai_model(r, Some(task), &empty_spec)?;
                let ctx = router::remote_max_context(r).unwrap_or(32768);
                Some((model, ctx))
            })?;
        let label = match task {
            AdviserTask::Chat => "chat",
            AdviserTask::Agent => "agente",
            AdviserTask::Reasoning => "ragionamento",
            AdviserTask::Vision => "immagini",
            AdviserTask::Embeddings => "ricerca",
        };
        let mut p = defaults::profile(format!("{cloud_model} (escalation cloud per {label})"), "auto", &cloud_model, ctx, true);
        p.id = adviser::auto_profile_id(task);
        p.name = format!("Automatico: {label}");
        Some(p)
    }

    /// The model adviser's answer for this device, from the models found on disk right now.
    pub fn recommend(&self) -> aiw_core::api::Recommendations {
        let device = self.device();
        let infos = self.0.runtimes.list();
        let entries = self.catalog_entries();
        let (local, index) = self.rescan_models_with_index(&device, &infos, &entries);
        let catalog = self.catalog_from(&device, &infos, &index, &local, entries);
        let avail = defaults::Availability::from_runtimes(&infos);
        adviser::advise(&device, &local, &catalog, &avail)
    }
    /// The adviser's answer from the models already known (no disk scan), as used at the start
    /// of every run.
    pub(crate) fn live_local_models(&self) -> Vec<LocalModel> {
        let mut local = self.0.models.read().unwrap().clone();
        let system = self.available_system_models();
        local.retain(|m| !system.iter().any(|s| s.id == m.id));
        local.extend(system);
        self.local_enrichment(local)
    }
    pub(crate) fn live_recommendations(&self) -> aiw_core::api::Recommendations {
        let local = self.live_local_models();
        let avail = defaults::Availability::from_runtimes(&self.0.runtimes.list());
        adviser::advise(&self.device(), &local, &self.catalog_entries(), &avail)
    }
    pub(crate) fn cloud_fallback_profile(&self) -> Result<Option<InferenceProfile>> {
        let Some(raw) = self.0.config.get_str("routing.cloud_fallback_profile") else {
            return Ok(None);
        };
        let id = raw.trim();
        if id.is_empty() || adviser::parse_auto_profile(id).is_some() {
            return Ok(None);
        }
        Ok(self.0.store.get_doc::<InferenceProfile>("profile", id)?.filter(|p| p.runtime_id != "auto"))
    }
    /// What `auto:<task>` stands for right now. Looks at the models already known (no disk scan:
    /// this runs at the start of every run) and the runtimes' current state.
    ///
    /// When the adviser finds nothing installed for chat, agent or reasoning but the `default`
    /// profile points at a model, that profile is used, so installs that picked their model by
    /// hand (an Ollama or remote model the adviser cannot see) keep working. When no local model
    /// fits or supports the task and `routing.cloud_fallback_profile` is configured, that profile
    /// is returned. Otherwise nothing usable is a conflict the person can fix.
    pub fn resolve_auto_profile(&self, task: aiw_core::api::AdviserTask) -> Result<InferenceProfile> {
        self.resolve_auto_profile_with_mode(task, self.routing_mode())
    }
    pub(crate) fn resolve_auto_profile_with_mode(
        &self,
        task: aiw_core::api::AdviserTask,
        mode: aiw_core::config::RoutingMode,
    ) -> Result<InferenceProfile> {
        use aiw_core::api::AdviserTask;
        let allow_remote = mode.allows_remote() && self.allow_cloud_models();
        let rec = self.live_recommendations();
        if let Some(mut p) = adviser::auto_profile(task, &rec, allow_remote) {
            self.apply_saved_context(&mut p);
            return Ok(p);
        }
        if task != AdviserTask::Vision {
            if let Some(p) = self
                .0
                .store
                .get_doc::<InferenceProfile>("profile", "default")?
                .filter(|p| !p.model.is_empty() && (allow_remote || !self.is_remote_runtime(&p.runtime_id)))
            {
                return Ok(p);
            }
        }
        if allow_remote {
            if let Some(fallback) = self.cloud_fallback_profile()? {
                return Ok(fallback);
            }
            if let Some(p) = self.cloud_escalation_profile(task) {
                return Ok(p);
            }
        }
        Err(Error::Conflict(match task {
            AdviserTask::Vision => "Nessun modello installato sa leggere le immagini: scaricane uno da Modelli (cerca «vision») o scegli un altro profilo in Agenti.".into(),
            _ => "Non c'è ancora un modello adatto a questo dispositivo: scaricane uno da Modelli e riprova.".into(),
        }))
    }
    pub fn save_profile(&self, mut p: InferenceProfile) -> Result<InferenceProfile> {
        if p.id.trim().is_empty() || p.runtime_id.trim().is_empty() {
            return Err(Error::Invalid("profilo senza id o runtime".into()));
        }
        if p.id.starts_with("auto:") {
            return Err(Error::Invalid("gli id che iniziano con «auto:» sono riservati ai profili automatici".into()));
        }
        if p.runtime_id == "auto" {
            if p.model.trim().is_empty() {
                return Err(Error::Invalid("con il runtime automatico serve un modello".into()));
            }
            if !p.params.adapters.is_empty() {
                return Err(Error::Invalid(
                    "gli adapter si caricano all'avvio di un runtime preciso: scegli il runtime invece di «Automatico»".into(),
                ));
            }
        } else {
            let manifest = self.0.runtimes.manifest(&p.runtime_id)?;
            // A runtime that cannot load an adapter says so now, not at the first message.
            aiw_runtimes::adapters::validate(&manifest, &p.params.adapters)?;
        }
        p.params.fallback_profile_id = p.params.fallback_profile_id.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        if let Some(fb_id) = p.params.fallback_profile_id.as_deref() {
            if fb_id == p.id {
                return Err(Error::Invalid("un profilo non può avere se stesso come fallback".into()));
            }
            if fb_id.starts_with("auto:") {
                return Err(Error::Invalid("il profilo di fallback non può essere un profilo automatico".into()));
            }
            let Some(target) = self.0.store.get_doc::<InferenceProfile>("profile", fb_id)? else {
                return Err(Error::Invalid(format!("il profilo di fallback `{fb_id}` non esiste")));
            };
            if target.params.fallback_profile_id.as_deref().is_some_and(|s| !s.trim().is_empty()) {
                return Err(Error::Invalid(format!(
                    "il profilo di fallback `{fb_id}` ha già un proprio fallback: è consentito un solo salto"
                )));
            }
            let referenced_by_other = self
                .0
                .store
                .list_docs::<InferenceProfile>("profile")?
                .into_iter()
                .any(|other| other.id != p.id && other.params.fallback_profile_id.as_deref() == Some(p.id.as_str()));
            if referenced_by_other {
                return Err(Error::Invalid(format!(
                    "il profilo `{}` è già usato come fallback da un altro profilo: non può avere un ulteriore fallback",
                    p.id
                )));
            }
        }
        self.0.store.put_doc("profile", &p.id, &p)?;
        Ok(p)
    }
    pub fn agents(&self) -> Result<Vec<AgentProfile>> {
        self.0.store.list_docs("agent")
    }
    pub fn agent(&self, id: &str) -> Result<AgentProfile> {
        self.0.store.get_doc("agent", id)?.ok_or_else(|| Error::NotFound(format!("agente {id} non trovato")))
    }
    pub fn save_agent(&self, a: AgentProfile) -> Result<AgentProfile> {
        if !["plan", "ask", "auto-edit", "auto", "yolo"].contains(&a.mode.as_str()) {
            return Err(Error::Invalid(format!("modalità non valida: {}", a.mode)));
        }
        if !["read-only", "workspace-write", "off"].contains(&a.sandbox.as_str()) {
            return Err(Error::Invalid(format!("sandbox non valida: {}", a.sandbox)));
        }
        if a.max_turns < 1 {
            return Err(Error::Invalid("max_turns deve essere almeno 1".into()));
        }
        if let Some(b) = &a.budget {
            for (name, v) in [("max_tokens", b.max_tokens), ("max_turns", b.max_turns.map(u64::from)), ("max_seconds", b.max_seconds)] {
                if v == Some(0) {
                    return Err(Error::Invalid(format!("budget.{name} deve essere almeno 1 (ometti il campo per nessun limite)")));
                }
            }
        }
        if let Some(schema) = &a.output_schema {
            aiw_agent::schema::check_schema(schema).map_err(|e| Error::Invalid(format!("output_schema non valido: {e}")))?;
        }
        if let Some(ov) = &a.inference_overrides {
            ov.validate().map_err(Error::Invalid)?;
        }
        // `auto:<task>` is resolved when a run starts: nothing to look up (or to be installed) yet.
        if adviser::parse_auto_profile(&a.inference_profile).is_none()
            && self.0.store.get_doc::<InferenceProfile>("profile", &a.inference_profile)?.is_none()
        {
            return Err(Error::Invalid(format!("il profilo di inferenza `{}` non esiste", a.inference_profile)));
        }
        let unknown: Vec<&str> = a.tools.iter().map(String::as_str).filter(|t| !self.is_known_tool(t)).collect();
        if !unknown.is_empty() {
            return Err(Error::Invalid(format!(
                "strumenti sconosciuti: {} (usa \"*\" oppure i nomi elencati in Strumenti)",
                unknown.join(", ")
            )));
        }
        routing::check_candidates(self, &a)?;
        if let Some(AgentRoles::Custom(rp)) = &a.roles {
            for role in ModelRole::ALL {
                let Some(id) = rp.get(role) else { continue };
                if adviser::parse_auto_profile(id).is_none() && self.0.store.get_doc::<InferenceProfile>("profile", id)?.is_none() {
                    return Err(Error::Invalid(format!("ruoli: il profilo «{id}» del ruolo {} non esiste", role.as_str())));
                }
            }
        }
        // Collections the agent may search: they must exist now (one deleted later is just ignored).
        let existing = self.0.store.kb_collections()?;
        if let Some(missing) = a.knowledge.iter().find(|id| !existing.iter().any(|c| &c.id == *id)) {
            return Err(Error::Invalid(format!("documenti: la raccolta «{missing}» non esiste")));
        }
        let mut a = a;
        if a.inference_overrides.as_ref().is_some_and(InferenceOverrides::is_empty) {
            a.inference_overrides = None;
        }
        let is_new = self.0.store.get_doc::<AgentProfile>("agent", &a.id).ok().flatten().is_none();
        self.check_isolation(&mut a)?;
        let explicit_harness = a.harness.is_some();
        if let Some(b) = a.harness.clone() {
            // An explicit binding is checked like `set_agent_harness`; `none` is stored as absent.
            self.check_harness_binding(&a.id, &b)?;
            if b.mode == HarnessMode::Off {
                a.harness = None;
            }
        }
        if !explicit_harness {
            // Like the isolation: an editor that does not know the field must not lose the binding by saving.
            a.harness = self.0.store.get_doc::<AgentProfile>("agent", &a.id).ok().flatten().and_then(|old| old.harness);
        }
        if is_new {
            // An agent that did not exist starts from nothing: no credential and no folder left by an agent that had this id.
            self.remove_agent_credentials(&a.id)?;
            self.archive_agent_workspace(&a.id)?;
        }
        self.0.store.put_doc("agent", &a.id, &a)?;
        if explicit_harness {
            self.audit_user("agent.harness", &format!("{} {:?}", a.id, a.harness.as_ref().map_or(HarnessMode::Off, |b| b.mode)));
        }
        Ok(a)
    }
    /// A name an agent profile may list: `*` (every enabled tool), a registry tool, an internal
    /// tool of the agent loop, a management tool by its contract name (it may not be registered
    /// yet in this build) or an MCP tool (`mcp__server__tool`; the server may be offline).
    fn is_known_tool(&self, name: &str) -> bool {
        name == "*"
            || name.starts_with("mcp__")
            || aiw_agent::internal::is_internal(name)
            || management::is_known(name)
            || self.0.tools.get(name).is_some()
    }
    /// Deletes a custom agent. The agents seeded by [`defaults::agents`] and the ones a workflow
    /// still delegates to are refused with a conflict.
    pub fn delete_agent(&self, id: &str) -> Result<()> {
        let agent = self.agent(id)?;
        if defaults::is_builtin_agent(id) {
            return Err(Error::Conflict(format!(
                "«{}» è un agente integrato e non si può eliminare: puoi modificarlo o crearne una copia.",
                agent.name
            )));
        }
        let used_by: Vec<String> = self
            .workflows()?
            .into_iter()
            .filter(|w| w.steps.iter().flat_map(|s| s.with_inner()).any(|s| matches!(s, WorkflowStep::Agent { agent: a, .. } if a == id)))
            .map(|w| w.name)
            .collect();
        if !used_by.is_empty() {
            return Err(Error::Conflict(format!(
                "L'agente «{}» è usato dai workflow: {}. Modificali prima di eliminarlo.",
                agent.name,
                used_by.join(", ")
            )));
        }
        let teams = self.teams_using_agent(id)?;
        if !teams.is_empty() {
            return Err(Error::Conflict(format!(
                "L'agente «{}» è usato dai team: {}. Modificali prima di eliminarlo.",
                agent.name,
                teams.join(", ")
            )));
        }
        // The folder goes out of the way first: if it cannot be moved the agent stays. Once the profile is gone its credentials are
        // refused at the next call whatever happens next (the broker checks that the agent exists), and a run still going finds no
        // folder (`root_must_exist`); the credentials are removed for good right after, and again if an agent is made with this id.
        let archived = self.archive_agent_workspace(id)?;
        self.0.store.delete_doc("agent", id)?;
        self.remove_agent_credentials(id)?;
        self.cancel_runs_of_agent(id);
        self.0.store.reset_profile_rewards(id)?;
        self.audit_user("agent.delete", &format!("{} ({id})", agent.name));
        if archived.is_some() {
            self.audit_user("agent.workspace_archived", id);
        }
        Ok(())
    }
    /// The profile a session runs with, and the team when its agent id is `team:<id>`. A
    /// supervisor team runs as its supervisor (the team's budget and output schema win); the
    /// other strategies have no model in charge, so they run under a neutral profile that never
    /// narrows the members: the widest mode and sandbox among them.
    pub(crate) fn session_agent(&self, agent_id: &str) -> Result<(AgentProfile, Option<TeamDef>)> {
        if let Some(base) = agent_id.strip_prefix(proactive::PROACTIVE_PREFIX) {
            return Ok((self.proactive_agent(base)?, None));
        }
        if let Some((kind, base)) = channels::agent_kind(agent_id) {
            return Ok((self.channel_agent(kind, base)?, None));
        }
        let Some(team_id) = agent_id.strip_prefix(TEAM_PREFIX) else { return Ok((self.with_harness(self.agent(agent_id)?), None)) };
        let team = self.team(team_id)?;
        let locals: Vec<AgentProfile> = team
            .members
            .iter()
            .map(|m| m.agent.as_str())
            .chain(team.supervisor.as_deref())
            .chain(team.aggregator.as_deref())
            .filter(|id| !id.starts_with(REMOTE_PREFIX))
            .map(|id| self.agent(id))
            .collect::<Result<_>>()?;
        let mut agent = match (team.strategy.as_str(), &team.supervisor) {
            ("supervisor", Some(sup)) => {
                let mut a = self.agent(sup)?;
                for tool in ["agent", aiw_agent::internal::TEAM_STATE] {
                    if !a.tools.iter().any(|t| t == "*" || t == tool) {
                        a.tools.push(tool.into());
                    }
                }
                a
            }
            _ => {
                let first = locals.first().ok_or_else(|| Error::Invalid("il team non ha agenti locali".into()))?;
                let widest = |f: fn(&AgentProfile) -> u8| locals.iter().max_by_key(|a| f(a)).unwrap_or(first);
                AgentProfile {
                    id: agent_id.into(),
                    name: team.name.clone(),
                    description: team.description.clone(),
                    inference_profile: first.inference_profile.clone(),
                    system_prompt: String::new(),
                    tools: vec!["*".into()],
                    mode: widest(|a| host::mode_rank(&a.mode)).mode.clone(),
                    sandbox: widest(|a| sandbox_rank(&a.sandbox)).sandbox.clone(),
                    max_turns: first.max_turns,
                    output_schema: None,
                    budget: None,
                    candidate_profiles: vec![],
                    roles: None,
                    knowledge: vec![],
                    delegate_tools: vec![],
                    isolation: None,
                    harness: None,
                    inference_overrides: None,
                }
            }
        };
        if team.output_schema.is_some() {
            agent.output_schema = team.output_schema.clone();
        }
        if team.budget.is_some() {
            agent.budget = team.budget.clone();
        }
        Ok((agent, Some(team)))
    }

    /// Adds what a supervisor team needs to a run input: only the members as sub-agents and the
    /// `# Team` section of the system prompt.
    fn apply_team(&self, input: &mut RunInput, team: &TeamDef) {
        input.in_team = true;
        if team.strategy != "supervisor" {
            return;
        }
        let described = |m: &TeamMember| {
            if !m.role.trim().is_empty() {
                return m.role.trim().to_string();
            }
            self.agent(&m.agent).map(|a| a.description).unwrap_or_default()
        };
        input.subagents = team.members.iter().map(|m| (m.agent.clone(), described(m))).collect();
        input.system_extra.push(aiw_agent::team::supervisor_section(team, &input.subagents));
    }

    // ------------------------------------------------------------------ teams
    pub fn teams(&self) -> Result<Vec<TeamDef>> {
        self.0.store.list_docs("team")
    }
    pub fn team(&self, id: &str) -> Result<TeamDef> {
        self.0.store.get_doc("team", id)?.ok_or_else(|| Error::NotFound(format!("team {id} non trovato")))
    }
    pub fn save_team(&self, t: TeamDef) -> Result<TeamDef> {
        if t.id.trim().is_empty() || t.name.trim().is_empty() {
            return Err(Error::Invalid("il team ha bisogno di un id e di un nome".into()));
        }
        if !["supervisor", "parallel", "pipeline"].contains(&t.strategy.as_str()) {
            return Err(Error::Invalid(format!("strategia non valida: {} (supervisor, parallel o pipeline)", t.strategy)));
        }
        if t.members.is_empty() || t.members.len() > 8 {
            return Err(Error::Invalid("un team ha da 1 a 8 membri".into()));
        }
        let mut seen = std::collections::HashSet::new();
        for m in &t.members {
            if !seen.insert(m.agent.as_str()) {
                return Err(Error::Invalid(format!("il membro `{}` compare più volte", m.agent)));
            }
            self.check_team_agent(&m.agent)?;
        }
        match (t.strategy.as_str(), &t.supervisor) {
            ("supervisor", None) => return Err(Error::Invalid("la strategia supervisor richiede un supervisore".into())),
            (_, Some(sup)) => {
                self.check_team_agent(sup)?;
                if sup.starts_with(REMOTE_PREFIX) {
                    return Err(Error::Invalid("il supervisore deve essere un agente locale".into()));
                }
                if seen.contains(sup.as_str()) {
                    return Err(Error::Invalid(format!("il supervisore `{sup}` non può essere anche un membro")));
                }
            }
            _ => {}
        }
        if let Some(agg) = &t.aggregator {
            self.check_team_agent(agg)?;
            if agg.starts_with(REMOTE_PREFIX) {
                return Err(Error::Invalid("l'aggregatore deve essere un agente locale".into()));
            }
        }
        if let Some(b) = &t.budget {
            for (name, v) in [("max_tokens", b.max_tokens), ("max_turns", b.max_turns.map(u64::from)), ("max_seconds", b.max_seconds)] {
                if v == Some(0) {
                    return Err(Error::Invalid(format!("budget.{name} deve essere almeno 1 (ometti il campo per nessun limite)")));
                }
            }
        }
        if let Some(schema) = &t.output_schema {
            aiw_agent::schema::check_schema(schema).map_err(|e| Error::Invalid(format!("output_schema non valido: {e}")))?;
        }
        self.0.store.put_doc("team", &t.id, &t)?;
        Ok(t)
    }
    /// A team member, supervisor or aggregator: an existing local agent or `remote:<id>`.
    fn check_team_agent(&self, id: &str) -> Result<()> {
        if id.starts_with(REMOTE_PREFIX) {
            return Ok(());
        }
        if self.0.store.get_doc::<AgentProfile>("agent", id)?.is_none() {
            return Err(Error::Invalid(format!("l'agente `{id}` non esiste")));
        }
        Ok(())
    }
    pub fn delete_team(&self, id: &str) -> Result<()> {
        let team = self.team(id)?;
        let used_by: Vec<String> = self
            .workflows()?
            .into_iter()
            .filter(|w| w.steps.iter().flat_map(|s| s.with_inner()).any(|s| matches!(s, WorkflowStep::Team { team: t, .. } if t == id)))
            .map(|w| w.name)
            .collect();
        if !used_by.is_empty() {
            return Err(Error::Conflict(format!(
                "Il team «{}» è usato dai workflow: {}. Modificali prima di eliminarlo.",
                team.name,
                used_by.join(", ")
            )));
        }
        self.0.store.delete_doc("team", id)?;
        self.audit_user("team.delete", &format!("{} ({id})", team.name));
        Ok(())
    }
    /// Names of the teams that use the agent as supervisor, member or aggregator.
    fn teams_using_agent(&self, id: &str) -> Result<Vec<String>> {
        Ok(self
            .teams()?
            .into_iter()
            .filter(|t| {
                t.supervisor.as_deref() == Some(id) || t.aggregator.as_deref() == Some(id) || t.members.iter().any(|m| m.agent == id)
            })
            .map(|t| t.name)
            .collect())
    }
    /// Deletes an inference profile that no agent (or workflow step) uses any more.
    pub fn delete_profile(&self, id: &str) -> Result<()> {
        if adviser::parse_auto_profile(id).is_some() {
            return Err(Error::Invalid("i profili automatici non si eliminano: seguono il modello consigliato".into()));
        }
        let profile = self.profile(id)?;
        let mut used_by: Vec<String> = self.agents()?.into_iter().filter(|a| a.inference_profile == id).map(|a| a.name).collect();
        used_by.extend(
            self.workflows()?
                .into_iter()
                .filter(|w| {
                    w.steps.iter().flat_map(|s| s.with_inner()).any(|s| matches!(s, WorkflowStep::Llm { profile: p, .. } if p == id))
                })
                .map(|w| format!("workflow {}", w.name)),
        );
        if !used_by.is_empty() {
            return Err(Error::Conflict(format!(
                "Il profilo «{}» è usato da: {}. Assegna loro un altro profilo prima di eliminarlo.",
                profile.name,
                used_by.join(", ")
            )));
        }
        self.0.store.delete_doc("profile", id)?;
        self.audit_user("profile.delete", &format!("{} ({id})", profile.name));
        Ok(())
    }
    pub fn policy_rules(&self) -> Vec<PolicyRule> {
        self.0.store.get_doc::<PolicyDoc>("policy", "default").ok().flatten().unwrap_or_default().rules
    }
    /// Replaces the policy rules after validating each one (see [`PolicyRule::validated`]).
    pub fn set_policy_rules(&self, rules: Vec<PolicyRule>) -> Result<()> {
        let rules = rules
            .into_iter()
            .enumerate()
            .map(|(i, r)| r.validated().map_err(|e| Error::Invalid(format!("regola {}: {e}", i + 1))))
            .collect::<Result<Vec<_>>>()?;
        self.0.store.put_doc("policy", "default", &PolicyDoc { rules })
    }
    /// The rules a run is judged by: the person's own (`policy_rules`, what the policy page shows)
    /// plus the ones built into the app, which ask for a confirmation for every management tool that
    /// changes something (see [`management::builtin_rules`]). Every place that builds a policy uses this one.
    pub fn run_rules(&self) -> Vec<PolicyRule> {
        let mut rules = self.policy_rules();
        rules.extend(management::builtin_rules());
        rules
    }
    pub fn hooks(&self) -> Vec<HookConfig> {
        self.0.store.get_doc::<HooksDoc>("hooks", "default").ok().flatten().unwrap_or_default().hooks
    }
    /// Replaces the hooks after validating each one (see [`HookConfig::validated`]).
    pub fn set_hooks(&self, hooks: Vec<HookConfig>) -> Result<()> {
        let hooks = hooks
            .into_iter()
            .enumerate()
            .map(|(i, h)| h.validated().map_err(|e| Error::Invalid(format!("hook {}: {e}", i + 1))))
            .collect::<Result<Vec<_>>>()?;
        self.0.store.put_doc("hooks", "default", &HooksDoc { hooks })
    }

    // ------------------------------------------------------------------ sessions & runs
    /// Whether `id` is currently an in-memory temporary session.
    pub fn is_temporary_session(&self, id: &str) -> bool {
        self.evict_expired_temporary_sessions();
        self.0.temporary.lock().unwrap().contains(id)
    }

    /// Whether `run_id` (or its root run, for sub-agents) belongs to a temporary session, open or already closed.
    pub(crate) fn is_temporary_run(&self, run_id: &str) -> bool {
        let root = self.root_run(run_id);
        let session_id = self.session_of_run(run_id).or_else(|| self.session_of_run(&root));
        let temporary = self.0.temporary.lock().unwrap();
        session_id.as_deref().is_some_and(|s| temporary.was_temporary(s))
            || temporary.was_temporary_run(run_id)
            || temporary.was_temporary_run(&root)
    }

    /// What the audit may say of something that happened in a chat or in a run: `detail`, or only that the chat was a
    /// temporary one. A temporary chat promises that nothing of it reaches the disk, and that holds after it is closed too.
    pub(crate) fn audit_detail(&self, session_id: Option<&str>, run_id: Option<&str>, detail: String) -> String {
        let temporary = session_id.is_some_and(|s| self.0.temporary.lock().unwrap().was_temporary(s))
            || run_id.is_some_and(|r| self.is_temporary_run(r));
        if temporary {
            TEMPORARY_AUDIT_DETAIL.into()
        } else {
            detail
        }
    }

    /// Sets the idle TTL used for evicting inactive temporary sessions from memory.
    pub fn set_temporary_session_ttl(&self, ttl: Duration) {
        self.0.temporary.lock().unwrap().set_ttl(ttl);
    }

    /// Evicts idle temporary sessions whose last activity is older than the configured TTL
    /// and that have no active run. Returns the evicted session IDs.
    pub fn evict_expired_temporary_sessions(&self) -> Vec<String> {
        let active_sessions: HashSet<String> = {
            let runs = self.0.runs.lock().unwrap();
            runs.values().filter(|h| !h.done).filter_map(|h| h.session_id.clone()).collect()
        };
        let evicted = self.0.temporary.lock().unwrap().evict_expired(&active_sessions);
        if !evicted.is_empty() {
            let mut runs = self.0.runs.lock().unwrap();
            runs.retain(|_, h| h.session_id.as_deref().is_none_or(|sid| !evicted.iter().any(|e| e == sid)));
            let mut allow = self.0.session_allow.lock().unwrap();
            let mut consent = self.0.session_image_consent.lock().unwrap();
            for id in &evicted {
                allow.remove(id);
                consent.remove(id);
            }
            self.0.session_approval_gates.lock().unwrap().retain(|(sid, _), _| !evicted.contains(sid));
        }
        evicted
    }

    /// What the background sweep does at every pass.
    pub(crate) fn periodic_eviction(&self) {
        self.evict_expired_temporary_sessions();
        self.prune_oai_responses();
    }

    /// Periodically sweeps expired idle temporary sessions and stored responses in the background.
    fn start_temporary_eviction(&self) {
        let Ok(handle) = tokio::runtime::Handle::try_current() else { return };
        let weak = Arc::downgrade(&self.0);
        handle.spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(60));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            interval.tick().await;
            loop {
                interval.tick().await;
                let Some(inner) = weak.upgrade() else { break };
                Engine(inner).periodic_eviction();
            }
        });
    }

    #[doc(hidden)]
    pub fn store_query_count(&self) -> usize {
        self.0.store.query_count()
    }

    #[doc(hidden)]
    pub fn reset_store_query_count(&self) {
        self.0.store.reset_query_count();
    }

    fn hydrate_sessions(&self, sessions: &mut [Session]) {
        if sessions.is_empty() {
            return;
        }
        let (docs, mut channels) = {
            let ids: Vec<&str> = sessions.iter().map(|s| s.id.as_str()).collect();
            let docs = self.0.store.list_docs_by_ids_and_kinds(&ids, &SESSION_META_DOC_KINDS).unwrap_or_default();
            let channels = self.channel_session_kinds_for(&ids);
            (docs, channels)
        };
        if sessions.len() == 1 {
            let s = &mut sessions[0];
            for (id, kind, value) in docs {
                if id == s.id {
                    apply_session_meta_doc(s, &kind, value);
                }
            }
            s.channel = channels.remove(&s.id);
            return;
        }
        let idx_by_id: HashMap<String, usize> = sessions.iter().enumerate().map(|(i, s)| (s.id.clone(), i)).collect();
        for (id, kind, value) in docs {
            if let Some(&idx) = idx_by_id.get(&id) {
                apply_session_meta_doc(&mut sessions[idx], &kind, value);
            }
        }
        for s in sessions {
            s.channel = channels.remove(&s.id);
        }
    }

    pub fn sessions(&self) -> Result<Vec<Session>> {
        self.sessions_filtered(None, false)
    }
    pub fn sessions_filtered(&self, query: Option<&str>, include_archived: bool) -> Result<Vec<Session>> {
        let mut list = self.0.store.sessions_query(query, include_archived, false)?;
        self.hydrate_sessions(&mut list);
        Ok(list)
    }
    pub fn search_messages(
        &self,
        query: &str,
        limit: Option<usize>,
        include_archived: bool,
    ) -> Result<Vec<aiw_core::api::SessionSearchHit>> {
        let capped = limit.unwrap_or(20).clamp(1, 100);
        self.0.store.search_messages(query, capped, include_archived, false)
    }
    /// Returns whether `id` exists either as an active in-memory temporary session or in SQLite,
    /// without hydrating metadata documents or channel bindings.
    pub fn session_exists(&self, id: &str) -> Result<bool> {
        self.evict_expired_temporary_sessions();
        if let Some(entry) = self.0.temporary.lock().unwrap().get_mut(id) {
            entry.touch();
            return Ok(true);
        }
        self.0.store.session_exists(id)
    }
    pub fn session(&self, id: &str) -> Result<Session> {
        self.evict_expired_temporary_sessions();
        if let Some(entry) = self.0.temporary.lock().unwrap().get_mut(id) {
            entry.touch();
            return Ok(entry.session.clone());
        }
        let mut s = self.0.store.session(id)?;
        self.hydrate_sessions(std::slice::from_mut(&mut s));
        Ok(s)
    }
    /// The hybrid routing override chosen for this conversation alone, if any.
    pub(crate) fn session_routing_mode(&self, session_id: &str) -> Option<String> {
        if let Some(entry) = self.0.temporary.lock().unwrap().get(session_id) {
            return entry.session.routing_mode.clone();
        }
        self.0.store.get_doc::<String>("session_routing_mode", session_id).ok().flatten()
    }
    fn validate_session_routing_mode(&self, mode: Option<&str>) -> Result<Option<String>> {
        match mode {
            Some(m) => {
                let parsed = aiw_core::config::RoutingMode::parse_strict(m).ok_or_else(|| {
                    Error::Invalid(format!("modalità di routing sconosciuta `{m}` (usa local_only, hybrid_ask o hybrid_auto)"))
                })?;
                let effective = self.routing_mode();
                if parsed > effective {
                    return Err(Error::Invalid(format!(
                        "la modalità effettiva è `{}`: una chat può solo restringerla, non impostare `{}`",
                        effective.as_str(),
                        parsed.as_str()
                    )));
                }
                Ok(Some(parsed.as_str().to_string()))
            }
            None => Ok(None),
        }
    }
    fn validate_session_profile(&self, agent_id: &str, profile_id: Option<&str>) -> Result<()> {
        if let Some(p) = profile_id {
            if agent_id.starts_with(TEAM_PREFIX) {
                return Err(Error::Invalid("un team usa i profili dei suoi membri: il modello non si cambia da qui".into()));
            }
            self.profile(p).map_err(|_| Error::Invalid(format!("il profilo di inferenza `{p}` non esiste")))?;
        }
        Ok(())
    }
    fn validate_session_mode(&self, agent_id: &str, mode: Option<&str>, owner: bool) -> Result<()> {
        if let Some(m) = mode {
            if !["plan", "ask", "auto-edit", "auto", "yolo"].contains(&m) {
                return Err(Error::Invalid(format!("modalità di approvazione `{m}` non valida")));
            }
            if let Some(ws_ceiling) = self.0.config.workspace_policy_mode_ceiling() {
                if host::mode_rank(m) > host::mode_rank(&ws_ceiling) {
                    return Err(Error::Denied(format!(
                        "la policy del workspace impone al massimo `{ws_ceiling}`: impossibile impostare `{m}`"
                    )));
                }
            }
            if !owner {
                let policy_mode = self.0.config.get_str("policy.mode").unwrap_or_else(|| "ask".into());
                let agent_mode = self.agent(agent_id).ok().map(|a| a.mode);
                let ceiling = match agent_mode.as_deref() {
                    Some(am) if host::mode_rank(am) < host::mode_rank(&policy_mode) => am,
                    _ => policy_mode.as_str(),
                };
                if host::mode_rank(m) > host::mode_rank(ceiling) {
                    return Err(Error::Denied(format!(
                        "solo il proprietario di questo computer può allentare la modalità oltre `{ceiling}` (richiesta `{m}`)"
                    )));
                }
            }
        }
        Ok(())
    }
    /// `None` or empty overrides clear them.
    fn validate_session_overrides(
        overrides: Option<aiw_core::api::InferenceOverrides>,
    ) -> Result<Option<aiw_core::api::InferenceOverrides>> {
        let next = overrides.filter(|ov| !ov.is_empty());
        if let Some(ov) = &next {
            ov.validate().map_err(Error::Invalid)?;
        }
        Ok(next)
    }
    /// `None` or a blank prompt clears it.
    fn validate_session_prompt(prompt: Option<String>) -> Result<Option<String>> {
        let next = prompt.filter(|p| !p.trim().is_empty());
        if let Some(p) = &next {
            aiw_core::api::validate_session_system_prompt(p).map_err(Error::Invalid)?;
        }
        Ok(next)
    }
    fn validate_session_title(title: &str) -> Result<String> {
        let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
        if title.is_empty() {
            return Err(Error::Invalid("il titolo non può essere vuoto".into()));
        }
        if title.chars().count() > MAX_TITLE_CHARS {
            return Err(Error::Invalid(format!("il titolo supera i {MAX_TITLE_CHARS} caratteri")));
        }
        Ok(title)
    }
    fn validate_session_topic(topic: Option<&str>) -> Result<Option<String>> {
        let cleaned = topic.map(|t| t.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|t| !t.is_empty());
        if let Some(t) = &cleaned {
            if t.chars().count() > 80 {
                return Err(Error::Invalid("il topic supera gli 80 caratteri".into()));
            }
        }
        Ok(cleaned)
    }
    fn validate_session_patch_fields(&self, agent_id: &str, patch: &mut SessionPatch, owner: bool) -> Result<ValidatedSessionFields> {
        if let Some(profile) = &patch.profile {
            self.validate_session_profile(agent_id, profile.as_deref())?;
        }
        if let Some(mode) = &patch.mode {
            self.validate_session_mode(agent_id, mode.as_deref(), owner)?;
        }
        let routing_mode = match &patch.routing_mode {
            Some(rm) => Some(self.validate_session_routing_mode(rm.as_deref())?),
            None => None,
        };
        let inference_overrides = patch.inference_overrides.take().map(Self::validate_session_overrides).transpose()?;
        let system_prompt = patch.system_prompt.take().map(Self::validate_session_prompt).transpose()?;
        Ok(ValidatedSessionFields { routing_mode, inference_overrides, system_prompt })
    }
    /// Applies multiple session updates in one call, validating all fields and hydrating the
    /// returned [`Session`] once at the end instead of once per field.
    pub fn patch_session(&self, id: &str, mut patch: SessionPatch, owner: bool) -> Result<Session> {
        if patch.is_empty() {
            return Err(Error::Invalid("niente da cambiare: indica almeno un campo da aggiornare".into()));
        }
        // The system prompt replaces the agent's own prompt, which only the owner can edit (agents are `FULL`): a paired
        // device could otherwise rewrite what the agent is told to do.
        if patch.system_prompt.is_some() && !owner {
            return Err(Error::Denied("il prompt di sistema di una conversazione lo cambia solo il proprietario".into()));
        }
        let cleaned_title = patch.title.as_deref().map(Self::validate_session_title).transpose()?;
        let cleaned_topic = match &patch.topic {
            Some(t) => Some(Self::validate_session_topic(t.as_deref())?),
            None => None,
        };

        self.evict_expired_temporary_sessions();
        let temp_agent_id = { self.0.temporary.lock().unwrap().get(id).map(|entry| entry.session.agent_id.clone()) };
        if let Some(agent_id) = temp_agent_id {
            let validated = self.validate_session_patch_fields(&agent_id, &mut patch, owner)?;
            if patch.pinned.is_some() {
                return Err(Error::Invalid("salva prima la chat temporanea nella cronologia per fissarla".into()));
            }
            if patch.archived.is_some() {
                return Err(Error::Invalid("salva prima la chat temporanea nella cronologia per archiviarla".into()));
            }
            let mut temp = self.0.temporary.lock().unwrap();
            let entry = temp.get_mut(id).ok_or_else(|| Error::NotFound(format!("sessione {id} non trovata")))?;
            if let Some(title) = cleaned_title {
                entry.session.title = title;
            }
            if let Some(profile) = patch.profile {
                entry.session.profile = profile;
            }
            if let Some(mode) = patch.mode {
                entry.session.mode = mode;
            }
            if let Some(rm) = validated.routing_mode {
                entry.session.routing_mode = rm;
            }
            if let Some(ov) = validated.inference_overrides {
                entry.session.inference_overrides = ov;
            }
            if let Some(sp) = validated.system_prompt {
                entry.session.system_prompt = sp;
            }
            if let Some(topic) = cleaned_topic {
                entry.session.topic = topic;
            }
            if patch.dismiss_topic_suggestion == Some(true) {
                entry.session.topic_suggestion = None;
            }
            entry.touch();
            return Ok(entry.session.clone());
        }

        let base = self.0.store.session(id)?;
        let validated = self.validate_session_patch_fields(&base.agent_id, &mut patch, owner)?;

        if let Some(title) = cleaned_title {
            self.0.store.rename_session(id, &title)?;
        }
        if let Some(profile) = patch.profile {
            match profile {
                Some(p) => self.0.store.put_doc("session_profile", id, &p)?,
                None => {
                    self.0.store.delete_doc("session_profile", id)?;
                }
            }
        }
        if let Some(mode) = patch.mode {
            match mode {
                Some(m) => self.0.store.put_doc("session_mode", id, &m)?,
                None => {
                    self.0.store.delete_doc("session_mode", id)?;
                }
            }
        }
        if let Some(rm) = validated.routing_mode {
            match rm {
                Some(val) => self.0.store.put_doc("session_routing_mode", id, &val)?,
                None => {
                    self.0.store.delete_doc("session_routing_mode", id)?;
                }
            }
        }
        if let Some(ov) = validated.inference_overrides {
            match ov {
                Some(val) => self.0.store.put_doc("session_inference_overrides", id, &val)?,
                None => {
                    self.0.store.delete_doc("session_inference_overrides", id)?;
                }
            }
        }
        if let Some(sp) = validated.system_prompt {
            match sp {
                Some(val) => self.0.store.put_doc("session_system_prompt", id, &val)?,
                None => {
                    self.0.store.delete_doc("session_system_prompt", id)?;
                }
            }
        }
        if let Some(pinned) = patch.pinned {
            let ts = pinned.then(now_rfc3339);
            self.0.store.set_session_pinned(id, ts.as_deref())?;
        }
        if let Some(archived) = patch.archived {
            let ts = archived.then(now_rfc3339);
            self.0.store.set_session_archived(id, ts.as_deref())?;
        }
        if let Some(topic) = cleaned_topic {
            self.0.store.set_session_topic(id, topic.as_deref())?;
        }
        if patch.dismiss_topic_suggestion == Some(true) {
            let _ = self.0.store.delete_doc("session_topic_suggestion", id);
        }
        self.session(id)
    }
    /// Sets or clears the per-conversation hybrid routing override (`local_only` | `hybrid_ask` | `hybrid_auto`).
    /// `None` inherits the effective mode. A chat can only tighten that mode, never loosen `local_only`.
    pub fn set_session_routing_mode(&self, id: &str, mode: Option<&str>) -> Result<Session> {
        let patch = SessionPatch { routing_mode: Some(mode.map(str::to_owned)), ..Default::default() };
        self.patch_session(id, patch, true)
    }
    /// Switches the model of a conversation: the next runs use `profile_id` (an `auto:*` id is allowed) instead of the agent's own
    /// profile. `None` goes back to the agent's. A team session keeps the profile of its own agent, so it refuses.
    pub fn set_session_profile(&self, id: &str, profile_id: Option<&str>) -> Result<Session> {
        let patch = SessionPatch { profile: Some(profile_id.map(str::to_owned)), ..Default::default() };
        self.patch_session(id, patch, true)
    }
    /// Overrides the approval mode of a single conversation (`plan` | `ask` | `auto-edit` | `auto` | `yolo`);
    /// `None` clears the override and returns to the agent's own mode.
    ///
    /// Workspace-tightened `policy.mode` acts as an upper ceiling for everyone. Non-owner callers
    /// (paired devices) may only tighten or keep the effective ceiling (never loosen above the
    /// stricter of the effective `policy.mode` and the session's agent mode).
    pub fn set_session_mode(&self, id: &str, mode: Option<&str>, owner: bool) -> Result<Session> {
        let patch = SessionPatch { mode: Some(mode.map(str::to_owned)), ..Default::default() };
        self.patch_session(id, patch, owner)
    }
    /// Sets or clears sampling and context overrides for a single conversation.
    /// `None` or an empty `InferenceOverrides` clears all overrides and returns to the profile defaults.
    pub fn set_session_inference_overrides(&self, id: &str, overrides: Option<aiw_core::api::InferenceOverrides>) -> Result<Session> {
        let patch = SessionPatch { inference_overrides: Some(overrides), ..Default::default() };
        self.patch_session(id, patch, true)
    }
    /// Sets or clears the system prompt override for a single conversation.
    /// `None` or an empty/whitespace-only string clears the override and returns to the agent's own system prompt.
    ///
    /// Delegates to [`Engine::patch_session`] with owner privileges (`owner = true`); non-owner HTTP
    /// requests (`PATCH /api/sessions/{id}`) enforce owner checks directly through [`Engine::patch_session`].
    pub fn set_session_system_prompt(&self, id: &str, prompt: Option<&str>) -> Result<Session> {
        let patch = SessionPatch { system_prompt: Some(prompt.map(str::to_owned)), ..Default::default() };
        self.patch_session(id, patch, true)
    }
    pub fn create_session(&self, agent_id: &str, title: Option<String>) -> Result<Session> {
        self.create_session_with(agent_id, title, None)
    }
    /// Creates an in-memory temporary session that never writes to SQLite until explicitly saved.
    pub fn create_temporary_session(&self, agent_id: &str, title: Option<String>) -> Result<Session> {
        self.create_session_with_temporary(agent_id, title, None, true)
    }
    /// `isolation: Some("worktree")` gives the session its own git worktree and branch.
    pub fn create_session_with(&self, agent_id: &str, title: Option<String>, isolation: Option<&str>) -> Result<Session> {
        self.create_session_with_temporary(agent_id, title, isolation, false)
    }
    /// Creates a session; when `temporary` is true, the session lives strictly in memory and
    /// git worktree isolation is disallowed.
    pub fn create_session_with_temporary(
        &self,
        agent_id: &str,
        title: Option<String>,
        isolation: Option<&str>,
        temporary: bool,
    ) -> Result<Session> {
        match agent_id.strip_prefix(TEAM_PREFIX) {
            Some(team_id) => self.team(team_id).map(|_| ())?,
            None => {
                let base = channels::agent_kind(agent_id)
                    .map(|(_, b)| b)
                    .unwrap_or_else(|| agent_id.strip_prefix(proactive::PROACTIVE_PREFIX).unwrap_or(agent_id));
                self.agent(base).map(|_| ())?
            }
        }
        if temporary && matches!(isolation, Some("worktree")) {
            return Err(Error::Invalid("l'isolamento in git worktree non è consentito per le chat temporanee".into()));
        }
        let now = now_rfc3339();
        let kind = if agent_id.starts_with(proactive::PROACTIVE_PREFIX) { "internal" } else { "user" };
        let mut s = Session {
            id: new_id("ses"),
            title: title.unwrap_or_else(|| "Nuova sessione".into()),
            agent_id: agent_id.into(),
            created_at: now.clone(),
            updated_at: now,
            last_status: None,
            kind: kind.into(),
            parent_id: None,
            fork_message_id: None,
            topic: None,
            pinned_at: None,
            archived_at: None,
            topic_suggestion: None,
            worktree: None,
            channel: None,
            profile: None,
            mode: None,
            routing_mode: None,
            ephemeral: temporary,
            inference_overrides: None,
            system_prompt: None,
        };
        if temporary {
            self.evict_expired_temporary_sessions();
            self.0.temporary.lock().unwrap().insert(temporary::TemporarySession::new(s.clone()));
            return Ok(s);
        }
        match isolation.unwrap_or("none") {
            "none" | "" => {}
            "worktree" if self.agent(isolation::base_agent_id(agent_id)).is_ok_and(|a| a.has_dedicated_workspace()) => {
                return Err(Error::Invalid(
                    "un agente con un workspace dedicato lavora nella sua cartella: non usa un git worktree isolato".into(),
                ));
            }
            "worktree" => {
                let wt = worktree::create(&self.workspace_root(), &self.0.dirs.worktrees(), &s.id)?;
                self.0.store.put_doc("worktree", &s.id, &wt)?;
                s.worktree = Some(wt);
            }
            other => return Err(Error::Invalid(format!("isolamento sconosciuto: {other} (usa none o worktree)"))),
        }
        self.0.store.upsert_session(&s)?;
        Ok(s)
    }
    /// Atomically promotes an in-memory temporary session into SQLite (including messages, FTS5
    /// indexing, compaction checkpoint, attachments, runs, events, and feedback) and removes the
    /// in-memory copy. Idempotent if the session is already persisted.
    pub fn save_temporary_session(&self, id: &str) -> Result<Session> {
        self.evict_expired_temporary_sessions();
        let snapshot = {
            let temp = self.0.temporary.lock().unwrap();
            temp.get(id).cloned()
        };
        let Some(mut entry) = snapshot else {
            return self.session(id);
        };
        if self.active_run(id).is_some() {
            return Err(Error::Conflict("attendi la fine della risposta in corso prima di salvare la chat nella cronologia".into()));
        }
        entry.session.ephemeral = false;
        let written_attachments = self.persist_temporary_attachments(id, &entry.attachments)?;
        if let Err(e) = self.0.store.save_temporary_session_atomic(
            &entry.session,
            &entry.messages,
            entry.compaction.as_ref(),
            &entry.runs,
            &entry.run_events,
            &entry.feedback,
            &entry.turn_versions,
            &entry.queued_messages,
        ) {
            for p in &written_attachments {
                let _ = std::fs::remove_file(p);
            }
            if !written_attachments.is_empty() {
                let _ = std::fs::remove_dir(self.attachments_dir(id));
            }
            return Err(e);
        }
        self.0.temporary.lock().unwrap().remove(id);
        self.session(id)
    }
    /// Renames a session; the title is a single trimmed line of at most [`MAX_TITLE_CHARS`].
    pub fn rename_session(&self, id: &str, title: &str) -> Result<Session> {
        let title = Self::validate_session_title(title)?;
        if let Some(entry) = self.0.temporary.lock().unwrap().get_mut(id) {
            entry.session.title = title;
            entry.touch();
            return Ok(entry.session.clone());
        }
        self.0.store.rename_session(id, &title)?;
        self.session(id)
    }
    /// Pins or unpins a session in the sidebar.
    pub fn set_session_pinned(&self, id: &str, pinned: bool) -> Result<Session> {
        if self.is_temporary_session(id) {
            return Err(Error::Invalid("salva prima la chat temporanea nella cronologia per fissarla".into()));
        }
        let ts = pinned.then(now_rfc3339);
        self.0.store.set_session_pinned(id, ts.as_deref())?;
        self.session(id)
    }
    /// Archives or unarchives a session.
    pub fn set_session_archived(&self, id: &str, archived: bool) -> Result<Session> {
        if self.is_temporary_session(id) {
            return Err(Error::Invalid("salva prima la chat temporanea nella cronologia per archiviarla".into()));
        }
        let ts = archived.then(now_rfc3339);
        self.0.store.set_session_archived(id, ts.as_deref())?;
        self.session(id)
    }
    /// Sets or clears the lightweight topic label of a session.
    pub fn set_session_topic(&self, id: &str, topic: Option<&str>) -> Result<Session> {
        let cleaned = Self::validate_session_topic(topic)?;
        if let Some(entry) = self.0.temporary.lock().unwrap().get_mut(id) {
            entry.session.topic = cleaned;
            entry.touch();
            return Ok(entry.session.clone());
        }
        self.0.store.set_session_topic(id, cleaned.as_deref())?;
        self.session(id)
    }
    /// Dismisses any pending topic-shift suggestion for this session.
    pub fn dismiss_topic_suggestion(&self, id: &str) -> Result<Session> {
        if let Some(entry) = self.0.temporary.lock().unwrap().get_mut(id) {
            entry.session.topic_suggestion = None;
            entry.touch();
            return Ok(entry.session.clone());
        }
        if !self.0.store.session_exists(id)? {
            return Err(Error::NotFound(format!("sessione {id} non trovata")));
        }
        let _ = self.0.store.delete_doc("session_topic_suggestion", id);
        self.session(id)
    }
    /// Branches a thread into a linked child session, copying history up to `fork_message_id` (or all
    /// completed messages currently persisted when `None`). The child gets its own session ID and run
    /// lock so it can run concurrently even while the parent session has an active run.
    pub fn branch_session(&self, parent_id: &str, fork_message_id: Option<&str>, title: Option<String>) -> Result<Session> {
        self.fork_session(parent_id, BranchOptions { fork_message_id, title, mode: BranchMode::Prefix, topic: None })
    }
    /// Fork of a temporary (in-memory) chat: the child is temporary too and nothing reaches SQLite or the disk.
    /// Only `prefix` forks exist for these chats: `suffix_extract` rewrites the parent and is not offered.
    fn fork_temporary_session(&self, parent: &Session, opts: BranchOptions<'_>, explicit_topic: Option<String>) -> Result<Session> {
        if opts.mode == BranchMode::SuffixExtract {
            return Err(Error::Invalid("una chat temporanea non si può separare: salvala nella cronologia prima".into()));
        }
        let history = self.messages(&parent.id)?;
        let (copied, resolved_fork_id) = match opts.fork_message_id {
            Some(mid) => {
                let pos = history
                    .iter()
                    .position(|m| m.id == mid)
                    .ok_or_else(|| Error::NotFound(format!("messaggio {mid} non trovato nella sessione {}", parent.id)))?;
                (history[..=pos].to_vec(), Some(mid.to_string()))
            }
            None => {
                let last = history.last().map(|m| m.id.clone());
                (history, last)
            }
        };
        let branch_title =
            opts.title.map(|t| t.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|t| !t.is_empty()).unwrap_or_else(|| {
                let base = parent.title.trim();
                if base.is_empty() || base == "Nuova sessione" {
                    "Nuovo branch".into()
                } else {
                    format!("{base} (branch)")
                }
            });
        let now = now_rfc3339();
        let child = Session {
            id: new_id("ses"),
            title: branch_title,
            agent_id: parent.agent_id.clone(),
            created_at: now.clone(),
            updated_at: now,
            last_status: None,
            kind: "user".into(),
            parent_id: Some(parent.id.clone()),
            fork_message_id: resolved_fork_id,
            topic: explicit_topic.or_else(|| parent.topic.clone()),
            pinned_at: None,
            archived_at: None,
            topic_suggestion: None,
            worktree: None,
            channel: None,
            profile: parent.profile.clone(),
            mode: parent.mode.clone(),
            routing_mode: parent.routing_mode.clone(),
            ephemeral: true,
            inference_overrides: parent.inference_overrides.clone(),
            system_prompt: parent.system_prompt.clone(),
        };
        let mut entry = temporary::TemporarySession::new(child.clone());
        if !copied.is_empty() {
            let cloned: Vec<ChatMessage> = copied
                .into_iter()
                .map(|mut m| {
                    m.id = new_id("msg");
                    m
                })
                .collect();
            entry.append_messages(&cloned);
        }
        let mut temp = self.0.temporary.lock().unwrap();
        if let Some(parent_entry) = temp.get(&parent.id) {
            for (_, m) in &entry.messages {
                if let Some(atts) = &m.attachments {
                    for a in atts {
                        if !entry.attachments.contains_key(&a.id) {
                            if let Some(att) = parent_entry.attachments.get(&a.id) {
                                entry.attachments.insert(a.id.clone(), att.clone());
                            }
                        }
                    }
                }
            }
        }
        temp.insert(entry);
        Ok(child)
    }
    /// Unified session forking supporting `prefix` (copy history up to a fork point) and
    /// `suffix_extract` (extract a topic-shifted suffix into a child and remove it from the parent).
    pub fn fork_session(&self, parent_id: &str, opts: BranchOptions<'_>) -> Result<Session> {
        let explicit_topic = opts.topic.as_deref().map(|t| t.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|t| !t.is_empty());
        if let Some(t) = &explicit_topic {
            if t.chars().count() > 80 {
                return Err(Error::Invalid("il topic supera gli 80 caratteri".into()));
            }
        }
        let parent = self.session(parent_id)?;
        if parent.ephemeral {
            return self.fork_temporary_session(&parent, opts, explicit_topic);
        }
        let history = self.0.store.messages_with_seq(parent_id, 0)?;
        let (selected, resolved_fork_id, child_checkpoint, remove_from_parent_seq) = match opts.mode {
            BranchMode::Prefix => {
                let (sel, fork_id) = match opts.fork_message_id {
                    Some(mid) => {
                        let pos = history
                            .iter()
                            .position(|(_, m)| m.id == mid)
                            .ok_or_else(|| Error::NotFound(format!("messaggio {mid} non trovato nella sessione {parent_id}")))?;
                        (history[..=pos].to_vec(), Some(mid.to_string()))
                    }
                    None => {
                        let in_flight_seq = {
                            let runs = self.0.runs.lock().unwrap();
                            runs.values().find(|h| !h.done && h.session_id.as_deref() == Some(parent_id)).and_then(|h| h.user_msg_seq)
                        };
                        let sel: Vec<(i64, ChatMessage)> = match in_flight_seq {
                            Some(cutoff) => history.into_iter().filter(|(seq, _)| *seq < cutoff).collect(),
                            None => history,
                        };
                        let last_id = sel.last().map(|(_, m)| m.id.clone());
                        (sel, last_id)
                    }
                };
                let fork_seq = sel.last().map(|(seq, _)| *seq).unwrap_or(0);
                let cp = self.0.store.compaction_checkpoint(parent_id)?.and_then(|cp| {
                    if cp.up_to_seq <= fork_seq {
                        let remapped = sel.iter().filter(|(seq, _)| *seq <= cp.up_to_seq).count() as i64;
                        (remapped > 0).then_some((remapped, cp.summary))
                    } else {
                        None
                    }
                });
                (sel, fork_id, cp, None)
            }
            BranchMode::SuffixExtract => {
                let mid = opts
                    .fork_message_id
                    .ok_or_else(|| Error::Invalid("fork_message_id è obbligatorio in modalità suffix_extract".into()))?;
                let pos = history
                    .iter()
                    .position(|(_, m)| m.id == mid)
                    .ok_or_else(|| Error::NotFound(format!("messaggio {mid} non trovato nella sessione {parent_id}")))?;
                if let Some(active_rid) = self.active_run(parent_id) {
                    let _ = self.cancel_run(&active_rid);
                }
                let remove_seq = history[pos].0;
                (history[pos..].to_vec(), Some(mid.to_string()), None, Some(remove_seq))
            }
        };
        let branch_title =
            opts.title.map(|t| t.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|t| !t.is_empty()).unwrap_or_else(|| {
                let base = parent.title.trim();
                if base.is_empty() || base == "Nuova sessione" {
                    "Nuovo branch".into()
                } else {
                    format!("{base} (branch)")
                }
            });
        let now = now_rfc3339();
        let child = Session {
            id: new_id("ses"),
            title: branch_title,
            agent_id: parent.agent_id.clone(),
            created_at: now.clone(),
            updated_at: now,
            last_status: None,
            kind: "user".into(),
            parent_id: Some(parent.id.clone()),
            fork_message_id: resolved_fork_id,
            topic: explicit_topic.or_else(|| parent.topic.clone()),
            pinned_at: None,
            archived_at: None,
            topic_suggestion: None,
            worktree: None,
            channel: None,
            profile: parent.profile.clone(),
            mode: parent.mode.clone(),
            routing_mode: parent.routing_mode.clone(),
            ephemeral: parent.ephemeral,
            inference_overrides: parent.inference_overrides.clone(),
            system_prompt: parent.system_prompt.clone(),
        };
        let cloned_msgs: Vec<ChatMessage> = selected
            .into_iter()
            .map(|(_, mut m)| {
                m.id = new_id("msg");
                m
            })
            .collect();
        self.copy_session_attachments(parent_id, &child.id, &cloned_msgs)?;
        let mut child_docs: Vec<(&str, serde_json::Value)> = Vec::new();
        if let Some(p) = &parent.profile {
            child_docs.push(("session_profile", json!(p)));
        }
        if let Some(m) = &parent.mode {
            child_docs.push(("session_mode", json!(m)));
        }
        if let Some(m) = &parent.routing_mode {
            child_docs.push(("session_routing_mode", json!(m)));
        }
        if let Some(ov) = &parent.inference_overrides {
            child_docs.push(("session_inference_overrides", serde_json::to_value(ov)?));
        }
        if let Some(sp) = &parent.system_prompt {
            child_docs.push(("session_system_prompt", json!(sp)));
        }
        if let Err(e) = self.0.store.create_forked_session(
            &child,
            parent_id,
            &cloned_msgs,
            child_checkpoint.as_ref().map(|(seq, s)| (*seq, s.as_str())),
            remove_from_parent_seq,
            &child_docs,
        ) {
            self.remove_attachments(&child.id);
            return Err(e);
        }
        // If branching was triggered while a topic suggestion was pending, clear the suggestion on the parent.
        let _ = self.0.store.delete_doc("session_topic_suggestion", parent_id);
        self.session(&child.id)
    }
    pub fn delete_session(&self, id: &str) -> Result<()> {
        if self.is_temporary_session(id) {
            self.cancel_session_runs(id);
            self.0.temporary.lock().unwrap().discard(id);
            self.0.runs.lock().unwrap().retain(|_, h| h.session_id.as_deref() != Some(id));
            self.0.session_allow.lock().unwrap().remove(id);
            self.0.session_image_consent.lock().unwrap().remove(id);
            self.0.session_approval_gates.lock().unwrap().retain(|(sid, _), _| sid != id);
            return Ok(());
        }
        self.0.store.session(id)?; // not found: 404, like every other route of a session
                                   // A run still going would keep executing tools for a session that no longer exists.
        self.cancel_session_runs(id);
        if let Some(wt) = self.worktree_info(id) {
            if let Err(e) = worktree::remove(&wt) {
                tracing::warn!("worktree {}: {e}", wt.path);
            }
            self.0.store.delete_doc("worktree", id)?;
        }
        let _ = self.0.store.delete_doc("session_profile", id);
        let _ = self.0.store.delete_doc("session_mode", id);
        let _ = self.0.store.delete_doc("session_routing_mode", id);
        let _ = self.0.store.delete_doc("session_inference_overrides", id);
        let _ = self.0.store.delete_doc("session_system_prompt", id);
        let _ = self.0.store.delete_doc("session_topic_suggestion", id);
        self.tasks_forget_session(id);
        self.0.store.delete_session(id)?;
        self.remove_attachments(id);
        self.remove_agui_threads_of(id);
        self.0.session_allow.lock().unwrap().remove(id);
        self.0.session_image_consent.lock().unwrap().remove(id);
        self.0.session_approval_gates.lock().unwrap().retain(|(sid, _), _| sid != id);
        Ok(())
    }

    /// Stops every run of a session: a comparison has one per model, `active_run` names only one of them.
    fn cancel_session_runs(&self, session_id: &str) {
        let mut tokens: Vec<CancellationToken> = (self.0.runs.lock().unwrap().values())
            .filter(|h| !h.done && h.session_id.as_deref() == Some(session_id))
            .map(|h| h.cancel.clone())
            .collect();
        tokens.extend(
            (self.0.active_compares.lock().unwrap().values())
                .filter(|c| c.session_id == session_id)
                .flat_map(|c| c.cancels.iter().cloned()),
        );
        for token in tokens {
            token.cancel();
        }
    }

    // ------------------------------------------------------------------ worktrees
    fn worktree_info(&self, session_id: &str) -> Option<WorktreeInfo> {
        self.0.store.get_doc::<WorktreeInfo>("worktree", session_id).ok().flatten()
    }
    /// Directory the tools of a session work in: its worktree, or the shared workspace.
    pub fn session_root(&self, session_id: &str) -> PathBuf {
        match self.worktree_info(session_id) {
            Some(wt) if Path::new(&wt.root).is_dir() => PathBuf::from(wt.root),
            _ => self.workspace_root(),
        }
    }
    fn session_worktree(&self, session_id: &str) -> Result<WorktreeInfo> {
        self.0.store.session(session_id)?;
        self.worktree_info(session_id).ok_or_else(|| Error::Invalid("Questa sessione non usa un worktree.".into()))
    }
    fn ensure_idle(&self, session_id: &str) -> Result<()> {
        if self.active_run(session_id).is_some() {
            return Err(Error::Invalid("Aspetta la fine del run in corso (o fermalo) prima di applicare o scartare.".into()));
        }
        Ok(())
    }
    pub fn worktree_status(&self, session_id: &str) -> Result<WorktreeStatus> {
        worktree::status(&self.session_worktree(session_id)?)
    }
    /// Applies the session changes to the user's checkout (as uncommitted changes).
    pub fn worktree_apply(&self, session_id: &str) -> Result<WorktreeStatus> {
        self.ensure_idle(session_id)?;
        let mut wt = self.session_worktree(session_id)?;
        let files = worktree::apply(&mut wt)?;
        self.0.store.put_doc("worktree", session_id, &wt)?;
        self.audit_worktree(session_id, "worktree_apply", format!("{} file applicati da {} al workspace", files.len(), wt.branch));
        worktree::status(&wt)
    }
    /// Deletes the worktree and its branch; the session continues on the shared workspace.
    pub fn worktree_discard(&self, session_id: &str) -> Result<()> {
        self.ensure_idle(session_id)?;
        let wt = self.session_worktree(session_id)?;
        worktree::remove(&wt)?;
        self.0.store.delete_doc("worktree", session_id)?;
        self.audit_worktree(session_id, "worktree_discard", format!("worktree {} e branch {} eliminati", wt.path, wt.branch));
        Ok(())
    }
    fn audit_worktree(&self, session_id: &str, action: &str, detail: String) {
        self.record_audit(&AuditEntry {
            id: new_id("aud"),
            ts: now_rfc3339(),
            run_id: None,
            actor: "user".into(),
            action: action.into(),
            tool: None,
            decision: Some("approved".into()),
            detail: format!("{detail} (sessione {session_id})"),
        });
    }
    pub fn messages(&self, session_id: &str) -> Result<Vec<ChatMessage>> {
        self.evict_expired_temporary_sessions();
        if let Some(entry) = self.0.temporary.lock().unwrap().get_mut(session_id) {
            entry.touch();
            return Ok(entry.messages.iter().map(|(_, m)| m.clone()).collect());
        }
        self.0.store.session(session_id)?; // an unknown session is not an empty conversation
        self.0.store.messages(session_id)
    }
    /// Exports a single session in portable JSON (`json`), Markdown (`md`), or plain text (`txt`).
    pub fn export_session(&self, session_id: &str, format: Option<&str>) -> Result<ChatExportFile> {
        let fmt = chat_io::ChatExportFormat::parse(format)?;
        let mut session = self.session(session_id)?;
        let redactor = self.redactor();
        session.title = redactor.apply(&session.title);
        let messages = chat_io::redact_messages(&redactor, self.messages(session_id)?);
        chat_io::export_single(&session, &messages, fmt)
    }
    /// Exports all user sessions and their ordered messages into one portable JSON file.
    /// Excludes internal proactive sessions by default; archived sessions are included only when requested.
    pub fn export_all_sessions(&self, include_archived: bool) -> Result<ChatExportFile> {
        let exported = self.0.store.exportable_sessions_with_messages(include_archived)?;
        let redactor = self.redactor();
        let items = exported
            .into_iter()
            .map(|(mut s, msgs)| {
                s.title = redactor.apply(&s.title);
                let msgs = chat_io::redact_messages(&redactor, msgs);
                (s, msgs)
            })
            .collect();
        chat_io::export_bulk(items)
    }
    /// Imports chats from portable workspace JSON, Open WebUI JSON (standard or legacy), or ChatGPT JSON.
    /// Validates JSON before writing, assigns fresh IDs, binds to the chosen or default agent, and persists
    /// all sessions + their messages in one SQLite transaction with per-session savepoints so FTS5 indexes them automatically.
    pub fn import_sessions(&self, req: &ChatImportRequest) -> Result<ChatImportReport> {
        let target_agent = self.resolve_import_agent(req.agent_id.as_deref())?;
        let batch = chat_io::parse_import_payload(&req.content)?;
        chat_io::materialize_and_persist_batch(batch, &target_agent, |items| self.0.store.import_sessions_with_messages(items))
    }
    fn resolve_import_agent(&self, requested: Option<&str>) -> Result<String> {
        if let Some(id) = requested.map(str::trim).filter(|s| !s.is_empty()) {
            match id.strip_prefix(TEAM_PREFIX) {
                Some(team_id) => {
                    self.team(team_id)?;
                    return Ok(id.to_string());
                }
                None => {
                    self.agent(id)?;
                    return Ok(id.to_string());
                }
            }
        }
        if let Some(default_id) = self.0.config.get_str("agent.default").filter(|s| !s.trim().is_empty()) {
            if self.agent(&default_id).is_ok() {
                return Ok(default_id);
            }
        }
        if self.agent("operator").is_ok() {
            return Ok("operator".into());
        }
        let first = self.agents()?.into_iter().next().ok_or_else(|| Error::Invalid("nessun agente configurato nel workspace".into()))?;
        Ok(first.id)
    }

    // ------------------------------------------------------------------ turn edit, regenerate, retry, versions
    fn is_real_user_message(m: &ChatMessage) -> bool {
        m.role == "user" && !matches!(m.name.as_deref(), Some("aiw.self_check" | "aiw.format_check" | "aiw.check" | "aiw.handoff"))
    }

    fn resolve_turn_anchor(msgs: &[(i64, ChatMessage)], message_id: &str) -> Result<usize> {
        let idx = msgs
            .iter()
            .position(|(_, m)| m.id == message_id)
            .ok_or_else(|| Error::NotFound(format!("messaggio {message_id} non trovato")))?;
        if Self::is_real_user_message(&msgs[idx].1) {
            return Ok(idx);
        }
        (0..idx)
            .rev()
            .find(|&i| Self::is_real_user_message(&msgs[i].1))
            .ok_or_else(|| Error::Invalid("nessun messaggio utente precedente per questo turno".into()))
    }

    /// Whether a run of this session has yet to save what it produced.
    pub(crate) fn is_saving_a_run(&self, session_id: &str) -> bool {
        self.0.saving_runs.lock().unwrap_or_else(|e| e.into_inner()).values().any(|s| s == session_id)
    }

    fn ensure_no_active_run(&self, session_id: &str) -> Result<()> {
        if self.active_run(session_id).is_some() || self.active_compare_for_session(session_id).is_some() {
            return Err(Error::Conflict("in questa sessione c'è già un run in corso: aspetta che finisca o fermalo".into()));
        }
        Ok(())
    }

    /// Whether the chat lives only in memory; an unknown chat is an error.
    fn known_session_is_temporary(&self, id: &str) -> Result<bool> {
        if !self.session_exists(id)? {
            return Err(Error::NotFound(format!("sessione {id} non trovata")));
        }
        Ok(self.is_temporary_session(id))
    }

    fn session_messages_with_seq(&self, session_id: &str, is_temporary: bool) -> Result<Vec<(i64, ChatMessage)>> {
        if is_temporary {
            let temp = self.0.temporary.lock().unwrap();
            let entry = temp.get(session_id).ok_or_else(|| Error::NotFound(format!("sessione {session_id} non trovata")))?;
            return Ok(entry.messages.clone());
        }
        self.0.store.messages_with_seq(session_id, 0)
    }

    fn save_session_turn_version(&self, session_id: &str, is_temporary: bool, anchor_id: &str, tail: &[ChatMessage]) -> Result<()> {
        if is_temporary {
            let mut temp = self.0.temporary.lock().unwrap();
            let entry = temp.get_mut(session_id).ok_or_else(|| Error::NotFound(format!("sessione {session_id} non trovata")))?;
            entry.save_turn_version(anchor_id, tail)?;
            return Ok(());
        }
        self.0.store.save_turn_version(session_id, anchor_id, tail)?;
        Ok(())
    }

    fn replace_session_message(&self, session_id: &str, is_temporary: bool, msg: &ChatMessage) -> Result<()> {
        if is_temporary {
            let mut temp = self.0.temporary.lock().unwrap();
            let entry = temp.get_mut(session_id).ok_or_else(|| Error::NotFound(format!("sessione {session_id} non trovata")))?;
            entry.replace_message(msg);
            return Ok(());
        }
        self.0.store.replace_message(session_id, msg)
    }

    fn remove_session_messages_from(&self, session_id: &str, is_temporary: bool, message_id: &str) -> Result<Vec<ChatMessage>> {
        if is_temporary {
            let mut temp = self.0.temporary.lock().unwrap();
            let entry = temp.get_mut(session_id).ok_or_else(|| Error::NotFound(format!("sessione {session_id} non trovata")))?;
            return Ok(entry.remove_messages_from(message_id));
        }
        self.0.store.remove_messages_from(session_id, message_id)
    }

    fn invalidate_session_compaction_from(&self, session_id: &str, is_temporary: bool, from_seq: i64) -> Result<()> {
        if is_temporary {
            let mut temp = self.0.temporary.lock().unwrap();
            let entry = temp.get_mut(session_id).ok_or_else(|| Error::NotFound(format!("sessione {session_id} non trovata")))?;
            entry.invalidate_compaction_checkpoint_from(from_seq);
            return Ok(());
        }
        self.0.store.invalidate_compaction_checkpoint_from(session_id, from_seq)
    }

    /// Saved versions of one turn (`Some(anchor)`) or of the whole chat, without their messages.
    fn session_version_metas(&self, session_id: &str, is_temporary: bool, anchor_id: Option<&str>) -> Result<Vec<store::TurnVersionMeta>> {
        if is_temporary {
            let temp = self.0.temporary.lock().unwrap();
            let entry = temp.get(session_id).ok_or_else(|| Error::NotFound(format!("sessione {session_id} non trovata")))?;
            return Ok(entry.turn_version_metas(anchor_id));
        }
        match anchor_id {
            Some(anchor) => self.0.store.turn_version_metas(session_id, anchor),
            None => self.0.store.session_turn_version_metas(session_id),
        }
    }

    fn build_turn_versions_from_metas(
        anchor_id: &str,
        live_hash: &str,
        last_created_at: Option<&str>,
        saved: &[store::TurnVersionMeta],
    ) -> aiw_core::api::TurnVersionsResponse {
        let mut versions = Vec::with_capacity(saved.len() + 1);
        let mut active_index = None;
        for (i, row) in saved.iter().enumerate() {
            let active = row.content_hash == live_hash;
            if active {
                active_index = Some(i + 1);
            }
            versions.push(aiw_core::api::TurnVersionSummary {
                id: row.id.clone(),
                index: i + 1,
                created_at: row.created_at.clone(),
                active,
            });
        }
        if active_index.is_none() {
            let idx = saved.len() + 1;
            let created_at = last_created_at.map(str::to_owned).unwrap_or_else(now_rfc3339);
            versions.push(aiw_core::api::TurnVersionSummary { id: "current".into(), index: idx, created_at, active: true });
            active_index = Some(idx);
        }
        aiw_core::api::TurnVersionsResponse {
            anchor_message_id: anchor_id.to_owned(),
            active_index: active_index.unwrap_or(1),
            total: versions.len(),
            versions,
        }
    }

    fn build_turn_versions(
        &self,
        session_id: &str,
        is_temporary: bool,
        msgs: &[(i64, ChatMessage)],
        anchor_idx: usize,
    ) -> Result<aiw_core::api::TurnVersionsResponse> {
        let anchor_id = &msgs[anchor_idx].1.id;
        let live_hash = store::turn_messages_content_hash_iter(msgs[anchor_idx..].iter().map(|(_, m)| m))?;
        let saved = self.session_version_metas(session_id, is_temporary, Some(anchor_id))?;
        let last_created_at = msgs.last().map(|(_, m)| m.created_at.as_str());
        Ok(Self::build_turn_versions_from_metas(anchor_id, &live_hash, last_created_at, &saved))
    }

    /// Snapshots the replaced tail, edits a user message in place, truncates later rows,
    /// invalidates any stale compaction checkpoint, and starts a new run without duplicating the user bubble.
    #[allow(clippy::too_many_arguments)]
    pub async fn edit_message(
        &self,
        session_id: &str,
        message_id: &str,
        content: String,
        thinking: Option<ThinkingMode>,
        web_search: Option<WebSearchMode>,
        knowledge_collections: Vec<String>,
        origin: Option<RunOrigin>,
    ) -> Result<String> {
        let is_temporary = self.known_session_is_temporary(session_id)?;
        self.ensure_no_active_run(session_id)?;
        let msgs = self.session_messages_with_seq(session_id, is_temporary)?;
        let idx = msgs
            .iter()
            .position(|(_, m)| m.id == message_id)
            .ok_or_else(|| Error::NotFound(format!("messaggio {message_id} non trovato")))?;
        if !Self::is_real_user_message(&msgs[idx].1) {
            return Err(Error::Invalid("si possono modificare solo i messaggi dell'utente".into()));
        }
        let has_attachments = msgs[idx].1.attachments.as_ref().is_some_and(|a| !a.is_empty());
        if content.trim().is_empty() && !has_attachments {
            return Err(Error::Invalid("messaggio vuoto".into()));
        }
        let tail: Vec<ChatMessage> = msgs[idx..].iter().map(|(_, m)| m.clone()).collect();
        self.save_session_turn_version(session_id, is_temporary, message_id, &tail)?;

        let (user_seq, mut updated) = msgs[idx].clone();
        updated.content = content;
        if updated.name.as_deref() == Some(BLOCKED_PROMPT_MESSAGE) {
            updated.name = None;
        }
        self.replace_session_message(session_id, is_temporary, &updated)?;
        if let Some((_, next_msg)) = msgs.get(idx + 1) {
            self.remove_session_messages_from(session_id, is_temporary, &next_msg.id)?;
        }
        self.invalidate_session_compaction_from(session_id, is_temporary, user_seq)?;
        let effective_thinking = thinking.or_else(|| self.0.turn_thinking.lock().unwrap().get(message_id).copied());
        let effective_web_search = web_search.or_else(|| self.0.turn_web_search.lock().unwrap().get(message_id).copied());
        let effective_knowledge = if knowledge_collections.iter().any(|s| !s.trim().is_empty()) {
            knowledge_collections
        } else {
            self.0.turn_knowledge.lock().unwrap().get(message_id).cloned().unwrap_or_default()
        };
        self.start_run_body(
            session_id,
            updated.content.clone(),
            updated.name.clone(),
            0,
            effective_thinking,
            effective_web_search,
            vec![],
            origin,
            None,
            None,
            effective_knowledge,
            None,
            Some((user_seq, updated)),
        )
        .await
    }

    /// Snapshots the target assistant turn, truncates from that turn's assistant output onward,
    /// invalidates any stale compaction checkpoint, and re-runs the preceding user prompt with its
    /// original attachments, thinking mode, and web search mode.
    pub async fn regenerate_message(
        &self,
        session_id: &str,
        message_id: &str,
        thinking: Option<ThinkingMode>,
        web_search: Option<WebSearchMode>,
        knowledge_collections: Vec<String>,
        origin: Option<RunOrigin>,
    ) -> Result<String> {
        let is_temporary = self.known_session_is_temporary(session_id)?;
        self.ensure_no_active_run(session_id)?;
        let msgs = self.session_messages_with_seq(session_id, is_temporary)?;
        let idx = msgs
            .iter()
            .position(|(_, m)| m.id == message_id)
            .ok_or_else(|| Error::NotFound(format!("messaggio {message_id} non trovato")))?;
        if msgs[idx].1.role != "assistant" {
            return Err(Error::Invalid("si possono rigenerare solo le risposte dell'assistente".into()));
        }
        let anchor_idx = Self::resolve_turn_anchor(&msgs, message_id)?;
        let (anchor_seq, anchor_msg) = msgs[anchor_idx].clone();
        let tail: Vec<ChatMessage> = msgs[anchor_idx..].iter().map(|(_, m)| m.clone()).collect();
        self.save_session_turn_version(session_id, is_temporary, &anchor_msg.id, &tail)?;

        if let Some((cut_seq, cut_msg)) = msgs.get(anchor_idx + 1) {
            self.remove_session_messages_from(session_id, is_temporary, &cut_msg.id)?;
            self.invalidate_session_compaction_from(session_id, is_temporary, *cut_seq)?;
        }
        let effective_thinking = thinking.or_else(|| self.0.turn_thinking.lock().unwrap().get(&anchor_msg.id).copied());
        let effective_web_search = web_search.or_else(|| self.0.turn_web_search.lock().unwrap().get(&anchor_msg.id).copied());
        let effective_knowledge = if knowledge_collections.iter().any(|s| !s.trim().is_empty()) {
            knowledge_collections
        } else {
            self.0.turn_knowledge.lock().unwrap().get(&anchor_msg.id).cloned().unwrap_or_default()
        };
        self.start_run_body(
            session_id,
            anchor_msg.content.clone(),
            anchor_msg.name.clone(),
            0,
            effective_thinking,
            effective_web_search,
            vec![],
            origin,
            None,
            None,
            effective_knowledge,
            None,
            Some((anchor_seq, anchor_msg)),
        )
        .await
    }

    /// Removes trailing `aiw.run_error` rows and incomplete assistant/tool output after the last user prompt,
    /// invalidates any stale compaction checkpoint, and restarts the last user prompt in place.
    pub async fn retry_run(
        &self,
        session_id: &str,
        thinking: Option<ThinkingMode>,
        web_search: Option<WebSearchMode>,
        knowledge_collections: Vec<String>,
        origin: Option<RunOrigin>,
    ) -> Result<String> {
        let is_temporary = self.known_session_is_temporary(session_id)?;
        self.ensure_no_active_run(session_id)?;
        let msgs = self.session_messages_with_seq(session_id, is_temporary)?;
        let anchor_idx = msgs
            .iter()
            .rposition(|(_, m)| Self::is_real_user_message(m))
            .ok_or_else(|| Error::Invalid("nessun messaggio utente da riprovare in questa sessione".into()))?;
        let (anchor_seq, mut anchor_msg) = msgs[anchor_idx].clone();
        if anchor_msg.name.as_deref() == Some(BLOCKED_PROMPT_MESSAGE) {
            anchor_msg.name = None;
            self.replace_session_message(session_id, is_temporary, &anchor_msg)?;
        }
        if let Some((cut_seq, cut_msg)) = msgs.get(anchor_idx + 1) {
            self.remove_session_messages_from(session_id, is_temporary, &cut_msg.id)?;
            self.invalidate_session_compaction_from(session_id, is_temporary, *cut_seq)?;
        }
        let effective_thinking = thinking.or_else(|| self.0.turn_thinking.lock().unwrap().get(&anchor_msg.id).copied());
        let effective_web_search = web_search.or_else(|| self.0.turn_web_search.lock().unwrap().get(&anchor_msg.id).copied());
        let effective_knowledge = if knowledge_collections.iter().any(|s| !s.trim().is_empty()) {
            knowledge_collections
        } else {
            self.0.turn_knowledge.lock().unwrap().get(&anchor_msg.id).cloned().unwrap_or_default()
        };
        self.start_run_body(
            session_id,
            anchor_msg.content.clone(),
            anchor_msg.name.clone(),
            0,
            effective_thinking,
            effective_web_search,
            vec![],
            origin,
            None,
            None,
            effective_knowledge,
            None,
            Some((anchor_seq, anchor_msg)),
        )
        .await
    }

    /// Lists saved and active versions for the turn containing `message_id`.
    pub fn message_versions(&self, session_id: &str, message_id: &str) -> Result<aiw_core::api::TurnVersionsResponse> {
        let is_temporary = self.known_session_is_temporary(session_id)?;
        let msgs = self.session_messages_with_seq(session_id, is_temporary)?;
        let anchor_idx = Self::resolve_turn_anchor(&msgs, message_id)?;
        self.build_turn_versions(session_id, is_temporary, &msgs, anchor_idx)
    }

    /// Batch map of message ID -> version metadata for turns in `session_id` that have > 1 version.
    pub fn session_versions(&self, session_id: &str) -> Result<HashMap<String, aiw_core::api::TurnVersionsResponse>> {
        let is_temporary = self.known_session_is_temporary(session_id)?;
        let metas = self.session_version_metas(session_id, is_temporary, None)?;
        if metas.is_empty() {
            return Ok(HashMap::new());
        }
        let mut by_anchor: HashMap<String, Vec<store::TurnVersionMeta>> = HashMap::new();
        for meta in metas {
            by_anchor.entry(meta.anchor_message_id.clone()).or_default().push(meta);
        }
        let msgs = self.session_messages_with_seq(session_id, is_temporary)?;
        let anchor_positions: Vec<usize> =
            msgs.iter().enumerate().filter_map(|(i, (_, m))| by_anchor.contains_key(&m.id).then_some(i)).collect();
        if anchor_positions.is_empty() {
            return Ok(HashMap::new());
        }
        let min_anchor = anchor_positions[0];
        let suffix_hashes = store::turn_suffix_hashes_from(&msgs, min_anchor)?;
        let last_created_at = msgs.last().map(|(_, m)| m.created_at.as_str());
        let mut out = HashMap::new();
        for &i in &anchor_positions {
            let anchor_id = &msgs[i].1.id;
            let saved = &by_anchor[anchor_id];
            let live_hash = &suffix_hashes[i - min_anchor];
            let info = Self::build_turn_versions_from_metas(anchor_id, live_hash, last_created_at, saved);
            if info.total <= 1 {
                continue;
            }
            out.insert(anchor_id.clone(), info.clone());
            for (_, follower) in msgs.iter().skip(i + 1) {
                if Self::is_real_user_message(follower) {
                    break;
                }
                if follower.role == "assistant" {
                    out.insert(follower.id.clone(), info.clone());
                }
            }
        }
        Ok(out)
    }

    /// Restores a previously saved turn version snapshot in place, archiving the current live tail first.
    pub fn activate_message_version(
        &self,
        session_id: &str,
        message_id: &str,
        version_id: &str,
    ) -> Result<aiw_core::api::TurnVersionsResponse> {
        let mut session = self.session(session_id)?;
        let is_temporary = session.ephemeral;
        self.ensure_no_active_run(session_id)?;
        let msgs = self.session_messages_with_seq(session_id, is_temporary)?;
        let anchor_idx = Self::resolve_turn_anchor(&msgs, message_id)?;
        let (anchor_seq, anchor_msg) = msgs[anchor_idx].clone();
        let live_tail: Vec<ChatMessage> = msgs[anchor_idx..].iter().map(|(_, m)| m.clone()).collect();
        self.save_session_turn_version(session_id, is_temporary, &anchor_msg.id, &live_tail)?;

        let row = if is_temporary {
            let temp = self.0.temporary.lock().unwrap();
            let entry = temp.get(session_id).ok_or_else(|| Error::NotFound(format!("sessione {session_id} non trovata")))?;
            entry.turn_version(&anchor_msg.id, version_id)
        } else {
            self.0.store.turn_version(session_id, &anchor_msg.id, version_id)?
        }
        .ok_or_else(|| Error::NotFound(format!("versione {version_id} non trovata")))?;
        let target_msgs: Vec<ChatMessage> = serde_json::from_str(&row.messages_json)?;
        self.remove_session_messages_from(session_id, is_temporary, &anchor_msg.id)?;
        self.invalidate_session_compaction_from(session_id, is_temporary, anchor_seq)?;
        session.updated_at = now_rfc3339();
        if is_temporary {
            let mut temp = self.0.temporary.lock().unwrap();
            let entry = temp.get_mut(session_id).ok_or_else(|| Error::NotFound(format!("sessione {session_id} non trovata")))?;
            entry.append_messages(&target_msgs);
            entry.session.updated_at = session.updated_at;
            entry.touch();
        } else {
            self.0.store.append_messages(session_id, &target_msgs)?;
            self.0.store.upsert_session(&session)?;
        }

        let updated_msgs = self.session_messages_with_seq(session_id, is_temporary)?;
        let updated_anchor = Self::resolve_turn_anchor(&updated_msgs, &anchor_msg.id)?;
        self.build_turn_versions(session_id, is_temporary, &updated_msgs, updated_anchor)
    }

    #[doc(hidden)]
    pub fn append_test_messages(&self, session_id: &str, msgs: &[ChatMessage]) {
        self.0.store.append_messages(session_id, msgs).unwrap();
    }

    #[doc(hidden)]
    pub fn insert_test_active_run(&self, session_id: &str) -> String {
        let rid = new_id("run");
        self.0.runs.lock().unwrap().insert(
            rid.clone(),
            RunHandle {
                session_id: Some(session_id.into()),
                cancel: CancellationToken::new(),
                events: vec![],
                images: vec![],
                done: false,
                persisted: false,
                origin: None,
                user_msg_seq: None,
                ephemeral: false,
            },
        );
        rid
    }

    #[doc(hidden)]
    pub fn upsert_test_compaction_checkpoint(&self, session_id: &str, up_to_seq: i64, summary: &str) {
        self.0.store.upsert_compaction_checkpoint(session_id, up_to_seq, summary).unwrap();
    }

    #[doc(hidden)]
    pub fn has_compaction_checkpoint(&self, session_id: &str) -> bool {
        self.0.store.compaction_checkpoint(session_id).unwrap().is_some()
    }

    // ------------------------------------------------------------------ feedback
    /// Rates an assistant message (1 = good, -1 = bad) with an optional note; rating the same
    /// message again replaces the previous rating.
    pub fn set_feedback(&self, session_id: &str, message_id: &str, rating: i32, note: Option<String>) -> Result<Feedback> {
        if rating != 1 && rating != -1 {
            return Err(Error::Invalid("la valutazione deve essere 1 (utile) o -1 (da migliorare)".into()));
        }
        let note = note.map(|n| n.trim().to_string()).filter(|n| !n.is_empty());
        if note.as_ref().is_some_and(|n| n.chars().count() > MAX_FEEDBACK_NOTE_CHARS) {
            return Err(Error::Invalid(format!("la nota supera i {MAX_FEEDBACK_NOTE_CHARS} caratteri")));
        }
        let msg = self
            .messages(session_id)?
            .into_iter()
            .find(|m| m.id == message_id)
            .ok_or_else(|| Error::NotFound(format!("messaggio {message_id} non trovato")))?;
        if msg.role != "assistant" {
            return Err(Error::Invalid("si possono valutare solo le risposte dell'assistente".into()));
        }
        if self.is_temporary_session(session_id) {
            let mut temp = self.0.temporary.lock().unwrap();
            let entry = temp.get_mut(session_id).ok_or_else(|| Error::NotFound(format!("sessione {session_id} non trovata")))?;
            let run_id = entry
                .runs
                .iter()
                .rev()
                .find(|r| r.started_at <= msg.created_at && r.finished_at.as_ref().is_none_or(|f| msg.created_at <= *f))
                .map(|r| r.id.clone());
            let saved = entry.upsert_feedback(Feedback {
                id: new_id("fbk"),
                session_id: session_id.into(),
                message_id: message_id.into(),
                run_id,
                rating,
                note,
                created_at: now_rfc3339(),
            });
            // Never write to SQLite, profile_rewards, or trigger reflection for temporary sessions.
            return Ok(saved);
        }
        // The run that produced the message is the one running when it was written. Run ids and
        // message times are RFC 3339 with the same precision, so strings compare as instants.
        let run_id = self
            .0
            .store
            .session_runs(session_id)?
            .into_iter()
            .rev()
            .find(|r| r.started_at <= msg.created_at && r.finished_at.as_ref().is_none_or(|f| msg.created_at <= *f))
            .map(|r| r.id);
        let saved = self.0.store.upsert_feedback(&Feedback {
            id: new_id("fbk"),
            session_id: session_id.into(),
            message_id: message_id.into(),
            run_id,
            rating,
            note,
            created_at: now_rfc3339(),
        })?;
        self.reward_from_feedback(session_id, message_id, saved.run_id.as_deref(), rating);
        if rating < 0 {
            self.maybe_reflect(session_id, saved.run_id.clone(), learning::ReflectTrigger::Feedback);
        }
        Ok(saved)
    }
    /// Removes the rating of a message (no error when there is none).
    pub fn delete_feedback(&self, session_id: &str, message_id: &str) -> Result<()> {
        if let Some(entry) = self.0.temporary.lock().unwrap().get_mut(session_id) {
            entry.delete_feedback(message_id);
            return Ok(());
        }
        self.0.store.session(session_id)?;
        self.0.store.delete_feedback(session_id, message_id)?;
        self.forget_feedback_reward(session_id, message_id);
        Ok(())
    }
    pub fn session_feedback(&self, session_id: &str) -> Result<Vec<Feedback>> {
        self.evict_expired_temporary_sessions();
        if let Some(entry) = self.0.temporary.lock().unwrap().get_mut(session_id) {
            entry.touch();
            return Ok(entry.feedback.clone());
        }
        self.0.store.session(session_id)?;
        self.0.store.session_feedback(session_id)
    }

    pub(crate) fn emit(&self, run_id: &str, ev: AgEvent) {
        let terminal = ev.is_terminal();
        let image = extract_session_image(run_id, &ev);
        let timed = TimedEvent::now(ev);
        let mut to_persist: Option<(Option<String>, bool, Vec<SeqEvent>)> = None;
        let seq = {
            let mut runs = self.0.runs.lock().unwrap();
            let h = runs.entry(run_id.to_string()).or_insert_with(|| RunHandle {
                session_id: None,
                cancel: CancellationToken::new(),
                events: vec![],
                images: vec![],
                done: false,
                persisted: false,
                origin: None,
                ephemeral: false,
                user_msg_seq: None,
            });
            let seq = h.events.len() as u64;
            h.events.push(SeqEvent { seq, event: timed.clone() });
            if let Some(img) = image {
                h.images.push(img);
            }
            if terminal {
                h.done = true;
                to_persist = Some((h.session_id.clone(), h.ephemeral, h.events.clone()));
            }
            seq
        };
        let _ = self.0.bus.send(RunEventMsg { run_id: run_id.to_string(), seq, event: timed });
        if let Some((sid, ephemeral, evs)) = to_persist {
            if ephemeral {
                // A temporary chat keeps its run events in memory only: never in SQLite.
                if let Some(sid) = sid {
                    if let Some(entry) = self.0.temporary.lock().unwrap().get_mut(&sid) {
                        entry.run_events.insert(run_id.to_string(), evs);
                        entry.touch();
                    }
                }
            } else if let Err(e) = self.0.store.save_events(run_id, &evs) {
                tracing::warn!(run_id, error = %e, "failed to persist run events before evicting run handle");
            }
            self.0.runs.lock().unwrap().remove(run_id);
        }
    }

    /// Events of a run so far (memory first, then temporary sessions, then the database for finished runs).
    pub fn run_events(&self, run_id: &str) -> Vec<SeqEvent> {
        if let Some(h) = self.0.runs.lock().unwrap().get(run_id) {
            return h.events.clone();
        }
        if let Some(evs) = self.0.temporary.lock().unwrap().run_events(run_id) {
            return evs;
        }
        self.0.store.events(run_id).unwrap_or_default()
    }
    /// Events of a run with `seq >= from_seq` and whether the run is already finished.
    /// Active runs read the unseen slice and `done` flag atomically under `self.0.runs`;
    /// temporary sessions and SQLite only hold finished runs, so they return `done = true`.
    pub fn run_events_from(&self, run_id: &str, from_seq: u64) -> (Vec<SeqEvent>, bool) {
        if let Some(h) = self.0.runs.lock().unwrap().get(run_id) {
            let start = h.events.partition_point(|e| e.seq < from_seq);
            return (h.events[start..].to_vec(), h.done);
        }
        if let Some(evs) = self.0.temporary.lock().unwrap().run_events_from(run_id, from_seq) {
            return (evs, true);
        }
        (self.0.store.events_from(run_id, from_seq).unwrap_or_default(), true)
    }
    /// The screenshots tools produced in the runs of a session, oldest first. Events come from memory
    /// or the database (so they survive a restart); the total is capped at
    /// [`MAX_SESSION_IMAGE_CHARS`] of base64, keeping the most recent images.
    pub fn session_images(&self, session_id: &str) -> Result<Vec<SessionImage>> {
        self.session_images_capped(session_id, MAX_SESSION_IMAGE_CHARS)
    }
    fn session_images_capped(&self, session_id: &str, max_chars: usize) -> Result<Vec<SessionImage>> {
        let temp_runs = self
            .0
            .temporary
            .lock()
            .unwrap()
            .get(session_id)
            .map(|entry| (entry.runs.iter().map(|r| r.id.clone()).collect::<Vec<_>>(), entry.run_events.clone()));
        if temp_runs.is_none() {
            self.0.store.session(session_id)?; // an unknown session is a 404, not "no images"
        }
        let mut out: Vec<SessionImage> = Vec::new();
        let mut total = 0usize;
        let mut seen_runs: HashSet<String> = HashSet::new();

        // Unpersisted in-memory runs first (newest first), then temporary or SQLite image events.
        let mut in_memory: Vec<(bool, String, Vec<SessionImage>)> = {
            let runs = self.0.runs.lock().unwrap();
            runs.iter()
                .filter(|(_, h)| !h.persisted && h.session_id.as_deref() == Some(session_id))
                .map(|(run_id, h)| (h.done, run_id.clone(), h.images.clone()))
                .collect()
        };
        in_memory.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.cmp(&a.1)));

        let mut capped = false;
        'mem: for (_, run_id, images) in in_memory {
            seen_runs.insert(run_id);
            for img in images.into_iter().rev() {
                if total + img.data.len() > max_chars {
                    capped = true;
                    break 'mem;
                }
                total += img.data.len();
                out.push(img);
            }
        }

        if !capped {
            if let Some((run_ids, run_events)) = temp_runs {
                'temp: for run_id in run_ids.into_iter().rev() {
                    if seen_runs.contains(&run_id) {
                        continue;
                    }
                    let Some(evs) = run_events.get(&run_id) else { continue };
                    for ev in evs.iter().rev() {
                        let Some(img) = extract_session_image(&run_id, &ev.event.event) else { continue };
                        if total + img.data.len() > max_chars {
                            break 'temp;
                        }
                        total += img.data.len();
                        out.push(img);
                    }
                }
            } else {
                for (run_id, json) in self.0.store.session_image_events(session_id)? {
                    if seen_runs.contains(&run_id) {
                        continue;
                    }
                    let Ok(ev) = serde_json::from_str::<TimedEvent>(&json) else { continue };
                    let Some(img) = extract_session_image(&run_id, &ev.event) else { continue };
                    if total + img.data.len() > max_chars {
                        break;
                    }
                    total += img.data.len();
                    out.push(img);
                }
            }
        }

        out.reverse();
        Ok(out)
    }
    /// Message of the RUN_ERROR that closed the run, when it ended in error.
    fn run_error_code(&self, run_id: &str) -> Option<String> {
        match self.run_events(run_id).last().map(|e| &e.event.event) {
            Some(AgEvent::RunError { code, .. }) => code.clone(),
            _ => None,
        }
    }
    fn run_error(&self, run_id: &str) -> Option<(String, Option<String>, Option<Value>)> {
        match self.run_events(run_id).last().map(|e| &e.event.event) {
            Some(AgEvent::RunError { message, code, params }) => Some((message.clone(), code.clone(), params.clone())),
            _ => None,
        }
    }
    fn run_error_text(&self, run_id: &str) -> Option<String> {
        self.run_error(run_id).map(|(message, _, _)| message)
    }

    /// Extracts count-only cloud escalation notices (`aiw.cloud_notice`) and privacy masking
    /// telemetry (`aiw.privacy`) from a finished run's event stream, paired with the id of the
    /// first assistant message (`TextMessageStart` / `ReasoningStart`) that followed each notice
    /// so persisted rows stay in their original turn order on reload.
    pub(crate) fn run_audit_messages(&self, run_id: &str) -> Vec<(Option<String>, ChatMessage)> {
        let events = self.run_events(run_id);
        let mut pending: Vec<ChatMessage> = Vec::new();
        let mut out: Vec<(Option<String>, ChatMessage)> = Vec::new();
        for se in &events {
            match &se.event.event {
                AgEvent::Custom { name, value } => {
                    if let Some(msg) = self.audit_message_from_custom(name, value) {
                        pending.push(msg);
                    }
                }
                AgEvent::TextMessageStart { message_id, .. } | AgEvent::ReasoningStart { message_id } => {
                    for msg in pending.drain(..) {
                        out.push((Some(message_id.clone()), msg));
                    }
                }
                _ => {}
            }
        }
        for msg in pending {
            out.push((None, msg));
        }
        out
    }

    fn audit_message_from_custom(&self, name: &str, value: &Value) -> Option<ChatMessage> {
        let obj = value.as_object()?;
        let str_field = |k: &str| obj.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
        let resolve_provider = |runtime: Option<&str>| -> Option<String> {
            if let Some(n) = str_field("provider").or_else(|| str_field("name")) {
                return Some(n.to_string());
            }
            let rt = runtime?;
            Some(self.0.runtimes.manifest(rt).map(|m| m.name).unwrap_or_else(|_| rt.to_string()))
        };
        let (msg_name, payload) = if name == router::RUNTIME_EVENT {
            if obj.get("escalated").and_then(Value::as_bool) != Some(true) {
                return None;
            }
            let runtime = str_field("runtime");
            let provider = resolve_provider(runtime)?;
            let model = str_field("model");
            let reason = str_field("escalation_reason")
                .or_else(|| {
                    obj.get("fallback")
                        .and_then(Value::as_object)
                        .and_then(|f| f.get("note"))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                })
                .or_else(|| str_field("reason"));
            let mut m = Map::new();
            m.insert("provider".into(), json!(provider));
            if let Some(rt) = runtime {
                m.insert("runtime".into(), json!(rt));
            }
            if let Some(model) = model {
                m.insert("model".into(), json!(model));
            }
            if let Some(reason) = reason {
                m.insert("reason".into(), json!(reason));
            }
            (CLOUD_NOTICE_MESSAGE, Value::Object(m))
        } else if name == aiw_agent::ESCALATION_EVENT {
            let runtime = str_field("runtime");
            let provider = resolve_provider(runtime)?;
            let model = str_field("model");
            let reason = str_field("reason");
            let mut m = Map::new();
            m.insert("provider".into(), json!(provider));
            if let Some(rt) = runtime {
                m.insert("runtime".into(), json!(rt));
            }
            if let Some(model) = model {
                m.insert("model".into(), json!(model));
            }
            if let Some(reason) = reason {
                m.insert("reason".into(), json!(reason));
            }
            (CLOUD_NOTICE_MESSAGE, Value::Object(m))
        } else if name == router::PRIVACY_EVENT {
            let count = |k: &str| obj.get(k).and_then(Value::as_u64).unwrap_or(0);
            let redacted_secrets = count("redacted_secrets");
            let masked_pii = count("masked_pii");
            let stripped_images = count("stripped_images");
            let sent_images = count("sent_images");
            if redacted_secrets == 0 && masked_pii == 0 && stripped_images == 0 && sent_images == 0 {
                return None;
            }
            let mut m = Map::new();
            m.insert("mode".into(), json!(str_field("mode").unwrap_or("mask")));
            m.insert("image_policy".into(), json!(str_field("image_policy").unwrap_or("ask")));
            m.insert("redacted_secrets".into(), json!(redacted_secrets));
            m.insert("masked_pii".into(), json!(masked_pii));
            m.insert("stripped_images".into(), json!(stripped_images));
            m.insert("sent_images".into(), json!(sent_images));
            if let Some(rt) = str_field("runtime") {
                m.insert("runtime".into(), json!(rt));
            }
            if let Some(model) = str_field("model") {
                m.insert("model".into(), json!(model));
            }
            (PRIVACY_NOTICE_MESSAGE, Value::Object(m))
        } else if name == aiw_agent::CLOUD_BUDGET_EVENT {
            let used = obj.get("used").and_then(Value::as_u64);
            let limit = obj.get("limit").and_then(Value::as_u64);
            let role = str_field("role");
            let fallback = str_field("fallback");
            let message = str_field("message");
            if (used.is_none() || limit.is_none()) && message.is_none() {
                return None;
            }
            let mut m = Map::new();
            if let Some(used) = used {
                m.insert("used".into(), json!(used));
            }
            if let Some(limit) = limit {
                m.insert("limit".into(), json!(limit));
            }
            if let Some(role) = role {
                m.insert("role".into(), json!(role));
            }
            m.insert("fallback".into(), json!(fallback.unwrap_or("local")));
            if let Some(message) = message {
                m.insert("message".into(), json!(message));
            }
            (CLOUD_BUDGET_NOTICE_MESSAGE, Value::Object(m))
        } else {
            return None;
        };
        Some(ChatMessage {
            id: new_id("msg"),
            role: "system".into(),
            content: payload.to_string(),
            reasoning: None,
            tool_calls: None,
            tool_call_id: None,
            name: Some(msg_name.into()),
            attachments: None,
            error_code: None,
            error_params: None,
            created_at: now_rfc3339(),
        })
    }
    /// The run currently in progress for a session, if any (lets clients re-attach).
    pub fn active_run(&self, session_id: &str) -> Option<String> {
        self.0.runs.lock().unwrap().iter().find(|(_, h)| !h.done && h.session_id.as_deref() == Some(session_id)).map(|(id, _)| id.clone())
    }
    pub fn run_done(&self, run_id: &str) -> bool {
        self.0.runs.lock().unwrap().get(run_id).map(|h| h.done).unwrap_or(true)
    }

    fn session_allow(&self, session_id: &str) -> Arc<Mutex<HashSet<String>>> {
        self.0.session_allow.lock().unwrap().entry(session_id.to_string()).or_default().clone()
    }

    pub(crate) fn session_approval_gate(&self, session_id: &str, tool: &str) -> Arc<tokio::sync::Mutex<()>> {
        self.0
            .session_approval_gates
            .lock()
            .unwrap()
            .entry((session_id.to_string(), tool.to_string()))
            .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
            .clone()
    }

    pub(crate) fn run_cancel_token(&self, run_id: &str) -> Option<CancellationToken> {
        if run_id.is_empty() {
            return None;
        }
        self.0.runs.lock().unwrap().get(run_id).map(|h| h.cancel.clone())
    }

    pub(crate) fn session_image_consent(&self, scope_id: &str) -> Arc<Mutex<SessionImageConsentCache>> {
        self.0.session_image_consent.lock().unwrap().entry(scope_id.to_string()).or_default().clone()
    }

    /// One line that makes the assistant answer in the language chosen in `ui.language`. With
    /// `auto` (the default) nothing is added: the generic rule "answer in the user's language" applies.
    fn language_line(&self) -> String {
        match self.0.config.get_str("ui.language").as_deref() {
            Some("it") => "Lingua scelta dall'utente: rispondi in italiano, salvo che l'utente scriva in un'altra lingua.".into(),
            Some("en") => "Language chosen by the user: reply in English, unless the user writes in another language.".into(),
            _ => String::new(),
        }
    }

    fn agents_md(&self) -> String {
        self.agents_md_in(&self.workspace_root(), false)
    }

    /// The instructions of the person: the global ones and the ones in the folder an agent works in (an agent with a
    /// folder of its own never gets the `AGENTS.md` of the shared workspace). `confined`: the folder is the one of an agent
    /// apart, where the agent itself can write: its `AGENTS.md` is read only if it is a regular file, never a link to something
    /// else (the engine reads it outside the sandbox).
    fn agents_md_in(&self, workspace: &Path, confined: bool) -> String {
        let mut out = String::new();
        let global = std::fs::read_to_string(self.0.dirs.root.join("AGENTS.md")).ok();
        let own = if confined {
            isolation::read_regular_text(workspace, "AGENTS.md", 20_000)
        } else {
            // The shared workspace: a link to a file inside it is common (`AGENTS.md -> CLAUDE.md`) and is read; one that leads out of it,
            // into a place hidden from the agents, or a file with another name elsewhere is not (see `aiw_core::confined`).
            aiw_core::confined::read_text_within(workspace, &self.shell_sandbox().hidden, &workspace.join("AGENTS.md"), 20_000)
        };
        for (label, text) in [("globali", global), ("del workspace", own)] {
            if let Some(t) = text {
                out.push_str(&format!("# Istruzioni {label} (AGENTS.md)\n{}\n\n", t.chars().take(20_000).collect::<String>()));
            }
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn build_input(
        &self,
        run_id: &str,
        thread_id: &str,
        agent: AgentProfile,
        profile: InferenceProfile,
        history: Vec<aiw_runtimes::Msg>,
        user_input: String,
        cancel: CancellationToken,
        depth: u32,
        session_allow: Arc<Mutex<HashSet<String>>>,
    ) -> RunInput {
        self.build_input_at(run_id, thread_id, agent, profile, history, user_input, cancel, depth, session_allow, None)
    }

    /// [`Engine::build_input`] with an explicit working folder (`root`) instead of the one of the session.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn build_input_at(
        &self,
        run_id: &str,
        thread_id: &str,
        mut agent: AgentProfile,
        profile: InferenceProfile,
        history: Vec<aiw_runtimes::Msg>,
        user_input: String,
        cancel: CancellationToken,
        depth: u32,
        session_allow: Arc<Mutex<HashSet<String>>>,
        root: Option<PathBuf>,
    ) -> RunInput {
        // Controlled-browser tools are strictly owner-only (see SECURITY.md): strip them and
        // prevent `*` wildcard expansion into `browser_*` for any run whose root origin is not the owner.
        if !self.run_is_owner(run_id) {
            self.strip_browser_tools(&mut agent.tools);
            self.strip_browser_tools(&mut agent.delegate_tools);
        }
        // Chat runs and their sub-agents use the session id as thread id: an isolated session
        // works in its worktree. An agent with a folder of its own works there and nowhere else, whatever the session
        // says (a folder given explicitly, as an evaluation does, comes first).
        let root_given = root.is_some();
        let ws = match root {
            Some(r) => r,
            None if agent.has_dedicated_workspace() => self.dedicated_workspace(&agent.id),
            None => self.session_root(thread_id),
        };
        // The run works in a folder of an agent apart (its own, or the one of the agent it is a sub-agent of).
        let apart = ws.starts_with(self.0.dirs.agents());
        let isolated = if apart {
            " (workspace dedicato di questo agente: gli altri agenti non lo vedono e lui non vede il workspace condiviso)".to_string()
        } else {
            self.worktree_info(thread_id).map(|wt| format!(" (git worktree isolato, branch `{}`)", wt.branch)).unwrap_or_default()
        };
        let device = self.device();
        let mut tool_ctx = ToolContext::new(run_id, ws.clone());
        tool_ctx.read_roots = vec![self.0.dirs.skills()];
        // `<workspace>/.aiw` is read-only for the agent, unless it is (or holds) the app's own data folder:
        // that one is hidden, only its skills and the attachments of the session are readable.
        let ws_aiw = ws.join(".aiw");
        let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| aiw_core::paths::normalize(p));
        let (ws_aiw_c, data_c) = (canon(&ws_aiw), canon(&self.0.dirs.root));
        if !(ws_aiw_c.starts_with(&data_c) || data_c.starts_with(&ws_aiw_c)) {
            tool_ctx.read_roots.push(ws_aiw);
        }
        tool_ctx.shell = self.shell_sandbox();
        // The folders of the person are for the agents of the shared workspace: an agent apart does not get them.
        if !apart {
            self.apply_folders(&mut tool_ctx);
        }
        // The shell reads what the sandbox does not hide: so an agent apart has the shared workspace hidden from its commands
        // too (its file tools already stop at its own folder). If the shared workspace holds the folder of the agent, that
        // folder stays reachable: it is the workspace of the run.
        if apart {
            let shared = std::fs::canonicalize(self.workspace_root()).unwrap_or_else(|_| self.workspace_root());
            if shared.parent().is_some() && !shared.starts_with(&ws) {
                tool_ctx.shell.hidden.push(shared);
            }
        }
        // The credentials of the agent, for its own run only: not a background proposal, not a channel run (text from outside),
        // not a run in a folder somebody chose (an evaluation). A sub-agent gets the ones of its parent (host.rs).
        if !root_given {
            tool_ctx.credentials = self.credential_broker(&agent.id, run_id);
        }
        // A folder that disappears (the agent was removed) is not re-created by a tool that is still working.
        if apart {
            tool_ctx.root_must_exist = true;
        }
        // Tests only: a stand-in server on loopback (a build never reaches local addresses from a tool).
        #[cfg(test)]
        if tests_isolation::private_network_allowed(&self.0.dirs.root) {
            tool_ctx.allow_private_network = true;
        }
        // An agent can close its own network, never open the one the settings closed.
        if agent.isolation.as_ref().is_some_and(|i| i.close_shell_network) {
            tool_ctx.shell.network = false;
        }
        // Files the person attached in this session: read-only, like skills.
        let attached = self.attachments_dir(thread_id);
        if attached.is_dir() {
            tool_ctx.read_roots.push(attached);
        }
        tool_ctx.sandbox = SandboxMode::parse(&agent.sandbox);
        tool_ctx.require_read_before_overwrite = true;
        tool_ctx.cancel = cancel;
        tool_ctx.checkpoint_dir = Some(self.0.dirs.checkpoints());
        tool_ctx.allow_domains =
            self.0.config.get("network.allow_domains").and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default();
        let folders_line = if apart { String::new() } else { self.folders_env_line().unwrap_or_default() };
        let env = format!(
            "# Ambiente\n- Data e ora: {}\n- Dispositivo: {} ({} {}, classe {})\n- Cartella di lavoro: {}{isolated}{folders_line}\n- Inferenza locale: runtime `{}`, modello `{}`",
            jiff::Zoned::now().strftime("%A %d %B %Y, %H:%M"),
            device.name,
            device.os,
            device.arch,
            device.tier.to_uppercase(),
            ws.display(),
            profile.runtime_id,
            profile.model
        );
        let session_id = (!thread_id.is_empty()).then_some(thread_id);
        let routing_policy = self.session_routing_policy(session_id);
        let mut subagents: Vec<(String, String)> = self
            .agents()
            .unwrap_or_default()
            .into_iter()
            // The Assistant is the agent the person talks to: as a sub-agent it would have none of its management
            // tools, so the other agents are not offered it (their `agent` and `handoff` tools stay as they were).
            .filter(|a| a.id != agent.id && a.id != defaults::ASSISTANT_ID)
            .map(|a| (a.id, a.description))
            .collect();
        if routing_policy.allows_remote() {
            subagents.extend(self.remote_subagents());
        }
        let agent_budget = agent.budget.clone().unwrap_or_default();
        let budget = Arc::new(if depth == 0 { self.run_budget(&agent_budget, None) } else { RunBudget::unlimited() });
        tool_ctx.mcp_run = Some(Arc::new(mcp_host::EngineRunMcp::new(
            self.clone(),
            run_id,
            thread_id,
            profile.clone(),
            budget.clone(),
            tool_ctx.cancel.clone(),
        )));
        let thinking = self.thinking_for(&profile, None);
        let mut system_extra = vec![env, if apart { self.agents_md_in(&ws, true) } else { self.agents_md() }, self.language_line()];
        // What the agent may call by name (a sub-agent is told by host.rs, once it knows whose credentials it uses).
        if depth == 0 {
            if let Some(line) = tool_ctx.credentials.as_ref().and_then(|b| Self::credentials_prompt(b, &agent.tools)) {
                system_extra.push(line);
            }
        }
        // Models by role: only for the run the person started, never for a sub-agent.
        let roles = if depth == 0 { self.resolve_roles(&agent, &profile, routing_policy, session_id) } else { None };
        let hybrid = if depth == 0 { self.hybrid_config(&profile, routing_policy) } else { None };
        RunInput {
            run_id: run_id.into(),
            thread_id: thread_id.into(),
            policy: Policy::new(agent.mode.clone(), self.run_rules(), aiw_tools::shell::sandbox_backend().is_some()),
            agent,
            profile,
            history,
            history_seqs: vec![],
            user_msg_seq: 0,
            user_input,
            user_extra: Default::default(),
            system_extra,
            tool_ctx,
            hooks: self.hooks(),
            compact_at: self.0.config.get_f64("context.compact_at").unwrap_or(0.8),
            depth,
            session_allow,
            subagents,
            budget,
            max_parallel_subagents: self.0.config.get("agents.max_parallel_subagents").and_then(|v| v.as_u64()).unwrap_or(3).max(1)
                as usize,
            in_team: false,
            shared: Default::default(),
            root_run: run_id.into(),
            thinking,
            web_search: None,
            roles,
            hybrid,
            knowledge_collections: None,
            response_format: None,
        }
    }

    /// The reasoning mode of a run: the override of the run, else the profile's. A model that does
    /// not have the `reasoning` capability (or is not known) gets none: nothing is sent to it.
    pub(crate) fn thinking_for(&self, profile: &aiw_core::api::InferenceProfile, over: Option<ThinkingMode>) -> Option<ThinkingMode> {
        let mode = over.or(profile.params.thinking)?;
        let models = self.0.models.read().unwrap();
        models.iter().any(|m| m.id == profile.model && m.capabilities.iter().any(|c| c == "reasoning")).then_some(mode)
    }

    /// The budget of a new top-level run: the agent's own limits, else the `agents.budget.*` settings
    /// (0 there means no limit). `cap_seconds` is a time limit that no setting can raise.
    fn run_budget(&self, own: &aiw_core::api::BudgetLimits, cap_seconds: Option<u64>) -> RunBudget {
        let setting = |key: &str| self.0.config.get(key).and_then(|v| v.as_u64()).filter(|n| *n > 0);
        RunBudget::new(
            own.max_tokens.or_else(|| setting("agents.budget.max_tokens")),
            own.max_turns.or_else(|| setting("agents.budget.max_turns").map(|n| n.min(u32::MAX as u64) as u32)),
            own.max_seconds.or_else(|| setting("agents.budget.max_seconds")).map(|s| cap_seconds.map_or(s, |c| s.min(c))).or(cap_seconds),
        )
        .with_cloud_budget(setting("routing.cloud_budget_tokens"))
    }

    /// The skills of the user (`<data>/skills`, read as they are) and those the workspace brings (`<workspace>/.aiw/skills`, which
    /// must stay inside the workspace: a link there cannot carry another file into the prompt).
    pub(crate) fn skills(&self) -> Vec<aiw_agent::Skill> {
        use aiw_agent::skills::SkillRoot;
        let ws = self.workspace_root();
        aiw_agent::skills::discover_in(&[
            SkillRoot::trusted(self.0.dirs.skills()),
            SkillRoot::confined(ws.join(".aiw").join("skills"), ws, self.shell_sandbox().hidden),
        ])
    }

    /// The skills of a run that works in the folder of an agent apart: the global ones only. Neither the ones of the shared
    /// workspace nor the ones in the agent's own folder: the engine reads a skill outside the sandbox when the agent loads it, and
    /// a folder the agent writes in could hold a link to a file of someone else.
    pub(crate) fn global_skills(&self) -> Vec<aiw_agent::Skill> {
        aiw_agent::skills::discover(&[self.0.dirs.skills()])
    }

    /// Starts an agent run in a session; events stream on the bus and via [`Engine::run_events`].
    pub async fn start_run(&self, session_id: &str, input: String) -> Result<String> {
        self.start_run_with(session_id, input, None).await
    }

    /// `kind: Some("a2ui.action")` marks the user turn as an A2UI action sent by a surface.
    pub async fn start_run_with(&self, session_id: &str, input: String, kind: Option<&str>) -> Result<String> {
        self.start_run_opts(session_id, input, kind, None).await
    }

    /// [`Engine::start_run_with`] with the reasoning of this run: `thinking` wins over the one of
    /// the profile (the "Ragionamento" selector of the chat). `None` keeps the profile's.
    pub async fn start_run_opts(
        &self,
        session_id: &str,
        input: String,
        kind: Option<&str>,
        thinking: Option<ThinkingMode>,
    ) -> Result<String> {
        self.start_run_attach(session_id, input, kind, thinking, vec![]).await
    }

    /// [`Engine::start_run_opts`] with files attached to the message (`data` is base64). The text
    /// may be empty when there is at least one file. The limits are checked here: a message over
    /// them is refused whole.
    pub async fn start_run_attach(
        &self,
        session_id: &str,
        input: String,
        kind: Option<&str>,
        thinking: Option<ThinkingMode>,
        uploads: Vec<aiw_core::api::AttachmentUpload>,
    ) -> Result<String> {
        self.start_run_from(session_id, input, kind, thinking, None, uploads, None).await
    }

    /// [`Engine::start_run_attach`] for a run a person asked for through the server: `origin` says
    /// who they are and what their client can show. `None` is a run without an origin (what
    /// [`Engine::start_run_attach`] does): the management tools do nothing in it.
    #[allow(clippy::too_many_arguments)]
    pub async fn start_run_from(
        &self,
        session_id: &str,
        input: String,
        kind: Option<&str>,
        thinking: Option<ThinkingMode>,
        web_search: Option<WebSearchMode>,
        uploads: Vec<aiw_core::api::AttachmentUpload>,
        origin: Option<RunOrigin>,
    ) -> Result<String> {
        self.start_run_scoped(session_id, input, kind, thinking, web_search, uploads, origin, vec![]).await
    }

    /// [`Engine::start_run_from`] with an optional per-turn allowlist of knowledge collection IDs.
    /// An empty list applies no per-turn narrowing.
    #[allow(clippy::too_many_arguments)]
    pub async fn start_run_scoped(
        &self,
        session_id: &str,
        input: String,
        kind: Option<&str>,
        thinking: Option<ThinkingMode>,
        web_search: Option<WebSearchMode>,
        uploads: Vec<aiw_core::api::AttachmentUpload>,
        origin: Option<RunOrigin>,
        knowledge_collections: Vec<String>,
    ) -> Result<String> {
        self.start_run_ctx_scoped(session_id, input, kind, thinking, web_search, uploads, origin, None, knowledge_collections, None).await
    }

    /// [`Engine::start_run_from`] with what the client application says about itself for this run
    /// only (`app_context`, a ready-made section of text: the AG-UI `context` and `state`). It goes to
    /// the model in the system prompt, as data and not as instructions, and is not part of the session history.
    #[allow(clippy::too_many_arguments)]
    pub async fn start_run_ctx(
        &self,
        session_id: &str,
        input: String,
        kind: Option<&str>,
        thinking: Option<ThinkingMode>,
        web_search: Option<WebSearchMode>,
        uploads: Vec<aiw_core::api::AttachmentUpload>,
        origin: Option<RunOrigin>,
        app_context: Option<String>,
    ) -> Result<String> {
        self.start_run_ctx_scoped(session_id, input, kind, thinking, web_search, uploads, origin, app_context, vec![], None).await
    }

    /// [`Engine::start_run_ctx`] with optional per-turn knowledge collection scoping and per-run overrides
    /// (`inference_overrides` and `system_prompt`) that take precedence over session overrides, which in turn
    /// take precedence over profile and agent defaults.
    #[allow(clippy::too_many_arguments)]
    pub async fn start_run_with_overrides(
        &self,
        session_id: &str,
        input: String,
        kind: Option<&str>,
        thinking: Option<ThinkingMode>,
        web_search: Option<WebSearchMode>,
        uploads: Vec<aiw_core::api::AttachmentUpload>,
        origin: Option<RunOrigin>,
        app_context: Option<String>,
        knowledge_collections: Vec<String>,
        run_overrides: Option<aiw_core::api::RunOverrides>,
    ) -> Result<String> {
        self.start_run_ctx_scoped(
            session_id,
            input,
            kind,
            thinking,
            web_search,
            uploads,
            origin,
            app_context,
            knowledge_collections,
            run_overrides,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn start_run_ctx_scoped(
        &self,
        session_id: &str,
        input: String,
        kind: Option<&str>,
        thinking: Option<ThinkingMode>,
        web_search: Option<WebSearchMode>,
        uploads: Vec<aiw_core::api::AttachmentUpload>,
        origin: Option<RunOrigin>,
        app_context: Option<String>,
        knowledge_collections: Vec<String>,
        run_overrides: Option<aiw_core::api::RunOverrides>,
    ) -> Result<String> {
        if input.trim().is_empty() && uploads.is_empty() {
            return Err(Error::Invalid("messaggio vuoto".into()));
        }
        if let Some(ov) = &run_overrides {
            ov.validate().map_err(Error::Invalid)?;
        }
        let files = if uploads.is_empty() {
            Vec::new()
        } else {
            tokio::task::spawn_blocking(move || attachments::prepare(uploads)).await.map_err(Error::other)??
        };
        let name = match kind {
            None | Some("") => None,
            Some(aiw_agent::a2ui::ACTION_NAME) => {
                if !input.starts_with(aiw_agent::a2ui::ACTION_PREFIX) {
                    return Err(Error::Invalid(format!("un'azione A2UI deve iniziare con {}", aiw_agent::a2ui::ACTION_PREFIX)));
                }
                Some(aiw_agent::a2ui::ACTION_NAME.to_string())
            }
            Some(other) => return Err(Error::Invalid(format!("tipo di messaggio non valido: {other}"))),
        };
        self.start_run_inner(
            session_id,
            input,
            name,
            0,
            thinking,
            web_search,
            files,
            origin,
            app_context,
            None,
            knowledge_collections,
            run_overrides,
        )
        .await
    }

    /// Most handoffs one user message can chain before the conversation stops with a note.
    const MAX_HANDOFFS: u32 = 3;

    /// Starts a run; `hops` is how many handoffs led to it (0 for a run the user asked for). Boxed:
    /// a handoff starts the next run from inside the task of the previous one.
    #[allow(clippy::too_many_arguments)]
    fn start_run_inner<'a>(
        &'a self,
        session_id: &'a str,
        input: String,
        name: Option<String>,
        hops: u32,
        thinking: Option<ThinkingMode>,
        web_search: Option<WebSearchMode>,
        files: Vec<attachments::Prepared>,
        origin: Option<RunOrigin>,
        app_context: Option<String>,
        task: Option<bgtasks::Seed>,
        knowledge_collections: Vec<String>,
        run_overrides: Option<aiw_core::api::RunOverrides>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<String>> + Send + 'a>> {
        Box::pin(self.start_run_body(
            session_id,
            input,
            name,
            hops,
            thinking,
            web_search,
            files,
            origin,
            app_context,
            task,
            knowledge_collections,
            run_overrides,
            None,
        ))
    }

    #[allow(clippy::too_many_arguments)]
    async fn start_run_body(
        &self,
        session_id: &str,
        input: String,
        name: Option<String>,
        hops: u32,
        thinking: Option<ThinkingMode>,
        web_search: Option<WebSearchMode>,
        files: Vec<attachments::Prepared>,
        origin: Option<RunOrigin>,
        app_context: Option<String>,
        task: Option<bgtasks::Seed>,
        knowledge_collections: Vec<String>,
        run_overrides: Option<aiw_core::api::RunOverrides>,
        existing_user_msg: Option<(i64, ChatMessage)>,
    ) -> Result<String> {
        let mut session = self.session(session_id)?;
        let is_temporary = session.ephemeral;
        // 404 is reserved for the session itself: a session whose agent, profile or runtime was
        // removed meanwhile is a conflict the user can fix (the UI must not treat it as deleted).
        let gone = |what: &str, e: Error| match e {
            Error::NotFound(m) => Error::Conflict(format!("{m}: {what} di questa sessione non esiste più, scegline un altro in Agenti")),
            other => other,
        };
        let (mut agent, team) = self.session_agent(&session.agent_id).map_err(|e| gone("l'agente o il team", e))?;
        if let Some(m) = session.mode.clone() {
            agent.mode = m;
        }
        // A workspace-tightened `policy.mode` (`.aiw/config.json`) caps every run: neither an
        // agent default nor a stored session override can loosen past it.
        if let Some(ws_ceiling) = self.0.config.workspace_policy_mode_ceiling() {
            if host::mode_rank(&agent.mode) > host::mode_rank(&ws_ceiling) {
                agent.mode = ws_ceiling;
            }
        }
        // Apply system prompt override precedence: RunBody > Session > AgentProfile.
        if let Some(sp) = session.system_prompt.as_deref().filter(|s| !s.trim().is_empty()) {
            agent.system_prompt = sp.to_string();
        }
        if let Some(sp) = run_overrides.as_ref().and_then(|o| o.system_prompt.as_deref()).filter(|s| !s.trim().is_empty()) {
            agent.system_prompt = sp.to_string();
        }
        // A background task works while nobody is watching: never freer than «ask» (nothing that writes or acts without a
        // confirmation), and with what is left of the task's own limits as the budget of this run.
        if let Some(seed) = &task {
            if host::mode_rank(&agent.mode) > host::mode_rank("ask") {
                agent.mode = "ask".into();
            }
            agent.budget = Some(seed.remaining.clone());
        }
        // The router (top-level runs of agents with candidate profiles) may replace the agent's own profile.
        // A team session keeps the profile of its own agent: its members run with theirs.
        let routed = if team.is_none() { self.route_profile(&agent) } else { None };
        // A profile whose runtime is `auto` is resolved now, by the runtime router; `route_plan` keeps the
        // alternatives for the fallback.
        // A model chosen for this conversation from the chat wins over the agent's profile and the router.
        let chosen = if team.is_none() { session.profile.clone() } else { None };
        let run_id = new_id("run");
        let cancel = CancellationToken::new();
        let saving_guard;
        {
            // Check and insert under the same lock: two runs on one session would interleave
            // their messages without seeing each other. If the active run is paused on an open
            // interactive prompt (`ask_user` or `aiw_secret_request`), decline the prompt and
            // supersede the paused run cleanly instead of returning a 409 conflict.
            let superseded = {
                let runs = self.0.runs.lock().unwrap();
                runs.iter()
                    .find(|(_, h)| !h.done && h.session_id.as_deref() == Some(session_id))
                    .map(|(id, h)| (id.clone(), h.cancel.clone()))
            };
            if existing_user_msg.is_none() {
                if let Some((prev_id, prev_cancel)) = superseded {
                    if self.has_open_interaction(&prev_id) {
                        self.decline_interactions_for_run(&prev_id);
                        prev_cancel.cancel();
                        for _ in 0..200 {
                            let done = self.0.runs.lock().unwrap().get(&prev_id).is_none_or(|h| h.done);
                            if done {
                                break;
                            }
                            tokio::time::sleep(Duration::from_millis(10)).await;
                        }
                    }
                }
            }
            let mut runs = self.0.runs.lock().unwrap();
            if runs.values().any(|h| !h.done && h.session_id.as_deref() == Some(session_id))
                || self.0.active_compares.lock().unwrap().values().any(|c| c.session_id == session_id)
            {
                return Err(Error::Conflict("in questa sessione c'è già un run in corso: aspetta che finisca o fermalo".into()));
            }
            runs.insert(
                run_id.clone(),
                RunHandle {
                    session_id: Some(session_id.into()),
                    cancel: cancel.clone(),
                    events: vec![],
                    images: vec![],
                    done: false,
                    persisted: false,
                    origin,
                    ephemeral: is_temporary,
                    user_msg_seq: None,
                },
            );
            // Together with the handle, so that a resolution never finds the run gone and its answer not yet saved.
            saving_guard = SavingGuard::new(self.clone(), run_id.clone(), session_id);
        }
        let run_guard = RunCleanupGuard::new(self.clone(), run_id.clone());
        // Load the post-compaction history snapshot under the active session run lock so both
        // runtime selection (`require_vision`) and history replay inspect the exact same window.
        let (checkpoint, mut stored_after) = if is_temporary {
            let temp = self.0.temporary.lock().unwrap();
            let entry = temp.get(session_id).ok_or_else(|| Error::NotFound(format!("sessione {session_id} non trovata")))?;
            let cp = entry.compaction.clone();
            let after_seq = cp.as_ref().map_or(0, |c| c.up_to_seq);
            let msgs = entry.messages_after_seq(after_seq);
            (cp, msgs)
        } else {
            let cp = self.0.store.compaction_checkpoint(session_id)?;
            let after_seq = cp.as_ref().map_or(0, |c| c.up_to_seq);
            let msgs = self.0.store.messages_with_seq(session_id, after_seq)?;
            (cp, msgs)
        };
        if let Some((existing_seq, _)) = &existing_user_msg {
            stored_after.retain(|(s, _)| *s < *existing_seq);
        }
        let require_vision = files.iter().any(|f| f.kind == aiw_core::api::AttachmentKind::Image)
            || existing_user_msg.as_ref().is_some_and(|(_, m)| attachments::has_image(m))
            || attachments::history_has_replayable_images(&stored_after);
        let (mut profile, route_plan) = match (&chosen, &routed) {
            (Some(id), _) => {
                self.profile_routed_for_session_with_vision(id, Some(session_id), require_vision).map_err(|e| gone("il profilo", e))?
            }
            (None, Some((p, _))) => {
                self.profile_routed_for_session_with_vision(&p.id, Some(session_id), require_vision).map_err(|e| gone("il profilo", e))?
            }
            (None, None) => self
                .profile_routed_for_session_with_vision(&agent.inference_profile, Some(session_id), require_vision)
                .map_err(|e| gone("il profilo", e))?,
        };
        // Apply inference parameter override precedence: RunBody > Session > AgentProfile > InferenceProfile.
        let mut effective_response_format = None;
        if let Some(agent_ov) = &agent.inference_overrides {
            agent_ov.apply_to(&mut profile.params);
            effective_response_format = agent_ov.response_format.clone();
        }
        if let Some(sess_ov) = session.inference_overrides.as_ref() {
            sess_ov.apply_to(&mut profile.params);
            if sess_ov.response_format.is_some() {
                effective_response_format = sess_ov.response_format.clone();
            }
        }
        if let Some(run_ov) = run_overrides.as_ref().and_then(|o| o.inference_overrides.as_ref()) {
            run_ov.apply_to(&mut profile.params);
            if run_ov.response_format.is_some() {
                effective_response_format = run_ov.response_format.clone();
            }
        }
        let manifest = self.0.runtimes.manifest(&profile.runtime_id).map_err(|e| gone("il runtime", e))?;
        if profile.model.is_empty() && manifest.launch.as_ref().map(|l| l.requires_model).unwrap_or(false) {
            return Err(Error::Invalid(format!(
                "Il profilo \"{}\" non ha un modello: scaricane uno da Modelli e selezionalo in Agenti → Profili.",
                profile.name
            )));
        }
        // Only a model+runtime pair known not to see images loses them — unless hybrid cloud vision
        // escalation is enabled for this session, in which case `runner.rs` needs the image parts
        // to escalate the turn to `vision_profile`.
        let routing_policy = self.session_routing_policy(Some(session_id));
        let hybrid_vision =
            self.hybrid_config(&profile, routing_policy).is_some_and(|h| h.allows_role("vision") && h.vision_profile.is_some());
        let vision = self.vision_support(&profile).unwrap_or(true) || hybrid_vision;
        // The files are written now that the run is registered (a second run on the session is
        // refused above, and the registration keeps it out while a PDF is read); the guard drops the
        // handle again if this fails.
        let (attached, attached_files) = if let Some((_, ref existing)) = existing_user_msg {
            let attached = existing.attachments.clone().unwrap_or_default();
            let attached_files = if attached.is_empty() {
                Vec::new()
            } else if is_temporary {
                self.load_attachment_files(session_id, &attached, vision)
            } else {
                let eng = self.clone();
                let sid = session_id.to_string();
                let atts = attached.clone();
                tokio::task::spawn_blocking(move || eng.load_attachment_files(&sid, &atts, vision)).await.map_err(Error::other)?
            };
            (attached, attached_files)
        } else {
            self.save_attachments(session_id, files, vision).await?
        };
        if is_temporary {
            let mut temp = self.0.temporary.lock().unwrap();
            let entry = temp.get_mut(session_id).ok_or_else(|| Error::NotFound(format!("sessione {session_id} non trovata")))?;
            entry.start_run(&run_id);
        } else {
            self.0.store.start_run(&run_id, Some(session_id))?;
        }
        if let Some((p, choice)) = &routed {
            if !is_temporary {
                self.remember_route(&run_id, &agent.id, &p.id);
            }
            self.emit(
                &run_id,
                AgEvent::Custom { name: "aiw.route".into(), value: json!({"profile": choice.profile, "reason": choice.reason}) },
            );
        }
        if let Some(plan) = &route_plan {
            self.emit(&run_id, AgEvent::Custom { name: router::RUNTIME_EVENT.into(), value: router::runtime_event(plan, None) });
        }
        let (mut history, mut history_seqs) = (Vec::new(), Vec::new());
        if let Some(cp) = &checkpoint {
            let [sum_user, sum_asst] = aiw_agent::summary_history_msgs(&cp.summary);
            history.push(sum_user);
            history_seqs.push(cp.up_to_seq);
            history.push(sum_asst);
            history_seqs.push(cp.up_to_seq);
        }
        let (recent_msgs, recent_seqs, history_vision_blocked) =
            self.history_with_attachments_seqs(session_id, stored_after, vision).await?;
        history.extend(recent_msgs);
        history_seqs.extend(recent_seqs);
        let (user_msg, user_msg_seq) = if let Some((seq, msg)) = existing_user_msg {
            (msg, seq)
        } else {
            let msg = ChatMessage {
                id: new_id("msg"),
                role: "user".into(),
                content: input.clone(),
                reasoning: None,
                tool_calls: None,
                tool_call_id: None,
                name,
                attachments: (!attached.is_empty()).then(|| attached.clone()),
                error_code: None,
                error_params: None,
                created_at: now_rfc3339(),
            };
            let seq = if is_temporary {
                let mut temp = self.0.temporary.lock().unwrap();
                let entry = temp.get_mut(session_id).ok_or_else(|| Error::NotFound(format!("sessione {session_id} non trovata")))?;
                entry.append_messages(std::slice::from_ref(&msg));
                entry.max_message_seq()
            } else {
                self.0.store.append_messages(session_id, std::slice::from_ref(&msg))?;
                self.0.store.max_message_seq(session_id)?
            };
            (msg, seq)
        };
        if let Some(t) = thinking {
            self.0.turn_thinking.lock().unwrap().insert(user_msg.id.clone(), t);
        }
        if let Some(ws) = web_search {
            self.0.turn_web_search.lock().unwrap().insert(user_msg.id.clone(), ws);
        }
        if let Some(h) = self.0.runs.lock().unwrap().get_mut(&run_id) {
            h.user_msg_seq = Some(user_msg_seq);
        }
        if session.title == "Nuova sessione" && user_msg.name.is_none() {
            session.title = match attached.first() {
                Some(first) if input.trim().is_empty() => session_title(&first.name),
                _ => session_title(&input),
            };
        }
        session.updated_at = now_rfc3339();
        session.last_status = Some("running".into());
        if is_temporary {
            let mut temp = self.0.temporary.lock().unwrap();
            let entry = temp.get_mut(session_id).ok_or_else(|| Error::NotFound(format!("sessione {session_id} non trovata")))?;
            entry.session.title = session.title.clone();
            entry.session.updated_at = session.updated_at.clone();
            entry.session.last_status = session.last_status.clone();
        } else {
            self.0.store.upsert_session(&session)?;
        }
        let mode = self.thinking_for(&profile, thinking);
        // «Consenti per la sessione» never covers a background task: nobody is watching, so each action is confirmed on its
        // own, and what was allowed in the chat of the same session does not carry over either.
        let allow = if task.is_some() { Default::default() } else { self.session_allow(session_id) };
        let mut run_input = self.build_input(&run_id, session_id, agent, profile, history, input, cancel, 0, allow);
        run_input.history_seqs = history_seqs;
        run_input.user_msg_seq = user_msg_seq;
        run_input.thinking = mode;
        run_input.web_search = self.effective_web_search(Some(session_id), web_search);
        run_input.response_format = effective_response_format;
        let turn_knowledge: Vec<String> = {
            let mut seen = HashSet::new();
            knowledge_collections
                .iter()
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .filter(|s| seen.insert(*s))
                .map(str::to_string)
                .collect()
        };
        if !turn_knowledge.is_empty() {
            self.0.turn_knowledge.lock().unwrap().insert(user_msg.id.clone(), turn_knowledge.clone());
            run_input.knowledge_collections = Some(turn_knowledge);
        }
        let task_ctx = task.as_ref().map(|seed| seed.context(run_input.budget.clone()));
        let mut current_vision_blocked = false;
        if !attached_files.is_empty() {
            let (extra, vision_blocked) = attachments::user_extra(&attached_files, vision);
            run_input.user_extra = extra;
            current_vision_blocked = vision_blocked;
        }
        if history_vision_blocked || current_vision_blocked {
            self.emit(
                &run_id,
                AgEvent::Custom { name: attachments::ATTACHMENTS_EVENT.into(), value: json!({"warning": attachments::NO_VISION_WARNING}) },
            );
        }
        // A proactive run cannot be talked into more than reading: only `deny` rules survive (an `allow` rule
        // would lift plan mode) and nobody is there to answer a confirmation.
        let proactive_run = session.agent_id.starts_with(proactive::PROACTIVE_PREFIX);
        // A run started by a message from outside is read-only in the same way (nobody is asked), unless the
        // channel is in `ask` mode: then the normal rules apply but never freer than «ask», and every
        // confirmation is asked in the app and in the channel, where it expires.
        let channel_kind = channels::agent_kind(&session.agent_id).map(|(k, _)| k);
        let read_only_run = proactive_run || channel_kind == Some(channels::RunKind::ReadOnly);
        if read_only_run {
            run_input.policy.mode = "plan".into();
            run_input.policy.retain_rules(|r| r.action == "deny");
        }
        if channel_kind == Some(channels::RunKind::Ask) && host::mode_rank(&run_input.policy.mode) > host::mode_rank("ask") {
            run_input.policy.mode = "ask".into();
        }
        // What the assistant remembers: pinned notes and the ones that match this message.
        // Temporary chats are strictly isolated from persisted memory (no recall, no `memory_touch` writes).
        if !is_temporary {
            let memory = self.memory_prompt(&run_input.agent.id, &run_input.user_input).await;
            run_input.system_extra.extend(memory);
        }
        // Which document collections exist (the passages themselves are found with `kb_search`, never injected).
        run_input.system_extra.extend(self.kb_prompt_scoped(&run_input.agent, run_input.knowledge_collections.as_deref()));
        // What the client application said about itself (AG-UI `context` and `state`): data for this run only.
        run_input.system_extra.extend(app_context.filter(|c| !c.trim().is_empty()));
        if let Some(team) = &team {
            self.apply_team(&mut run_input, team);
        }
        let engine = self.clone();
        let rid = run_id.clone();
        let (from_name, from_mode) = (run_input.agent.name.clone(), run_input.policy.mode.clone());
        tokio::spawn(async move {
            let run_guard = run_guard;
            let host = EngineHost::new(engine.clone(), Some(session.id.clone()), None).with_route(rid.clone(), route_plan);
            let host = if read_only_run { host.denying_approvals() } else { host };
            let host = match &task_ctx {
                Some(ctx) => host.with_task(ctx.clone()),
                None => host,
            };
            let host = Arc::new(if channel_kind == Some(channels::RunKind::Ask) {
                host.with_approval_timeout(channels::APPROVAL_WAIT)
            } else {
                host
            });
            // What the run produced is stored whatever its outcome: when it was cancelled or failed
            // its files were still written and its commands run, and the next turn must know.
            // (`new_messages[0]` is the user message, stored above.)
            let (out, res) = match team {
                Some(team) if aiw_agent::team::is_scripted(&team.strategy) => {
                    aiw_agent::team::run_team_partial(run_input, team, host).await
                }
                _ => AgentRunner::run_partial(run_input, host).await,
            };
            let status = match &res {
                Ok(()) => "succeeded",
                Err(Error::Cancelled) => "cancelled",
                Err(_) => "failed",
            };
            if let Err(e) = &res {
                if !engine.run_done(&rid) {
                    let (code, params) = match e {
                        Error::Cancelled => (Some("cancelled".into()), None),
                        _ => (None, None),
                    };
                    engine.emit(&rid, AgEvent::RunError { message: e.to_string(), code, params });
                }
            }
            // Ensure the run handle is removed even if the runner returned without emitting a
            // terminal event, before post-run hooks or handoffs start a follow-up run.
            drop(run_guard);
            // A task's run has written its messages to the session at every step already: only the rest is left.
            let already = task_ctx.as_ref().map_or(0, |c| c.saved.load(std::sync::atomic::Ordering::SeqCst));
            let stored_raw: Vec<ChatMessage> = out.new_messages.get(1 + already..).unwrap_or(&[]).to_vec();
            let mut stored = splice_audit_messages(stored_raw, engine.run_audit_messages(&rid));
            // A prompt refused by a UserPromptSubmit hook stays visible in the chat but must never
            // reach the model on a later turn.
            if engine.run_error_code(&rid).as_deref() == Some("hook_blocked") {
                let blocked = ChatMessage { name: Some(BLOCKED_PROMPT_MESSAGE.into()), ..user_msg.clone() };
                if is_temporary {
                    if let Some(entry) = engine.0.temporary.lock().unwrap().get_mut(&session.id) {
                        entry.replace_message(&blocked);
                    }
                } else {
                    let _ = engine.0.store.replace_message(&session.id, &blocked);
                }
            }
            // A run that ended in error leaves it in the history, so that the chat shows the same
            // thing after a reload as it showed live (RUN_ERROR).
            stored.extend(engine.run_error(&rid).map(|(text, error_code, error_params)| ChatMessage {
                id: new_id("msg"),
                role: "system".into(),
                content: text,
                reasoning: None,
                tool_calls: None,
                tool_call_id: None,
                name: Some(RUN_ERROR_MESSAGE.into()),
                attachments: None,
                error_code,
                error_params,
                created_at: now_rfc3339(),
            }));
            if is_temporary {
                if let Some(entry) = engine.0.temporary.lock().unwrap().get_mut(&session.id) {
                    entry.append_messages(&stored);
                    if let Some(cp) = &out.compaction {
                        if cp.up_to_seq > 0 && !cp.summary.trim().is_empty() {
                            entry.upsert_compaction(cp.up_to_seq, &cp.summary);
                        }
                    }
                    entry.finish_run(&rid, status);
                    entry.session.last_status = Some(status.into());
                    entry.session.updated_at = now_rfc3339();
                }
            } else {
                let _ = engine.0.store.append_messages(&session.id, &stored);
                if let Some(cp) = &out.compaction {
                    if cp.up_to_seq > 0 && !cp.summary.trim().is_empty() {
                        let _ = engine.0.store.upsert_compaction_checkpoint(&session.id, cp.up_to_seq, &cp.summary);
                    }
                }
                let _ = engine.0.store.finish_run(&rid, status);
                let should_update_topic = if let Ok(mut s) = engine.0.store.session(&session.id) {
                    s.last_status = Some(status.into());
                    s.updated_at = now_rfc3339();
                    let _ = engine.0.store.upsert_session(&s);
                    s.kind == "user" && status == "succeeded"
                } else {
                    false
                };
                // Run topic classification before rolling summary and cached thread embedding work
                // inside one background task so there is no post-turn write race on session metadata.
                let bg_engine = engine.clone();
                let bg_sid = session.id.clone();
                tokio::spawn(async move {
                    if should_update_topic {
                        bg_engine.update_session_topic_bg(&bg_sid);
                    }
                    bg_engine.update_session_summary_bg(&bg_sid).await;
                });
                let out_of_budget = engine
                    .run_events(&rid)
                    .iter()
                    .any(|e| matches!(&e.event.event, AgEvent::Custom { name, .. } if name == "aiw.budget_exceeded"));
                if status == "failed" || out_of_budget {
                    engine.maybe_reflect(&session.id, Some(rid.clone()), learning::ReflectTrigger::Failure);
                }
            }
            drop(saving_guard);
            if let Some(ctx) = &task_ctx {
                // A task goes on, pauses or ends here; it does not follow a handoff (the next agent would run outside it).
                let ended = match &res {
                    Ok(()) => bgtasks::SegmentEnd::Done(out.ended),
                    Err(Error::Cancelled) => bgtasks::SegmentEnd::Cancelled,
                    Err(e) => bgtasks::SegmentEnd::Failed(e.to_string()),
                };
                engine.task_segment_ended(ctx, ended, &out.final_text).await;
            } else if let (Ok(()), Some((to, summary))) = (&res, out.handoff) {
                engine.continue_handoff(&session.id, &from_name, &from_mode, &to, &summary, hops, thinking, web_search).await;
            } else if status == "succeeded" {
                engine.drain_next_queued_message(&session.id).await;
            }
        });
        Ok(run_id)
    }

    // ------------------------------------------------------------------ session message queue

    /// Lists queued follow-up messages for a session in FIFO order.
    pub fn list_queued_messages(&self, session_id: &str) -> Result<Vec<aiw_core::api::QueuedMessage>> {
        self.evict_expired_temporary_sessions();
        if let Some(entry) = self.0.temporary.lock().unwrap().get(session_id) {
            return Ok(entry.list_queued_messages().into_iter().map(|m| m.to_public()).collect());
        }
        if !self.session_exists(session_id)? {
            return Err(Error::NotFound(format!("sessione {session_id} non trovata")));
        }
        Ok(self.0.store.list_queued_messages(session_id)?.into_iter().map(|m| m.to_public()).collect())
    }

    /// Validates attachments for a queued message using the same limits as normal runs
    /// (`MAX_ATTACHMENTS_PER_MESSAGE`, `MAX_ATTACHMENT_BYTES`, `MAX_ATTACHMENTS_TOTAL_BYTES`).
    async fn validate_queued_attachments(
        uploads: Vec<aiw_core::api::AttachmentUpload>,
    ) -> Result<(Vec<aiw_core::api::AttachmentUpload>, Vec<aiw_core::api::QueuedAttachmentMeta>)> {
        if uploads.is_empty() {
            return Ok((Vec::new(), Vec::new()));
        }
        let cloned = uploads.clone();
        let prepared = tokio::task::spawn_blocking(move || attachments::prepare(cloned)).await.map_err(Error::other)??;
        let metas = prepared
            .into_iter()
            .map(|p| aiw_core::api::QueuedAttachmentMeta { name: p.name, mime: p.mime, size: p.bytes.len() as u64 })
            .collect();
        Ok((uploads, metas))
    }

    /// Appends a follow-up message to the session's FIFO queue.
    pub async fn enqueue_message(&self, session_id: &str, req: EnqueueMessageInput) -> Result<aiw_core::api::QueuedMessage> {
        self.evict_expired_temporary_sessions();
        if req.input.trim().is_empty() && req.uploads.is_empty() {
            return Err(Error::Invalid("messaggio vuoto".into()));
        }
        if self.0.active_compares.lock().unwrap().values().any(|c| c.session_id == session_id) {
            return Err(Error::Conflict("non puoi accodare messaggi durante un confronto tra modelli".into()));
        }
        let is_temporary = self.is_temporary_session(session_id);
        if !is_temporary && !self.session_exists(session_id)? {
            return Err(Error::NotFound(format!("sessione {session_id} non trovata")));
        }
        let (attachments, attachment_metas) = Self::validate_queued_attachments(req.uploads).await?;
        let now = now_rfc3339();
        let record = store::StoredQueuedMessage {
            id: new_id("qmsg"),
            session_id: session_id.to_string(),
            seq: 0,
            input: req.input,
            attachments,
            attachment_metas,
            knowledge_collections: req.knowledge_collections,
            thinking: req.thinking,
            web_search: req.web_search,
            origin_owner: req.origin.is_some_and(|o| o.owner),
            created_at: now.clone(),
            updated_at: now,
        };
        let saved = if is_temporary {
            let mut temp = self.0.temporary.lock().unwrap();
            let entry = temp.get_mut(session_id).ok_or_else(|| Error::NotFound(format!("sessione {session_id} non trovata")))?;
            entry.enqueue_message(record)?
        } else {
            self.0.store.enqueue_message(record)?
        };
        Ok(saved.to_public())
    }

    /// Updates an existing queued message's text (and optionally attachments/collections/thinking/web_search).
    pub async fn update_queued_message(
        &self,
        session_id: &str,
        id: &str,
        req: UpdateQueuedMessageInput,
    ) -> Result<aiw_core::api::QueuedMessage> {
        self.evict_expired_temporary_sessions();
        let is_temporary = self.is_temporary_session(session_id);
        let mut record = if is_temporary {
            let temp = self.0.temporary.lock().unwrap();
            let entry = temp.get(session_id).ok_or_else(|| Error::NotFound(format!("sessione {session_id} non trovata")))?;
            entry.get_queued_message(id).ok_or_else(|| Error::NotFound(format!("messaggio in coda {id} non trovato")))?
        } else {
            if !self.session_exists(session_id)? {
                return Err(Error::NotFound(format!("sessione {session_id} non trovata")));
            }
            self.0
                .store
                .get_queued_message(session_id, id)?
                .ok_or_else(|| Error::NotFound(format!("messaggio in coda {id} non trovato")))?
        };
        if let Some(new_uploads) = req.uploads {
            let (attachments, attachment_metas) = Self::validate_queued_attachments(new_uploads).await?;
            record.attachments = attachments;
            record.attachment_metas = attachment_metas;
        }
        if req.input.trim().is_empty() && record.attachments.is_empty() {
            return Err(Error::Invalid("messaggio vuoto".into()));
        }
        record.input = req.input;
        if let Some(kc) = req.knowledge_collections {
            record.knowledge_collections = kc;
        }
        if let Some(t) = req.thinking {
            record.thinking = t;
        }
        if let Some(ws) = req.web_search {
            record.web_search = ws;
        }
        record.origin_owner = record.origin_owner && req.by_owner;
        record.updated_at = now_rfc3339();
        let updated = if is_temporary {
            let mut temp = self.0.temporary.lock().unwrap();
            let entry = temp.get_mut(session_id).ok_or_else(|| Error::NotFound(format!("sessione {session_id} non trovata")))?;
            entry.update_queued_message(&record)?
        } else {
            self.0.store.update_queued_message(&record)?
        };
        if !updated {
            return Err(Error::NotFound(format!("messaggio in coda {id} non trovato")));
        }
        Ok(record.to_public())
    }

    /// Removes a queued message without affecting any active run.
    pub fn delete_queued_message(&self, session_id: &str, id: &str) -> Result<()> {
        self.evict_expired_temporary_sessions();
        if self.is_temporary_session(session_id) {
            let removed = self.0.temporary.lock().unwrap().get_mut(session_id).is_some_and(|e| e.delete_queued_message(id));
            if !removed {
                return Err(Error::NotFound(format!("messaggio in coda {id} non trovato")));
            }
            return Ok(());
        }
        if !self.session_exists(session_id)? {
            return Err(Error::NotFound(format!("sessione {session_id} non trovata")));
        }
        if !self.0.store.delete_queued_message(session_id, id)? {
            return Err(Error::NotFound(format!("messaggio in coda {id} non trovato")));
        }
        Ok(())
    }

    /// Cancels any active run on `session_id`, waits for it to settle, removes the chosen queued
    /// message, and starts it immediately.
    pub async fn send_queued_message_now(&self, session_id: &str, id: &str, origin: Option<RunOrigin>) -> Result<String> {
        self.evict_expired_temporary_sessions();
        if self.0.active_compares.lock().unwrap().values().any(|c| c.session_id == session_id) {
            return Err(Error::Conflict("attendi la fine del confronto tra modelli prima di inviare un messaggio in coda".into()));
        }
        let is_temporary = self.is_temporary_session(session_id);
        let exists = if is_temporary {
            let temp = self.0.temporary.lock().unwrap();
            let entry = temp.get(session_id).ok_or_else(|| Error::NotFound(format!("sessione {session_id} non trovata")))?;
            entry.get_queued_message(id).is_some()
        } else {
            if !self.session_exists(session_id)? {
                return Err(Error::NotFound(format!("sessione {session_id} non trovata")));
            }
            self.0.store.get_queued_message(session_id, id)?.is_some()
        };
        if !exists {
            return Err(Error::NotFound(format!("messaggio in coda {id} non trovato")));
        }

        struct SendNowGuard {
            engine: Engine,
            session_id: String,
        }
        impl Drop for SendNowGuard {
            fn drop(&mut self) {
                self.engine.0.queue_send_now.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.session_id);
            }
        }
        {
            let mut active = self.0.queue_send_now.lock().unwrap();
            if !active.insert(session_id.to_string()) {
                return Err(Error::Conflict("un altro messaggio in coda è già in fase di avvio".into()));
            }
        }
        let _guard = SendNowGuard { engine: self.clone(), session_id: session_id.to_string() };

        // Cancel any active run on this session and decline open interactions so it settles promptly.
        let active = {
            let runs = self.0.runs.lock().unwrap();
            runs.iter()
                .find(|(_, h)| !h.done && h.session_id.as_deref() == Some(session_id))
                .map(|(rid, h)| (rid.clone(), h.cancel.clone()))
        };
        if let Some((active_rid, cancel)) = active {
            if self.has_open_interaction(&active_rid) {
                self.decline_interactions_for_run(&active_rid);
            }
            cancel.cancel();
        }
        // Also when the run is already over: its answer may still be on its way to the history.
        let mut waited = 0;
        while self.session_busy(session_id) {
            if waited >= 500 {
                return Err(Error::Conflict("la risposta in corso non si è ancora fermata: il messaggio resta in coda, riprova".into()));
            }
            waited += 1;
            tokio::time::sleep(Duration::from_millis(10)).await;
        }

        let item = if is_temporary {
            let mut temp = self.0.temporary.lock().unwrap();
            temp.get_mut(session_id).and_then(|e| e.take_queued_message_by_id(id))
        } else {
            self.0.store.take_queued_message_by_id(session_id, id)?
        };
        let Some(item) = item else {
            return Err(Error::NotFound(format!("messaggio in coda {id} non trovato")));
        };
        // The run never gets more rights than whoever wrote the message: the client of the owner also sends the
        // head of the queue by itself. Read from the item just taken, which may have been edited while waiting.
        let caller = origin.unwrap_or(RunOrigin { owner: true, questions: true, secrets: true });
        let effective_origin = RunOrigin {
            owner: caller.owner && item.origin_owner,
            questions: caller.questions,
            secrets: caller.secrets && item.origin_owner,
        };
        self.start_queued_message(item, effective_origin).await
    }

    /// Is a run of this session still going, or its answer not yet saved?
    fn session_busy(&self, session_id: &str) -> bool {
        self.0.runs.lock().unwrap().values().any(|h| !h.done && h.session_id.as_deref() == Some(session_id))
            || self.0.saving_runs.lock().unwrap().values().any(|s| s == session_id)
    }

    /// Pops and dispatches the head queued message for `session_id` after a normal run succeeds.
    async fn drain_next_queued_message(&self, session_id: &str) {
        if self.0.queue_send_now.lock().unwrap().contains(session_id) {
            return;
        }
        if self.0.active_compares.lock().unwrap().values().any(|c| c.session_id == session_id)
            || self.0.runs.lock().unwrap().values().any(|h| !h.done && h.session_id.as_deref() == Some(session_id))
        {
            return;
        }
        let next = if self.is_temporary_session(session_id) {
            let mut temp = self.0.temporary.lock().unwrap();
            temp.get_mut(session_id).and_then(|e| e.take_head_queued_message())
        } else {
            match self.0.store.take_head_queued_message(session_id) {
                Ok(v) => v,
                Err(e) => {
                    tracing::warn!("impossibile leggere la coda messaggi per {session_id}: {e}");
                    return;
                }
            }
        };
        let Some(item) = next else {
            return;
        };
        let origin = RunOrigin { owner: item.origin_owner, questions: true, secrets: item.origin_owner };
        let id = item.id.clone();
        if let Err(e) = self.start_queued_message(item, origin).await {
            tracing::warn!("impossibile avviare il messaggio in coda {id} per {session_id}: {e}");
        }
    }

    /// Starts the run of a message just taken from the queue. If it cannot start, the message goes
    /// back to its place: what the user wrote must not be lost.
    async fn start_queued_message(&self, item: store::StoredQueuedMessage, origin: RunOrigin) -> Result<String> {
        let started = self
            .start_run_with_overrides(
                &item.session_id,
                item.input.clone(),
                None,
                item.thinking,
                item.web_search,
                item.attachments.clone(),
                Some(origin),
                None,
                item.knowledge_collections.clone(),
                None,
            )
            .await;
        if started.is_err() {
            let (id, session_id) = (item.id.clone(), item.session_id.clone());
            // A temporary chat can have been saved to the history meanwhile: its queue is then in the store.
            let back = {
                let mut temp = self.0.temporary.lock().unwrap();
                match temp.get_mut(&session_id) {
                    Some(entry) => {
                        entry.requeue_message(item);
                        Ok(())
                    }
                    None => self.0.store.requeue_message(&item),
                }
            };
            if let Err(e) = back {
                tracing::warn!("impossibile rimettere in coda il messaggio {id} per {session_id}: {e}");
            }
        }
        started
    }

    /// Computes lightweight topic label and optional topic-shift suggestion in the background
    /// after a turn completes, without blocking the reply or moving messages automatically.
    pub fn update_session_topic_bg(&self, session_id: &str) {
        let Ok(session) = self.0.store.session(session_id) else {
            return;
        };
        if session.kind != "user" {
            return;
        }
        let Ok(messages) = self.0.store.messages(session_id) else {
            return;
        };
        let mut current_topic = session.topic.clone();
        if current_topic.is_none() {
            if let Some(inferred) = topics::infer_topic(&messages) {
                let _ = self.0.store.set_session_topic(session_id, Some(&inferred));
                current_topic = Some(inferred);
            }
        }
        if let Some(suggestion) = topics::detect_topic_shift(&messages, current_topic.as_deref()) {
            let _ = self.0.store.put_doc("session_topic_suggestion", session_id, &suggestion);
        } else {
            let _ = self.0.store.delete_doc("session_topic_suggestion", session_id);
        }
    }

    /// The run of a session ended asking for a handoff: moves the session to the new agent and
    /// starts it with the summary. A handoff that cannot be carried out leaves a note instead.
    #[allow(clippy::too_many_arguments)]
    async fn continue_handoff(
        &self,
        session_id: &str,
        from_name: &str,
        from_mode: &str,
        to: &str,
        summary: &str,
        hops: u32,
        thinking: Option<ThinkingMode>,
        web_search: Option<WebSearchMode>,
    ) {
        let note = |text: String| {
            let msg = ChatMessage {
                id: new_id("msg"),
                role: "system".into(),
                content: text,
                reasoning: None,
                tool_calls: None,
                tool_call_id: None,
                name: Some(HANDOFF_MESSAGE.into()),
                attachments: None,
                error_code: None,
                error_params: None,
                created_at: now_rfc3339(),
            };
            if let Some(entry) = self.0.temporary.lock().unwrap().get_mut(session_id) {
                entry.append_messages(&[msg]);
            } else {
                let _ = self.0.store.append_messages(session_id, &[msg]);
            }
        };
        if hops >= Self::MAX_HANDOFFS {
            return note(format!("Limite di {} passaggi tra agenti raggiunto: la conversazione si ferma qui.", Self::MAX_HANDOFFS));
        }
        let target = match self.agent(to) {
            Ok(a) if host::mode_rank(&a.mode) <= host::mode_rank(from_mode) => a,
            Ok(a) => return note(format!("Passaggio a «{}» rifiutato: ha una modalità più permissiva di quella di partenza.", a.name)),
            Err(e) => return note(format!("Passaggio a `{to}` non riuscito: {e}")),
        };
        // The boundary of an agent that is kept apart is checked again here, when the conversation really moves.
        let from_apart = self
            .session(session_id)
            .ok()
            .and_then(|s| self.agent(isolation::base_agent_id(&s.agent_id)).ok())
            .is_some_and(|a| self.kept_apart(&a));
        if from_apart || self.kept_apart(&target) {
            return note(format!("Passaggio a «{}» rifiutato: la conversazione non passa da o verso un agente isolato.", target.name));
        }
        let temporary = if let Some(entry) = self.0.temporary.lock().unwrap().get_mut(session_id) {
            entry.session.agent_id = to.to_string();
            entry.session.updated_at = now_rfc3339();
            entry.touch();
            true
        } else {
            match self.0.store.session(session_id) {
                Ok(mut s) => {
                    s.agent_id = to.to_string();
                    s.updated_at = now_rfc3339();
                    let _ = self.0.store.upsert_session(&s);
                    false
                }
                Err(_) => return, // the session was deleted meanwhile
            }
        };
        if temporary {
            self.audit_user("agent.handoff", TEMPORARY_AUDIT_DETAIL);
        } else {
            self.audit_user("agent.handoff", &format!("{from_name} → {} (sessione {session_id})", target.name));
        }
        let input = format!("[Passaggio da {from_name}] {summary}");
        // The next agent starts without an origin: a handoff does not carry the person's rights over.
        if let Err(e) = self
            .start_run_inner(
                session_id,
                input,
                Some(HANDOFF_MESSAGE.into()),
                hops + 1,
                thinking,
                web_search,
                vec![],
                None,
                None,
                None,
                vec![],
                None,
            )
            .await
        {
            note(format!("Il passaggio a «{}» non è partito: {e}", target.name));
        }
    }

    /// Who started a run that is still going, when the server started it for a person. `None` for
    /// every other run (and for one that has finished): see [`RunOrigin`].
    /// The run a person started that this run belongs to: itself, or, for a sub-agent, the run that delegated to it (and so on up).
    pub fn root_run(&self, run_id: &str) -> String {
        let parents = self.0.run_parents.lock().unwrap();
        let mut id = run_id;
        for _ in 0..16 {
            match parents.get(id) {
                Some(p) => id = p,
                None => break,
            }
        }
        id.to_string()
    }

    pub fn run_origin(&self, run_id: &str) -> Option<RunOrigin> {
        self.0.runs.lock().unwrap().get(run_id).filter(|h| !h.done).and_then(|h| h.origin)
    }

    /// Whether the root run (following `run_parents` for subagents) was started by the owner.
    pub(crate) fn run_is_owner(&self, run_id: &str) -> bool {
        let root = self.root_run(run_id);
        self.run_origin(&root).is_some_and(|o| o.owner)
    }

    /// Refusal reason when a non-owner run attempts to invoke a `browser_*` tool.
    pub(crate) fn browser_tool_refusal(&self, run_id: &str, tool: &str) -> Option<String> {
        if !is_browser_tool(tool) {
            return None;
        }
        if !self.run_is_owner(run_id) {
            return Some(management::NOT_THE_OWNER.into());
        }
        None
    }

    /// Strips `browser_*` tools from an agent's tool list and expands `*` into all non-explicit-grant,
    /// non-browser registry tools plus internal tools so wildcard lists never expose `browser_*`.
    pub(crate) fn strip_browser_tools(&self, tools: &mut Vec<String>) {
        if !tools.iter().any(|t| t == "*") {
            tools.retain(|t| !is_browser_tool(t));
            return;
        }
        let reg = self.tool_registry();
        let mut seen = HashSet::new();
        let mut expanded = Vec::new();
        for t in reg.all() {
            let name = t.name();
            if !t.explicit_grant() && !is_browser_tool(name) && seen.insert(name.to_string()) {
                expanded.push(name.to_string());
            }
        }
        for &name in &aiw_agent::internal::NAMES {
            if !is_browser_tool(name) && seen.insert(name.to_string()) {
                expanded.push(name.to_string());
            }
        }
        for name in tools.iter() {
            if name != "*" && !is_browser_tool(name) && seen.insert(name.clone()) {
                expanded.push(name.clone());
            }
        }
        *tools = expanded;
    }

    pub fn cancel_run(&self, run_id: &str) -> Result<()> {
        let runs = self.0.runs.lock().unwrap();
        let h = runs.get(run_id).ok_or_else(|| Error::NotFound(format!("run {run_id} non trovato")))?;
        h.cancel.cancel();
        Ok(())
    }

    // ------------------------------------------------------------------ approvals
    pub fn approvals(&self) -> Vec<ApprovalRequest> {
        self.0.approvals.lock().unwrap().values().map(|p| p.req.clone()).collect()
    }
    /// Seconds after which an approval request of an agent is refused (`approvals.timeout_s`, 0 = never).
    fn approval_timeout(&self) -> Option<Duration> {
        self.0.config.get("approvals.timeout_s").and_then(|v| v.as_u64()).filter(|s| *s > 0).map(Duration::from_secs)
    }
    pub(crate) async fn wait_approval(&self, req: ApprovalRequest, session_id: Option<String>) -> bool {
        self.wait_approval_outcome(req, session_id, self.approval_timeout()).await == ApprovalOutcome::Allowed
    }
    /// Waits for the user's answer for at most `timeout`. The request is withdrawn when the wait
    /// ends for any reason, and a timeout is written to the audit trail as `decision: "timeout"`.
    pub(crate) async fn wait_approval_outcome(
        &self,
        req: ApprovalRequest,
        session_id: Option<String>,
        timeout: Option<Duration>,
    ) -> ApprovalOutcome {
        /// Withdraws the request when the run stops waiting (answered, cancelled, dropped): a stale
        /// request must not stay in the inbox, where a later "allow" would record a decision
        /// that nobody was waiting for.
        struct Withdraw<'a>(&'a Engine, String);
        impl Drop for Withdraw<'_> {
            fn drop(&mut self) {
                if self.0 .0.approvals.lock().unwrap().remove(&self.1).is_some() {
                    self.0.notify(WorkspaceTopic::Approvals);
                }
            }
        }
        let (tx, rx) = oneshot::channel();
        let _withdraw = Withdraw(self, req.id.clone());
        let (run_id, tool, reason) = (req.run_id.clone(), req.tool.clone(), req.reason.clone());
        let cancel = self.run_cancel_token(&run_id);
        if cancel.as_ref().is_some_and(CancellationToken::is_cancelled) {
            return ApprovalOutcome::Denied;
        }
        let audit_session_id = session_id.clone();
        self.0.approvals.lock().unwrap().insert(req.id.clone(), PendingApproval { req, tx, session_id });
        self.notify(WorkspaceTopic::Approvals);
        let wait_answer = async {
            match timeout {
                Some(limit) => match tokio::time::timeout(limit, rx).await {
                    Ok(a) => Ok(a),
                    Err(_) => Err(limit),
                },
                None => Ok(rx.await),
            }
        };
        let result = if let Some(cancel) = cancel {
            tokio::select! {
                _ = cancel.cancelled() => return ApprovalOutcome::Denied,
                r = wait_answer => r,
            }
        } else {
            wait_answer.await
        };
        let answer = match result {
            Ok(a) => a,
            Err(limit) => {
                let detail = self.audit_detail(
                    audit_session_id.as_deref(),
                    Some(&run_id),
                    format!("nessuna risposta entro {} s: {reason}", limit.as_secs()),
                );
                self.record_audit(&AuditEntry {
                    id: new_id("aud"),
                    ts: now_rfc3339(),
                    run_id: Some(run_id),
                    actor: "system".into(),
                    action: "approval".into(),
                    tool: Some(tool),
                    decision: Some("timeout".into()),
                    detail,
                });
                return ApprovalOutcome::TimedOut;
            }
        };
        if answer.unwrap_or(false) {
            ApprovalOutcome::Allowed
        } else {
            ApprovalOutcome::Denied
        }
    }

    /// Coordinates an interactive `cloud_escalation` confirmation within a session so parallel
    /// slots (e.g. compare runs) serialize their prompts and reuse a session-wide allow without
    /// showing duplicate approval cards. Honors run cancellation immediately.
    pub(crate) async fn confirm_cloud_escalation(
        &self,
        run_id: &str,
        session_id: Option<String>,
        args: Value,
        reason: String,
        timeout: Option<Duration>,
        emit_fn: impl Fn(&str, AgEvent),
    ) -> Result<()> {
        if let Some(sid) = session_id.as_deref() {
            if self.session_allow(sid).lock().unwrap().contains("cloud_escalation") {
                return Ok(());
            }
        }
        let cancel = self.run_cancel_token(run_id);
        let _gate_guard = if let Some(sid) = session_id.as_deref() {
            let gate = self.session_approval_gate(sid, "cloud_escalation");
            if let Some(ref c) = cancel {
                tokio::select! {
                    _ = c.cancelled() => return Err(Error::Cancelled),
                    guard = gate.lock_owned() => Some(guard),
                }
            } else {
                Some(gate.lock_owned().await)
            }
        } else {
            None
        };
        if cancel.as_ref().is_some_and(CancellationToken::is_cancelled) {
            return Err(Error::Cancelled);
        }
        if let Some(sid) = session_id.as_deref() {
            if self.session_allow(sid).lock().unwrap().contains("cloud_escalation") {
                return Ok(());
            }
        }
        let req = ApprovalRequest {
            id: new_id("apr"),
            run_id: run_id.to_string(),
            tool: "cloud_escalation".into(),
            args,
            reason,
            risk: "medium".into(),
        };
        let req_id = req.id.clone();
        if !run_id.is_empty() {
            emit_fn(run_id, AgEvent::approval_request(&req));
        }
        let outcome = self.wait_approval_outcome(req, session_id, timeout.or_else(|| self.approval_timeout())).await;
        let allowed = outcome == ApprovalOutcome::Allowed;
        if !run_id.is_empty() {
            emit_fn(run_id, AgEvent::approval_resolved(&req_id, allowed));
        }
        if !allowed && cancel.as_ref().is_some_and(CancellationToken::is_cancelled) {
            return Err(Error::Cancelled);
        }
        match outcome {
            ApprovalOutcome::Allowed => Ok(()),
            ApprovalOutcome::Denied => Err(Error::Denied("escalation verso il modello remoto rifiutata dall'utente".into())),
            ApprovalOutcome::TimedOut => Err(Error::Denied(
                "nessuna risposta entro il tempo limite (approvals.timeout_s): escalation verso il modello remoto rifiutata".into(),
            )),
        }
    }
    /// Answers a confirmation as someone who is not the owner (a channel, a paired phone): that is
    /// enough for the tools of the agents, but never for a management tool, which only the owner may
    /// decide (see [`Engine::respond_approval_as`]).
    pub fn respond_approval(&self, id: &str, allow: bool, remember: bool) -> Result<()> {
        self.respond_approval_as(id, allow, remember, false)
    }

    /// Would [`Engine::respond_approval_as`] take this answer? It looks and changes nothing: `NotFound` when the request is
    /// closed, `Denied` when it is the request of a management or browser tool and the caller is not the owner.
    pub fn check_approval_answer(&self, id: &str, owner: bool) -> Result<()> {
        let approvals = self.0.approvals.lock().unwrap();
        match approvals.get(id) {
            None => Err(Error::NotFound(format!("richiesta {id} non trovata (forse già gestita)"))),
            Some(p) if (management::is_management(&p.req.tool) || is_browser_tool(&p.req.tool)) && !owner => {
                Err(Error::Denied(NOT_OWNER_MESSAGE.into()))
            }
            Some(_) => Ok(()),
        }
    }

    /// Answers a confirmation. `owner` says whether the caller has full access to this computer:
    /// the request of a management or browser tool answered by anyone else is refused and stays open.
    pub fn respond_approval_as(&self, id: &str, allow: bool, remember: bool, owner: bool) -> Result<()> {
        let (p, remember) = {
            let mut approvals = self.0.approvals.lock().unwrap();
            let (management, browser) = match approvals.get(id) {
                Some(p) => (management::is_management(&p.req.tool), is_browser_tool(&p.req.tool)),
                None => return Err(Error::NotFound(format!("richiesta {id} non trovata (forse già gestita)"))),
            };
            if (management || browser) && !owner {
                return Err(Error::Denied(NOT_OWNER_MESSAGE.into()));
            }
            let p = approvals.remove(id).expect("the request was found above");
            // «Consenti per la sessione» does not exist for a management tool, nor for images: each one is asked about.
            let remember = remember && !management && p.req.tool != "cloud_image_consent";
            (p, remember)
        };
        if allow && remember {
            if let Some(s) = p.session_id.as_ref().filter(|s| !self.session_is_task(s)) {
                self.session_allow(s).lock().unwrap().insert(p.req.tool.clone());
            }
        }
        self.record_audit(&AuditEntry {
            id: new_id("aud"),
            ts: now_rfc3339(),
            run_id: Some(p.req.run_id.clone()),
            actor: "user".into(),
            action: "approval".into(),
            tool: Some(p.req.tool.clone()),
            decision: Some(if allow { "approved" } else { "rejected" }.into()),
            detail: self.audit_detail(
                p.session_id.as_deref(),
                Some(&p.req.run_id),
                if remember && allow { "consentito per tutta la sessione".into() } else { p.req.reason.clone() },
            ),
        });
        let _ = p.tx.send(allow);
        self.notify(WorkspaceTopic::Approvals);
        Ok(())
    }

    // ------------------------------------------------------------------ workflows
    pub fn workflows(&self) -> Result<Vec<WorkflowDef>> {
        let mut list: Vec<WorkflowDef> = self.0.store.list_docs("workflow")?;
        for w in &mut list {
            if let WorkflowTrigger::Webhook { secret } = &mut w.trigger {
                if !secret.is_empty() {
                    *secret = aiw_core::api::SECRET_MASK.into();
                }
            }
        }
        Ok(list)
    }
    pub fn save_workflow(&self, mut w: WorkflowDef) -> Result<WorkflowDef> {
        aiw_workflow::validate(&w)?;
        let mut preserved_secret = false;
        if let WorkflowTrigger::Webhook { secret } = &mut w.trigger {
            let existing = self.0.store.get_doc::<WorkflowDef>("workflow", &w.id)?.and_then(|prev| match prev.trigger {
                WorkflowTrigger::Webhook { secret } if !secret.is_empty() => Some(secret),
                _ => None,
            });
            let trimmed = secret.trim();
            if secret == aiw_core::api::SECRET_MASK || trimmed.is_empty() {
                if let Some(prev) = existing {
                    *secret = prev;
                    preserved_secret = true;
                } else {
                    *secret = format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple());
                }
            } else if trimmed.len() < 16 {
                *secret = format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple());
            }
        }
        self.0.store.put_doc("workflow", &w.id, &w)?;
        if preserved_secret {
            if let WorkflowTrigger::Webhook { secret } = &mut w.trigger {
                *secret = aiw_core::api::SECRET_MASK.into();
            }
        }
        Ok(w)
    }

    /// Starts a webhook-triggered workflow after checking its secret (plain or HMAC-SHA256 of
    /// the body, GitHub style). A JSON object body is merged into the inputs; any body is also
    /// available as `{{inputs.payload}}`.
    pub async fn trigger_webhook(&self, id: &str, secret: Option<&str>, signature: Option<&str>, body: &[u8]) -> Result<WorkflowRun> {
        let wf: WorkflowDef = self.0.store.get_doc("workflow", id)?.ok_or_else(|| Error::NotFound(format!("workflow {id} non trovato")))?;
        let WorkflowTrigger::Webhook { secret: expected } = &wf.trigger else {
            return Err(Error::NotFound(format!("workflow {id} senza trigger webhook")));
        };
        if !wf.enabled {
            return Err(Error::Denied("workflow disattivato".into()));
        }
        let by_secret = secret.map(|s| webhook::constant_time_eq(s.as_bytes(), expected.as_bytes())).unwrap_or(false);
        let by_signature = signature.map(|sig| webhook::verify_signature(expected.as_bytes(), body, sig)).unwrap_or(false);
        if expected.is_empty() || !(by_secret || by_signature) {
            return Err(Error::Denied("segreto del webhook non valido".into()));
        }
        let mut inputs = Map::new();
        match serde_json::from_slice::<Value>(body) {
            Ok(Value::Object(o)) => {
                inputs.insert("payload".into(), Value::String(String::from_utf8_lossy(body).into_owned()));
                inputs.extend(o);
            }
            Ok(other) => {
                inputs.insert("payload".into(), other);
            }
            Err(_) => {
                inputs.insert("payload".into(), Value::String(String::from_utf8_lossy(body).chars().take(100_000).collect()));
            }
        }
        let now = jiff::Zoned::now();
        if let Some(block) = self.automation_gate().evaluate(&now, false) {
            self.record_audit(&AuditEntry {
                id: new_id("aud"),
                ts: now_rfc3339(),
                run_id: None,
                actor: "webhook".into(),
                action: "workflow.skipped".into(),
                tool: None,
                decision: Some(block.reason.into()),
                detail: format!("{}: {}", wf.name, block.text),
            });
            return Err(Error::Conflict(block.text));
        }
        self.run_workflow(id, inputs, "webhook").await
    }
    pub fn delete_workflow(&self, id: &str) -> Result<bool> {
        self.0.store.delete_doc("workflow", id)
    }
    pub fn workflow_runs(&self) -> Vec<WorkflowRun> {
        let mem = self.0.workflow_runs.lock().unwrap().clone();
        let mut all = self.0.store.workflow_runs(50).unwrap_or_default();
        for r in mem {
            if let Some(x) = all.iter_mut().find(|x| x.id == r.id) {
                *x = r;
            } else {
                all.insert(0, r);
            }
        }
        all.sort_by(|a, b| b.started_at.cmp(&a.started_at));
        all
    }
    /// Evaluates due scheduled workflows against the shared [`automation_gate::AutomationGate`].
    /// Blocked triggers are recorded in audit and status; allowed triggers launch and charge active
    /// execution time to the shared daily budget.
    pub async fn scheduled_workflows_pass(&self, now: jiff::Zoned) -> usize {
        let wfs: Vec<WorkflowDef> = self.0.store.list_docs("workflow").unwrap_or_default();
        let due = self.0.scheduler.lock().unwrap().due(&wfs, &now);
        let mut launched = 0usize;
        for id in due {
            let name = wfs.iter().find(|w| w.id == id).map(|w| w.name.as_str()).unwrap_or(id.as_str());
            if let Some(block) = self.automation_gate().evaluate(&now, false) {
                tracing::info!(workflow = %id, reason = block.reason, "scheduled trigger skipped by safety gate");
                self.record_workflow_skip(Some(format!("{name}: {}", block.text)));
                self.record_audit(&AuditEntry {
                    id: new_id("aud"),
                    ts: now_rfc3339(),
                    run_id: None,
                    actor: "workflow".into(),
                    action: "workflow.skipped".into(),
                    tool: None,
                    decision: Some(block.reason.into()),
                    detail: format!("{name}: {}", block.text),
                });
                continue;
            }
            self.record_workflow_skip(None);
            tracing::info!(workflow = %id, "scheduled trigger");
            if self.run_workflow(&id, Map::new(), "workflow").await.is_ok() {
                launched += 1;
            }
        }
        launched
    }

    /// Starts a workflow in the background and returns its first state.
    pub async fn run_workflow(&self, id: &str, inputs: Map<String, Value>, actor: &str) -> Result<WorkflowRun> {
        self.run_workflow_with_confirm(id, inputs, actor, false).await
    }

    /// Starts a workflow; manual runs (`actor == "user"`) may bypass quiet hours and battery gates,
    /// but never bypass an active kill switch unless `confirm_kill_switch` is true.
    pub async fn run_workflow_with_confirm(
        &self,
        id: &str,
        inputs: Map<String, Value>,
        actor: &str,
        confirm_kill_switch: bool,
    ) -> Result<WorkflowRun> {
        if self.automation_gate().is_killed() && !(actor == "user" && confirm_kill_switch) {
            return Err(Error::Conflict(
                "Fermato dal pulsante di emergenza: riattiva l'automazione nelle impostazioni o conferma esplicitamente l'avvio.".into(),
            ));
        }
        let wf: WorkflowDef = self.0.store.get_doc("workflow", id)?.ok_or_else(|| Error::NotFound(format!("workflow {id} non trovato")))?;
        if !wf.enabled {
            return Err(Error::Denied("workflow disattivato".into()));
        }
        let state = aiw_workflow::WorkflowState::new(&wf, inputs);
        let run_id = state.run.id.clone();
        let charge_budget = matches!(actor, "workflow" | "webhook")
            || matches!(wf.trigger, WorkflowTrigger::Cron { .. } | WorkflowTrigger::Interval { .. } | WorkflowTrigger::Webhook { .. });
        self.record_audit(&AuditEntry {
            id: new_id("aud"),
            ts: now_rfc3339(),
            run_id: Some(run_id.clone()),
            actor: actor.into(),
            action: "workflow.run".into(),
            tool: None,
            decision: None,
            detail: wf.name.clone(),
        });
        self.spawn_workflow_state(wf, state, charge_budget).await
    }

    async fn spawn_workflow_state(&self, wf: WorkflowDef, state: aiw_workflow::WorkflowState, charge_budget: bool) -> Result<WorkflowRun> {
        let run_id = state.run.id.clone();
        let cancel = CancellationToken::new();
        self.0.workflow_cancels.lock().unwrap().insert(run_id.clone(), cancel.clone());
        let (tx, rx) = oneshot::channel();
        let host = EngineHost::for_workflow(self.clone(), wf, Some(tx)).with_cancel(cancel);
        let engine = self.clone();
        let cleanup_id = run_id.clone();
        tokio::spawn(async move {
            let started = Instant::now();
            aiw_workflow::run_from(state, &host).await;
            engine.0.workflow_cancels.lock().unwrap().remove(&cleanup_id);
            if charge_budget {
                let active = started.elapsed().saturating_sub(host.approval_waited());
                engine.spend_add(&jiff::Zoned::now(), active.as_secs_f64());
            }
        });
        rx.await.map_err(|_| Error::Runtime("il workflow non è partito".into()))
    }

    /// Cancels all active workflow runs when the emergency kill switch is pressed.
    pub(crate) fn workflows_killed(&self) -> usize {
        let tokens: Vec<CancellationToken> = self.0.workflow_cancels.lock().unwrap().values().cloned().collect();
        for token in &tokens {
            token.cancel();
        }
        let reason = "Fermato dal pulsante di emergenza: riparte solo quando riattivi l'automazione nelle impostazioni.";
        let active_ids: Vec<String> = self
            .workflow_runs()
            .into_iter()
            .filter(|r| matches!(r.status.as_str(), "running" | "waiting_approval"))
            .map(|r| r.id)
            .collect();
        let mut count = 0usize;
        for run_id in active_ids {
            let known = self.0.workflow_runs.lock().unwrap().iter().find(|r| r.id == run_id).cloned();
            let run = known.or_else(|| self.0.store.workflow_run(&run_id).ok().flatten());
            if let Some(mut run) = run.filter(|r| matches!(r.status.as_str(), "running" | "waiting_approval")) {
                for s in run.steps.iter_mut().filter(|s| matches!(s.status.as_str(), "running" | "waiting")) {
                    s.status = "failed".into();
                    s.error = Some("Fermato dal pulsante di emergenza.".into());
                }
                run.status = "cancelled".into();
                run.pause_reason = Some("kill_switch".into());
                run.pause_text = Some(reason.into());
                run.finished_at = Some(now_rfc3339());
                let _ = self.0.store.save_workflow_run(&run);
                let mut runs = self.0.workflow_runs.lock().unwrap();
                if let Some(m) = runs.iter_mut().find(|r| r.id == run_id) {
                    *m = run;
                } else {
                    runs.insert(0, run);
                }
                let _ = self.0.store.clear_workflow_state(&run_id);
                count += 1;
            }
        }
        count
    }

    /// Resumes a paused workflow run (e.g. one paused after an app restart).
    pub async fn resume_workflow_run(&self, run_id: &str, force: bool) -> Result<WorkflowRun> {
        let mut st = self
            .0
            .store
            .workflow_state(run_id)?
            .ok_or_else(|| Error::NotFound(format!("esecuzione workflow {run_id} non trovata o non riprendibile")))?;
        if st.run.status != "paused" {
            return Err(Error::Conflict(format!("l'esecuzione {run_id} non è in pausa (stato: {})", st.run.status)));
        }
        if let Some(block) = self.automation_gate().evaluate(&jiff::Zoned::now(), force) {
            return Err(Error::Conflict(block.text));
        }
        let wf: WorkflowDef = match self.0.store.get_doc("workflow", &st.run.workflow_id)? {
            Some(wf) => wf,
            None => {
                let at = st.next.min(st.run.steps.len().saturating_sub(1));
                if let Some(step) = st.run.steps.get_mut(at) {
                    step.status = "failed".into();
                    step.error = Some(format!("il workflow «{}» non esiste più", st.run.workflow_id));
                }
                st.run.status = "failed".into();
                st.run.pause_reason = None;
                st.run.pause_text = None;
                st.run.finished_at = Some(now_rfc3339());
                let _ = self.0.store.save_workflow_run(&st.run);
                let _ = self.0.store.clear_workflow_state(run_id);
                return Err(Error::NotFound(format!("workflow {} non trovato", st.run.workflow_id)));
            }
        };
        self.record_audit(&AuditEntry {
            id: new_id("aud"),
            ts: now_rfc3339(),
            run_id: Some(run_id.to_string()),
            actor: "user".into(),
            action: "workflow.resume".into(),
            tool: None,
            decision: None,
            detail: format!("{} (dal passo {})", wf.name, st.next + 1),
        });
        st.run.status = "running".into();
        st.run.pause_reason = None;
        st.run.pause_text = None;
        let charge_budget = matches!(wf.trigger, WorkflowTrigger::Cron { .. } | WorkflowTrigger::Interval { .. });
        self.spawn_workflow_state(wf, st, charge_budget).await
    }

    /// Cancels an active or paused workflow run explicitly.
    pub fn cancel_workflow_run(&self, run_id: &str) -> Result<WorkflowRun> {
        if let Some(token) = self.0.workflow_cancels.lock().unwrap().get(run_id).cloned() {
            token.cancel();
        }
        let known = self.0.workflow_runs.lock().unwrap().iter().find(|r| r.id == run_id).cloned();
        let mut run = known
            .or_else(|| self.0.store.workflow_run(run_id).ok().flatten())
            .ok_or_else(|| Error::NotFound(format!("esecuzione workflow {run_id} non trovata")))?;
        if !matches!(run.status.as_str(), "running" | "waiting_approval" | "paused") {
            return Err(Error::Conflict(format!("l'esecuzione {run_id} è già terminata (stato: {})", run.status)));
        }
        for s in run.steps.iter_mut().filter(|s| matches!(s.status.as_str(), "running" | "waiting")) {
            s.status = "failed".into();
            s.error = Some("annullato dall'utente".into());
        }
        run.status = "cancelled".into();
        run.pause_reason = None;
        run.pause_text = None;
        run.finished_at = Some(now_rfc3339());
        self.0.store.save_workflow_run(&run)?;
        {
            let mut runs = self.0.workflow_runs.lock().unwrap();
            if let Some(m) = runs.iter_mut().find(|r| r.id == run_id) {
                *m = run.clone();
            } else {
                runs.insert(0, run.clone());
            }
        }
        let _ = self.0.store.clear_workflow_state(run_id);
        self.record_audit(&AuditEntry {
            id: new_id("aud"),
            ts: now_rfc3339(),
            run_id: Some(run_id.to_string()),
            actor: "user".into(),
            action: "workflow.cancel".into(),
            tool: None,
            decision: None,
            detail: run.workflow_id.clone(),
        });
        Ok(run)
    }

    /// Ends a run that nobody is going to finish: the steps that were going are `failed`, the run
    /// `cancelled`, its saved state is dropped.
    pub(crate) fn abandon_workflow_run(&self, run_id: &str, reason: &str) {
        let known = self.0.workflow_runs.lock().unwrap().iter().find(|r| r.id == run_id).cloned();
        let run = known.or_else(|| self.0.store.workflow_run(run_id).ok().flatten());
        if let Some(mut run) = run.filter(|r| matches!(r.status.as_str(), "running" | "waiting_approval" | "paused")) {
            for s in run.steps.iter_mut().filter(|s| matches!(s.status.as_str(), "running" | "waiting")) {
                s.status = "failed".into();
                s.error = Some(reason.into());
            }
            run.status = "cancelled".into();
            run.finished_at = Some(now_rfc3339());
            let _ = self.0.store.save_workflow_run(&run);
            if let Some(m) = self.0.workflow_runs.lock().unwrap().iter_mut().find(|r| r.id == run_id) {
                *m = run;
            }
        }
        let _ = self.0.store.clear_workflow_state(run_id);
    }

    /// Recovers workflow runs that were interrupted by a restart (state saved at every step).
    /// Matching `tasks_recover`, interrupted runs are marked `paused` with reason `restart` and
    /// never replay side effects automatically on startup; the user inspects and resumes or
    /// cancels each run explicitly. A run whose workflow no longer exists is marked failed.
    fn resume_workflows(&self) {
        let states = self.0.store.workflow_states().unwrap_or_default();
        for mut st in states {
            let run_id = st.run.id.clone();
            // A sub-workflow is never resumed on its own: its parent starts it again from the step
            // that was waiting for it when the parent is resumed.
            if st.run.parent_run_id.is_some() {
                self.abandon_workflow_run(&run_id, "interrotto dal riavvio: il workflow padre lo riavvia");
                continue;
            }
            let live = matches!(st.run.status.as_str(), "running" | "waiting_approval" | "paused");
            let finished = self
                .0
                .store
                .workflow_run(&run_id)
                .ok()
                .flatten()
                .is_some_and(|r| !matches!(r.status.as_str(), "running" | "waiting_approval" | "paused"));
            if !live || finished {
                let _ = self.0.store.clear_workflow_state(&run_id);
                continue;
            }
            let wf: Option<WorkflowDef> = self.0.store.get_doc("workflow", &st.run.workflow_id).ok().flatten();
            let Some(wf) = wf else {
                let at = st.next.min(st.run.steps.len().saturating_sub(1));
                if let Some(step) = st.run.steps.get_mut(at) {
                    step.status = "failed".into();
                    step.error = Some(format!("il workflow «{}» non esiste più: run interrotto dal riavvio", st.run.workflow_id));
                }
                st.run.status = "failed".into();
                st.run.pause_reason = None;
                st.run.pause_text = None;
                st.run.finished_at = Some(now_rfc3339());
                let _ = self.0.store.save_workflow_run(&st.run);
                let _ = self.0.store.clear_workflow_state(&run_id);
                continue;
            };
            if st.run.status == "paused" {
                continue;
            }
            st.run.status = "paused".into();
            st.run.pause_reason = Some("restart".into());
            st.run.pause_text = Some("Interrotto dal riavvio dell'app: riprendi quando vuoi.".into());
            let _ = self.0.store.save_workflow_run(&st.run);
            let _ = self.0.store.save_workflow_state(&st);
            self.record_audit(&AuditEntry {
                id: new_id("aud"),
                ts: now_rfc3339(),
                run_id: Some(run_id.clone()),
                actor: "workflow".into(),
                action: "workflow.paused".into(),
                tool: None,
                decision: Some("restart".into()),
                detail: format!("{} (interrotto dal riavvio al passo {})", wf.name, st.next + 1),
            });
        }
    }

    // ------------------------------------------------------------------ tools & MCP
    /// The registry tools (built-in and MCP) followed by the internal tools of the agent loop
    /// (`source: "internal"`: always on, listed so that an agent profile can name them).
    pub fn tools(&self) -> Vec<ToolInfo> {
        let mut all = self.0.tools.info();
        all.extend(aiw_agent::internal_tools().into_iter().map(|t| ToolInfo {
            name: t.name.into(),
            description: t.description.into(),
            source: "internal".into(),
            server: None,
            // They act on nothing by themselves: whatever they trigger goes through the policy as a tool call of its own.
            risk: "read".into(),
            enabled: true,
            available: true,
            unavailable_reason: None,
            parameters: t.parameters,
        }));
        all
    }
    pub fn set_tool_enabled(&self, name: &str, enabled: bool) -> Result<()> {
        if aiw_agent::internal::is_internal(name) {
            return Err(Error::Invalid(format!("«{name}» è uno strumento interno dell'agente: non si può attivare o disattivare")));
        }
        self.0.tools.get(name).ok_or_else(|| Error::NotFound(format!("tool {name} non trovato")))?;
        self.0.tools.set_enabled(name, enabled);
        self.0.store.put_doc("tool_settings", "disabled", &self.0.tools.disabled())
    }
    pub fn mcp_servers(&self) -> Vec<McpServerInfo> {
        let tools = self.0.tools.info();
        self.0
            .store
            .list_docs::<McpServerConfig>("mcp")
            .unwrap_or_default()
            .into_iter()
            .map(|c| {
                let (mut status, mut error, attempt, capabilities) = self.mcp_state_view(&c.id);
                let approval_required = c.enabled && !self.mcp_approved(&c);
                let (approval_hash, command_line) = if approval_required {
                    status = "approval_required".into();
                    let line = aiw_tools::mcp::launch::command_line(&c);
                    error = Some(format!("Questo server esegue il comando `{line}` su questo computer: confermalo per avviarlo"));
                    (Some(aiw_tools::mcp::launch::approval_hash(&c)), Some(line))
                } else {
                    (None, None)
                };
                let t = tools.iter().filter(|t| t.server.as_deref() == Some(c.name.as_str())).map(|t| t.name.clone()).collect();
                let signed_in = self.oauth_signed_in(&c.id);
                McpServerInfo {
                    config: secrets::masked(c),
                    status,
                    tools: t,
                    error,
                    capabilities,
                    attempt,
                    signed_in,
                    approval_required,
                    approval_hash,
                    command_line,
                }
            })
            .collect()
    }
    pub(crate) async fn connect_mcp(&self, cfg: McpServerConfig) -> Result<()> {
        // A command the person has not confirmed (new, or changed since) never runs; a copy of the
        // previous command that is still running is stopped.
        if !self.mcp_approved(&cfg) {
            self.stop_mcp(&cfg);
            return Err(Error::Denied(format!(
                "Questo server esegue il comando `{}` su questo computer: serve la tua conferma",
                aiw_tools::mcp::launch::command_line(&cfg)
            )));
        }
        let events = Arc::new(mcp_host::EngineMcpEvents(Arc::downgrade(&self.0)));
        let opts = aiw_tools::mcp::McpOptions { sandbox: self.mcp_sandbox_for(&cfg), ..Default::default() };
        let c = McpClient::with_options(&cfg, events, opts);
        let old = self.0.mcp.lock().unwrap().insert(cfg.id.clone(), c.clone());
        if let Some(old) = old {
            old.shutdown().await;
        }
        self.register_mcp_tools(&c);
        let r = c.start().await;
        if let Err(e) = &r {
            tracing::warn!(server = %cfg.name, "MCP connection failed: {e}");
        }
        r
    }
    /// Saves (and connects, when enabled) an MCP server. The configuration is checked before
    /// anything is stored; a header or variable that comes back as [`SECRET_MASK`] keeps the
    /// secret already stored for it.
    pub async fn save_mcp_server(&self, mut cfg: McpServerConfig) -> Result<McpServerInfo> {
        validate_mcp(&cfg)?;
        cfg.name = cfg.name.trim().replace(' ', "_");
        cfg.url = cfg.url.map(|u| u.trim().to_string());
        cfg.command = cfg.command.map(|c| c.trim().to_string());
        if cfg.transport != "stdio" {
            cfg.sandbox = "off".into(); // only a local process can be isolated
        }
        if cfg.id.is_empty() {
            cfg.id = new_id("mcp");
        }
        let stored = self.0.store.get_doc::<McpServerConfig>("mcp", &cfg.id)?;
        let cfg = secrets::unmasked(cfg, stored.as_ref());
        self.0.store.put_doc("mcp", &cfg.id, &cfg)?;
        if let Some(old) = stored.as_ref().filter(|o| o.name != cfg.name) {
            self.0.tools.unregister_prefix(&aiw_tools::openai_safe_name(&format!("mcp__{}__", old.name)));
        }
        if cfg.enabled {
            let _ = self.connect_mcp(cfg.clone()).await;
        } else {
            self.stop_mcp(&cfg);
        }
        self.mcp_servers()
            .into_iter()
            .find(|s| s.config.id == cfg.id)
            .ok_or_else(|| Error::NotFound(format!("server MCP {} non trovato", cfg.id)))
    }
    pub async fn remove_mcp_server(&self, id: &str) -> Result<()> {
        let Some(cfg) = self.0.store.get_doc::<McpServerConfig>("mcp", id)? else {
            return Err(Error::NotFound(format!("server MCP {id} non trovato")));
        };
        self.stop_mcp(&cfg);
        self.oauth_forget(id);
        self.forget_mcp_approval(id);
        self.0.store.delete_doc("mcp", id)?;
        Ok(())
    }
    /// Disconnects a server and takes its tools out of the registry.
    fn stop_mcp(&self, cfg: &McpServerConfig) {
        self.0.tools.unregister_prefix(&aiw_tools::openai_safe_name(&format!("mcp__{}__", cfg.name)));
        let old = self.0.mcp.lock().unwrap().remove(&cfg.id);
        if let Some(c) = old {
            tokio::spawn(async move { c.shutdown().await });
        }
    }

    // ------------------------------------------------------------------ config & audit
    pub fn resolve_locale(&self, accept_language: Option<&str>) -> Locale {
        Locale::resolve(accept_language, self.0.config.get_str("ui.language").as_deref())
    }
    pub fn config(&self) -> ConfigView {
        self.config_for(Locale::It)
    }
    pub fn config_for(&self, locale: Locale) -> ConfigView {
        self.0.config.view_for(locale)
    }
    pub fn set_config(&self, layer: &str, key: &str, value: Value) -> Result<ConfigView> {
        self.set_config_for(layer, key, value, Locale::It)
    }
    pub fn set_config_for(&self, layer: &str, key: &str, value: Value, locale: Locale) -> Result<ConfigView> {
        if key == "workspace.root" && self.0.runtimes.sandboxed() {
            return Err(Error::Unsupported(
                "la versione Mac App Store (sandbox) lavora nella cartella dell'app: per dare accesso ad altre cartelle del computer usa Impostazioni → Cartelle consentite".into(),
            ));
        }
        if key == "connectors.mail.imap" {
            return Err(Error::Invalid(
                "gli account di posta (con le password) si modificano dall'editor «Account di posta (IMAP)», non da qui".into(),
            ));
        }
        self.0.config.set(Layer::parse(layer)?, key, value)?;
        if key == "proactive.level" {
            self.proactive_level_set();
        }
        if key == "server.tls" {
            self.tls_prepare();
        }
        if key.starts_with("connectors.") {
            self.sync_connectors();
        }
        if key.starts_with("search.") {
            self.sync_search();
        }
        if key.starts_with("browser.") {
            self.sync_browser();
        }
        if key == "workspace.root" {
            if let Some(p) = self.0.config.get_str("workspace.root") {
                let root = aiw_core::paths::expand_home(&p);
                std::fs::create_dir_all(&root)?;
                *self.0.workspace_root.write().unwrap() = root.clone();
                self.0.config.set_workspace_root_with_hidden(Some(&root), self.shell_sandbox().hidden);
            }
        }
        if key == "sandbox.deny_read" {
            let root = self.workspace_root();
            self.0.config.set_workspace_root_with_hidden(Some(&root), self.shell_sandbox().hidden);
        }
        self.audit_user("config.set", &format!("{layer}:{key}"));
        Ok(self.config_for(locale))
    }
    pub fn audit(&self) -> Vec<AuditEntry> {
        self.0.store.audit(500).unwrap_or_default()
    }

    // ------------------------------------------------------------------ checkpoints
    /// What a rewind of the run would do. `NotFound` when the run saved no checkpoint.
    pub fn checkpoint_info(&self, run_id: &str) -> Result<CheckpointInfo> {
        if !aiw_tools::checkpoint::valid_run_id(run_id) {
            return Err(Error::Invalid("identificativo di run non valido".into()));
        }
        aiw_tools::checkpoint::plan(&self.0.dirs.checkpoints(), run_id)
            .ok_or_else(|| Error::NotFound(format!("nessun checkpoint per il run {run_id}")))
    }

    /// Checkpoints of the runs of a session, newest run first.
    pub fn session_checkpoints(&self, session_id: &str) -> Result<Vec<CheckpointInfo>> {
        let ids: Vec<String> = if let Some(entry) = self.0.temporary.lock().unwrap().get(session_id) {
            entry.runs.iter().rev().map(|r| r.id.clone()).collect()
        } else {
            self.0.store.session_run_ids(session_id)?
        };
        Ok(ids.iter().filter_map(|id| aiw_tools::checkpoint::plan(&self.0.dirs.checkpoints(), id)).collect())
    }

    /// Puts back the originals saved by the run and deletes the files it created. Refused while the run is going.
    pub fn rewind(&self, run_id: &str) -> Result<RewindResult> {
        let info = self.checkpoint_info(run_id)?;
        let agent_running = self.0.runs.lock().unwrap().get(run_id).is_some_and(|r| !r.done);
        let workflow_running = self
            .0
            .workflow_runs
            .lock()
            .unwrap()
            .iter()
            .any(|r| r.id == run_id && matches!(r.status.as_str(), "running" | "waiting_approval"));
        if agent_running || workflow_running {
            return Err(Error::Conflict("il run è ancora in corso: fermalo prima di ripristinare i file".into()));
        }
        let res = aiw_tools::checkpoint::rewind(&self.0.dirs.checkpoints(), run_id)?;
        self.record_audit(&AuditEntry {
            id: new_id("aud"),
            ts: now_rfc3339(),
            run_id: Some(run_id.into()),
            actor: "user".into(),
            action: "checkpoint.rewind".into(),
            tool: None,
            decision: None,
            detail: format!(
                "ripristinati {}, eliminati {}, esterni {}, falliti {} (previsti {} + {})",
                res.restored.len(),
                res.deleted.len(),
                res.external.len(),
                res.failed.len(),
                info.restore.len(),
                info.delete.len()
            ),
        });
        Ok(res)
    }

    // ------------------------------------------------------------------ OpenAI-compatible gateway
    /// Model ids exposed on `/v1/models`: inference profiles, system models and local GGUF files.
    pub fn gateway_models(&self) -> Vec<String> {
        let mut v: Vec<String> = self
            .profiles()
            .unwrap_or_default()
            .into_iter()
            .filter(|p| self.ensure_runtime_allowed(&p.runtime_id, false).is_ok())
            .map(|p| p.id)
            .collect();
        v.extend(self.0.models.read().unwrap().iter().filter(|m| m.format == "gguf").map(|m| m.id.clone()));
        v.extend(self.available_system_models().into_iter().map(|m| m.id));
        let mut seen = HashSet::new();
        v.retain(|id| seen.insert(id.clone()));
        v
    }
    pub async fn preview_system_model(&self, id: &str, prompt: &str) -> Result<String> {
        use aiw_runtimes::{ChatDelta, ChatRequest, Msg};
        use futures::StreamExt;
        let prompt = prompt.trim();
        if prompt.is_empty() || prompt.chars().count() > 2000 {
            return Err(Error::Invalid("Scrivi una richiesta da 1 a 2000 caratteri.".into()));
        }
        // A system model (Apple Intelligence…) or a model downloaded on this device.
        let (backend, model_name) = if let Some(model) = self.available_system_models().into_iter().find(|m| m.id == id) {
            (self.0.runtimes.backend(&model.runtimes[0], Some(id)).await?, id.to_string())
        } else if self.models().iter().any(|m| m.id == id && m.origin != "system") {
            self.gateway_backend(id).await?
        } else {
            return Err(Error::NotFound("Modello non disponibile su questo dispositivo.".into()));
        };
        let cancel = CancellationToken::new();
        let _guard = cancel.clone().drop_guard();
        tokio::time::timeout(std::time::Duration::from_secs(90), async {
            let mut stream = backend
                .chat(
                    ChatRequest { model: model_name, messages: vec![Msg::user(prompt)], max_tokens: Some(512), ..Default::default() },
                    cancel,
                )
                .await?;
            let mut answer = String::new();
            while let Some(delta) = stream.next().await {
                if let ChatDelta::Text(text) = delta? {
                    answer.push_str(&text);
                }
            }
            if answer.is_empty() {
                return Err(Error::Runtime("Il modello non ha restituito una risposta.".into()));
            }
            Ok(answer)
        })
        .await
        .map_err(|_| Error::Runtime("Il modello non ha risposto entro 90 secondi. Riprova.".into()))?
    }

    /// Centralized backend-opening guard: enforces `privacy.allow_cloud_models` before opening any
    /// `kind == "remote"` runtime across chat, gateway, proactive checks, and workflows, and merges
    /// saved per-model load defaults underneath incoming profile/router `load` overrides
    /// (`profile/router > model default > global runtime setting > manifest default`).
    pub(crate) async fn open_backend_with_privacy(
        &self,
        runtime_id: &str,
        model: Option<&str>,
        mut opts: aiw_runtimes::BackendOptions<'_>,
    ) -> Result<Arc<dyn ChatBackend>> {
        if !self.allow_cloud_models() && self.is_remote_runtime(runtime_id) {
            return Err(self.cloud_egress_blocked_error(runtime_id));
        }
        if let Some(cfg) = model.and_then(|m| self.model_load_config(m).ok().flatten()) {
            opts.load = aiw_runtimes::LoadOverrides::from_model_config(&cfg).overlay(&opts.load);
        }
        self.0.runtimes.backend_for_with_privacy(runtime_id, model, opts).await
    }

    /// Centralized backend-opening guard with default privacy hooks.
    pub(crate) async fn open_backend(
        &self,
        runtime_id: &str,
        model: Option<&str>,
        load: aiw_runtimes::LoadOverrides,
        adapters: &[aiw_core::api::AdapterRef],
    ) -> Result<Arc<dyn ChatBackend>> {
        self.open_backend_with_privacy(
            runtime_id,
            model,
            aiw_runtimes::BackendOptions {
                load,
                adapters,
                hooks: aiw_runtimes::PrivacyHooks::default(),
                restart_policy: aiw_runtimes::RestartPolicy::Normal,
            },
        )
        .await
    }

    /// Convenience wrapper around [`open_backend`](Self::open_backend) with default overrides/adapters.
    pub(crate) async fn open_backend_simple(&self, runtime_id: &str, model: Option<&str>) -> Result<Arc<dyn ChatBackend>> {
        self.open_backend(runtime_id, model, aiw_runtimes::LoadOverrides::default(), &[]).await
    }

    /// Resolves a gateway model name to a backend and the model to send to it.
    pub async fn gateway_backend(&self, model: &str) -> Result<(Arc<dyn ChatBackend>, String)> {
        match self.profile(model) {
            Ok(p) => {
                self.ensure_runtime_allowed(&p.runtime_id, false)?;
                let load = aiw_runtimes::LoadOverrides::from_inference_params(&p.params);
                return Ok((self.open_backend(&p.runtime_id, Some(&p.model), load, &p.params.adapters).await?, p.model));
            }
            Err(e) if e.is_denied() => return Err(e),
            Err(_) => {}
        }
        if let Some(local) = self.available_system_models().into_iter().find(|m| m.id == model) {
            let runtime = &local.runtimes[0];
            self.ensure_runtime_allowed(runtime, false)?;
            return Ok((self.open_backend_simple(runtime, Some(model)).await?, model.to_string()));
        }
        if self.0.models.read().unwrap().iter().any(|m| m.id == model) {
            // A bare local GGUF: llama-server when it is there, else the in-process engine.
            let avail = defaults::Availability::from_runtimes(&self.0.runtimes.list());
            let runtime = avail.gguf_runtime().unwrap_or("llama-server");
            self.ensure_runtime_allowed(runtime, false)?;
            return Ok((self.open_backend_simple(runtime, Some(model)).await?, model.to_string()));
        }
        if let Some((rt, m)) = model.split_once('/') {
            if self.0.runtimes.manifest(rt).is_ok() {
                self.ensure_runtime_allowed(rt, false)?;
                return Ok((self.open_backend_simple(rt, Some(m)).await?, m.to_string()));
            }
        }
        let p = self.fallback_profile()?;
        self.ensure_runtime_allowed(&p.runtime_id, false)?;
        let load = aiw_runtimes::LoadOverrides::from_inference_params(&p.params);
        Ok((self.open_backend(&p.runtime_id, Some(&p.model), load, &p.params.adapters).await?, p.model))
    }

    /// Profile used when a gateway client names no known model: `default`, else the profile of the
    /// default agent (`agent.default`), else the first profile (`default` may have been deleted).
    /// Skips remote profiles when `privacy.allow_cloud_models` is false or `routing.mode` is `local_only`.
    fn fallback_profile(&self) -> Result<InferenceProfile> {
        let allow_remote = self.allow_cloud_models() && self.routing_mode().allows_remote();
        let allowed = |p: &InferenceProfile| allow_remote || !self.is_remote_runtime(&p.runtime_id);
        match self.profile("default") {
            Ok(p) => return Ok(p),
            Err(e) if e.is_denied() => return Err(e),
            Err(_) => {}
        }
        let agent = self.0.config.get_str("agent.default").unwrap_or_else(|| "operator".into());
        if let Ok(a) = self.agent(&agent) {
            match self.profile(&a.inference_profile) {
                Ok(p) => return Ok(p),
                Err(e) if e.is_denied() => return Err(e),
                Err(_) => {}
            }
        }
        let profiles = self.profiles()?;
        if let Some(p) = profiles.iter().find(|p| allowed(p)) {
            return Ok(p.clone());
        }
        if !self.allow_cloud_models() {
            if let Some(remote) = profiles.iter().find(|p| self.is_remote_runtime(&p.runtime_id)) {
                return Err(self.cloud_egress_blocked_error(&remote.runtime_id));
            }
        }
        Err(Error::NotFound("nessun profilo di inferenza: creane uno in Agenti → Profili".into()))
    }

    /// Runs one tool on behalf of an external caller (workflow, MCP client, API) with the
    /// workspace defaults: policy from `policy.mode` + rules, approvals in the global inbox,
    /// sandbox from `sandbox.mode`, audit trail.
    pub async fn execute_tool(
        &self,
        run_id: &str,
        actor_kind: &str,
        actor: &str,
        tool: &str,
        args: Value,
    ) -> Result<aiw_tools::ToolOutput> {
        let reg = self.tool_registry();
        let t = reg.get(tool).ok_or_else(|| Error::NotFound(format!("tool {tool} non trovato")))?;
        if !reg.is_enabled(tool) {
            return Err(Error::Denied(format!("il tool {tool} è disattivato")));
        }
        // A management tool works only in a chat run the server started for a person. From here
        // (a workflow, an MCP client) it never does, so nobody is asked to confirm it either. The
        // agent loop asks the same question before its own confirmation (`RunHost::refuse_tool`).
        if let Some(why) = management::refusal(self, run_id, tool) {
            return Err(Error::Denied(why));
        }
        // Tools marked `explicit_grant()` are never covered by wildcards and are refused on direct
        // execution paths (`/mcp`, workflow tool steps) before policy evaluation or approval requests.
        if t.explicit_grant() {
            return Err(Error::Denied(format!("il tool {tool} richiede una concessione esplicita e non può essere eseguito direttamente")));
        }
        if let Err(why) = t.available() {
            return Err(Error::Unsupported(why));
        }
        let mode = self.0.config.get_str("policy.mode").unwrap_or_else(|| "ask".into());
        let policy = Policy::new(mode, self.run_rules(), aiw_tools::shell::sandbox_backend().is_some());
        let subject = t.subject(&args);
        let audit = |decision: &str| {
            self.record_audit(&AuditEntry {
                id: new_id("aud"),
                ts: now_rfc3339(),
                run_id: Some(run_id.into()),
                actor: actor_kind.into(),
                action: "tool".into(),
                tool: Some(tool.into()),
                decision: Some(decision.into()),
                detail: format!("{actor}: {}", subject.clone().unwrap_or_default()),
            });
        };
        match policy.evaluate(tool, t.risk(), subject.as_deref(), false) {
            aiw_agent::Decision::Allow => audit("allow"),
            aiw_agent::Decision::Deny(r) => {
                audit("deny");
                return Err(Error::Denied(format!("negato dalla policy: {r}")));
            }
            aiw_agent::Decision::Ask(reason) => {
                let req = ApprovalRequest {
                    id: new_id("apr"),
                    run_id: run_id.into(),
                    tool: tool.into(),
                    args: args.clone(),
                    reason: format!("{actor}: {reason}"),
                    risk: aiw_agent::policy::risk_level(t.risk()).into(),
                };
                match self.wait_approval_outcome(req, None, self.approval_timeout()).await {
                    ApprovalOutcome::Allowed => {}
                    ApprovalOutcome::Denied => {
                        audit("rejected");
                        return Err(Error::Denied("rifiutato dall'utente".into()));
                    }
                    ApprovalOutcome::TimedOut => {
                        audit("timeout");
                        return Err(Error::Denied(
                            "nessuna risposta entro il tempo limite (approvals.timeout_s): richiesta rifiutata".into(),
                        ));
                    }
                }
                audit("approved");
            }
        }
        let mut ctx = ToolContext::new(run_id, self.workspace_root());
        ctx.sandbox = SandboxMode::parse(&self.0.config.get_str("sandbox.mode").unwrap_or_else(|| "workspace-write".into()));
        ctx.shell = self.shell_sandbox();
        self.apply_folders(&mut ctx);
        ctx.checkpoint_dir = Some(self.0.dirs.checkpoints());
        ctx.allow_domains = self.0.config.get("network.allow_domains").and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default();
        t.call(args, &ctx).await
    }

    /// Runs an agent to completion and returns `(final answer, session id)`. Reuses
    /// `session_id` when given, otherwise creates a session titled `title`.
    pub async fn run_agent_task(&self, agent_id: &str, prompt: &str, session_id: Option<&str>, title: &str) -> Result<(String, String)> {
        let session_id = match session_id {
            Some(s) => s.to_string(),
            None => self.create_session(agent_id, Some(title.to_string()))?.id,
        };
        let mut rx = self.subscribe();
        let run_id = self.start_run(&session_id, prompt.to_string()).await?;
        // If the caller stops waiting (a workflow step timeout, a dropped task) the agent run must
        // not go on in the background.
        struct CancelOnDrop<'a>(&'a Engine, &'a str);
        impl Drop for CancelOnDrop<'_> {
            fn drop(&mut self) {
                let _ = self.0.cancel_run(self.1);
            }
        }
        let cancel_guard = CancelOnDrop(self, &run_id);
        loop {
            if self.run_done(&run_id) {
                break;
            }
            match tokio::time::timeout(Duration::from_secs(1), rx.recv()).await {
                Ok(Ok(m)) if m.run_id == run_id && m.event.event.is_terminal() => break,
                _ => {}
            }
        }
        std::mem::forget(cancel_guard);
        // Let the run task persist its messages.
        for _ in 0..50 {
            if self.0.store.session(&session_id).ok().and_then(|s| s.last_status).as_deref() != Some("running") {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        if let Some(err) = self.run_events(&run_id).iter().find_map(|e| {
            if let AgEvent::RunError { message, .. } = &e.event.event {
                Some(message.clone())
            } else {
                None
            }
        }) {
            return Err(Error::Runtime(err));
        }
        let text = self
            .messages(&session_id)?
            .into_iter()
            .rev()
            .find(|m| m.role == "assistant" && !m.content.is_empty())
            .map(|m| m.content)
            .unwrap_or_default();
        Ok((text, session_id))
    }

    /// Tool execution for workflows and the API (policy + approval apply).
    /// How the policy reads a shell command line (the rule tester shows it).
    pub fn analyze_command(&self, command: &str) -> aiw_core::api::CommandAnalysis {
        let a = aiw_agent::shellparse::analyze(command, aiw_agent::shellparse::Flavor::native());
        aiw_core::api::CommandAnalysis { commands: a.commands, also: a.also, confident: a.confident }
    }

    /// The registry tools are looked up in (tests of other crates add fake tools to it).
    pub fn tool_registry(&self) -> Arc<ToolRegistry> {
        self.0.tools.clone()
    }
}

/// Checks an MCP server configuration before it is stored: a name, a known transport, the
/// command of a `stdio` server, a valid `http(s)` address for an `http` one.
fn validate_mcp(cfg: &McpServerConfig) -> Result<()> {
    if cfg.name.trim().is_empty() {
        return Err(Error::Invalid("serve un nome".into()));
    }
    match cfg.transport.as_str() {
        "stdio" => {
            if cfg.command.as_deref().is_none_or(|c| c.trim().is_empty()) {
                return Err(Error::Invalid("un server MCP stdio richiede il comando da avviare".into()));
            }
            if !["off", "read-only", "workspace-write"].contains(&cfg.sandbox.as_str()) {
                return Err(Error::Invalid(format!("isolamento `{}` non valido: usa off, read-only o workspace-write", cfg.sandbox)));
            }
            if cfg.sandbox != "off" && !aiw_tools::sandbox::can_wrap_process() {
                return Err(Error::Unsupported(
                    "su questo sistema i server MCP non si possono isolare (su Windows non è disponibile, su Linux serve bubblewrap): scegli «Nessuno»".into(),
                ));
            }
        }
        "http" => {
            let url = cfg.url.as_deref().map(str::trim).filter(|u| !u.is_empty());
            let Some(url) = url else {
                return Err(Error::Invalid("un server MCP http richiede l'indirizzo (url)".into()));
            };
            match reqwest::Url::parse(url) {
                Ok(u) if matches!(u.scheme(), "http" | "https") && u.host_str().is_some() => {}
                _ => return Err(Error::Invalid(format!("indirizzo MCP non valido: {url} (serve un URL http o https)"))),
            }
        }
        other => return Err(Error::Invalid(format!("trasporto MCP `{other}` non valido: usa stdio o http"))),
    }
    Ok(())
}

/// Registers in-process llama.cpp as the `llama-embedded` runtime with its current settings.
/// Title of a new session: the first non-empty line of its first message, at most 60 chars.
fn session_title(input: &str) -> String {
    input.lines().map(str::trim).find(|l| !l.is_empty()).map(|l| l.chars().take(60).collect()).unwrap_or_else(|| "Sessione".into())
}

/// Maximum size in characters of a workflow file read from `<workspace>/.aiw/workflows`.
const MAX_WORKSPACE_WORKFLOW_CHARS: usize = 256 * 1024;

/// A workflow file inside the working folder is repository content: whoever wrote the repository
/// could schedule commands with it. It is imported disabled; once the user enables it from the
/// app the choice holds only while the file stays exactly as it was when it was enabled.
fn workspace_workflow(mut wf: WorkflowDef, stored: Option<&WorkflowDef>) -> WorkflowDef {
    let unchanged = stored.map(|st| WorkflowDef { enabled: wf.enabled, ..st.clone() } == wf).unwrap_or(false);
    wf.enabled = unchanged && stored.map(|st| st.enabled).unwrap_or(false);
    wf
}

#[cfg(feature = "llama-embedded")]
fn register_embedded(runtimes: &RuntimeRegistry, resolver: aiw_runtimes::ModelResolver) {
    let s = runtimes.settings("llama-embedded").unwrap_or_default();
    let settings = aiw_runtimes::embedded::EmbeddedSettings {
        ctx_size: s.get("ctx_size").and_then(|v| v.as_u64()).unwrap_or(8192) as u32,
        gpu_layers: s.get("gpu_layers").and_then(|v| v.as_u64()).unwrap_or(999) as u32,
        threads: None,
    };
    runtimes.register_bridge("llama-embedded", Arc::new(aiw_runtimes::embedded::EmbeddedLlama::new(resolver, settings)));
}

/// Registers ONNX Runtime GenAI (loaded at run time, see `aiw_runtimes::ortgenai`) as `ort-genai`.
#[cfg(not(target_os = "ios"))]
fn register_ort_genai(runtimes: &RuntimeRegistry, resolver: aiw_runtimes::ModelResolver) {
    let s = runtimes.settings("ort-genai").unwrap_or_default();
    let d = aiw_runtimes::ortgenai::OrtGenAiSettings::default();
    let settings = aiw_runtimes::ortgenai::OrtGenAiSettings {
        library_path: s.get("library_path").and_then(|v| v.as_str()).unwrap_or_default().to_string(),
        execution_provider: s.get("execution_provider").and_then(|v| v.as_str()).unwrap_or(&d.execution_provider).to_string(),
        max_length: s.get("max_length").and_then(|v| v.as_u64()).map(|v| v as u32).unwrap_or(d.max_length),
    };
    runtimes.register_bridge("ort-genai", Arc::new(aiw_runtimes::ortgenai::OrtGenAi::new(resolver, settings)));
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_attachments;
#[cfg(test)]
mod tests_auto;
#[cfg(test)]
mod tests_background;
#[cfg(test)]
mod tests_backup;
#[cfg(test)]
mod tests_brief;
#[cfg(test)]
mod tests_channels;
#[cfg(test)]
mod tests_confined;
#[cfg(test)]
mod tests_contexts;
#[cfg(test)]
mod tests_drafts;
#[cfg(test)]
mod tests_eval;
#[cfg(test)]
mod tests_vault;
// The folders of the person exist on macOS only; the tests use canonicalised temp dirs (verbatim paths on Windows).
#[cfg(test)]
mod tests_compaction;
#[cfg(test)]
mod tests_credentials;
#[cfg(all(test, unix))]
mod tests_folders;
#[cfg(test)]
mod tests_fork;
#[cfg(test)]
mod tests_hardening;
#[cfg(test)]
mod tests_harness;
#[cfg(test)]
mod tests_inference;
#[cfg(test)]
mod tests_isolation;
#[cfg(test)]
mod tests_kb;
#[cfg(test)]
mod tests_learning;
#[cfg(test)]
mod tests_mcp;
#[cfg(test)]
mod tests_memory;
#[cfg(test)]
mod tests_optimize;
#[cfg(test)]
mod tests_proactive;
#[cfg(test)]
mod tests_queue;
#[cfg(test)]
mod tests_roles;
#[cfg(test)]
mod tests_router;
#[cfg(test)]
mod tests_routing;
#[cfg(test)]
mod tests_search;
#[cfg(test)]
mod tests_session_model;
#[cfg(test)]
mod tests_tasks;
#[cfg(test)]
mod tests_temporary;
#[cfg(test)]
mod tests_thinking;
#[cfg(test)]
mod tests_tls;
#[cfg(test)]
mod tests_traces;
#[cfg(test)]
mod tests_train;
#[cfg(test)]
mod tests_tts;
#[cfg(test)]
mod tests_validation;
#[cfg(test)]
mod tests_web_search;
#[cfg(test)]
mod tests_workflow;
#[cfg(test)]
mod tests_workspace_events;

fn splice_audit_messages(stored: Vec<ChatMessage>, audits: Vec<(Option<String>, ChatMessage)>) -> Vec<ChatMessage> {
    if audits.is_empty() {
        return stored;
    }
    let mut by_msg_id: HashMap<String, Vec<ChatMessage>> = HashMap::new();
    let mut trailing: Vec<ChatMessage> = Vec::new();
    let stored_ids: HashSet<&str> = stored.iter().map(|m| m.id.as_str()).collect();
    for (anchor, msg) in audits {
        match anchor {
            Some(id) if stored_ids.contains(id.as_str()) => by_msg_id.entry(id).or_default().push(msg),
            _ => trailing.push(msg),
        }
    }
    let mut out = Vec::with_capacity(stored.len() + trailing.len());
    for msg in stored {
        if let Some(prefix) = by_msg_id.remove(&msg.id) {
            out.extend(prefix);
        }
        out.push(msg);
    }
    out.extend(trailing);
    out
}

fn sandbox_rank(s: &str) -> u8 {
    match s {
        "read-only" => 0,
        "workspace-write" => 1,
        _ => 2,
    }
}

/// Lowercase ASCII words joined by `-`, truncated to `max_len` with no trailing `-`.
/// Returns an empty string when `input` contains no ASCII alphanumeric characters.
pub(crate) fn slug(input: &str, max_len: usize) -> String {
    let out: String = input.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    out.split('-')
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("-")
        .chars()
        .take(max_len)
        .collect::<String>()
        .trim_end_matches('-')
        .to_string()
}

#[cfg(test)]
mod slug_tests {
    use super::slug;

    #[test]
    fn slug_lowercases_collapses_and_trims_trailing_dashes_after_truncation() {
        assert_eq!(slug("Studio PC #2", 32), "studio-pc-2");
        assert_eq!(slug("qwen3-0.6b-q8_0", 40), "qwen3-0-6b-q8-0");
        assert_eq!(slug("  ---!!!  ", 48), "");
        // Truncating right on a dash boundary must trim the trailing dash.
        let on_boundary = format!("{}-tail", "a".repeat(31));
        assert_eq!(slug(&on_boundary, 32), "a".repeat(31));
        assert_eq!(slug("hello---world", 48), "hello-world");
    }
}

#[cfg(test)]
mod telemetry_tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

    #[tokio::test]
    async fn engine_telemetry_caches_within_ttl_refreshes_after_expiry_and_stays_deterministic_after_set_device() {
        let data = tempfile::tempdir().unwrap();
        let ws = tempfile::tempdir().unwrap();
        let mut dev = DeviceProfile {
            id: "dev_tel".into(),
            name: "Studio-PC".into(),
            os: "linux".into(),
            os_version: "Ubuntu".into(),
            arch: "x86_64".into(),
            form_factor: "desktop".into(),
            cpu: aiw_core::api::CpuInfo { brand: "CPU".into(), cores: 8, threads: 16, features: vec![] },
            memory_mb: 65536,
            available_memory_mb: 40000,
            accelerators: vec![
                aiw_core::api::Accelerator {
                    kind: "cpu".into(),
                    name: "CPU".into(),
                    vendor: None,
                    memory_mb: None,
                    memory_used_mb: None,
                    memory_free_mb: None,
                    driver: None,
                    details: None,
                },
                aiw_core::api::Accelerator {
                    kind: "cuda".into(),
                    name: "RTX 4090".into(),
                    vendor: Some("NVIDIA".into()),
                    memory_mb: Some(24564),
                    memory_used_mb: Some(12000),
                    memory_free_mb: Some(12564),
                    driver: None,
                    details: None,
                },
            ],
            tier: "xl".into(),
        };
        let e = Engine::new(EngineOptions {
            data_dir: Some(data.path().to_path_buf()),
            workspace_root: Some(ws.path().to_path_buf()),
            mode: "embedded".into(),
            device: Some(dev.clone()),
            offline: true,
            ..Default::default()
        })
        .await
        .unwrap();

        // Synthetic profile stays deterministic and never calls live host probes.
        let t0 = e.telemetry().await;
        assert_eq!(t0.memory_mb, 65536);
        assert_eq!(t0.available_memory_mb, 40000);
        assert_eq!(t0.accelerators.len(), 1);
        assert_eq!(t0.accelerators[0].memory_used_mb, Some(12000));

        // Live probes are cached within TTL and refreshed after TTL expires.
        let ram_calls = Arc::new(AtomicUsize::new(0));
        let vram_calls = Arc::new(AtomicUsize::new(0));
        let avail = Arc::new(AtomicU64::new(38912));
        let vram_used = Arc::new(AtomicU64::new(19866));

        let rc = ram_calls.clone();
        let av = avail.clone();
        let vc = vram_calls.clone();
        let vu = vram_used.clone();
        e.set_live_telemetry_probes(
            Arc::new(move || {
                rc.fetch_add(1, Ordering::SeqCst);
                av.load(Ordering::SeqCst)
            }),
            Arc::new(move |profile, _| {
                vc.fetch_add(1, Ordering::SeqCst);
                let used = vu.load(Ordering::SeqCst);
                profile
                    .accelerators
                    .iter()
                    .filter(|a| a.kind != "cpu")
                    .map(|a| aiw_core::api::AcceleratorMemory {
                        kind: a.kind.clone(),
                        name: a.name.clone(),
                        memory_mb: a.memory_mb,
                        memory_used_mb: Some(used),
                        memory_free_mb: a.memory_mb.map(|t| t.saturating_sub(used)),
                    })
                    .collect()
            }),
            Duration::from_millis(60),
        );

        let t1 = e.telemetry().await;
        assert_eq!(t1.available_memory_mb, 38912);
        assert_eq!(t1.accelerators[0].memory_used_mb, Some(19866));
        assert_eq!(ram_calls.load(Ordering::SeqCst), 1);
        assert_eq!(vram_calls.load(Ordering::SeqCst), 1);

        // Second call within TTL hits the cache.
        avail.store(30000, Ordering::SeqCst);
        vram_used.store(22000, Ordering::SeqCst);
        let t2 = e.telemetry().await;
        assert_eq!(t2.available_memory_mb, 38912);
        assert_eq!(t2.accelerators[0].memory_used_mb, Some(19866));
        assert_eq!(ram_calls.load(Ordering::SeqCst), 1);
        assert_eq!(vram_calls.load(Ordering::SeqCst), 1);

        // After TTL expires, probes run again and update the cached values.
        tokio::time::sleep(Duration::from_millis(75)).await;
        let t3 = e.telemetry().await;
        assert_eq!(t3.available_memory_mb, 30000);
        assert_eq!(t3.accelerators[0].memory_used_mb, Some(22000));
        assert_eq!(ram_calls.load(Ordering::SeqCst), 2);
        assert_eq!(vram_calls.load(Ordering::SeqCst), 2);

        // Engine::set_device switches back to deterministic synthetic mode.
        dev.available_memory_mb = 50000;
        dev.accelerators[1].memory_used_mb = Some(4096);
        e.set_device(dev);
        let t4 = e.telemetry().await;
        assert_eq!(t4.available_memory_mb, 50000);
        assert_eq!(t4.accelerators[0].memory_used_mb, Some(4096));
        assert_eq!(ram_calls.load(Ordering::SeqCst), 2);
        assert_eq!(vram_calls.load(Ordering::SeqCst), 2);
    }
}
