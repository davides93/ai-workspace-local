// API contract shared by every transport (Tauri IPC, HTTP+SSE, mock).
// Mirrors the Rust types in crates/aiw-core/src/{api,events}.rs and the model hub contract in
// docs/architecture/model-hub.md — keep them in sync.

export type Platform = "windows" | "macos" | "linux" | "android" | "ios" | "web";

export type AcceleratorKind =
  "cpu" | "cuda" | "rocm" | "metal" | "vulkan" | "sycl" | "opencl" | "directml" | "npu" | "coreml" | "qnn" | "webgpu";

export interface Accelerator {
  kind: AcceleratorKind;
  name: string;
  vendor?: string;
  memory_mb?: number;
  memory_used_mb?: number;
  memory_free_mb?: number;
  driver?: string;
  details?: string;
}

export interface AcceleratorMemory {
  kind: AcceleratorKind;
  name: string;
  memory_mb?: number;
  memory_used_mb?: number;
  memory_free_mb?: number;
}

export interface SystemTelemetry {
  memory_mb: number;
  available_memory_mb: number;
  accelerators: AcceleratorMemory[];
}

export type DeviceTier = "xs" | "s" | "m" | "l" | "xl";

export interface DeviceProfile {
  id: string;
  name: string;
  os: Platform;
  os_version: string;
  arch: string;
  form_factor: "desktop" | "laptop" | "phone" | "tablet" | "server";
  cpu: { brand: string; cores: number; threads: number; features: string[] };
  memory_mb: number;
  available_memory_mb: number;
  accelerators: Accelerator[];
  tier: DeviceTier;
}

/** Docker/Podman of the computer (GET /api/containers). Read-only facts; `hint` is the one next step. */
export interface ContainerEngine {
  engine: "docker" | "podman";
  installed: boolean;
  version?: string | null;
  running: boolean;
  compose: boolean;
  rootless?: boolean | null;
  cpus?: number | null;
  memory_mb?: number | null;
}
export type ContainerState = "ready" | "compose_missing" | "engine_stopped" | "not_installed" | "unsupported";
export interface ContainerStatus {
  state: ContainerState;
  engine?: "docker" | "podman" | null;
  hint: "none" | "install_docker" | "start_docker" | "install_compose";
  engines: ContainerEngine[];
  os: string;
}

export interface SystemInfo {
  version: string;
  mode: "embedded" | "daemon" | "demo";
  data_dir: string;
  workspace_root: string;
  /** Mac App Store build (App Sandbox): no external programs, the agents work in the app's own folder. */
  sandboxed?: boolean;
  /** The person can hand more folders of the computer to the agents (Mac App Store build): see `FoldersInfo`. */
  folder_access?: boolean;
  /** Sandbox that contains shell commands here: `bwrap`, `sandbox-exec`, `windows-low-integrity`; absent when there is none. */
  shell_sandbox?: string;
  /** MCP stdio servers can be isolated on this machine (not on Windows). */
  mcp_sandbox?: boolean;
  uptime_s: number;
  pairing_code?: string;
  device: DeviceProfile;
  peers: PeerDevice[];
}

/** Shutdown counts returned by POST /api/kill (`Engine::kill`). */
export interface KillResult {
  runs: number;
  workflows: number;
  approvals: number;
  questions: number;
  secret_requests: number;
  training: number;
  channels: number;
  sidecars: number;
  browser: boolean;
}

/** A folder of the computer the person lets the agents use besides the workspace (Mac App Store build). */
export interface FolderGrant {
  id: string;
  /** Last component of the path. */
  name: string;
  /** Where it is now; empty when it cannot be opened. */
  path: string;
  /** False when the permission could not be reopened (folder gone or renamed): the agents do not see it. */
  available: boolean;
  /** Why it is not available. */
  problem?: string;
  added: string;
}

export interface FoldersInfo {
  /** This build lets the person grant folders. */
  supported: boolean;
  folders: FolderGrant[];
}

/** Result of adding folders from the macOS panel. */
export interface FoldersAdded extends FoldersInfo {
  /** Folders added now. */
  added: number;
  /** Folders refused, each with the reason in a sentence. */
  refused: string[];
}

export interface DiscoveredDevice {
  id: string;
  name: string;
  os: string;
  tier: string;
  version: string;
  address: string;
  last_seen: string;
}

/** An access token as the API lists it (never the secret). */
export interface ApiTokenInfo {
  id: string;
  name: string;
  /** owner: this computer's own app and CLI; device: a paired phone or computer; gateway: an app of the person. */
  kind: "owner" | "device" | "gateway";
  device_id?: string;
  /** First characters of the token, with an ellipsis. */
  prefix: string;
  scopes: string[];
  created_at: string;
  last_used_at?: string;
  last_used_ip?: string;
  expires_at?: string;
  revoked_at?: string;
}
/** A token right after creation or rotation: the only time the secret is shown. */
export interface ApiTokenCreated extends ApiTokenInfo {
  token: string;
}
export interface ApiTokenCreate {
  name: string;
  kind?: "gateway" | "device";
  expires_in_days?: number;
  scopes?: string[];
}
/** A certificate that is chosen but not served until the restart. */
export interface TlsPending {
  fingerprint: string;
  fingerprint_of: "ca" | "certificate";
  names: string[];
  expires_at?: string;
}
export interface TlsStatus {
  mode: "off" | "self_signed" | "files";
  active: boolean;
  lan: boolean;
  port: number;
  /** SHA-256 as AB:CD:… */
  fingerprint?: string;
  fingerprint_of?: "ca" | "certificate";
  names: string[];
  expires_at?: string;
  /** The certificate of the saved setting, while the listener still serves another one (the fields above). */
  pending?: TlsPending;
  error?: string;
  /** The CA of the saved setting can be downloaded: with `pending`, its fingerprint is the one in there. */
  ca_available: boolean;
  /** Plain HTTP beyond this computer. */
  warning: boolean;
}

/**
 * Whether the secrets are encrypted on disk (`GET /api/security/secrets`): `active` = sealed with a key held by the system keychain;
 * `off` = switched off by the setting; `unavailable` = there is a keychain but it cannot be used now; `key_lost` = sealed values
 * exist and their key is not in the keychain; `not_used` = this build or process does not use a keychain. Counts only, never a value.
 */
export interface SecretsAtRest {
  state: "active" | "off" | "unavailable" | "key_lost" | "not_used";
  backend?: string;
  detail?: string;
  encrypted: number;
  plain: number;
  unreadable: number;
}

export interface MeshState {
  /** mDNS discovery running (the LAN server is on). */
  discovery: boolean;
  /** This device's address on the LAN, when reachable. */
  address: string | null;
  discovered: DiscoveredDevice[];
  peers: PeerDevice[];
}

/** Voice mode: which speech-to-text backend would be used, and the voice settings. */
export interface VoiceStatus {
  available: boolean;
  runtime: string | null;
  model: string | null;
  /** e.g. "whisper.cpp server · ggml-small-q8_0" */
  backend: string | null;
  /** Why voice is unavailable, or what to do to enable it. */
  detail: string | null;
  /** ISO 639-1 code or "auto". */
  language: string;
  /** Preferred local system voice for replies ("" = first one for the language). */
  tts_voice: string;
  models: string[];
  /** Neural speech (Piper, a speech server): what reads replies aloud, besides the system voices. */
  tts: TtsStatus;
}

/** A voice of a neural speech engine. */
export interface TtsVoice {
  id: string;
  name: string;
  /** ISO 639-1 code. */
  language: string;
  engine: "piper" | "openai";
}

export interface TtsStatus {
  /** The setting `voice.tts.engine`. */
  setting: "auto" | "system" | "piper" | "openai";
  /** What would speak: "system" means the voices of the operating system, spoken by the app. */
  engine: "system" | "piper" | "openai";
  /** A neural engine can speak. */
  neural: boolean;
  /** True when the resolved active neural TTS backend targets a non-loopback (remote) host. */
  remote: boolean;
  backend: string | null;
  /** Why a neural engine is not available, or what to do to enable it. */
  detail: string | null;
  voices: TtsVoice[];
  /** Languages the neural engine speaks (empty with `any_language` for a server). */
  languages: string[];
  any_language: boolean;
  /** Voice in use for each language. */
  picks: Record<string, string>;
  speed: number;
  /** Most characters of one request. */
  max_chars: number;
}

/** Request of `POST /api/voice/speak`. */
export interface SpeakRequest {
  text: string;
  language?: string;
  voice?: string;
  speed?: number;
}

/** Synthesised audio: a WAV as base64 (the app's IPC bridge carries JSON only). */
export interface Speech {
  mime: string;
  audio: string;
  backend: string;
  elapsed_ms: number;
}

export interface Transcript {
  text: string;
  language: string | null;
  backend: string;
  duration_ms: number | null;
  elapsed_ms: number;
}

/** What a paired device tells about itself when pairing (absent for peers paired before it existed). */
export interface PeerHardware {
  arch: string;
  tier: string;
  memory_mb: number;
  vram_mb: number;
  accelerators: string[];
  unified_memory: boolean;
}

export interface PeerDevice {
  id: string;
  name: string;
  os: Platform;
  address: string;
  status: "online" | "offline";
  shared_runtimes: string[];
  hardware?: PeerHardware;
}

// ---------- Settings schema (JSON Schema subset → generated forms) ----------
export interface FieldSchema {
  type: "string" | "integer" | "number" | "boolean" | "array" | "object";
  title?: string;
  description?: string;
  default?: unknown;
  enum?: (string | number)[];
  minimum?: number;
  maximum?: number;
  step?: number;
  items?: { type: "string" | "number" | "integer" };
  secret?: boolean;
  advanced?: boolean;
  placeholder?: string;
}

export interface SettingsSchema {
  type: "object";
  properties: Record<string, FieldSchema>;
  required?: string[];
}

// ---------- Runtimes ----------
export type RuntimeKind = "embedded" | "sidecar" | "system" | "remote";
export type RuntimeStatus = "running" | "starting" | "available" | "installable" | "unsupported" | "stopped" | "error";

export interface RuntimeInfo {
  id: string;
  name: string;
  vendor?: string;
  kind: RuntimeKind;
  description: string;
  platforms: Platform[];
  accelerators: AcceleratorKind[];
  formats: string[];
  /** `none`: the runtime has no HTTP API of its own (embedded or bridged in-process). */
  api: "openai" | "ollama" | "native" | "none";
  capabilities: string[];
  status: RuntimeStatus;
  status_detail?: string;
  endpoint?: string;
  loaded_models: string[];
  /** AIW holds the model itself (a process it started or an in-process engine): `unload` frees it. */
  managed?: boolean;
  settings_schema: SettingsSchema;
  settings: Record<string, unknown>;
  install_hint?: string;
  /** AIW can install this runtime by itself on this device (pip into its own environment, Homebrew). */
  install_auto?: boolean;
  homepage?: string;
  /** Format of the LoRA adapters a profile can name (`gguf` file, `mlx`/`peft` folder); missing: the runtime cannot load them. */
  adapter_format?: "gguf" | "mlx" | "peft";
  /** What is sent to this runtime leaves the device. Missing: a server that does not say it. */
  is_external?: boolean;
  /**
   * Masking really applied to what leaves the device; only for an external runtime. `unknown` is not from the server: a
   * setting that decides it was written and the runtimes have not been read again yet (`shared/query/runtimes.ts`).
   */
  cloud_masking?: "mask" | "strict" | "off" | "unknown";
}

/** What installing a runtime takes here (GET /api/runtimes/:id/install-plan). */
export interface InstallPlan {
  runtime_id: string;
  runtime_name: string;
  /** A recipe exists for this OS; otherwise only `hint` (manual instructions) applies. */
  automatic: boolean;
  steps: { title: string; command: string }[];
  prerequisites: { name: string; ok: boolean; hint?: string }[];
  hint?: string;
  homepage?: string | null;
  note: string;
}

/** An installation in progress or finished (POST/GET /api/runtimes/:id/install). */
export interface InstallJob {
  runtime_id: string;
  state: "running" | "done" | "failed";
  /** 1-based step that is running (or ran last). */
  step: number;
  steps: number;
  log: string[];
  error?: string;
}

// ---------- Updates ----------
export type UpdateChannel = "alpha" | "beta" | "rc" | "stable";
export type UpdateState = "idle" | "checking" | "downloading" | "ready" | "installing" | "error";

export interface ReleaseInfo {
  tag: string;
  version: string;
  channel: UpdateChannel;
  /** Release notes (Markdown) as published on GitHub. */
  notes: string;
  published_at?: string | null;
  page: string;
  /** Installer for this OS; missing when the release has none for it. */
  asset?: { name: string; size: number; url: string } | null;
}

/** GET /api/update — current version, channel in use and what the last check found. */
export interface UpdateStatus {
  current: string;
  /** The channel in use (what `auto` resolved to). */
  channel: UpdateChannel;
  /** The setting as saved: auto | stable | beta | alpha. */
  configured: string;
  state: UpdateState;
  available?: ReleaseInfo | null;
  releases?: ReleaseInfo[];
  checked_at?: string | null;
  received: number;
  total: number;
  /** Verified installer on disk. */
  file?: string | null;
  /** What to do next after the installer was started. */
  message?: string | null;
  error?: string | null;
}

// ---------- Backup and diagnostics ----------
export interface BackupManifestFile {
  path: string;
  size: number;
  sha256: string;
}
/** `manifest.json` of a backup archive. */
export interface BackupManifest {
  format: number;
  app: string;
  app_version: string;
  /** Schema of the database inside the archive. */
  schema_version: number;
  created_at: string;
  os: string;
  arch: string;
  /** The archive holds secrets: keep it like the data folder itself. */
  sensitive: boolean;
  /** What was left out, in words. */
  excluded: string[];
  skipped: string[];
  files: BackupManifestFile[];
}
/** POST /api/backup — the archive itself travels as base64 in `data`. */
export interface BackupFile {
  file_name: string;
  size: number;
  sensitive: boolean;
  manifest: BackupManifest;
  data: string;
}
/** POST /api/backup/inspect — every file, size, SHA-256 and path was checked (a bad archive is an error). */
export interface BackupInspect {
  manifest: BackupManifest;
  verified: boolean;
  current_schema_version: number;
  /** False when the database comes from a newer version of the app. */
  restorable_here: boolean;
}

// ---------- Models ----------
export type Fit = "great" | "ok" | "tight" | "no";

/** Can this runtime run a model/variant on the current device? (`reason` explains a "no"). */
export interface RuntimeCompat {
  id: string;
  name: string;
  available: boolean;
  reason: string;
}

export type ModelOrigin = "aiw" | "ollama" | "lmstudio" | "hf-cache" | "manual" | "system";

/** Per-model hardware load defaults that override global runtime settings. */
export interface ModelLoadConfig {
  ctx_size?: number;
  gpu_layers?: number;
  flash_attn?: boolean;
  cache_type?: string;
  threads?: number;
}

export interface LocalModel {
  id: string;
  name: string;
  path?: string;
  format: string;
  size_bytes: number;
  quant?: string;
  params_b?: number;
  context_length?: number;
  arch?: string;
  capabilities: string[];
  /** Ids of `runtime_compat`, available runtimes first. */
  runtimes: string[];
  source?: string;
  /** Empty (`""`, older stores and hand-copied files) is read as `manual`. */
  origin: ModelOrigin | "";
  /** Only models inside `models.dir` can be deleted from the UI. */
  removable: boolean;
  runtime_compat: RuntimeCompat[];
  fit: Fit | "";
  fit_detail: string;
  /** Saved per-model hardware load overrides (overrides global runtime defaults). */
  load_config?: ModelLoadConfig;
}

export interface CatalogModel {
  id: string;
  name: string;
  family: string;
  publisher: string;
  description: string;
  params_b: number;
  active_params_b?: number;
  format: string;
  quant: string;
  size_bytes: number;
  context_length: number;
  capabilities: string[];
  license: string;
  source: { kind: "hf"; repo: string; file: string } | { kind: "system"; runtime: string };
  min_memory_mb: number;
  tags: string[];
  fit: Fit;
  fit_detail: string;
  installed: boolean;
  runtime_compat: RuntimeCompat[];
  /** False for system models (nothing to download). */
  downloadable: boolean;
  /** How well it suits each task, 0 (not suited) to 3 (very good). */
  suitability?: TaskScores;
  /** Licence allows commercial use: false for CC BY-NC weights, absent when the entry does not say. */
  commercial_use?: boolean;
}

export interface TaskScores {
  chat: number;
  agent: number;
  reasoning: number;
  vision: number;
  embeddings: number;
}

/** What the model adviser recommends for: `auto:<task>` (all but embeddings) is an agent's inference profile. */
export type AdviserTask = "chat" | "agent" | "reasoning" | "vision" | "embeddings";

/** A model the adviser proposes, installed (`model` is the local id) or to download (`catalog_id` is set). */
export interface ModelChoice {
  model: string;
  name: string;
  runtime_id: string;
  context: number;
  thinking?: ThinkingMode;
  fit: Fit;
  size_bytes: number;
  catalog_id?: string;
  /** One sentence in Italian. */
  reason: string;
}

export interface TaskAdvice {
  installed: ModelChoice | null;
  /** Set when nothing installed fits the task or something clearly better would. */
  download: ModelChoice | null;
}

/** One way of running a model here, as ranked by the runtime router (`GET /api/route`). */
export interface RouteCandidate {
  rank: number;
  runtime_id: string;
  runtime_name: string;
  /** Model sent to this runtime when it is not the requested one. */
  model?: string;
  accelerator: string;
  /** `all` | `partial` | `none`. */
  offload: "all" | "partial" | "none";
  gpu_layers?: number;
  context: number;
  need_mb: number;
  kv_mb: number;
  kv_estimated: boolean;
  remote: boolean;
  ready: boolean;
  reason: string;
}

export interface RouteExclusion {
  runtime_id: string;
  runtime_name: string;
  reason: string;
  reason_code?: string;
  reason_params?: Record<string, unknown>;
}

export interface RouteDecision {
  model: string;
  wanted_context: number;
  candidates: RouteCandidate[];
  excluded: RouteExclusion[];
  notes: string[];
}

/** `GET /api/recommend`. */
export type Recommendations = { tier: "xs" | "s" | "m" | "l" | "xl" } & Record<AdviserTask, TaskAdvice>;

export type DownloadStatus = "queued" | "running" | "verifying" | "done" | "error" | "cancelled";

/** A download job; `received`/`total` are aggregated over all of its files. */
export interface DownloadProgress {
  id: string;
  model_id: string;
  /** File currently being transferred. */
  file: string;
  received: number;
  total: number;
  status: DownloadStatus;
  error?: string;
  provider: string;
  model_ref: string;
  variant: string;
  files_total: number;
  files_done: number;
  speed_bps: number;
  dest: string;
}

// ---------- Model hub (docs/architecture/model-hub.md §3) ----------
export interface ModelProviderInfo {
  id: string;
  name: string;
  description: string;
  homepage: string;
  /** search | files | auth | multi_file */
  capabilities: string[];
  formats: string[];
  auth: "none" | "optional" | "required";
  auth_configured: boolean;
  endpoint: string;
}

export interface RemoteModel {
  provider: string;
  id: string;
  name: string;
  publisher: string;
  description?: string;
  formats: string[];
  tags: string[];
  capabilities: string[];
  downloads?: number;
  likes?: number;
  updated_at?: string;
  license?: string;
  gated: boolean;
  params_b?: number;
  url: string;
}

export interface SearchPage {
  items: RemoteModel[];
  next_cursor?: string;
}

export interface RemoteFile {
  path: string;
  size_bytes: number;
  sha256?: string;
  role: "weights" | "mmproj" | "config" | "tokenizer" | "other";
}

export interface ModelVariant {
  id: string;
  label: string;
  format: string;
  quant?: string;
  files: RemoteFile[];
  size_bytes: number;
  fit: Fit;
  fit_detail: string;
  recommended: boolean;
  runtimes: RuntimeCompat[];
  installed: boolean;
}

export interface RemoteModelDetail {
  model: RemoteModel;
  revision: string;
  variants: ModelVariant[];
}

/**
 * Body of POST /api/models/pull: the first shape that matches wins on the server. In the hub form
 * `variant` may be left out or empty: the server then picks the only or the recommended variant.
 */
export type PullRequest =
  | { provider: string; model: string; variant?: string; revision?: string }
  | { id: string }
  | { repo: string; file: string }
  | { url: string; file_name?: string; sha256?: string };

export interface ModelSearchParams {
  provider: string;
  q: string;
  format?: string;
  sort?: "downloads" | "likes" | "updated";
  limit?: number;
  cursor?: string;
}

// ---------- Profiles & agents ----------
export interface InferenceProfile {
  id: string;
  name: string;
  description?: string;
  runtime_id: string;
  model: string;
  params: InferenceParams;
}

/** How much a model reasons before answering ("Ragionamento"): `off`, `auto` (where it pays) or `deep` (always, longer). Absent: the model's own default. */
export type ThinkingMode = "off" | "auto" | "deep";

/** Per-run web search preference: `auto` (agent default), `on` (expose and use web_search), or `off` (block web_search for parent and subagents). */
export type WebSearchMode = "auto" | "on" | "off";

export interface InferenceParams {
  temperature?: number;
  top_p?: number;
  max_tokens?: number;
  context?: number;
  thinking?: ThinkingMode;
  /** Most tokens spent reasoning, when the runtime can limit it. */
  thinking_budget?: number;
  adapters?: AdapterRef[];
  /** With the runtime `auto`: the router may also pick a paired device or a remote server. */
  allow_remote?: boolean;
  /** Per-profile GPU offload layers override (`0` = CPU only, `-1` = all). */
  gpu_layers?: number;
  /** Per-profile Flash Attention override. */
  flash_attn?: boolean;
  /** Per-profile KV cache quantization override (`f16`, `q8_0`, `q4_0`). */
  cache_type?: string;
  /** Per-profile CPU thread count override. */
  threads?: number;
  /** Profile the run continues on when this one fails. */
  fallback_profile_id?: string;
}

/** A LoRA adapter on disk: a GGUF file for llama.cpp, a folder for MLX and PEFT. */
export interface AdapterRef {
  path: string;
  /** Strength of the adapter (1 = as trained); the runtime default when missing. */
  scale?: number;
}

export type PolicyMode = "plan" | "ask" | "auto-edit" | "auto" | "yolo";
export type SandboxMode = "read-only" | "workspace-write" | "off";

export interface AgentProfile {
  id: string;
  name: string;
  description: string;
  inference_profile: string;
  system_prompt: string;
  tools: string[];
  mode: PolicyMode;
  sandbox: SandboxMode;
  max_turns: number;
  /** JSON Schema of the final answer (subset: type, properties, required, items, enum, additionalProperties, minItems, maxItems). */
  output_schema?: unknown;
  /** Limits of one run (sub-agents included); a missing value falls back to the `agents.budget.*` settings. */
  budget?: BudgetLimits;
  /** Profiles the router may choose from, one per run, when the setting `routing.bandit` is on. */
  candidate_profiles?: string[];
  /** Models by role inside one run. Absent: one model (`inference_profile`) for everything. */
  roles?: AgentRoles;
  /** Ids of the document collections this agent can search with `kb_search`. Absent or empty: all of them. */
  knowledge?: string[];
  /**
   * Tools a sub-agent of this agent receives, instead of the intersection with the tools of its parent
   * (the Assistente delegates work without offering its own `aiw_*` tools). Absent: the intersection.
   */
  delegate_tools?: string[];
  /** How the agent takes its working method from a harness (`own` or `inherit`); absent when unbound. */
  harness?: AgentHarnessBinding;
  /** Optional sampling & context overrides applied over `InferenceProfile.params` (precedence: RunBody > Session > AgentProfile > InferenceProfile). */
  inference_overrides?: InferenceOverrides;
}

/** The four jobs a model can have inside one run (plan, act, check, summarize). */
export type ModelRole = "plan" | "act" | "check" | "summarize";

/** Profile id of each role (an `auto:*` id is allowed); a role left out uses the agent's own profile. */
export type RoleProfiles = Partial<Record<ModelRole, string>>;

/** `"auto"`: the engine decides from the device class; an object: the profile of each role. */
export type AgentRoles = "auto" | RoleProfiles;

/** What the bandit router knows about a candidate profile: the rewards (thumbs, evaluation tasks) it earned. */
export interface RoutingCandidate {
  profile: string;
  n: number;
  reward_sum: number;
  /** Missing while it was never rewarded. */
  mean?: number;
}

export interface RoutingStats {
  /** The setting `routing.bandit`. */
  enabled: boolean;
  candidates: RoutingCandidate[];
}

/** Each limit is optional; a set one is at least 1 (the backend refuses 0). */
export interface BudgetLimits {
  max_tokens?: number;
  max_turns?: number;
  max_seconds?: number;
}

// ---------- Teams ----------
export type TeamStrategy = "supervisor" | "parallel" | "pipeline";

export interface TeamMember {
  /** A local agent id, or `remote:<id>` for a remote agent. */
  agent: string;
  /** What the member is for (the description the supervisor sees). */
  role: string;
}

/** An agent that runs elsewhere and speaks A2A. Teams use it as `remote:<id>`; the token is always `SECRET_MASK`. */
export interface RemoteAgent {
  id: string;
  name: string;
  /** A2A base URL or the URL of its Agent Card. */
  url: string;
  token: string;
  /** The remote agent to ask for (`metadata.agent`); empty: its default. */
  skill?: string;
  description: string;
  /** A paired device: offered automatically, managed from the devices page. */
  paired?: boolean;
}

/** A group of agents used in chat like one agent: the session's agent id is `team:<id>`. */
export interface TeamDef {
  id: string;
  name: string;
  description: string;
  strategy: TeamStrategy;
  /** Agent that orchestrates the members; required for `supervisor`. */
  supervisor?: string;
  members: TeamMember[];
  /** Agent that merges the member results of a `parallel` team (optional). */
  aggregator?: string;
  budget?: BudgetLimits;
  /** JSON Schema of the final answer (same subset as the agents'). */
  output_schema?: unknown;
}

/** Prefix of a session's agent id that names a team. */
export const TEAM_PREFIX = "team:";
/** Prefix of the id of a remote agent in a team. */
export const REMOTE_PREFIX = "remote:";

/** How automatic routing treats remote/cloud endpoints (`routing.mode`). */
export type RoutingMode = "local_only" | "hybrid_ask" | "hybrid_auto";

// ---------- Sessions, messages, runs ----------
export interface TopicSuggestion {
  topic: string;
  message_id: string;
  reason?: string;
}

export interface SessionsQuery {
  q?: string;
  include_archived?: boolean;
}

export interface JsonSchemaFormat {
  name: string;
  description?: string;
  schema: Record<string, unknown>;
  strict?: boolean;
}

export type ResponseFormat =
  { type: "text" } | { type: "json_object" } | { type: "json_schema"; json_schema: JsonSchemaFormat };

export interface SessionSearchQuery {
  q: string;
  limit?: number;
  include_archived?: boolean;
}

export interface SessionSearchHit {
  session_id: string;
  session_title: string;
  agent_id: string;
  message_id: string;
  snippet: string;
  updated_at: string;
  match_count: number;
}

export interface InferenceOverrides {
  temperature?: number;
  top_p?: number;
  max_tokens?: number;
  context?: number;
  response_format?: ResponseFormat;
}

export interface RunOverrides {
  inference_overrides?: InferenceOverrides;
  system_prompt?: string;
}

export interface SessionPatchInput {
  title?: string;
  profile?: string | null;
  mode?: PolicyMode | null;
  routing_mode?: RoutingMode | null;
  inference_overrides?: InferenceOverrides | null;
  system_prompt?: string | null;
  pinned?: boolean;
  archived?: boolean;
  topic?: string | null;
  dismiss_topic_suggestion?: boolean;
}

export type BranchMode = "prefix" | "suffix_extract";

export interface BranchSessionInput {
  fork_message_id?: string;
  title?: string;
  mode?: BranchMode;
  topic?: string;
}

export interface Session {
  id: string;
  title: string;
  agent_id: string;
  created_at: string;
  updated_at: string;
  last_status?: RunStatus;
  /** Thread visibility kind: `user` (default) or `internal` (e.g. proactive proposal runs). */
  kind?: "user" | "internal";
  /** Parent thread id when this session was branched from another thread. */
  parent_id?: string;
  /** Message id in the parent thread where this branch forked. */
  fork_message_id?: string;
  /** Lightweight topic label inferred for this thread. */
  topic?: string;
  /** Timestamp when the thread was pinned to the top of the sidebar. */
  pinned_at?: string;
  /** Timestamp when the thread was archived. */
  archived_at?: string;
  /** Optional non-blocking suggestion to split a shifted topic into a linked child thread. */
  topic_suggestion?: TopicSuggestion;
  /** Present when the session works in its own git worktree (branch `aiw/<id>`). */
  worktree?: WorktreeInfo;
  /** Present when the conversation comes from a channel: `telegram` | `slack` | `email`, or `shared` (a shared context). */
  channel?: ChannelKind | "shared";
  /** Inference profile chosen for this conversation only (the model switched from the chat); absent: the agent's own. */
  profile?: string;
  /** Approval mode chosen for this conversation only; absent: the agent's own. */
  mode?: PolicyMode;
  /** Hybrid routing override for this conversation only. A chat can only tighten the effective mode. */
  routing_mode?: RoutingMode;
  /** True when the session lives only in memory (temporary chat) and has not been saved to history. */
  ephemeral?: boolean;
  /** Sampling and context overrides chosen for this conversation only; absent: the profile's own parameters. */
  inference_overrides?: InferenceOverrides;
  /** System prompt override chosen for this conversation only; absent: the agent's own system prompt. */
  system_prompt?: string;
}

export type ChatExportFormat = "json" | "md" | "txt";

export interface ChatExportFile {
  file_name: string;
  mime_type: string;
  format: ChatExportFormat;
  content: string;
  session_count: number;
}

export interface ChatImportRequest {
  content: string;
  agent_id?: string;
}

export interface ChatImportFailure {
  index: number;
  title?: string;
  reason: string;
}

export interface ChatImportReport {
  format: "aiw" | "chatgpt" | "openwebui" | (string & {});
  imported: number;
  failed: number;
  sessions: Session[];
  failures: ChatImportFailure[];
}

export interface WorktreeInfo {
  path: string;
  root: string;
  branch: string;
  base: string;
  repo: string;
}

export interface ChangedFile {
  status: string;
  path: string;
}

export interface WorktreeStatus extends WorktreeInfo {
  files: ChangedFile[];
  diff_stat: string;
  diff: string;
  truncated: boolean;
}

/** What a rewind of a run would do (paths relative to the workspace of the run). */
export interface CheckpointInfo {
  run_id: string;
  root?: string;
  /** Put back to their original content. */
  restore: string[];
  /** Created by the run: deleted. */
  delete: string[];
  /** Outside the workspace: listed, never touched. */
  external: string[];
}

export interface RewindResult {
  run_id: string;
  restored: string[];
  deleted: string[];
  external: string[];
  failed: string[];
}

/** The user's rating of an assistant message (one per message). */
export interface Feedback {
  id: string;
  session_id: string;
  message_id: string;
  /** The run that produced the message, when the engine could tell. */
  run_id?: string;
  /** 1 = thumbs up, -1 = thumbs down. */
  rating: 1 | -1;
  note?: string;
  created_at: string;
}

/** Longest note the engine accepts with a rating. */
export const MAX_FEEDBACK_NOTE_CHARS = 2000;

export type LessonKind = "memory" | "skill";
export type LessonStatus = "pending" | "approved" | "rejected";

/** What the agent learned from a conversation, proposed to the user: nothing is written until it is approved. */
export interface Lesson {
  id: string;
  session_id: string;
  run_id?: string;
  agent_id: string;
  /** memory: a note for AGENTS.md. skill: a new skill. */
  kind: LessonKind;
  title: string;
  /** Markdown. */
  content: string;
  /** Why the agent proposes it. */
  reason: string;
  status: LessonStatus;
  created_at: string;
  decided_at?: string;
}

/** What a memory is about (crates/aiw-engine/src/memory.rs `KINDS`). */
export type MemoryKind = "about_you" | "preference" | "how_to_work" | "fact" | "reminder";
/** active: in use. proposed: the assistant guessed it, waiting for the user. forgotten: soft-deleted, can be restored. */
export type MemoryStatus = "active" | "proposed" | "forgotten";

/** Something the assistant remembers, stored on this device only. */
export interface Memory {
  id: string;
  text: string;
  kind: MemoryKind;
  /** `all` (every assistant) or the id of one agent. */
  scope: string;
  /** Pinned memories are always in the prompt ("Ricorda sempre"). */
  pinned: boolean;
  session_id?: string;
  created_at: string;
  updated_at: string;
  last_used_at?: string;
  /** When a reminder is due (RFC 3339). */
  due_at?: string;
  status: MemoryStatus;
  has_embedding?: boolean;
  /** Only in search results: the fused rank score, higher is better. */
  score?: number;
}

/** Body of `POST /api/memories`: active at once. */
export interface MemoryCreate {
  text: string;
  kind?: MemoryKind;
  scope?: string;
  pinned?: boolean;
  due_at?: string;
}

/** Body of `PATCH /api/memories/{id}`: only the given fields change; an empty `due_at` clears the date. */
export interface MemoryPatch {
  text?: string;
  kind?: MemoryKind;
  scope?: string;
  pinned?: boolean;
  due_at?: string;
}

/** Filters of `GET /api/memories`; no `status` = active and proposed. */
export interface MemoryQuery {
  status?: MemoryStatus | "all";
  kind?: MemoryKind;
  /** Search text: the answer is ranked by relevance. */
  q?: string;
}

// ---- Documents: the local knowledge base (crates/aiw-engine/src/kb.rs)

/** A set of documents the assistant can search. */
export interface KbCollection {
  id: string;
  name: string;
  description: string;
  created_at: string;
  /** Documents, whatever their status. */
  documents: number;
  /** Searchable passages (of the documents that are ready). */
  chunks: number;
  /** Passages that also have a vector for the current embedding model. */
  embedded_chunks: number;
  /** Target passage size in characters (200..=4000). */
  chunk_size: number;
  /** Overlap in characters repeated between consecutive passages (0..chunk_size). */
  chunk_overlap: number;
  /** Default maximum number of passages returned per search (1..=30). */
  top_k: number;
  /** Minimum cosine similarity threshold for semantic retrieval (0.0..=1.0). */
  min_similarity: number;
}

export interface KbCollectionCreate {
  name: string;
  description?: string;
  chunk_size?: number;
  chunk_overlap?: number;
  top_k?: number;
  min_similarity?: number;
}

export interface KbCollectionPatch {
  name?: string;
  description?: string;
  chunk_size?: number;
  chunk_overlap?: number;
  top_k?: number;
  min_similarity?: number;
}

export interface KbReindexBody {
  force_rechunk?: boolean;
}

export type KbDocumentStatus = "indexing" | "ready" | "failed";

export interface KbDocument {
  id: string;
  collection_id: string;
  name: string;
  /** Path of the file on this computer, or `caricato` for a file sent from the app. */
  source: string;
  mime: string;
  /** Bytes. */
  size: number;
  sha256: string;
  status: KbDocumentStatus;
  /** Why it failed (Italian). */
  error?: string;
  chunks: number;
  embedded_chunks: number;
  created_at: string;
}

export interface KbSkipped {
  name: string;
  reason: string;
}

export type KbJobState = "running" | "done" | "cancelled";

/** Progress and outcome of adding files or a folder, or of a reindex. */
export interface KbJob {
  id: string;
  collection_id: string;
  folder_id?: string;
  state: KbJobState;
  total: number;
  done: number;
  added: number;
  /** Same content already there: nothing was done. */
  unchanged: number;
  /** A changed file at the same path replaced its old document. */
  replaced: number;
  failed: number;
  current?: string;
  /** The first files left out (see `skipped_total`). */
  skipped: KbSkipped[];
  skipped_total: number;
}

export interface KbAddResult {
  job: KbJob;
}

export type KbWatchedFolderStatus = "ok" | "error" | "cancelled";

export interface KbWatchedFolder {
  id: string;
  collection_id: string;
  path: string;
  auto_sync: boolean;
  interval_secs: number;
  last_synced_at?: string;
  last_status?: KbWatchedFolderStatus;
  last_error?: string;
  file_count: number;
  created_at: string;
}

export interface KbWatchedFolderCreate {
  path: string;
  auto_sync?: boolean;
  interval_secs?: number;
}

export interface KbWatchedFolderPatch {
  auto_sync?: boolean;
  interval_secs?: number;
}

export interface KbWatchedFolderAddResult {
  folder: KbWatchedFolder;
  job: KbJob;
}

export interface KbFetchUrlResult {
  url: string;
  title: string;
  mime: string;
  text: string;
  size: number;
}

export interface KbStatus {
  /** The embedding model that gives search by meaning; absent = keywords only. */
  embedding_model?: string;
  /** Running jobs and the latest finished ones, newest first. */
  jobs: KbJob[];
  /** Whether the caller is on the local host computer and allowed to link or manage folders. */
  local?: boolean;
}

export interface KbSearchBody {
  query: string;
  /** Name or id; absent = every collection. */
  collection?: string;
  max_results?: number;
}

export interface KbHit {
  chunk_id: string;
  document_id: string;
  document_name: string;
  collection_id: string;
  collection_name: string;
  /** Position of the passage in the document, from 1. */
  part: number;
  text: string;
  score: number;
}

export interface KbSearchResult {
  hits: KbHit[];
  /** Was the meaning of the question used too? False = keywords only. */
  semantic: boolean;
}

/** Longest memory text the engine accepts (characters). */
export const MAX_MEMORY_CHARS = 1000;

/** Limits of the engine on what the user can edit before approving. */
export const MAX_LESSON_TITLE_CHARS = 120;
export const MAX_LESSON_CONTENT_CHARS = 6000;

/** One grader of an evaluation task: `kind` plus the fields of that kind (path, pattern, criteria…). */
export interface EvalGraderSpec {
  kind: "file_exists" | "file_contains" | "output_matches" | "json_schema" | "command" | "judge" | (string & {});
  [field: string]: unknown;
}

export interface EvalTask {
  id: string;
  prompt: string;
  agent?: string;
  profile?: string;
  /** Files written in the working folder before the run. */
  files?: Record<string, string>;
  timeout_s?: number;
  graders: EvalGraderSpec[];
}

/** A set of tasks given to an agent, with the graders that say whether each one worked. */
export interface EvalSuite {
  id: string;
  name: string;
  description?: string;
  agent?: string;
  profile?: string;
  tasks: EvalTask[];
}

export interface EvalGraderResult {
  kind: string;
  passed: boolean;
  /** 0..1: 0 or 1 for the deterministic graders, the judge's own score for `judge`. */
  score: number;
  detail: string;
}

export interface EvalTaskResult {
  task_id: string;
  attempt: number;
  passed: boolean;
  score: number;
  graders: EvalGraderResult[];
  duration_ms: number;
  tokens: number;
  turns: number;
  run_id?: string;
  error?: string;
  workdir?: string;
}

export interface EvalSummary {
  passed: number;
  total: number;
  score: number;
  pass_rate: number;
}

export type EvalStatus = "running" | "completed" | "failed";

/** The outcome of running a suite; it is stored after every task, so it can be read while it goes on. */
export interface EvalReport {
  id: string;
  suite_id: string;
  suite_name: string;
  status: EvalStatus;
  started_at: string;
  finished_at?: string;
  agent?: string;
  profile?: string;
  repeat: number;
  tasks: EvalTaskResult[];
  summary: EvalSummary;
  error?: string;
}

export interface EvalRunRequest {
  agent?: string;
  profile?: string;
  repeat?: number;
}

/** What a report says about one task, all its attempts together. */
export interface EvalSide {
  attempts: number;
  passed: number;
  pass_rate: number;
  score: number;
  avg_tokens: number;
  avg_duration_ms: number;
}

export interface EvalTaskDelta {
  task_id: string;
  a?: EvalSide | null;
  b?: EvalSide | null;
  /** `b - a`, only when both reports ran the task. */
  pass_rate_delta?: number | null;
  score_delta?: number | null;
}

export interface EvalReportRef {
  id: string;
  suite_id: string;
  agent?: string | null;
  profile?: string | null;
}

export interface EvalComparison {
  a: EvalReportRef;
  b: EvalReportRef;
  tasks: EvalTaskDelta[];
  total_a: EvalSide;
  total_b: EvalSide;
  pass_rate_delta: number;
  score_delta: number;
}

export type OptimizationStatus = "running" | "done" | "failed" | "applied";

/** A candidate system prompt and how the suite went with it. */
export interface PromptVariant {
  prompt: string;
  rationale: string;
  score: number;
  pass_rate: number;
  /** The report of the suite run with this prompt. */
  report_id?: string;
  /** Unified diff against the prompt the agent had. */
  diff: string;
}

/** The suite run with the agent's prompt and with variants of it; applying one to the agent is the user's choice. */
export interface PromptOptimization {
  id: string;
  suite_id: string;
  agent_id: string;
  status: OptimizationStatus;
  started_at: string;
  finished_at?: string;
  base_prompt: string;
  baseline_score: number;
  baseline_pass_rate: number;
  baseline_report_id?: string;
  variants: PromptVariant[];
  /** Index in `variants` of the one that beats the baseline; missing when none does. */
  best?: number;
  /** Index of the variant applied to the agent. */
  applied?: number;
  error?: string;
}

export interface OptimizeRequest {
  agent: string;
  /** 1 to 5 (default 3). */
  variants?: number;
  profile?: string;
  repeat?: number;
}

export type RunStatus = "running" | "waiting_approval" | "succeeded" | "failed" | "cancelled";

export interface ToolCall {
  id: string;
  name: string;
  arguments: string;
}

/**
 * `name` of the stored `system` message that records how a run ended in error (`content` is the text the
 * chat showed as RUN_ERROR). Part of the history, never of the model's context (api.rs `RUN_ERROR_MESSAGE`).
 */
export const RUN_ERROR_MESSAGE = "aiw.run_error";

/**
 * `name` of a stored `system` audit message recording a cloud escalation notice (`content` is JSON with
 * provider, runtime, model, reason). Part of the history, never of the model's context (api.rs `CLOUD_NOTICE_MESSAGE`).
 */
export const CLOUD_NOTICE_MESSAGE = "aiw.cloud_notice";

/**
 * `name` of a stored `system` audit message recording count-only cloud privacy telemetry (`content` is JSON
 * matching `aiw.privacy`). Part of the history, never of the model's context (api.rs `PRIVACY_NOTICE_MESSAGE`).
 */
export const PRIVACY_NOTICE_MESSAGE = "aiw.privacy";

/**
 * `name` of a stored `system` audit message recording a cloud token budget fallback notice (`content` is JSON
 * with used, limit, role, fallback, optional message). Part of the history, never of the model's context
 * (api.rs `CLOUD_BUDGET_NOTICE_MESSAGE`).
 */
export const CLOUD_BUDGET_NOTICE_MESSAGE = "aiw.cloud_budget";

export interface ChatMessage {
  id: string;
  /** A `system` message named `RUN_ERROR_MESSAGE` is the error that ended a run. */
  role: "user" | "assistant" | "tool" | "system";
  content: string;
  reasoning?: string;
  tool_calls?: ToolCall[];
  tool_call_id?: string;
  name?: string;
  /** Files the person attached to a `user` message (metadata only: `getAttachment` gives the bytes). */
  attachments?: Attachment[];
  /** Structured error code for `aiw.run_error` system messages. */
  error_code?: string;
  /** Structured error parameters for `aiw.run_error` system messages. */
  error_params?: Record<string, unknown>;
  created_at: string;
}

/** Summary of one saved or active turn version for a message anchor. */
export interface TurnVersionSummary {
  id: string;
  index: number;
  created_at: string;
  active: boolean;
}

/** Version history for a turn anchored at a persisted user message. */
export interface TurnVersionsResponse {
  anchor_message_id: string;
  active_index: number;
  total: number;
  versions: TurnVersionSummary[];
}

/** Inference telemetry captured for one candidate in a compare turn. */
export interface CompareStats {
  prompt_tokens?: number;
  completion_tokens?: number;
  tokens_per_s?: number;
  ttft_ms?: number;
  finish_reason?: string;
}

/** One model's candidate response within a multi-model compare turn. */
export interface CompareCandidate {
  id: string;
  group_id: string;
  slot_index: number;
  profile_id: string;
  profile_name: string;
  model?: string;
  runtime_id: string;
  routing: "local" | "cloud" | "cloud_masked" | string;
  run_id: string;
  status: "queued" | "running" | "succeeded" | "failed" | "cancelled" | string;
  content: string;
  reasoning?: string;
  stats?: CompareStats;
  error?: string;
  created_at: string;
  finished_at?: string;
}

/** One multi-model compare turn anchored at a persisted user message. */
export interface CompareGroup {
  id: string;
  session_id: string;
  anchor_message_id: string;
  status: "running" | "completed" | "selected" | "merged" | "cancelled" | string;
  selected_candidate_id?: string;
  merged_message_id?: string;
  created_at: string;
  resolved_at?: string;
  candidates: CompareCandidate[];
}

/** Result of promoting a compare candidate or merging sibling responses into linear history. */
export interface CompareResolveResponse {
  group: CompareGroup;
  message: ChatMessage;
  versions: TurnVersionsResponse;
}

/** What an attachment is, decided by the server (crates/aiw-core `AttachmentKind`). */
export type AttachmentKind = "image" | "text" | "document" | "file";

/** An attachment of a stored message. */
export interface Attachment {
  id: string;
  name: string;
  mime: string;
  /** Bytes. */
  size: number;
  kind: AttachmentKind;
}

/** A file sent with a message: `data` is the base64 of its bytes. */
export interface AttachmentUpload {
  name: string;
  mime: string;
  data: string;
}

/** An attachment read back: `data` is base64. */
export interface AttachmentData {
  name: string;
  mime: string;
  data: string;
}

/** Lightweight metadata for an attachment stored on a queued follow-up message. */
export interface QueuedAttachmentMeta {
  name: string;
  mime: string;
  size: number;
}

/** A follow-up user message queued for a session while a run is active. */
export interface QueuedMessage {
  id: string;
  session_id: string;
  seq: number;
  input: string;
  attachments?: QueuedAttachmentMeta[];
  knowledge_collections?: string[];
  thinking?: ThinkingMode;
  web_search?: WebSearchMode;
  created_at: string;
  updated_at: string;
}

/** Payload for `POST /api/sessions/{id}/queue`. */
export interface EnqueueMessageBody {
  input: string;
  attachments?: AttachmentUpload[];
  knowledge_collections?: string[];
  thinking?: ThinkingMode;
  web_search?: WebSearchMode;
}

/** Payload for `PATCH /api/sessions/{id}/queue/{item_id}`. */
export interface UpdateQueuedMessageBody {
  input: string;
  attachments?: AttachmentUpload[];
  knowledge_collections?: string[];
  thinking?: ThinkingMode | null;
  web_search?: WebSearchMode | null;
}

// AG-UI 1.0 event subset used by AIW (see docs/architecture/adr/0004-ag-ui-events.md)
export type AgEvent = { timestamp?: number } & (
  | { type: "RUN_STARTED"; threadId: string; runId: string }
  | { type: "RUN_FINISHED"; threadId: string; runId: string; result?: unknown }
  | { type: "RUN_ERROR"; message: string; code?: string; params?: Record<string, unknown> }
  | { type: "STEP_STARTED"; stepName: string }
  | { type: "STEP_FINISHED"; stepName: string }
  | { type: "TEXT_MESSAGE_START"; messageId: string; role: "assistant" }
  | { type: "TEXT_MESSAGE_CONTENT"; messageId: string; delta: string }
  | { type: "TEXT_MESSAGE_END"; messageId: string }
  | { type: "REASONING_START"; messageId: string }
  | { type: "REASONING_MESSAGE_CONTENT"; messageId: string; delta: string }
  | { type: "REASONING_END"; messageId: string }
  | { type: "TOOL_CALL_START"; toolCallId: string; toolCallName: string; parentMessageId?: string }
  | { type: "TOOL_CALL_ARGS"; toolCallId: string; delta: string }
  | { type: "TOOL_CALL_END"; toolCallId: string }
  | { type: "TOOL_CALL_RESULT"; messageId: string; toolCallId: string; content: string }
  | { type: "STATE_SNAPSHOT"; snapshot: RunState }
  | {
      type: "SUBAGENT_STARTED";
      subagentId: string;
      name: string /** Run of the sub-agent: its events are at `runEvents(runId)`. */;
      runId?: string;
    }
  | { type: "SUBAGENT_FINISHED"; subagentId: string; result?: string }
  | { type: "CUSTOM"; name: string; value: unknown }
);

export interface RunState {
  todos?: { content: string; status: "pending" | "in_progress" | "completed" }[];
  usage?: {
    prompt_tokens: number;
    completion_tokens: number;
    tokens_per_s?: number;
    context_used?: number;
    context_max?: number;
  };
  runtime?: string;
  model?: string;
  /** State shared by the agents of a team run (the `team_state` tool). */
  shared?: Record<string, unknown>;
}

export interface ApprovalRequest {
  id: string;
  run_id: string;
  tool: string;
  args: unknown;
  reason: string;
  risk: "low" | "medium" | "high";
}

// ---------- Workflows ----------
export type WorkflowTrigger =
  | { kind: "manual" }
  | { kind: "interval"; seconds: number }
  | { kind: "cron"; expr: string }
  | { kind: "file"; path: string }
  | { kind: "webhook"; secret?: string };

/** Options of the executable steps; the defaults (0, 2 s, none, `fail`) are left out. */
export interface StepOptions {
  /** Extra attempts after a failure, 0..5. */
  retry?: number;
  /** Seconds between attempts, 0..300 (default 2). */
  retry_delay_s?: number;
  /** Time limit of each attempt in seconds, 1..86400. */
  timeout_s?: number;
  /** `continue`: the step stays failed but the run goes on; `{{steps.<id>.error}}` holds the error. */
  on_error?: "fail" | "continue";
}

export type WorkflowStep =
  | ({ id: string; kind: "tool"; tool: string; args: Record<string, unknown> } & StepOptions)
  | ({ id: string; kind: "agent"; agent: string; prompt: string } & StepOptions)
  | ({ id: string; kind: "team"; team: string; prompt: string } & StepOptions)
  | ({ id: string; kind: "llm"; profile: string; prompt: string } & StepOptions)
  /** `do` is one inline tool/agent/llm step that can use `{{item}}`, `{{item.field}}` and `{{index}}`; the output is the JSON array of its outputs. */
  | ({ id: string; kind: "foreach"; items: string; do: WorkflowStep; parallel?: number } & StepOptions)
  /** Inline tool/agent/llm steps that run together; the output is the JSON object `{inner_id: output}`. */
  | ({ id: string; kind: "parallel"; steps: WorkflowStep[] } & StepOptions)
  /** Starts another workflow (it can be disabled) and waits for it; the output is the one of its last step. */
  | ({ id: string; kind: "workflow"; workflow: string; inputs?: Record<string, unknown> } & StepOptions)
  | { id: string; kind: "approval"; message: string; timeout_s?: number; default?: "deny" | "allow" }
  | { id: string; kind: "condition"; if: string; then: string[]; else?: string[] };

export interface WorkflowDef {
  id: string;
  name: string;
  description?: string;
  enabled: boolean;
  trigger: WorkflowTrigger;
  inputs: Record<string, unknown>;
  steps: WorkflowStep[];
}

export type WorkflowRunStatus = RunStatus | "paused";

export interface WorkflowRun {
  id: string;
  workflow_id: string;
  status: WorkflowRunStatus;
  started_at: string;
  finished_at?: string;
  /** The run of the workflow that started this one as a sub-workflow. */
  parent_run_id?: string;
  /** Why the run was paused or stopped (e.g. `restart`, `kill_switch`). */
  pause_reason?: string;
  /** Human-readable explanation of why the run is paused or stopped. */
  pause_text?: string;
  steps: {
    id: string;
    status: "pending" | "running" | "done" | "failed" | "skipped" | "waiting";
    output?: string;
    error?: string;
    attempts?: number;
  }[];
}

// ---------- Tools & MCP ----------
export type ToolRisk = "read" | "write" | "exec" | "network" | "computer";

export interface ToolInfo {
  name: string;
  description: string;
  /**
   * `internal` tools (todo, agent, skill, render_ui, code) are implemented by the agent loop itself: always on
   * (`enabled` and `available` are true, risk `read`), an agent profile can list them, but they have no switch
   * (`PUT /api/tools/{name}` answers 400).
   */
  source: "builtin" | "mcp" | "internal";
  server?: string;
  risk: ToolRisk;
  enabled: boolean;
  available: boolean;
  unavailable_reason?: string;
  parameters: unknown;
}

/**
 * What the API shows instead of a secret (MCP headers and environment, secret runtime settings). Sending it back
 * means "keep the stored value" (api.rs `SECRET_MASK`).
 */
export const SECRET_MASK = "••••••";

export type McpSandbox = "off" | "read-only" | "workspace-write";

/** How the policy reads a shell command line (`POST /api/policy/analyze`): the simple commands it is made of. */
export interface CommandAnalysis {
  /** Commands that run: an allow rule applies only if every one of them is allowed. */
  commands: string[];
  /** Other forms (wrappers, raw text) that only deny and ask rules look at. */
  also: string[];
  /** False when part of the line could not be parsed with confidence: no allow rule applies. */
  confident: boolean;
}

export interface McpServer {
  id: string;
  name: string;
  transport: "stdio" | "http";
  command?: string;
  args?: string[];
  url?: string;
  /**
   * Environment of a stdio server. Values are strings in practice (the Rust side holds JSON values); the ones whose
   * name looks like a secret come back as `SECRET_MASK`.
   */
  env?: Record<string, unknown>;
  /** Extra HTTP headers of an http server (e.g. `Authorization`); secret values come back as `SECRET_MASK`. */
  headers?: Record<string, unknown>;
  enabled: boolean;
  /** Lets the server ask the model of a run for completions (`sampling/createMessage`). Off by default. */
  sampling?: boolean;
  /** Client id registered by hand, for authorization servers without dynamic registration. */
  oauth_client_id?: string;
  /**
   * Isolation of a stdio server: `off` (it runs with the rights of the person; the default of servers saved before this
   * existed), `read-only` or `workspace-write` (private home, hidden data folder and secret locations).
   */
  sandbox?: McpSandbox;
  /** An isolated server may use the network (default true: most servers need it). */
  sandbox_network?: boolean;
  /**
   * `connecting`, `reconnecting` (backoff in progress, see `attempt`), `unreachable` (gave up: «Riconnetti»),
   * `auth_required` (the server answered 401: «Accedi»), `disconnected` (switched off), `approval_required`
   * (a stdio command the person has not confirmed yet, or that changed since: it does not run).
   */
  status:
    | "connected"
    | "connecting"
    | "reconnecting"
    | "unreachable"
    | "auth_required"
    | "disconnected"
    | "approval_required";
  /** The command waits for the confirmation of the person (`POST /api/mcp/servers/{id}/approve` with `approval_hash`). */
  approval_required?: boolean;
  approval_hash?: string;
  /** The command line to confirm, as the person reads it. */
  command_line?: string;
  tools: string[];
  error?: string;
  capabilities?: { tools: boolean; resources: boolean; prompts: boolean };
  attempt?: number;
  /** OAuth tokens are stored for this server (their values are never returned). */
  signed_in?: boolean;
}

/** A prompt a connected MCP server offers (`GET /api/mcp/prompts`). */
export interface McpPromptInfo {
  server_id: string;
  server: string;
  name: string;
  description: string;
  arguments: { name: string; description: string; required: boolean }[];
}

/** A prompt rendered (`POST /api/mcp/prompts/get`): `text` goes in the composer for the person to review. */
export interface McpPromptResult {
  description: string;
  text: string;
}

/** A personal saved prompt template (`GET /api/prompts`). */
export interface SavedPrompt {
  id: string;
  slug: string;
  title: string;
  description: string;
  body: string;
  tags: string[];
  pinned: boolean;
  updated_at: string;
}

/** Body of `POST /api/prompts`. */
export interface SavedPromptCreate {
  slug: string;
  title: string;
  description?: string;
  body: string;
  tags?: string[];
  pinned?: boolean;
}

/** Body of `PATCH /api/prompts/{id}`. */
export interface SavedPromptPatch {
  slug?: string;
  title?: string;
  description?: string;
  body?: string;
  tags?: string[];
  pinned?: boolean;
}

/** A question an MCP server asks the person during a run: a flat form (`GET /api/mcp/elicitations`). */
export interface McpElicitation {
  id: string;
  run_id: string;
  server: string;
  message: string;
  schema: {
    type: "object";
    properties: Record<
      string,
      { type: "string" | "number" | "integer" | "boolean"; title?: string; description?: string; enum?: string[] }
    >;
    required?: string[];
  };
}

export interface McpElicitationAnswer {
  action: "accept" | "decline" | "cancel";
  content?: Record<string, string | number | boolean>;
}

// ---------- Questions and secret requests of the agent (tools `ask_user` and `aiw_secret_request`) ----------

/**
 * `handover`: the agent asks the person to do a step in the controlled browser (log in, a verification code): `message` says what to
 * do, the answer is a confirmation (`confirmed: true` = «Ho finito: restituisci il controllo»), and the live view of the browser is in the card.
 */
export type QuestionKind = "choice" | "confirm" | "form" | "handover";

export interface QuestionOption {
  id: string;
  label: string;
  description?: string | null;
}

/** A field of a `form` question. */
export interface QuestionField {
  name: string;
  label: string;
  type: "string" | "number" | "integer" | "boolean" | "enum";
  /** The values of an `enum` field. */
  options?: string[];
  required?: boolean;
  placeholder?: string | null;
}

/** A question the agent asks the person and waits for (`GET /api/questions`, event `aiw.question`). Fields in snake_case. */
export interface Question {
  id: string;
  run_id: string;
  kind: QuestionKind;
  title?: string | null;
  message: string;
  options: QuestionOption[];
  multiple: boolean;
  allow_other: boolean;
  fields: QuestionField[];
  confirm_label?: string | null;
  deny_label?: string | null;
  expires_at?: string | null;
}

/** How a question ended (`aiw.question_resolved`). `unsupported`: the client cannot show questions. */
export type QuestionOutcome = "answered" | "declined" | "timeout" | "cancelled" | "unsupported";

/** What the person answered; the fields that do not apply to the kind of question are `null`. */
export interface QuestionAnswer {
  selected: string[] | null;
  other: string | null;
  confirmed: boolean | null;
  values: Record<string, string | number | boolean> | null;
}

/** Body of `POST /api/questions/{id}`: an answer or «Non ora». */
export type QuestionReply = ({ action: "answer" } & QuestionAnswer) | { action: "decline" };

/** A request for a secret (`GET /api/secret-requests`, event `aiw.secret_request`). It never carries a value: the value goes only in the body of the answer. */
export interface SecretRequest {
  id: string;
  run_id: string;
  /** What the secret is for, e.g. `provider_token:hf`: the reference the model uses to name it. */
  target: string;
  label: string;
  reason?: string | null;
  /** Where the engine will write it, in words (computed by the engine, not by the model). */
  destination: string;
  expires_at?: string | null;
}

export type SecretOutcome = "stored" | "declined" | "timeout" | "cancelled" | "unsupported";

/** Body of `POST /api/secret-requests/{id}`. The value lives here and nowhere else. */
export type SecretReply = { action: "provide"; value: string } | { action: "decline" };

// ---------- Live view of the controlled browser and the human takeover (`/api/browser`, owner only) ----------

/** Who drives the browser: the agent, nobody (the person paused it) or the person. */
export type BrowserMode = "agent" | "paused" | "human";

/** The agent asked the person to step in (`browser_handover`): the question of the chat that ends it. */
export interface BrowserHandover {
  question_id: string;
  run_id: string;
  /** What the person is asked to do, in the agent's words. */
  reason: string;
}

/** The page in front, as little as the person needs: never an address or a query. */
export interface BrowserPage {
  title: string;
  host: string;
  secure: boolean;
}

/** A window of the site that waits for an answer. `kind` is `confirm` or `prompt`; the engine may also name `alert` or `beforeunload`. */
export interface BrowserDialog {
  kind: "confirm" | "prompt" | (string & {});
  message: string;
  /** What a `prompt` has in its field to begin with. */
  default_text: string;
}

/** `GET /api/browser`. */
export interface BrowserState {
  running: boolean;
  /** The browser has no window of its own: the live view is the only way to see it. */
  headless: boolean;
  mode: BrowserMode;
  /** An action of the agent is still running: the person's input waits for it. */
  agent_busy: boolean;
  /** The agent has to look at the page again before it acts (the person drove in between). */
  stale: boolean;
  handover: BrowserHandover | null;
  page: BrowserPage | null;
  dialog: BrowserDialog | null;
  /** In words, the control that has the focus in the page (never its value); only while the person drives. */
  focus: string | null;
}

/** `GET /api/browser/frame`: the image is a JPEG data URL (the IPC carries JSON only); width and height are the page's CSS pixels. */
export type BrowserFrame = { running: false } | { running: true; image: string; width: number; height: number };

/**
 * A paired phone looking at the browser (`/api/browser/view/*`): it asks, the computer says yes, the phone then gets frames and nothing else.
 * `none`: no request; `pending`: waiting for the computer; `granted`: it may look for `seconds_left` more seconds.
 */
export interface BrowserViewStatus {
  state: "none" | "pending" | "granted";
  seconds_left: number;
}

/** What the computer shows the person: who asks to look, and who looks now. */
export interface BrowserViewRequests {
  requests: { id: string; device: string; expires_in_s: number }[];
  viewers: string[];
}

/** Body of `POST /api/browser/control`; `resume` is only for a pause. */
export type BrowserControlAction = "pause" | "resume" | "take" | "give_back";

/** Body of `POST /api/browser/input`: only while the person drives. Positions are fractions (0 to 1) of the frame. */
export type BrowserInput =
  | { type: "click"; x: number; y: number; button: "left"; count: number }
  | { type: "scroll"; x: number; y: number; dy: number }
  | { type: "key"; key: string; shift: boolean }
  /** At most 512 characters: a paste, a virtual keyboard, a password manager. */
  | { type: "text"; text: string };

/** Body of `POST /api/browser/dialog`. */
export interface BrowserDialogReply {
  action: "accept" | "dismiss";
  text?: string;
}

// ---------- Config & audit ----------
export interface ConfigLayer {
  name: "defaults" | "global" | "device" | "workspace";
  path?: string;
  values: Record<string, unknown>;
}

export interface ConfigView {
  layers: ConfigLayer[];
  effective: Record<string, unknown>;
  schema: SettingsSchema;
  ignored_workspace_keys?: string[];
}

export interface AuditEntry {
  id: string;
  ts: string;
  run_id?: string;
  actor: "agent" | "user" | "workflow" | "system";
  action: string;
  tool?: string;
  decision?: "allow" | "ask" | "deny" | "approved" | "rejected";
  detail: string;
}

// ---------- Policy & hooks (GET/PUT /api/policy, /api/hooks) ----------
export type PolicyAction = "allow" | "ask" | "deny";

export interface PolicyRule {
  /** Glob on the tool name (`shell`, `mcp__github__*`). */
  tool: string;
  /** Glob on the tool subject (path, command, url); empty = any. */
  pattern?: string | null;
  action: PolicyAction;
}

export type HookEvent =
  | "SessionStart"
  | "UserPromptSubmit"
  | "PreToolUse"
  | "PostToolUse"
  | "Stop"
  | "SubagentStart"
  | "SubagentStop"
  | "PreCompact";

export interface HookConfig {
  event: HookEvent;
  /** Glob on the tool name (tool events) or on the agent id (subagent events). */
  matcher?: string | null;
  command: string;
  timeout_s: number;
}

/** One entry of `GET /sessions/{id}/images`: an `aiw.image` event of one of the session's runs. */
export interface SessionImage extends AiwImage {
  run_id: string;
}

/** Payload of the `CUSTOM` event named `aiw.image` (screenshots of browser and computer-use tools). */
export interface AiwImage {
  toolCallId: string;
  mime: string;
  /** Base64 data. */
  data: string;
}

// ---------- Fine-tuning ----------
export type TrainMethod = "sft" | "dpo" | "grpo";

export interface TrainMethodFit {
  method: TrainMethod;
  /** Largest model, in billions of parameters, that fits when the method can run at all. */
  max_params_b?: number;
  /** Why it cannot run here. */
  blocked?: string;
}

/** `ready` can train and is installed; `missing` could train but is not installed; `unsupported` cannot run here. */
export interface TrainerInfo {
  id: string;
  name: string;
  description: string;
  state: "ready" | "missing" | "unsupported";
  reason?: string;
  methods: TrainMethodFit[];
  adapter_format: "mlx" | "peft";
  install_auto: boolean;
  install_hint?: string;
  homepage?: string;
}

export interface TrainDoctor {
  device: {
    name: string;
    os: string;
    arch: string;
    tier: string;
    memory_mb: number;
    vram_mb: number;
    unified_memory: boolean;
    accelerators: string[];
  };
  trainers: TrainerInfo[];
  can_train: string[];
  remote: string[];
  advice: string[];
}

export interface DatasetSpec {
  name?: string;
  method: TrainMethod;
  agent?: string;
  since?: string;
  until?: string;
  limit?: number;
  /** `feedback`, `succeeded`, `eval`. */
  sources?: string[];
  eval_reports?: string[];
  suite?: string;
  repeat?: number;
}

export interface DatasetInfo {
  id: string;
  name: string;
  method: TrainMethod;
  created_at: string;
  examples: number;
  train: number;
  valid: number;
  tokens_est: number;
  agents: string[];
  sources: string[];
  path: string;
}

export interface TrainParams {
  epochs?: number;
  iters?: number;
  learning_rate?: number;
  rank?: number;
  batch_size?: number;
}

export interface TrainJobRequest {
  method: TrainMethod;
  trainer?: string;
  base_model: string;
  dataset_id: string;
  params?: TrainParams;
  name?: string;
  eval_suite?: string;
  eval_profile?: string;
  reward_suite?: string;
}

export type TrainJobStatus = "queued" | "running" | "succeeded" | "failed" | "cancelled";

export interface TrainJob {
  id: string;
  method: TrainMethod;
  trainer: string;
  base_model: string;
  dataset_id: string;
  params: TrainParams;
  status: TrainJobStatus;
  created_at: string;
  started_at?: string;
  finished_at?: string;
  log_path: string;
  /** 0..1, when the trainer prints it. */
  progress?: number;
  adapter_id?: string;
  metrics?: Record<string, unknown>;
  error?: string;
  name?: string;
  eval_suite?: string;
  eval_profile?: string;
  reward_suite?: string;
}

export interface AdapterInfo {
  id: string;
  name: string;
  base_model: string;
  method: TrainMethod;
  trainer: string;
  dataset_id: string;
  created_at: string;
  /** What a profile names in `params.adapters[].path`. */
  path: string;
  metrics?: Record<string, unknown>;
  format: "mlx" | "peft" | "gguf";
  job_id?: string;
}

// ---- proactive assistant (crates/aiw-engine/src/proactive.rs)

export type ProposalKind = "proposal" | "briefing";
export type ProposalStatus = "open" | "approved" | "dismissed" | "expired" | "done";

/** What the assistant noticed and what it would do. It never acts by itself: approving starts a normal run. */
export interface Proposal {
  id: string;
  kind: ProposalKind;
  title: string;
  /** What was noticed, in plain words. */
  noticed: string;
  /** What the assistant would do, ready to run (empty for a briefing). */
  instruction: string;
  /** `reminder:<id>`, `workflow_failed:<run>`, `files:<folder>:<ts>`, `approval:<id>`, `briefing:<date>`… */
  source: string;
  agent_id: string;
  status: ProposalStatus;
  created_at: string;
  expires_at: string;
  decided_at?: string;
  /** The run and session an approval started. */
  run_id?: string;
  session_id?: string;
}

export interface ProposalQuery {
  status?: ProposalStatus;
  kind?: ProposalKind;
}

export type ProactiveLevel = "off" | "propose" | "act_readonly";

export interface TickResult {
  wake: "interval" | "briefing" | "reminder" | "manual";
  outcome: "proposed" | "nothing" | "skipped";
  reason?: string;
  proposals: string[];
  model_called: boolean;
  /** Why the model step was left out (no model here and no paired device answering). */
  model_skipped?: string;
  /** Name of the paired device that answered the filter instead of a model on this one. */
  delegated_to?: string;
  at: string;
}

/** `POST /api/proactive/background-tick` body: a check woken by the phone's operating system. */
export interface BackgroundRequest {
  reason?: "interval" | "briefing" | "shortcut";
  /** Hard time budget in seconds (default 25). */
  budget_s?: number;
  on_power?: boolean;
}

export interface LocalNotice {
  title: string;
  body: string;
}

/** What a background check did, small enough for a local notification. */
export interface BackgroundSummary {
  reason: "interval" | "briefing" | "shortcut";
  outcome: "proposed" | "nothing" | "skipped";
  new_proposals: number;
  briefing?: string;
  model_step: "ran" | "delegated" | "skipped" | "not_needed";
  /** Why the model step was skipped, or the device it went to. */
  model_note?: string;
  skipped_reason?: string;
  notification?: LocalNotice;
  timed_out: boolean;
  elapsed_ms: number;
  at: string;
}

/** The phone side of the background checks (WorkManager, BGTaskScheduler), as the native plugin reports it. */
export interface BackgroundStatus {
  platform: "android" | "ios" | "desktop";
  /** False on the desktop: the app stays alive in the tray instead. */
  supported: boolean;
  notifications: "granted" | "denied" | "not_determined" | "unsupported";
  /** A periodic check is waiting for the system to run it. */
  scheduled: boolean;
  /** A sentence about what the system promises (it decides when the checks run). */
  detail?: string;
}

export interface ProactiveStatus {
  level: ProactiveLevel;
  last_tick?: TickResult;
  /** Why the last tick could not run (quiet hours, budget, power, kill switch…). */
  skipped_reason?: string;
  next_wake?: string;
  budget_used_minutes: number;
  budget_minutes: number;
  open_proposals: number;
  stopped_by_kill_switch: boolean;
  on_power?: boolean;
  quiet_hours?: string;
  in_quiet_hours?: boolean;
  only_on_power?: boolean;
  workflow_skipped_reason?: string;
}

// ---- background tasks (what the assistant does while the person is elsewhere: a chain of runs in one chat session)

export type TaskStatus = "queued" | "running" | "paused" | "succeeded" | "failed" | "cancelled";

/**
 * Why a task is paused. `user`: the person did it. `quiet_hours`, `battery`, `daily_budget`: rules of the proactive
 * assistant; the task starts again by itself (`auto_resume`) and the person may force it. `task_budget`: it used up its own
 * budget (resuming needs `extend`). `kill_switch`: stopped by the emergency button (not even forcing resumes it).
 * `restart`: the app was restarted, nothing starts by itself. `error`: it could not start.
 */
export type TaskPauseReason =
  "user" | "quiet_hours" | "battery" | "daily_budget" | "task_budget" | "kill_switch" | "restart" | "error";

export type TaskInstructionStatus = "pending" | "delivered" | "blocked";

/** Something the person said to a running task: read at the next step (`delivered`), or refused (`blocked`, with `note`). */
export interface TaskInstruction {
  id: string;
  text: string;
  source: "user" | "voice";
  created_at: string;
  status: TaskInstructionStatus;
  delivered_at?: string;
  note?: string;
}

/** A line of the task's history (paused, resumed, instruction read, confirmation refused…). */
export interface TaskNote {
  at: string;
  text: string;
}

export interface TaskProgress {
  turns: number;
  tokens: number;
  seconds: number;
  last_tool?: string;
  /** The last thing the agent said. */
  last_text?: string;
  updated_at?: string;
}

export interface BackgroundTask {
  id: string;
  title: string;
  instruction: string;
  agent_id: string;
  /** The chat session its steps (runs) go into. */
  session_id: string;
  origin: "proposal" | "user";
  proposal_id?: string;
  status: TaskStatus;
  pause_reason?: TaskPauseReason;
  /** The reason of the pause in a sentence for the person. */
  pause_text?: string;
  /** It starts again by itself when the rule ends (quiet hours, battery, the day's time). */
  auto_resume: boolean;
  /** A pause was asked and the current step is being finished. */
  stopping: boolean;
  forced: boolean;
  /** The confirmation it waits for (the same request as in `approvals`). */
  waiting_approval?: ApprovalRequest;
  segments: number;
  current_run_id?: string;
  run_ids: string[];
  limits: BudgetLimits;
  progress: TaskProgress;
  instructions: TaskInstruction[];
  notes: TaskNote[];
  result?: string;
  error?: string;
  created_at: string;
  updated_at: string;
  finished_at?: string;
}

export interface TaskQuery {
  status?: TaskStatus;
}

/** `POST /api/tasks` body. */
export interface TaskCreate {
  instruction: string;
  title?: string;
  agent_id?: string;
  limits?: BudgetLimits;
}

/** `POST /api/tasks/{id}/resume` body: `force` goes past the rules of the proactive assistant, `extend` adds to the task's budget. */
export interface TaskResume {
  force?: boolean;
  extend?: BudgetLimits;
}

/** Longest instruction the engine accepts for a task (in characters). */
export const MAX_TASK_INSTRUCTION_CHARS = 4000;

// ---- Channels (Telegram, Slack, email) and the IMAP accounts of the mail connector

export type ChannelKind = "telegram" | "slack" | "email";
export type ChannelMode = "read_only" | "ask";
export type ChannelState = "off" | "connecting" | "connected" | "error" | "unavailable";

export interface ChannelStatus {
  state: ChannelState;
  detail: string;
  since?: string;
  /** Messages from people who are not on the list: dropped, counted, never answered. */
  ignored: number;
  handled: number;
  conversations: number;
}

/** A channel as the API shows it: secrets are always `SECRET_MASK` (or empty when not set). */
export interface Channel {
  id: string;
  kind: ChannelKind;
  name: string;
  enabled: boolean;
  agent_id: string;
  mode: ChannelMode;
  allowed: string[];
  briefing: boolean;
  secrets: Record<string, string>;
  settings: Record<string, unknown>;
}

export interface ChannelInfo extends Channel {
  status: ChannelStatus;
  /** The agent runs in auto/yolo and the channel is in `ask` mode: it runs as `ask`. */
  downgraded: boolean;
}

export interface ChannelCreate {
  kind: ChannelKind;
  name?: string;
  agent_id?: string;
  mode?: ChannelMode;
  allowed?: string[];
  secrets?: Record<string, string>;
  settings?: Record<string, unknown>;
}

export interface ChannelPatch {
  name?: string;
  enabled?: boolean;
  agent_id?: string;
  mode?: ChannelMode;
  allowed?: string[];
  briefing?: boolean;
  secrets?: Record<string, string>;
  settings?: Record<string, unknown>;
}

export interface ChannelTestResult {
  ok: boolean;
  detail: string;
}

export interface ChannelPairing {
  code: string;
  expires_at: string;
  /** The message to send to the bot, e.g. `/start 123456`. */
  command: string;
}

/** An IMAP account of the mail connector. The password is `SECRET_MASK` when one is stored. */
export interface MailAccount {
  id: string;
  host: string;
  port: number;
  username: string;
  password: string;
  folders: string[];
}

export interface MailAccountTest {
  ok: boolean;
  detail: string;
  folders: { name: string; recent: number }[];
}

// ---- shared contexts: one conversation that goes on across several channels

/** An account of a shared context: a sender on the list of a channel (Telegram user id, Slack user id, email address). */
export interface ContextMember {
  channel_id: string;
  sender: string;
}

export interface ContextMemberInfo {
  channel_id: string;
  channel_name: string;
  kind: ChannelKind;
  sender: string;
  /** Why this account does not take part right now (channel gone, off the list, sender check of an email channel off). */
  problem?: string;
}

/**
 * The owner's statement that these accounts are the same person: their direct messages are answered in one session,
 * with one history. Never made by guessing; applies to direct conversations only (never groups or public channels).
 */
export interface ChannelContext {
  id: string;
  name: string;
  /** The assistant that answers on every channel of the context. */
  agent_id: string;
  /** The shared session, also listed in the chat. */
  session_id: string;
  members: ContextMember[];
  created_at: string;
}

export interface ContextInfo extends ChannelContext {
  members_info: ContextMemberInfo[];
  /** `read_only` as soon as one channel is: never freer than the most restricted channel. */
  mode: ChannelMode;
  session_title: string;
}

export interface ContextCreate {
  name: string;
  members: ContextMember[];
}

export interface ContextPatch {
  name?: string;
  members?: ContextMember[];
}

// ---- email drafts: reviewed by the owner, sent only after they approve exactly this content

export type DraftStatus = "draft" | "sending" | "sent" | "failed" | "uncertain" | "rejected" | "cancelled";

export interface DraftAttachment {
  name: string;
  mime: string;
  size: number;
  sha256: string;
  /** Where it came from (a path in the workspace). */
  source: string;
}

/** A draft is not an automatic reply of an email channel: it can have any recipient, and nothing leaves before the owner's approval. */
export interface EmailDraft {
  id: string;
  status: DraftStatus;
  channel_id: string;
  from: string;
  to: string[];
  cc: string[];
  /** Hidden recipients: shown for the review, never in the headers of the message. */
  bcc: string[];
  subject: string;
  body: string;
  in_reply_to?: string;
  references?: string;
  attachments: DraftAttachment[];
  created_by: "assistant" | "user";
  /** `mail:<message-id>`, `calendar:<event>`, `chat`, `user`… */
  source: string;
  session_id?: string;
  /** SHA-256 of everything that goes on the wire. The approval sends it back: a draft changed since is refused (409). */
  content_hash: string;
  revision: number;
  created_at: string;
  updated_at: string;
  decided_at?: string;
  sent_at?: string;
  message_id?: string;
  /** Why it failed, or the reason of a refusal. */
  note?: string;
  /** Another recent draft with the same content. */
  duplicate_of?: string;
}

export interface EmailDraftCreate {
  channel_id?: string;
  to?: string[];
  cc?: string[];
  bcc?: string[];
  subject?: string;
  body?: string;
  in_reply_to?: string;
  references?: string;
  /** Paths inside the workspace. */
  attachments?: string[];
  source?: string;
}

export interface EmailDraftPatch {
  channel_id?: string;
  to?: string[];
  cc?: string[];
  bcc?: string[];
  subject?: string;
  body?: string;
  add_attachments?: string[];
  /** `sha256` of the attachments to remove. */
  remove_attachments?: string[];
  /** The revision the editor was showing: a draft that changed since (the assistant revised it) is a 409, not overwritten. */
  expected_revision?: number;
}

export interface EmailDraftSend {
  approved_hash: string;
  /** After an `uncertain` outcome: send again anyway. */
  resend?: boolean;
}

/** Lightweight topic name emitted on the workspace invalidation stream (`GET /api/events` or `aiw://workspace-event`). */
export type WorkspaceTopic =
  | "approvals"
  | "questions"
  | "secret_requests"
  | "mcp_elicitations"
  | "browser"
  | "browser_view"
  | "email_drafts"
  | "channels"
  | "lessons"
  | "system"
  | "proposals"
  | "tasks"
  | "update"
  | "audit"
  | "contexts"
  | "mesh"
  | "memories"
  | "kb"
  | "train"
  | "*";

export interface WorkspaceEvent {
  topic: WorkspaceTopic;
  ts: number;
}

export type HarnessMode = "none" | "own" | "inherit";

export interface AgentHarnessBinding {
  mode: HarnessMode;
  harness_id?: string | null;
}

export interface HarnessSummary {
  id: string;
  scope: "agent" | "domain";
  agent_id: string | null;
  domain: string | null;
  active: number | null;
  versions: number[];
}

/** Where a version comes from: the same closed list as `ORIGINS` in `crates/aiw-agent/src/harness_tree.rs`. */
export const HARNESS_ORIGINS = ["import", "manuale", "sonda", "lezione", "fork"] as const;
export type HarnessOrigin = (typeof HARNESS_ORIGINS)[number];

export interface HarnessRefInfo {
  harness_id: string;
  version: number;
}

export interface HarnessVersionFiles {
  n: number;
  files: Record<string, string>;
}

// ---- Gateway live request logs (crates/aiw-server/src/gateway_logs.rs)

export type GatewayProtocol = "openai" | "anthropic" | "audio";

export interface GatewayLogEntry {
  id: string;
  timestamp: string;
  protocol: GatewayProtocol;
  method: string;
  path: string;
  status: number;
  requested_model?: string | null;
  resolved_model?: string | null;
  latency_ms: number;
  ttft_ms?: number | null;
  prompt_tokens?: number | null;
  completion_tokens?: number | null;
  tokens_per_sec?: number | null;
  stream: boolean;
  error?: string | null;
  /** Left out by the server when empty. */
  headers?: Record<string, string>;
  request_body?: string | null;
  response_body?: string | null;
  truncated?: boolean;
}

export interface GatewayLogSnapshot {
  /** Oldest first. */
  entries: GatewayLogEntry[];
  capture_payloads: boolean;
  capacity: number;
}
