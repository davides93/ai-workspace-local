//! Wire DTOs. Field names match `apps/ui/src/shared/api/types.ts` exactly.

use crate::schema::SettingsSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

// ---------------------------------------------------------------- device

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Accelerator {
    /// cpu | cuda | rocm | metal | vulkan | sycl | opencl | directml | npu | coreml | qnn | webgpu
    pub kind: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vendor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_mb: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_used_mb: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_free_mb: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<String>,
}

/// Live memory sample for one accelerator (`GET /api/system/telemetry`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AcceleratorMemory {
    /// Matches [`Accelerator::kind`] (`cuda` | `rocm` | `metal` | `vulkan`…).
    pub kind: String,
    /// Matches [`Accelerator::name`].
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_mb: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_used_mb: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_free_mb: Option<u64>,
}

/// Lightweight live host RAM and GPU VRAM snapshot (`GET /api/system/telemetry`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SystemTelemetry {
    pub memory_mb: u64,
    pub available_memory_mb: u64,
    pub accelerators: Vec<AcceleratorMemory>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CpuInfo {
    pub brand: String,
    pub cores: u32,
    pub threads: u32,
    pub features: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DeviceProfile {
    pub id: String,
    pub name: String,
    /// windows | macos | linux | android | ios | web
    pub os: String,
    pub os_version: String,
    pub arch: String,
    /// desktop | laptop | phone | tablet | server
    pub form_factor: String,
    pub cpu: CpuInfo,
    pub memory_mb: u64,
    pub available_memory_mb: u64,
    pub accelerators: Vec<Accelerator>,
    /// xs | s | m | l | xl
    pub tier: String,
}

impl DeviceProfile {
    pub fn has_accelerator(&self, kind: &str) -> bool {
        self.accelerators.iter().any(|a| a.kind == kind)
    }
    /// Largest dedicated accelerator memory (VRAM), if any.
    pub fn vram_mb(&self) -> u64 {
        self.accelerators.iter().filter(|a| a.kind != "cpu").filter_map(|a| a.memory_mb).max().unwrap_or(0)
    }
    /// Apple Silicon / mobile SoCs share memory between CPU and GPU. An Intel Mac does not: it has
    /// a Metal GPU too, but with its own (or carved-out) memory, no Neural Engine and no MLX.
    pub fn unified_memory(&self) -> bool {
        matches!(self.os.as_str(), "ios" | "android") || (self.os == "macos" && self.arch == "aarch64" && self.has_accelerator("metal"))
    }
}

/// Voice mode: which speech-to-text backend would be used, and the voice settings.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct VoiceStatus {
    pub available: bool,
    /// Runtime that transcribes (`whisper-server`, `localai`, `aiw-peer`…).
    pub runtime: Option<String>,
    /// Model it uses, when the runtime needs one.
    pub model: Option<String>,
    /// Human description, e.g. "whisper.cpp server · ggml-small-q8_0".
    pub backend: Option<String>,
    /// Why voice is unavailable, or what to do to enable it.
    pub detail: Option<String>,
    /// ISO 639-1 code or `auto`.
    pub language: String,
    /// Preferred local system voice for reading replies aloud (empty = first one for the language).
    pub tts_voice: String,
    /// Installed speech-to-text models.
    pub models: Vec<String>,
    /// Reading replies aloud: which engine speaks, with which voices.
    #[serde(default)]
    pub tts: TtsStatus,
}

/// A voice of a neural speech engine.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct TtsVoice {
    pub id: String,
    pub name: String,
    /// ISO 639-1 code (`it`, `en`…).
    pub language: String,
    /// `piper` | `openai`.
    pub engine: String,
}

/// Speech synthesis (reading replies aloud): the engine in use and why, the voices, the limits.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct TtsStatus {
    /// The setting `voice.tts.engine`: `auto` | `system` | `piper` | `openai`.
    pub setting: String,
    /// What would speak for the language of the voice settings: `system` (the voices of the
    /// operating system, spoken by the app), `piper` or `openai`.
    pub engine: String,
    /// A neural engine can speak (for at least one language).
    pub neural: bool,
    /// The resolved active neural engine targets a non-loopback (remote) server.
    #[serde(default)]
    pub remote: bool,
    /// Human description, e.g. "Piper · it_IT-paola-medium".
    pub backend: Option<String>,
    /// Why a neural engine is not available, or what to do to enable it.
    pub detail: Option<String>,
    /// Installed Piper voices, and the voice a server speaks with when one is set.
    pub voices: Vec<TtsVoice>,
    /// Languages the neural engine can speak; empty with `any_language` for a server.
    pub languages: Vec<String>,
    /// The engine speaks any language (an OpenAI-compatible server).
    pub any_language: bool,
    /// Voice chosen for each language (`voice.tts.voice`), as the engine resolves it now.
    pub picks: std::collections::BTreeMap<String, String>,
    pub speed: f64,
    /// Most characters of one request.
    pub max_chars: usize,
}

/// Answer of `POST /api/voice/speak`: the audio as base64 (the app's IPC bridge carries JSON only).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Speech {
    pub mime: String,
    pub audio: String,
    pub backend: String,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Transcript {
    pub text: String,
    pub language: Option<String>,
    pub backend: String,
    /// Length of the audio, when known (WAV).
    pub duration_ms: Option<u64>,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PeerDevice {
    pub id: String,
    pub name: String,
    pub os: String,
    pub address: String,
    pub status: String,
    pub shared_runtimes: Vec<String>,
    /// What the other device reported about itself at pairing (class, memory, accelerators), so that
    /// training can be pointed at the one that can do it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hardware: Option<PeerHardware>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PeerHardware {
    pub arch: String,
    /// xs | s | m | l | xl
    pub tier: String,
    pub memory_mb: u64,
    pub vram_mb: u64,
    /// Accelerator kinds (`cuda`, `metal`…).
    pub accelerators: Vec<String>,
    #[serde(default)]
    pub unified_memory: bool,
}

/// An agent that runs elsewhere and speaks A2A (another device, an orchestrator, a cloud agent). Teams and
/// agents delegate to it as `remote:<id>`. The API shows [`SECRET_MASK`] in place of the token.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RemoteAgent {
    pub id: String,
    pub name: String,
    /// A2A base URL (`http://host:7777`) or the URL of its Agent Card.
    pub url: String,
    #[serde(default)]
    pub token: String,
    /// The skill (agent) to ask for: sent as `metadata.agent`. Empty: the remote default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skill: Option<String>,
    #[serde(default)]
    pub description: String,
    /// True for a paired device, which is offered automatically and is managed from the devices list.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub paired: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SystemInfo {
    pub version: String,
    /// embedded | daemon | demo
    pub mode: String,
    pub data_dir: String,
    pub workspace_root: String,
    /// Mac App Store build (App Sandbox): see `EngineOptions::sandboxed`.
    #[serde(default)]
    pub sandboxed: bool,
    /// The person can hand more folders of the computer to the agents (a folder chosen in the macOS
    /// panel, with a permission that lasts): see `aiw_core::folders`. Only in the sandboxed shell.
    #[serde(default)]
    pub folder_access: bool,
    /// Sandbox that contains shell commands on this machine (`bwrap`, `sandbox-exec`,
    /// `windows-low-integrity`), or none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shell_sandbox: Option<String>,
    /// MCP stdio servers can be isolated on this machine (not on Windows).
    #[serde(default)]
    pub mcp_sandbox: bool,
    pub uptime_s: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pairing_code: Option<String>,
    pub device: DeviceProfile,
    pub peers: Vec<PeerDevice>,
}

// ---------------------------------------------------------------- runtimes

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeInfo {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vendor: Option<String>,
    /// embedded | sidecar | system | remote
    pub kind: String,
    pub description: String,
    pub platforms: Vec<String>,
    pub accelerators: Vec<String>,
    pub formats: Vec<String>,
    /// openai | ollama | native
    pub api: String,
    pub capabilities: Vec<String>,
    /// running | starting | available | installable | unsupported | stopped | error
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<String>,
    pub loaded_models: Vec<String>,
    /// Byte sizes of models in `loaded_models`, when the runtime reports them (e.g. Ollama `/api/tags`).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub loaded_model_sizes: std::collections::BTreeMap<String, u64>,
    pub settings_schema: SettingsSchema,
    pub settings: Map<String, Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install_hint: Option<String>,
    /// AIW can install this runtime by itself on this OS (a pip or Homebrew recipe exists).
    #[serde(default)]
    pub install_auto: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub homepage: Option<String>,
    /// Format of the LoRA adapters a profile of this runtime can name (`gguf`, `mlx`, `peft`);
    /// missing when the runtime cannot load them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adapter_format: Option<String>,
    /// Tie-break of the runtime router between equally good runtimes (lower = preferred).
    #[serde(default = "default_route_priority")]
    pub route_priority: u32,
    /// Maximum context window declared by a remote/cloud provider manifest (tokens).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_context: Option<u32>,
    /// Privacy classification of a remote provider (`private_lan` | `cloud_zero_retention` | `cloud_standard`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub privacy: Option<String>,
    /// Relative cost tier of a remote provider (`free` | `low` | `medium` | `high`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_tier: Option<String>,
    /// True when this runtime sends prompts off the local device (a `remote` runtime without a
    /// loopback endpoint, or a `sidecar` targeting a non-loopback endpoint).
    #[serde(default)]
    pub is_external: bool,
    /// Masking really applied to what leaves the device for this runtime (`mask` | `strict` | `off`),
    /// with the explicit setting and the inherited default resolved; only for an external runtime.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud_masking: Option<String>,
    /// AIW holds the model itself (a process it started or an in-process engine): `unload` frees it.
    #[serde(default)]
    pub managed: bool,
}

fn default_route_priority() -> u32 {
    50
}

// ---------------------------------------------------------------- models

/// Per-model hardware load defaults persisted in the engine store (`model_load_config`).
/// All fields are optional: omitted fields inherit from global runtime settings and then manifest defaults.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ModelLoadConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ctx_size: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu_layers: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flash_attn: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threads: Option<u32>,
}

impl ModelLoadConfig {
    /// Returns `true` when no override field is set.
    pub fn is_empty(&self) -> bool {
        self.ctx_size.is_none()
            && self.gpu_layers.is_none()
            && self.flash_attn.is_none()
            && self.cache_type.as_deref().map(str::trim).filter(|s| !s.is_empty()).is_none()
            && self.threads.is_none()
    }

    /// Normalizes blank `cache_type` strings to `None` and validates field ranges.
    pub fn normalize_and_validate(&mut self) -> Result<(), String> {
        if let Some(ct) = self.cache_type.as_deref() {
            let trimmed = ct.trim();
            if trimmed.is_empty() {
                self.cache_type = None;
            } else if !matches!(trimmed, "f16" | "q8_0" | "q4_0") {
                return Err("cache_type deve essere uno tra f16, q8_0, q4_0".into());
            } else if trimmed != ct {
                self.cache_type = Some(trimmed.to_string());
            }
        }
        if let Some(c) = self.ctx_size {
            if !(512..=1_048_576).contains(&c) {
                return Err("ctx_size deve essere compreso tra 512 e 1048576".into());
            }
        }
        if let Some(g) = self.gpu_layers {
            if !(-1..=999).contains(&g) {
                return Err("gpu_layers deve essere compreso tra -1 e 999".into());
            }
        }
        if let Some(t) = self.threads {
            if !(1..=256).contains(&t) {
                return Err("threads deve essere compreso tra 1 e 256".into());
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct LocalModel {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mmproj_path: Option<String>,
    pub format: String,
    pub size_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quant: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params_b: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_length: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arch: Option<String>,
    pub capabilities: Vec<String>,
    /// Ids of `runtime_compat`, available runtimes first.
    pub runtimes: Vec<String>,
    /// Exact provenance (`provider:model@revision`, `ollama:qwen3:4b`, …) when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// aiw | ollama | lmstudio | hf-cache | manual
    #[serde(default)]
    pub origin: String,
    /// Can be deleted from `models.dir` through the API (never true for other apps' stores).
    #[serde(default)]
    pub removable: bool,
    #[serde(default)]
    pub runtime_compat: Vec<RuntimeCompat>,
    /// great | ok | tight | no — computed for the current device
    #[serde(default)]
    pub fit: String,
    #[serde(default)]
    pub fit_detail: String,
    /// Per-model hardware load defaults saved by the user, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub load_config: Option<ModelLoadConfig>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum ModelSource {
    Hf { repo: String, file: String },
    System { runtime: String },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CatalogModel {
    pub id: String,
    pub name: String,
    pub family: String,
    pub publisher: String,
    pub description: String,
    pub params_b: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_params_b: Option<f64>,
    pub format: String,
    pub quant: String,
    pub size_bytes: u64,
    pub context_length: u64,
    pub capabilities: Vec<String>,
    pub license: String,
    pub source: ModelSource,
    pub min_memory_mb: u64,
    pub tags: Vec<String>,
    /// great | ok | tight | no — computed for the current device
    #[serde(default)]
    pub fit: String,
    #[serde(default)]
    pub fit_detail: String,
    #[serde(default)]
    pub installed: bool,
    #[serde(default)]
    pub runtime_compat: Vec<RuntimeCompat>,
    /// False for system models (Apple FM, Gemini Nano, Phi Silica): nothing to download.
    #[serde(default)]
    pub downloadable: bool,
    /// How well the model suits each task (see [`TaskScores`]). Optional: entries without it get
    /// the value the adviser derives from their capabilities and size.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suitability: Option<TaskScores>,
    /// Whether the licence allows commercial use: `Some(false)` for non-commercial weights (CC BY-NC),
    /// `Some(true)` when it does, `None` when the entry does not say. Only recorded for now: the app
    /// does not act on it yet (decision pending).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commercial_use: Option<bool>,
}

/// Coarse ordinal suitability of a model for each task of the model adviser:
/// 0 = not suited (a required capability is missing), 1 = acceptable, 2 = good, 3 = very good.
/// It is a ranking aid derived from what a catalog entry declares, not a benchmark result.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct TaskScores {
    #[serde(default)]
    pub chat: u8,
    #[serde(default)]
    pub agent: u8,
    #[serde(default)]
    pub reasoning: u8,
    #[serde(default)]
    pub vision: u8,
    #[serde(default)]
    pub embeddings: u8,
}

/// What a model is advised for. `auto:<task>` as an inference profile id selects one of the
/// first four at run time.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum AdviserTask {
    /// Fast everyday chat.
    Chat,
    /// Reliable tool calling, with memory left for the context.
    Agent,
    /// As `Agent`, with the model's reasoning on.
    Reasoning,
    /// Needs the `vision` capability.
    Vision,
    /// Small and fixed.
    Embeddings,
}

impl AdviserTask {
    pub const ALL: [AdviserTask; 5] = [Self::Chat, Self::Agent, Self::Reasoning, Self::Vision, Self::Embeddings];
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Chat => "chat",
            Self::Agent => "agent",
            Self::Reasoning => "reasoning",
            Self::Vision => "vision",
            Self::Embeddings => "embeddings",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.as_str() == s)
    }
}

/// One model the adviser proposes, installed (`model` = local model id) or to download
/// (`catalog_id` is set and `model` is the id it will have once installed).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ModelChoice {
    pub model: String,
    pub name: String,
    pub runtime_id: String,
    /// Context window to use (tokens).
    pub context: u32,
    /// Reasoning default for the task; `None` sends nothing to the runtime.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking: Option<ThinkingMode>,
    /// great | ok | tight — how comfortably it runs on this device.
    pub fit: String,
    #[serde(default)]
    pub size_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog_id: Option<String>,
    /// One sentence in Italian for a non-technical person.
    pub reason: String,
}

/// The best installed choice for a task and the best one to download, when there is one.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct TaskAdvice {
    #[serde(default)]
    pub installed: Option<ModelChoice>,
    /// Present when nothing installed fits the task or something clearly better would.
    #[serde(default)]
    pub download: Option<ModelChoice>,
}

/// Answer of `GET /api/recommend`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Recommendations {
    /// Device class: xs | s | m | l | xl.
    pub tier: String,
    pub chat: TaskAdvice,
    pub agent: TaskAdvice,
    pub reasoning: TaskAdvice,
    pub vision: TaskAdvice,
    pub embeddings: TaskAdvice,
}

impl Recommendations {
    pub fn for_task(&self, t: AdviserTask) -> &TaskAdvice {
        match t {
            AdviserTask::Chat => &self.chat,
            AdviserTask::Agent => &self.agent,
            AdviserTask::Reasoning => &self.reasoning,
            AdviserTask::Vision => &self.vision,
            AdviserTask::Embeddings => &self.embeddings,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct DownloadProgress {
    pub id: String,
    pub model_id: String,
    /// Current file.
    pub file: String,
    /// Aggregated over every file of the job.
    pub received: u64,
    pub total: u64,
    /// queued | running | verifying | done | error | cancelled
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default)]
    pub provider: String,
    #[serde(default)]
    pub model_ref: String,
    #[serde(default)]
    pub variant: String,
    #[serde(default)]
    pub files_total: u32,
    #[serde(default)]
    pub files_done: u32,
    #[serde(default)]
    pub speed_bps: u64,
    /// Destination folder (absolute).
    #[serde(default)]
    pub dest: String,
}

// ---------------------------------------------------------------- model hub (docs/architecture/model-hub.md §3)

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ModelProviderInfo {
    /// catalog | hf | modelscope | ollama | url
    pub id: String,
    pub name: String,
    pub description: String,
    pub homepage: String,
    /// search | files | auth | multi_file
    pub capabilities: Vec<String>,
    /// Formats the provider can supply: gguf, mlx, onnx, safetensors, litertlm, …
    pub formats: Vec<String>,
    /// none | optional | required
    pub auth: String,
    pub auth_configured: bool,
    /// Effective base URL ("" when not applicable).
    pub endpoint: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RemoteModel {
    pub provider: String,
    /// Reference inside the provider: `Qwen/Qwen3-4B-GGUF`, `qwen3:4b`, `https://…`.
    pub id: String,
    pub name: String,
    pub publisher: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default)]
    pub formats: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    /// chat | tools | vision | embeddings | reasoning (deduced from tags and pipeline)
    #[serde(default)]
    pub capabilities: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub downloads: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub likes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    #[serde(default)]
    pub gated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params_b: Option<f64>,
    /// Web page of the model ("" when there is none).
    #[serde(default)]
    pub url: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct SearchPage {
    pub items: Vec<RemoteModel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RemoteFile {
    /// Path inside the repository.
    pub path: String,
    pub size_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    /// weights | mmproj | config | tokenizer | other
    pub role: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ModelVariant {
    /// Stable key inside the model: `Q4_K_M`, `repo`, `cpu-int4`, `latest`.
    pub id: String,
    pub label: String,
    pub format: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quant: Option<String>,
    /// Every shard plus the mmproj, or every file of the repository / sub-folder.
    pub files: Vec<RemoteFile>,
    pub size_bytes: u64,
    /// great | ok | tight | no
    #[serde(default)]
    pub fit: String,
    #[serde(default)]
    pub fit_detail: String,
    /// At most one variant per model.
    #[serde(default)]
    pub recommended: bool,
    #[serde(default)]
    pub runtimes: Vec<RuntimeCompat>,
    #[serde(default)]
    pub installed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RemoteModelDetail {
    pub model: RemoteModel,
    /// Commit sha, or `main` / `master` / tag.
    pub revision: String,
    pub variants: Vec<ModelVariant>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RuntimeCompat {
    pub id: String,
    pub name: String,
    /// Installed or registered on this device.
    pub available: bool,
    /// Why it is not available ("solo macOS", "da installare", …) — empty when available.
    #[serde(default)]
    pub reason: String,
}

/// One way of running a model on this device, as ranked by the runtime router (`GET /api/route`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RouteCandidate {
    /// 1 = the first choice.
    pub rank: u32,
    pub runtime_id: String,
    pub runtime_name: String,
    /// Model to send to this runtime when it is not the requested one (a system model that falls
    /// back to a local one); empty = the requested model.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub model: String,
    /// Accelerator used: cpu | metal | cuda | rocm | vulkan…
    pub accelerator: String,
    /// How much of the model sits on the accelerator: all | partial | none.
    pub offload: String,
    /// Value for the runtime's `gpu_layers` setting (-1 all, 0 none), when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu_layers: Option<i32>,
    /// Context window this candidate would run with (smaller than the one wanted when the memory is short).
    pub context: u32,
    /// Memory needed (weights, working buffers and KV cache), in MB.
    pub need_mb: u64,
    /// KV cache part of it, in MB.
    pub kv_mb: u64,
    /// The KV cache is a rough estimate (the model header does not say its shape).
    pub kv_estimated: bool,
    /// Runs on another device.
    pub remote: bool,
    /// Already running (or built in): no start-up wait.
    pub ready: bool,
    /// Why it has this rank.
    pub reason: String,
}

/// A runtime that cannot run the model here, and why.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RouteExclusion {
    pub runtime_id: String,
    pub runtime_name: String,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason_params: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub remote: bool,
}

/// The answer of the runtime router for one model.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct RouteDecision {
    pub model: String,
    /// Context window asked for.
    pub wanted_context: u32,
    pub candidates: Vec<RouteCandidate>,
    pub excluded: Vec<RouteExclusion>,
    /// Limits of the estimate (no data from the remote device, rough KV cache…).
    #[serde(default)]
    pub notes: Vec<String>,
}

/// Body of `POST /api/models/pull`: untagged, the first shape that matches wins.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum PullRequest {
    Hub {
        provider: String,
        model: String,
        /// Empty or absent: the recommended variant (or the only one).
        #[serde(default)]
        variant: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        revision: Option<String>,
    },
    Catalog {
        id: String,
    },
    /// v0.3 compatibility: one file of a Hugging Face repository.
    HfFile {
        repo: String,
        file: String,
    },
    Url {
        url: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        file_name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sha256: Option<String>,
    },
}

// ---------------------------------------------------------------- profiles & agents

/// Reasoning ("thinking") of a model that can do it: `off` never, `deep` always (larger budget),
/// `auto` only where it pays: the first model call of a run and the one after a failure.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ThinkingMode {
    Off,
    Auto,
    Deep,
}

/// Per-run web search preference: `auto` keeps the agent's default tool list, `on` exposes
/// `web_search` directly (when globally available) and asks the model to ground answers with it,
/// `off` excludes `web_search` for the agent and its subagents.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum WebSearchMode {
    Auto,
    On,
    Off,
}

/// Maximum length (in Unicode scalar values) accepted for a per-session or per-run system prompt override.
pub const MAX_SESSION_SYSTEM_PROMPT_CHARS: usize = 32_000;

/// Supported JSON Schema primitive types validated by [`check_json_schema`].
const JSON_SCHEMA_TYPES: [&str; 7] = ["object", "array", "string", "number", "integer", "boolean", "null"];

/// Checks that `schema` is a usable JSON Schema object whose `type`, `required`, `properties`,
/// `items`, `enum`, `minItems`, and `maxItems` keywords are structurally valid.
pub fn check_json_schema(schema: &serde_json::Value) -> Result<(), String> {
    check_json_schema_at(schema, "$")
}

fn check_json_schema_at(schema: &serde_json::Value, path: &str) -> Result<(), String> {
    let Some(obj) = schema.as_object() else {
        return Err(format!("{path}: lo schema deve essere un oggetto JSON"));
    };
    if let Some(t) = obj.get("type") {
        let names: Vec<&serde_json::Value> = match t {
            serde_json::Value::Array(a) => a.iter().collect(),
            other => vec![other],
        };
        if names.is_empty() {
            return Err(format!("{path}: tipo `[]` non valido (usa {})", JSON_SCHEMA_TYPES.join(", ")));
        }
        for n in names {
            if !n.as_str().is_some_and(|n| JSON_SCHEMA_TYPES.contains(&n)) {
                return Err(format!("{path}: tipo `{n}` non valido (usa {})", JSON_SCHEMA_TYPES.join(", ")));
            }
        }
    }
    if let Some(r) = obj.get("required") {
        if !r.as_array().is_some_and(|a| a.iter().all(serde_json::Value::is_string)) {
            return Err(format!("{path}: `required` deve essere un elenco di nomi"));
        }
    }
    if let Some(p) = obj.get("properties") {
        let Some(p) = p.as_object() else {
            return Err(format!("{path}: `properties` deve essere un oggetto"));
        };
        for (k, v) in p {
            check_json_schema_at(v, &format!("{path}.{k}"))?;
        }
    }
    if let Some(i) = obj.get("items") {
        check_json_schema_at(i, &format!("{path}[]"))?;
    }
    if let Some(e) = obj.get("enum") {
        if !e.is_array() {
            return Err(format!("{path}: `enum` deve essere un elenco"));
        }
    }
    for k in ["minItems", "maxItems"] {
        if obj.get(k).is_some_and(|v| v.as_u64().is_none()) {
            return Err(format!("{path}: `{k}` deve essere un intero non negativo"));
        }
    }
    Ok(())
}

/// OpenAI-compatible `json_schema` payload inside [`ResponseFormat::JsonSchema`].
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct JsonSchemaFormat {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub schema: serde_json::Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strict: Option<bool>,
}

/// OpenAI-compatible `response_format` constraint for chat completions and session overrides.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ResponseFormat {
    Text,
    JsonObject,
    JsonSchema { json_schema: JsonSchemaFormat },
}

impl ResponseFormat {
    /// Validates `self`, ensuring `json_schema` has a non-empty name and a valid JSON Schema object.
    pub fn validate(&self) -> Result<(), String> {
        match self {
            Self::Text | Self::JsonObject => Ok(()),
            Self::JsonSchema { json_schema } => {
                if json_schema.name.trim().is_empty() {
                    return Err("json_schema.name non può essere vuoto".into());
                }
                check_json_schema(&json_schema.schema)
            }
        }
    }
}

/// Per-agent, per-session, or per-run overrides for sampling parameters, context window size, and structured output.
/// Absent fields inherit from the lower-priority layer (`RunBody` > `Session` > `AgentProfile` > `InferenceProfile`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct InferenceOverrides {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_p: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_format: Option<ResponseFormat>,
}

impl InferenceOverrides {
    /// Returns `true` when no override field is set.
    pub fn is_empty(&self) -> bool {
        self.temperature.is_none()
            && self.top_p.is_none()
            && self.max_tokens.is_none()
            && self.context.is_none()
            && self.response_format.is_none()
    }

    /// Validates parameter bounds:
    /// - `temperature`: finite number in `0.0..=2.0`
    /// - `top_p`: finite number in `0.0..=1.0`
    /// - `max_tokens`: integer in `1..=`[`MAX_OVERRIDE_MAX_TOKENS`]
    /// - `context`: integer in `1..=`[`MAX_OVERRIDE_CONTEXT`]
    /// - `response_format`: valid `ResponseFormat` (non-empty name and valid JSON Schema when `json_schema`)
    pub fn validate(&self) -> Result<(), String> {
        if let Some(t) = self.temperature {
            if !t.is_finite() || !(0.0..=2.0).contains(&t) {
                return Err("temperature deve essere compreso tra 0.0 e 2.0".into());
            }
        }
        if let Some(p) = self.top_p {
            if !p.is_finite() || !(0.0..=1.0).contains(&p) {
                return Err("top_p deve essere compreso tra 0.0 e 1.0".into());
            }
        }
        if let Some(m) = self.max_tokens {
            if m == 0 || m > MAX_OVERRIDE_MAX_TOKENS {
                return Err(format!("max_tokens deve essere un intero tra 1 e {MAX_OVERRIDE_MAX_TOKENS}"));
            }
        }
        if let Some(c) = self.context {
            if c == 0 || c > MAX_OVERRIDE_CONTEXT {
                return Err(format!("context deve essere un intero tra 1 e {MAX_OVERRIDE_CONTEXT}"));
            }
        }
        if let Some(rf) = &self.response_format {
            rf.validate()?;
        }
        Ok(())
    }

    /// Merges `self` over `base`: fields present in `self` win over `base`.
    pub fn apply_to(&self, params: &mut InferenceParams) {
        if let Some(t) = self.temperature {
            params.temperature = Some(t);
        }
        if let Some(p) = self.top_p {
            params.top_p = Some(p);
        }
        if let Some(m) = self.max_tokens {
            params.max_tokens = Some(m);
        }
        if let Some(c) = self.context {
            params.context = Some(c);
        }
    }
}

/// Largest `context` (tokens) a per-session or per-run override may ask for: a huge value would make the runtime reload the model.
pub const MAX_OVERRIDE_CONTEXT: u32 = 262_144;
/// Largest `max_tokens` a per-session or per-run override may ask for.
pub const MAX_OVERRIDE_MAX_TOKENS: u32 = 131_072;

/// Validates a per-session or per-run system prompt override against [`MAX_SESSION_SYSTEM_PROMPT_CHARS`].
pub fn validate_session_system_prompt(prompt: &str) -> Result<(), String> {
    if prompt.chars().count() > MAX_SESSION_SYSTEM_PROMPT_CHARS {
        return Err(format!("system_prompt supera il limite di {MAX_SESSION_SYSTEM_PROMPT_CHARS} caratteri"));
    }
    Ok(())
}

/// Per-run overrides accepted by `POST /api/sessions/:id/runs`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct RunOverrides {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inference_overrides: Option<InferenceOverrides>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_prompt: Option<String>,
}

impl RunOverrides {
    pub fn validate(&self) -> Result<(), String> {
        if let Some(ov) = &self.inference_overrides {
            ov.validate()?;
        }
        if let Some(sp) = &self.system_prompt {
            validate_session_system_prompt(sp)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct InferenceParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_p: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<u32>,
    /// How much the model reasons before answering ("Ragionamento" in the UI). `None` keeps the
    /// model's own default and sends nothing to the runtime.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking: Option<ThinkingMode>,
    /// Most tokens the model may spend reasoning, when the runtime can limit it. `None`: the
    /// defaults of the mode (see `aiw_agent::thinking`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking_budget: Option<u32>,
    /// LoRA adapters applied to the model of the profile, by path (an adapter of the registry
    /// has its path in `AdapterInfo.path`). Only runtimes that declare `adapters` accept them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub adapters: Vec<AdapterRef>,
    /// With `runtime_id: "auto"`: the router may also choose a paired device or a remote server.
    /// Off by default: the conversation stays on this device.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub allow_remote: bool,
    /// Optional fallback inference profile id used when the primary runtime cannot start or fails
    /// before streaming (load, context-overflow, or unsupported-capability errors).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback_profile_id: Option<String>,
    /// Optional per-profile GPU layer offload override (`-1` = full offload, `0` = CPU only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu_layers: Option<i32>,
    /// Optional per-profile Flash Attention override.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flash_attn: Option<bool>,
    /// Optional per-profile KV cache quantization override (`f16`, `q8_0`, `q4_0`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_type: Option<String>,
    /// Optional per-profile CPU thread count override.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threads: Option<u32>,
}

/// A LoRA adapter on disk: a GGUF file for llama.cpp, a folder for MLX and PEFT.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AdapterRef {
    pub path: String,
    /// Strength of the adapter (1.0 = as trained); the runtime default when missing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct InferenceProfile {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub runtime_id: String,
    pub model: String,
    #[serde(default)]
    pub params: InferenceParams,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AgentProfile {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub inference_profile: String,
    #[serde(default)]
    pub system_prompt: String,
    /// Tool names; `"*"` means every enabled tool.
    pub tools: Vec<String>,
    /// plan | ask | auto-edit | auto | yolo
    pub mode: String,
    /// read-only | workspace-write | off
    pub sandbox: String,
    pub max_turns: u32,
    /// JSON Schema (a subset, see `aiw_agent::schema`) of the final answer: when set, the answer
    /// must be JSON that conforms to it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_schema: Option<serde_json::Value>,
    /// Limits of one run of this agent, sub-agents included; a missing value falls back to the
    /// `agents.budget.*` settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget: Option<BudgetLimits>,
    /// Inference profiles the router may choose from, one per run, when the setting `routing.bandit`
    /// is on (UCB1 over the thumbs and the evaluation results). Empty: the agent always uses
    /// `inference_profile`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub candidate_profiles: Vec<String>,
    /// Models by role inside one run (`plan`, `act`, `check`, `summarize`). Absent: the run uses
    /// `inference_profile` for everything, as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roles: Option<AgentRoles>,
    /// Ids of the knowledge-base collections this agent can search with `kb_search`. Empty: all
    /// of them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub knowledge: Vec<String>,
    /// Tools this agent can hand to its sub-agents without using them itself (`"*"`: every tool
    /// that does not need an explicit grant). A sub-agent gets its own list narrowed to
    /// `tools` + `delegate_tools` of the parent. Empty: only `tools` count, as always.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub delegate_tools: Vec<String>,
    /// How much this agent is kept apart from the others (a folder of its own, no shell network). Absent: the agent
    /// works in the shared workspace, as every agent always did. On save an absent value keeps the stored one, so an
    /// editor that does not know the field cannot switch the isolation off by saving; to switch it off the owner sends
    /// the object with both flags `false`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub isolation: Option<AgentIsolation>,
    /// How the agent takes its working method from a harness (PR 3b). Absent: the agent uses its `system_prompt`, as always.
    /// On save an absent value keeps the stored one (like `isolation`); `set_agent_harness` stores `none` as absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness: Option<AgentHarnessBinding>,
    /// Optional sampling & context overrides stored on the agent itself.
    /// Applied over `InferenceProfile.params` with precedence `RunBody` > `Session` > `AgentProfile` > `InferenceProfile`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inference_overrides: Option<InferenceOverrides>,
}

/// Where an agent takes its prompt from: `none` (its own `system_prompt`), `own` (the harness of the agent) or `inherit`
/// (the harness of a domain, added to the prompt).
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum HarnessMode {
    #[default]
    #[serde(rename = "none")]
    Off,
    Own,
    Inherit,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct AgentHarnessBinding {
    #[serde(default)]
    pub mode: HarnessMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness_id: Option<String>,
}

impl AgentProfile {
    /// The agent works in a folder of its own that no other agent can read or write.
    pub fn has_dedicated_workspace(&self) -> bool {
        self.isolation.as_ref().is_some_and(|i| i.dedicated_workspace)
    }
}

/// What keeps an agent apart from the others (issue #71). Everything here can only make the agent more closed than
/// the global settings: nothing in it opens a door.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct AgentIsolation {
    /// The agent works in a folder of its own, inside the data folder of the app (which no agent can see). No other
    /// agent reads or writes it, and this agent sees neither the shared workspace nor the folders the person granted.
    /// Needs a sandbox that is not `off` (without a sandbox nothing is kept apart).
    #[serde(default)]
    pub dedicated_workspace: bool,
    /// The commands of this agent never get the network, whatever `sandbox.shell_network` says.
    #[serde(default)]
    pub close_shell_network: bool,
}

impl AgentIsolation {
    /// At least one flag is on.
    pub fn is_active(&self) -> bool {
        self.dedicated_workspace || self.close_shell_network
    }
}

/// A credential of one agent, as the API lists it: what identifies it and where it may be used, never the value.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AgentCredentialInfo {
    /// What the agent calls it (`github`): the model names it in `web_fetch_auth`, never sees its value.
    pub name: String,
    /// The only hosts it is sent to (each also covers its subdomains).
    pub hosts: Vec<String>,
    /// The request header it travels in.
    pub header: String,
    /// What goes before the value in the header (`Bearer `).
    pub prefix: String,
    /// A value is stored and can be read back by this computer (false: it is empty, or sealed with a key that is not
    /// available now).
    pub set: bool,
    pub created_at: String,
    pub updated_at: String,
}

/// `PUT /api/agents/{id}/credentials/{name}`: what the owner sends to create or change a credential.
#[derive(Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct AgentCredentialInput {
    /// The hosts the credential may be sent to: at least one, bare names (`api.github.com`), no scheme, port or path.
    pub hosts: Vec<String>,
    /// Header name; absent: `Authorization` (or the one stored).
    #[serde(default)]
    pub header: Option<String>,
    /// Text before the value; absent: `Bearer ` for `Authorization`, nothing for another header (or the one stored).
    #[serde(default)]
    pub prefix: Option<String>,
    /// The secret. Required to create; absent when changing a credential that exists keeps the stored value. Never returned.
    #[serde(default)]
    pub value: Option<String>,
}

impl std::fmt::Debug for AgentCredentialInput {
    // Never the value: a `{:?}` in a log or a failed assertion must not print it.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AgentCredentialInput")
            .field("hosts", &self.hosts)
            .field("header", &self.header)
            .field("prefix", &self.prefix)
            .field("value", &self.value.as_ref().map(|_| "…"))
            .finish()
    }
}

/// The four jobs a model can have inside one agent run.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum ModelRole {
    /// The first model call of the run and the call after a failure: the most capable model, thinking on.
    Plan,
    /// The calls that carry on after successful tool results: thinking off.
    Act,
    /// A short verification pass before the run declares it is finished (only after acting tools).
    Check,
    /// Context compaction: the smallest available model.
    Summarize,
}

impl ModelRole {
    pub const ALL: [ModelRole; 4] = [ModelRole::Plan, ModelRole::Act, ModelRole::Check, ModelRole::Summarize];
    pub fn as_str(self) -> &'static str {
        match self {
            ModelRole::Plan => "plan",
            ModelRole::Act => "act",
            ModelRole::Check => "check",
            ModelRole::Summarize => "summarize",
        }
    }
}

/// The word `"auto"`: the engine decides the roles from the device class.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum AutoRoles {
    #[serde(rename = "auto")]
    Auto,
}

/// Profile id of each role (an `auto:*` id is allowed); a role left out uses the agent's own
/// `inference_profile`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct RoleProfiles {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub act: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summarize: Option<String>,
}

impl RoleProfiles {
    pub fn get(&self, r: ModelRole) -> Option<&str> {
        match r {
            ModelRole::Plan => self.plan.as_deref(),
            ModelRole::Act => self.act.as_deref(),
            ModelRole::Check => self.check.as_deref(),
            ModelRole::Summarize => self.summarize.as_deref(),
        }
    }
}

/// `roles` of an agent: the string `"auto"` or an object `{plan, act, check, summarize}`.
/// Absent (the default) means one model for the whole run.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum AgentRoles {
    Auto(AutoRoles),
    Custom(RoleProfiles),
}

/// What the bandit router knows about one candidate profile of an agent.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RoutingCandidate {
    pub profile: String,
    /// Rewards received: thumbs up/down on its answers and passed/failed evaluation tasks.
    pub n: u64,
    pub reward_sum: f64,
    /// `reward_sum / n`; missing while it was never rewarded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mean: Option<f64>,
}

/// `GET /api/agents/{id}/routing`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RoutingStats {
    /// The setting `routing.bandit`.
    pub enabled: bool,
    pub candidates: Vec<RoutingCandidate>,
}

/// Run budget: every limit is optional, and a set one is at least 1.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct BudgetLimits {
    /// Prompt + completion tokens summed over every model call.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u64>,
    /// Model calls, summed over the run and its sub-agents.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_turns: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_seconds: Option<u64>,
}

/// Prefix of the agent id that addresses a team: sessions and workflow steps run it as `team:<id>`.
pub const TEAM_AGENT_PREFIX: &str = "team:";

/// A team of agents used in chat like a single agent (session agent id `team:<id>`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TeamDef {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// supervisor | parallel | pipeline
    pub strategy: String,
    /// Agent id that orchestrates the members; required for the `supervisor` strategy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supervisor: Option<String>,
    pub members: Vec<TeamMember>,
    /// Agent that merges the member results for the `parallel` strategy (optional).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aggregator: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget: Option<BudgetLimits>,
    /// Schema of the final answer, same subset as [`AgentProfile::output_schema`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_schema: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TeamMember {
    /// A local agent id, or `remote:<id>` for a remote agent.
    pub agent: String,
    /// What this member is for; shown to the supervisor as the sub-agent description.
    #[serde(default)]
    pub role: String,
}

// ---------------------------------------------------------------- sessions & messages

pub fn default_session_kind() -> String {
    "user".into()
}

/// Optional non-blocking suggestion to split a shifted topic into a linked child thread.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TopicSuggestion {
    /// Suggested short topic label for the new thread.
    pub topic: String,
    /// Message where the topic shift was detected.
    pub message_id: String,
    /// Short explanation of why a split was suggested.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Session {
    pub id: String,
    pub title: String,
    pub agent_id: String,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_status: Option<String>,
    /// Thread visibility kind: `"user"` (default, shown in sidebar) or `"internal"` (e.g. proactive proposal runs).
    #[serde(default = "default_session_kind")]
    pub kind: String,
    /// Parent thread id when this session was branched from another thread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
    /// Message id in the parent thread from which this branch was forked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fork_message_id: Option<String>,
    /// Lightweight topic label inferred for this thread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topic: Option<String>,
    /// RFC3339 timestamp when the thread was pinned to the top of the sidebar.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned_at: Option<String>,
    /// RFC3339 timestamp when the thread was archived (hidden unless Archived filter is enabled).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archived_at: Option<String>,
    /// Optional non-blocking suggestion to split a detected topic shift into a linked child thread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topic_suggestion: Option<TopicSuggestion>,
    /// Set when the session works in its own git worktree instead of the shared workspace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<WorktreeInfo>,
    /// Set when the conversation comes from a channel: `telegram` | `slack` | `email`, or `shared` for the session of a
    /// shared context (one conversation that goes on across channels).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<String>,
    /// Inference profile chosen for this conversation only (the model switched from the chat). Absent: the agent's own profile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// Approval mode chosen for this conversation only (`plan` | `ask` | `auto-edit` | `auto` | `yolo`). Absent: the agent's own mode.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    /// Hybrid routing override for this conversation only (`local_only` | `hybrid_ask` | `hybrid_auto`).
    /// Absent: inherit the effective mode. A chat can only tighten that mode.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routing_mode: Option<String>,
    /// True when this session exists only in memory and has not been saved to SQLite.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ephemeral: bool,
    /// Sampling and context overrides chosen for this conversation only. Absent: the profile's own parameters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inference_overrides: Option<InferenceOverrides>,
    /// System prompt override chosen for this conversation only. Absent: the agent's own system prompt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_prompt: Option<String>,
}

/// One ranked match returned by `GET /api/sessions/search`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SessionSearchHit {
    pub session_id: String,
    pub session_title: String,
    pub agent_id: String,
    pub message_id: String,
    pub snippet: String,
    pub updated_at: String,
    pub match_count: usize,
}

/// Request to route a user message from the single-stream inbox (`POST /api/sessions/route`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct RouteMessageRequest {
    pub input: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking: Option<ThinkingMode>,
    #[serde(default)]
    pub attachments: Vec<AttachmentUpload>,
    #[serde(default)]
    pub force_new: bool,
}

/// Result of routing a message to an existing or newly created thread (`POST /api/sessions/route`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RouteMessageResult {
    pub session: Session,
    pub run_id: String,
    pub created: bool,
    pub switched: bool,
    /// `matched_topic` | `new_topic` | `parallel_busy` | `first_thread` | `current_empty` | `forced_new`
    pub reason: String,
    pub score: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_message_id: Option<String>,
}

/// Request to split a routed turn out into its own new thread (`POST /api/sessions/{id}/split`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct SplitSessionRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<String>,
}

/// Result of splitting a turn into a new thread (`POST /api/sessions/{id}/split`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SplitSessionResult {
    pub session: Session,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
}

/// Exported chat payload returned by `GET /api/sessions/{id}/export` and `GET /api/sessions/export`.
/// Returned as JSON so both HTTP and Tauri IPC (`aiw_request`, JSON-only) carry it identically.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ChatExportFile {
    pub file_name: String,
    pub mime_type: String,
    /// `json` | `md` | `txt`
    pub format: String,
    pub content: String,
    pub session_count: usize,
}

/// Request body of `POST /api/sessions/import`.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ChatImportRequest {
    /// Raw JSON file text (portable workspace JSON, Open WebUI JSON, or ChatGPT JSON).
    pub content: String,
    /// Optional local agent id to bind imported sessions to. Defaults to the workspace default agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
}

/// Per-entry error recorded when importing a batch of chats.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ChatImportFailure {
    pub index: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub reason: String,
}

/// Result of `POST /api/sessions/import`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ChatImportReport {
    /// Detected source format: `aiw` | `chatgpt` | `openwebui`
    pub format: String,
    pub imported: usize,
    pub failed: usize,
    pub sessions: Vec<Session>,
    pub failures: Vec<ChatImportFailure>,
}

/// A screenshot a tool produced during a session (an `aiw.image` event of one of its runs), so the
/// chat can show it again after a reload. `data` is base64 without the `data:` prefix.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SessionImage {
    pub run_id: String,
    /// Same name as in the event value.
    #[serde(rename = "toolCallId")]
    pub tool_call_id: String,
    pub mime: String,
    pub data: String,
}

/// A session isolated in a git worktree on branch `aiw/<id>`: parallel tasks never touch the
/// user's checkout until the changes are reviewed and applied.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WorktreeInfo {
    /// Worktree checkout.
    pub path: String,
    /// Directory the session works in (the workspace's sub-folder inside the worktree).
    pub root: String,
    pub branch: String,
    /// Commit the session diff is measured against; it moves forward after each apply.
    pub base: String,
    /// Top level of the user's checkout.
    pub repo: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ChangedFile {
    /// git status letter: A, M, D, R…
    pub status: String,
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WorktreeStatus {
    #[serde(flatten)]
    pub info: WorktreeInfo,
    pub files: Vec<ChangedFile>,
    pub diff_stat: String,
    pub diff: String,
    #[serde(default)]
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    /// JSON-encoded arguments, as produced by the model.
    pub arguments: String,
}

/// `name` of the stored `system` message that records how a run ended in error (`content` is the
/// message the UI showed as RUN_ERROR). It is part of the chat history, never of the model's
/// context, and clients that do not know it ignore a `system` message.
pub const RUN_ERROR_MESSAGE: &str = "aiw.run_error";
/// `name` of a user message that a `UserPromptSubmit` hook blocked: kept for the chat history,
/// never sent to the model.
pub const BLOCKED_PROMPT_MESSAGE: &str = "aiw.blocked_prompt";
/// `name` of the messages written by a handoff to another agent: the user message that opens the
/// next agent's run (`[Passaggio da …] summary`, sent to the model) and the `system` notes about a
/// handoff that was not carried out (history only).
pub const HANDOFF_MESSAGE: &str = "aiw.handoff";
/// `name` of a stored `system` audit message recording a cloud escalation notice (`content` is
/// count-/metadata-only JSON: provider, runtime, model, reason). Part of chat history, never sent
/// to the model.
pub const CLOUD_NOTICE_MESSAGE: &str = "aiw.cloud_notice";
/// `name` of a stored `system` audit message recording count-only cloud privacy telemetry
/// (`content` is JSON matching `aiw.privacy`: mode, image_policy, counts, optional runtime/model).
/// Never carries raw secrets, PII values, or image bytes; never sent to the model.
pub const PRIVACY_NOTICE_MESSAGE: &str = "aiw.privacy";
/// `name` of a stored `system` audit message recording a cloud token budget fallback notice
/// (`content` is metadata-only JSON: used, limit, role, fallback, optional message). Part of chat
/// history, never sent to the model.
pub const CLOUD_BUDGET_NOTICE_MESSAGE: &str = "aiw.cloud_budget";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ChatMessage {
    pub id: String,
    /// user | assistant | tool | system. A `system` message named [`RUN_ERROR_MESSAGE`] is the
    /// error that ended a run.
    pub role: String,
    pub content: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<Vec<ToolCall>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Files the person attached to a `user` message (metadata only: the bytes live in the
    /// attachments folder of the session, see `GET /api/sessions/{id}/attachments/{attachment_id}`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachments: Option<Vec<Attachment>>,
    /// Structured error code for `aiw.run_error` system messages (enables UI-side localization).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
    /// Structured error parameters for `aiw.run_error` system messages.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_params: Option<serde_json::Value>,
    pub created_at: String,
}

/// Summary of one saved or active turn version for a message anchor.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TurnVersionSummary {
    /// Snapshot identifier in `turn_versions`, or `"current"` when the live tail has not yet been archived.
    pub id: String,
    /// 1-based version number for display (`1`, `2`, ...).
    pub index: usize,
    pub created_at: String,
    pub active: bool,
}

/// Version history for a turn anchored at a persisted user message.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TurnVersionsResponse {
    pub anchor_message_id: String,
    /// 1-based index of the currently active version.
    pub active_index: usize,
    pub total: usize,
    pub versions: Vec<TurnVersionSummary>,
}

/// Inference telemetry captured for one candidate in a compare turn.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct CompareStats {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completion_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokens_per_s: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttft_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finish_reason: Option<String>,
}

/// One model's candidate response within a multi-model compare turn.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CompareCandidate {
    pub id: String,
    pub group_id: String,
    pub slot_index: usize,
    pub profile_id: String,
    pub profile_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    pub runtime_id: String,
    /// Routing badge for this slot: `"local"` | `"cloud"` | `"cloud_masked"`.
    pub routing: String,
    pub run_id: String,
    /// Slot lifecycle: `"queued"` | `"running"` | `"succeeded"` | `"failed"` | `"cancelled"`.
    pub status: String,
    #[serde(default)]
    pub content: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stats: Option<CompareStats>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<String>,
}

/// One multi-model compare turn anchored at a persisted user message.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CompareGroup {
    pub id: String,
    pub session_id: String,
    pub anchor_message_id: String,
    /// Group lifecycle: `"running"` | `"completed"` | `"selected"` | `"merged"` | `"cancelled"`.
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_candidate_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merged_message_id: Option<String>,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_at: Option<String>,
    pub candidates: Vec<CompareCandidate>,
}

/// Request body for `POST /api/sessions/{id}/compare/{group_id}/select`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SelectCompareRequest {
    pub candidate_id: String,
}

/// Result of promoting a compare candidate or merging sibling responses into linear history.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CompareResolveResponse {
    pub group: CompareGroup,
    pub message: ChatMessage,
    pub versions: TurnVersionsResponse,
}

/// Most attachments one message can carry.
pub const MAX_ATTACHMENTS_PER_MESSAGE: usize = 8;
/// Largest single attachment, in bytes.
pub const MAX_ATTACHMENT_BYTES: usize = 10 << 20;
/// Largest total size of the attachments of one message, in bytes.
pub const MAX_ATTACHMENTS_TOTAL_BYTES: usize = 25 << 20;

/// What an attachment is, decided by the server from the mime type, the extension and the content.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AttachmentKind {
    /// png, jpeg, webp or gif: the model sees it when it has vision.
    Image,
    /// UTF-8 text (notes, tables, code…): its content is given to the model.
    Text,
    /// A PDF whose text could be extracted: the text is given to the model.
    Document,
    /// Anything else: the model only knows it is there and where it is.
    File,
}

/// An attachment of a stored message. Never holds the bytes nor an absolute path.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Attachment {
    pub id: String,
    pub name: String,
    pub mime: String,
    /// Size in bytes.
    pub size: u64,
    pub kind: AttachmentKind,
}

/// A file sent with a message (`POST /api/sessions/{id}/runs`): `data` is the base64 of the bytes.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AttachmentUpload {
    pub name: String,
    #[serde(default)]
    pub mime: String,
    pub data: String,
}

/// An attachment read back (`GET /api/sessions/{id}/attachments/{attachment_id}`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AttachmentData {
    pub name: String,
    pub mime: String,
    /// Base64 of the bytes.
    pub data: String,
}

/// Lightweight metadata of an attachment stored on a queued message.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct QueuedAttachmentMeta {
    pub name: String,
    pub mime: String,
    /// Decoded size in bytes.
    pub size: u64,
}

/// Most follow-up messages one session can hold in its queue.
pub const MAX_QUEUED_MESSAGES: usize = 20;
/// Most bytes one session can hold in its queue, counted on the messages as they are stored (text, base64 attachments,
/// options): room for two messages with the largest attachments.
pub const MAX_QUEUED_BYTES: usize = 2 * (MAX_ATTACHMENTS_TOTAL_BYTES / 3 * 4 + (2 << 20));

/// A follow-up user message queued for a session while a run is active.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct QueuedMessage {
    pub id: String,
    pub session_id: String,
    pub seq: i64,
    pub input: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<QueuedAttachmentMeta>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub knowledge_collections: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking: Option<ThinkingMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web_search: Option<WebSearchMode>,
    pub created_at: String,
    pub updated_at: String,
}

/// Longest note accepted with a rating.
pub const MAX_FEEDBACK_NOTE_CHARS: usize = 2000;

/// The user's rating of an assistant message (one per message).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Feedback {
    pub id: String,
    pub session_id: String,
    pub message_id: String,
    /// The run that produced the message, when it can be told.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    /// 1 (thumbs up) or -1 (thumbs down).
    pub rating: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// When the rating was last set.
    pub created_at: String,
}

// ---------------------------------------------------------------- training

/// What goes into a training dataset (`POST /api/datasets`, `aiw train sft --from-traces …`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct DatasetSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// `sft` (conversations), `dpo` (preference pairs) or `grpo` (prompts to answer, from a suite).
    pub method: String,
    /// Only the sessions of this agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// RFC 3339 or `YYYY-MM-DD`, compared with the last activity of the session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<usize>,
    /// Where the examples come from: `feedback` (sessions with a thumbs up and no thumbs down),
    /// `succeeded` (sessions whose last run succeeded), `eval` (tasks that passed in `eval_reports`).
    /// Default for `sft`: `feedback`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<String>,
    /// Evaluation reports (ids) to take passed tasks from, and for `dpo` pairs from repeated runs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub eval_reports: Vec<String>,
    /// Suite whose task prompts are the training prompts (`grpo`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suite: Option<String>,
    /// Times each prompt appears (`grpo`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat: Option<u32>,
}

/// A dataset written to `~/.aiw/datasets/<id>/` (`train.jsonl`, `valid.jsonl`, `meta.json`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DatasetInfo {
    pub id: String,
    pub name: String,
    pub method: String,
    pub created_at: String,
    pub examples: usize,
    pub train: usize,
    pub valid: usize,
    /// Rough size in tokens (a quarter of the characters).
    pub tokens_est: u64,
    /// Agents the examples come from.
    pub agents: Vec<String>,
    pub sources: Vec<String>,
    pub path: String,
}

/// Knobs of a fine-tuning; whatever is missing falls back to the trainer's own default.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct TrainParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub epochs: Option<f32>,
    /// Optimizer steps (mlx-lm); with `epochs` also given, `iters` wins.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iters: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub learning_rate: Option<f64>,
    /// LoRA rank.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rank: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch_size: Option<u32>,
}

/// `POST /api/train/jobs`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct TrainJobRequest {
    /// `sft`, `dpo` or `grpo`.
    pub method: String,
    /// A trainer id (`mlx-lm-lora`, `trl`, `unsloth`); the first ready one that knows the method when missing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trainer: Option<String>,
    /// A local model (id or name), or a Hugging Face repository the trainer downloads.
    pub base_model: String,
    pub dataset_id: String,
    #[serde(default)]
    pub params: TrainParams,
    /// Name of the adapter that is registered at the end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Suite to run, once with the base model and once with the adapter, when the job succeeds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eval_suite: Option<String>,
    /// Inference profile the comparison starts from (its model with and without the adapter).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eval_profile: Option<String>,
    /// Suite whose graders reward the answers (`grpo`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reward_suite: Option<String>,
}

/// A fine-tuning, from `queued` to `succeeded`, `failed` or `cancelled`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TrainJob {
    pub id: String,
    pub method: String,
    pub trainer: String,
    pub base_model: String,
    pub dataset_id: String,
    pub params: TrainParams,
    /// queued | running | succeeded | failed | cancelled
    pub status: String,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<String>,
    pub log_path: String,
    /// 0..1, read from the log when the trainer prints it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adapter_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metrics: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eval_suite: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eval_profile: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reward_suite: Option<String>,
}

/// A LoRA adapter AIW trained, registered with the files it left in `~/.aiw/adapters/<id>/`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AdapterInfo {
    pub id: String,
    pub name: String,
    pub base_model: String,
    pub method: String,
    pub trainer: String,
    pub dataset_id: String,
    pub created_at: String,
    /// What a profile names in `params.adapters[].path`.
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metrics: Option<Value>,
    /// `mlx` or `peft` (a folder), `gguf` (a file).
    pub format: String,
    /// The job that produced it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job_id: Option<String>,
}

/// A lesson the agent proposes after reflecting on a conversation. Nothing is written anywhere
/// until the user approves it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Lesson {
    pub id: String,
    pub session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    pub agent_id: String,
    /// memory (a note for `AGENTS.md`) | skill (a new `SKILL.md`)
    pub kind: String,
    pub title: String,
    /// Markdown.
    pub content: String,
    /// Why the agent proposes it.
    pub reason: String,
    /// pending | approved | rejected
    pub status: String,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_at: Option<String>,
}

/// What the assistant remembers (long-term memory). Stored only on this device.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Memory {
    pub id: String,
    /// One fact, one sentence.
    pub text: String,
    /// about_you | preference | how_to_work | fact | reminder
    pub kind: String,
    /// `all` (every assistant) or the id of one agent.
    pub scope: String,
    /// Pinned memories are always in the prompt.
    pub pinned: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used_at: Option<String>,
    /// When a reminder is due (RFC 3339).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due_at: Option<String>,
    /// active | proposed (waiting for the user) | forgotten (soft delete, can be restored)
    pub status: String,
    /// Whether a semantic vector is stored for it (the vector itself is never sent out).
    #[serde(default)]
    pub has_embedding: bool,
}

/// A memory found by a search, with its fused rank score (higher is better).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MemoryHit {
    #[serde(flatten)]
    pub memory: Memory,
    pub score: f64,
}

// ---------------------------------------------------------------- knowledge base

/// Default target passage size (characters) for a knowledge-base collection.
pub const DEFAULT_KB_CHUNK_SIZE: usize = 1_200;
/// Default overlap (characters) repeated between consecutive passages.
pub const DEFAULT_KB_CHUNK_OVERLAP: usize = 150;
/// Default number of passages returned by a collection search.
pub const DEFAULT_KB_TOP_K: usize = 5;
/// Default minimum cosine similarity threshold for semantic matches.
pub const DEFAULT_KB_MIN_SIMILARITY: f32 = 0.25;

fn default_kb_chunk_size() -> usize {
    DEFAULT_KB_CHUNK_SIZE
}

fn default_kb_chunk_overlap() -> usize {
    DEFAULT_KB_CHUNK_OVERLAP
}

fn default_kb_top_k() -> usize {
    DEFAULT_KB_TOP_K
}

fn default_kb_min_similarity() -> f32 {
    DEFAULT_KB_MIN_SIMILARITY
}

/// A set of documents the assistant can search (the local knowledge base).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct KbCollection {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub created_at: String,
    /// Documents in the collection, whatever their status.
    #[serde(default)]
    pub documents: usize,
    /// Searchable passages (chunks of the documents that are ready).
    #[serde(default)]
    pub chunks: usize,
    /// Passages that also have a vector for the current embedding model.
    #[serde(default)]
    pub embedded_chunks: usize,
    /// Target passage size in characters (`200..=4000`).
    #[serde(default = "default_kb_chunk_size")]
    pub chunk_size: usize,
    /// Overlap in characters repeated between consecutive passages (`0..=chunk_size / 2`).
    #[serde(default = "default_kb_chunk_overlap")]
    pub chunk_overlap: usize,
    /// Default maximum number of passages returned per search (`1..=30`).
    #[serde(default = "default_kb_top_k")]
    pub top_k: usize,
    /// Minimum cosine similarity threshold for semantic retrieval (`0.0..=1.0`).
    #[serde(default = "default_kb_min_similarity")]
    pub min_similarity: f32,
}

/// Body of `POST /api/kb/collections`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct KbCollectionCreate {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub chunk_size: Option<usize>,
    #[serde(default)]
    pub chunk_overlap: Option<usize>,
    #[serde(default)]
    pub top_k: Option<usize>,
    #[serde(default)]
    pub min_similarity: Option<f32>,
}

/// Body of `PATCH /api/kb/collections/{id}`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct KbCollectionPatch {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub chunk_size: Option<usize>,
    #[serde(default)]
    pub chunk_overlap: Option<usize>,
    #[serde(default)]
    pub top_k: Option<usize>,
    #[serde(default)]
    pub min_similarity: Option<f32>,
}

/// Body of `POST /api/kb/collections/{id}/reindex`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct KbReindexBody {
    /// When true, re-chunks local-path files even if their SHA-256 content has not changed.
    #[serde(default)]
    pub force_rechunk: bool,
}

/// One document of a collection.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct KbDocument {
    pub id: String,
    pub collection_id: String,
    pub name: String,
    /// Absolute path of the file on this computer, or `caricato` for a file sent from the app.
    pub source: String,
    pub mime: String,
    /// Size in bytes.
    pub size: u64,
    pub sha256: String,
    /// indexing | ready | failed
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Passages the document was split into.
    pub chunks: usize,
    /// Passages that have a vector for the current embedding model.
    #[serde(default)]
    pub embedded_chunks: usize,
    pub created_at: String,
}

/// Body of `POST /api/kb/collections/{id}/documents`: files sent from the app, a path on this
/// computer (a file or a folder), or web page URLs. Exactly one of the three.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct KbAddBody {
    #[serde(default)]
    pub files: Option<Vec<AttachmentUpload>>,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub urls: Option<Vec<String>>,
}

/// Body of `POST /api/kb/fetch-url`: fetches a single public web page through the engine's
/// anti-SSRF fetcher and extracts readable text for inline chat attachment.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct KbFetchUrlBody {
    pub url: String,
}

/// Extracted web page returned by `POST /api/kb/fetch-url`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct KbFetchUrlResult {
    /// Canonical final URL after following vetted redirects.
    pub url: String,
    /// Extracted page title, or host and path fallback.
    pub title: String,
    /// Detected MIME type (`text/html`, `text/plain`, `text/markdown`, `application/pdf`, …).
    pub mime: String,
    /// Extracted readable text content.
    pub text: String,
    /// Size of the fetched/extracted content in bytes.
    pub size: u64,
}

/// A file that was not added, and why (Italian, for the person).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct KbSkipped {
    pub name: String,
    pub reason: String,
}

/// Progress and outcome of one indexing job (adding files or a folder, reindexing).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct KbJob {
    pub id: String,
    pub collection_id: String,
    /// Watched folder id when this job was triggered by a watched folder sync.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder_id: Option<String>,
    /// running | done | cancelled
    pub state: String,
    /// Files to process.
    pub total: usize,
    /// Files processed so far.
    pub done: usize,
    pub added: usize,
    /// Same content already in the collection: nothing done.
    pub unchanged: usize,
    /// A changed file at the same path replaced its old document.
    pub replaced: usize,
    pub failed: usize,
    /// Name of the file being processed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current: Option<String>,
    /// First files that were left out (see `skipped_total`).
    pub skipped: Vec<KbSkipped>,
    pub skipped_total: usize,
}

/// Answer of `POST /api/kb/collections/{id}/documents` and `.../reindex`: the job that does the work.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct KbAddResult {
    pub job: KbJob,
}

/// A persisted local folder linked to a knowledge base collection for incremental sync.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct KbWatchedFolder {
    pub id: String,
    pub collection_id: String,
    /// Canonical absolute path on this computer.
    pub path: String,
    pub auto_sync: bool,
    /// Sync interval in seconds (`0` when manual only; otherwise e.g. 300, 900, 3600).
    pub interval_secs: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_synced_at: Option<String>,
    /// ok | error | cancelled
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    /// Number of indexed documents currently linked to this folder.
    #[serde(default)]
    pub file_count: usize,
    pub created_at: String,
}

/// Body of `POST /api/kb/collections/{id}/folders`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct KbWatchedFolderCreate {
    pub path: String,
    #[serde(default)]
    pub auto_sync: Option<bool>,
    #[serde(default)]
    pub interval_secs: Option<u64>,
}

/// Body of `PATCH /api/kb/folders/{id}`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct KbWatchedFolderPatch {
    #[serde(default)]
    pub auto_sync: Option<bool>,
    #[serde(default)]
    pub interval_secs: Option<u64>,
}

/// Answer of `POST /api/kb/collections/{id}/folders`: the persisted folder and its initial sync job.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct KbWatchedFolderAddResult {
    pub folder: KbWatchedFolder,
    pub job: KbJob,
}

fn default_true() -> bool {
    true
}

/// Answer of `GET /api/kb/status`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct KbStatus {
    /// The embedding model that gives search by meaning, when there is one ready to use.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub embedding_model: Option<String>,
    /// Running jobs and the most recent finished ones, newest first.
    pub jobs: Vec<KbJob>,
    /// Whether the caller is on this host computer and allowed to link or manage local folders.
    #[serde(default = "default_true")]
    pub local: bool,
}

/// Body of `POST /api/kb/search`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct KbSearchBody {
    pub query: String,
    /// Name or id; absent = every collection.
    #[serde(default)]
    pub collection: Option<String>,
    #[serde(default)]
    pub max_results: Option<usize>,
}

/// A passage found by a search.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct KbHit {
    pub chunk_id: String,
    pub document_id: String,
    pub document_name: String,
    pub collection_id: String,
    pub collection_name: String,
    /// Position of the passage in the document, from 1.
    pub part: usize,
    pub text: String,
    /// Fused rank score (higher is better).
    pub score: f64,
}

/// Answer of `POST /api/kb/search`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct KbSearchResult {
    pub hits: Vec<KbHit>,
    /// Was the meaning of the question used too (an embedding model answered)? False = keywords only.
    pub semantic: bool,
}

/// Body of `POST /api/memories`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct MemoryCreate {
    pub text: String,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub pinned: Option<bool>,
    #[serde(default)]
    pub due_at: Option<String>,
}

/// Body of `PATCH /api/memories/{id}`: only the given fields change.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct MemoryPatch {
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub pinned: Option<bool>,
    /// Empty string clears the due date.
    #[serde(default)]
    pub due_at: Option<String>,
}

/// A candidate system prompt tried by a [`PromptOptimization`], with how the suite went with it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PromptVariant {
    pub prompt: String,
    pub rationale: String,
    pub score: f64,
    pub pass_rate: f64,
    /// Report of the suite run with this prompt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report_id: Option<String>,
    /// Unified diff of the prompt against the current one.
    pub diff: String,
}

/// Outcome of trying variants of an agent's system prompt against an evaluation suite.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PromptOptimization {
    pub id: String,
    pub suite_id: String,
    pub agent_id: String,
    /// running | done | failed | applied
    pub status: String,
    pub started_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<String>,
    /// System prompt of the agent when the optimization started.
    pub base_prompt: String,
    pub baseline_score: f64,
    pub baseline_pass_rate: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline_report_id: Option<String>,
    pub variants: Vec<PromptVariant>,
    /// Index in `variants` of the one that beats the baseline.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub best: Option<usize>,
    /// Index of the variant applied to the agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub applied: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Todo {
    pub content: String,
    /// pending | in_progress | completed
    pub status: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Usage {
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokens_per_s: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_used: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_max: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct RunState {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub todos: Option<Vec<Todo>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<Usage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// State shared by the agents of a team run (the `team_state` tool): a JSON object.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ApprovalRequest {
    pub id: String,
    pub run_id: String,
    pub tool: String,
    pub args: Value,
    pub reason: String,
    /// low | medium | high
    pub risk: String,
}

// ---------------------------------------------------------------- workflows

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum WorkflowTrigger {
    Manual,
    Interval {
        seconds: u64,
    },
    Cron {
        expr: String,
    },
    File {
        path: String,
    },
    /// `POST /hooks/{id}` with the secret (header `X-AIW-Secret` or `?secret=`) or a GitHub-style
    /// `X-Hub-Signature-256` HMAC of the body. The JSON body becomes the workflow inputs.
    Webhook {
        #[serde(default)]
        secret: String,
    },
}

/// The answer an `approval` step takes when nobody answers in time.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ApprovalDefault {
    #[default]
    Deny,
    Allow,
}

impl ApprovalDefault {
    fn is_deny(&self) -> bool {
        *self == ApprovalDefault::Deny
    }
}

/// How an approval request ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalOutcome {
    Allowed,
    Denied,
    /// Nobody answered within the time limit.
    TimedOut,
}

/// What a workflow does when a step fails (after its retries).
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum OnError {
    /// The run fails (default).
    #[default]
    Fail,
    /// The step stays `failed` but the run goes on; `{{steps.<id>.error}}` holds the error.
    Continue,
}

impl OnError {
    fn is_fail(&self) -> bool {
        *self == OnError::Fail
    }
}

pub const MAX_STEP_RETRY: u32 = 5;
pub const MAX_RETRY_DELAY_S: u64 = 300;
pub const MAX_STEP_TIMEOUT_S: u64 = 86_400;
pub const DEFAULT_RETRY_DELAY_S: u64 = 2;

/// How many sub-workflows can be nested (a top-level run is depth 0).
pub const MAX_SUBWORKFLOW_DEPTH: u32 = 3;
pub const MAX_FOREACH_PARALLEL: u32 = 8;
pub const MAX_FOREACH_ITEMS: usize = 200;

fn one() -> u32 {
    1
}
fn is_one(n: &u32) -> bool {
    *n == 1
}
fn default_retry_delay() -> u64 {
    DEFAULT_RETRY_DELAY_S
}
fn is_zero(n: &u32) -> bool {
    *n == 0
}
fn is_default_delay(n: &u64) -> bool {
    *n == DEFAULT_RETRY_DELAY_S
}

/// Options shared by the executable steps (`tool`, `agent`, `llm`, ...). Every field is optional
/// and the defaults reproduce the behaviour of a step without options; defaults are not serialized.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct StepOptions {
    /// Extra attempts after the first failure (0..=5).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub retry: u32,
    /// Seconds to wait between attempts (0..=300).
    #[serde(default = "default_retry_delay", skip_serializing_if = "is_default_delay")]
    pub retry_delay_s: u64,
    /// Time limit of each attempt in seconds (1..=86400).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_s: Option<u64>,
    #[serde(default, skip_serializing_if = "OnError::is_fail")]
    pub on_error: OnError,
}

impl Default for StepOptions {
    fn default() -> Self {
        Self { retry: 0, retry_delay_s: DEFAULT_RETRY_DELAY_S, timeout_s: None, on_error: OnError::Fail }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum WorkflowStep {
    Tool {
        id: String,
        tool: String,
        #[serde(default)]
        args: Map<String, Value>,
        #[serde(default, flatten)]
        opts: StepOptions,
    },
    Agent {
        id: String,
        agent: String,
        prompt: String,
        #[serde(default, flatten)]
        opts: StepOptions,
    },
    Llm {
        id: String,
        profile: String,
        prompt: String,
        #[serde(default, flatten)]
        opts: StepOptions,
    },
    /// Runs `do` once for every entry of `items` (a JSON array, or one entry per non-empty line),
    /// `parallel` at a time. `{{item}}`, `{{item.field}}` and `{{index}}` are available in `do`.
    /// The output is the JSON array of the outputs, in the order of the entries.
    Foreach {
        id: String,
        items: String,
        /// A single inline `tool`, `agent`, `team` or `llm` step.
        #[serde(rename = "do")]
        body: Box<WorkflowStep>,
        /// How many entries run at the same time (1..=8).
        #[serde(default = "one", skip_serializing_if = "is_one")]
        parallel: u32,
        #[serde(default, flatten)]
        opts: StepOptions,
    },
    /// Hands the prompt to a team (`/api/teams`) and waits for its final answer, which is the
    /// output. The team runs like an agent whose id is `team:<id>`, in its own session.
    Team {
        id: String,
        /// Id of the team to run.
        team: String,
        prompt: String,
        #[serde(default, flatten)]
        opts: StepOptions,
    },
    /// Runs inline `tool`, `agent`, `team` and `llm` steps all at once. The output is the JSON object
    /// `{inner_id: output}`; each inner output is also `{{steps.<inner_id>.output}}`.
    Parallel {
        id: String,
        steps: Vec<WorkflowStep>,
        #[serde(default, flatten)]
        opts: StepOptions,
    },
    /// Starts another workflow and waits for it. The output is the output of the last step of the
    /// child that finished (`done`); a failed or cancelled child is an error of this step. The child
    /// can be a disabled workflow (enabling only concerns the triggers) and runs at most 3 levels deep.
    Workflow {
        id: String,
        /// Id of the workflow to run.
        workflow: String,
        /// Inputs of the child; the values can use placeholders.
        #[serde(default)]
        inputs: Map<String, Value>,
        #[serde(default, flatten)]
        opts: StepOptions,
    },
    Approval {
        id: String,
        message: String,
        /// Seconds to wait for the answer (1..=86400); without it the step waits for ever.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timeout_s: Option<u64>,
        /// What counts as the answer when the time is up.
        #[serde(default, rename = "default", skip_serializing_if = "ApprovalDefault::is_deny")]
        on_timeout: ApprovalDefault,
    },
    Condition {
        id: String,
        #[serde(rename = "if")]
        condition: String,
        then: Vec<String>,
        #[serde(default, rename = "else", skip_serializing_if = "Option::is_none")]
        otherwise: Option<Vec<String>>,
    },
}

impl WorkflowStep {
    pub fn id(&self) -> &str {
        match self {
            WorkflowStep::Tool { id, .. }
            | WorkflowStep::Agent { id, .. }
            | WorkflowStep::Team { id, .. }
            | WorkflowStep::Llm { id, .. }
            | WorkflowStep::Foreach { id, .. }
            | WorkflowStep::Parallel { id, .. }
            | WorkflowStep::Workflow { id, .. }
            | WorkflowStep::Approval { id, .. }
            | WorkflowStep::Condition { id, .. } => id,
        }
    }

    /// The inline steps of a `foreach` (its `do`) or `parallel`.
    pub fn inner(&self) -> Vec<&WorkflowStep> {
        match self {
            WorkflowStep::Foreach { body, .. } => vec![body.as_ref()],
            WorkflowStep::Parallel { steps, .. } => steps.iter().collect(),
            _ => vec![],
        }
    }

    /// The step and its inline steps.
    pub fn with_inner(&self) -> Vec<&WorkflowStep> {
        std::iter::once(self).chain(self.inner()).collect()
    }

    /// The retry/timeout/error options of the steps that have them.
    pub fn opts(&self) -> Option<&StepOptions> {
        match self {
            WorkflowStep::Tool { opts, .. }
            | WorkflowStep::Agent { opts, .. }
            | WorkflowStep::Team { opts, .. }
            | WorkflowStep::Llm { opts, .. }
            | WorkflowStep::Foreach { opts, .. }
            | WorkflowStep::Parallel { opts, .. }
            | WorkflowStep::Workflow { opts, .. } => Some(opts),
            WorkflowStep::Approval { .. } | WorkflowStep::Condition { .. } => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WorkflowDef {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default)]
    pub enabled: bool,
    pub trigger: WorkflowTrigger,
    #[serde(default)]
    pub inputs: Map<String, Value>,
    pub steps: Vec<WorkflowStep>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WorkflowStepRun {
    pub id: String,
    /// pending | running | done | failed | skipped | waiting
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Attempts made so far, only for steps with `retry`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempts: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WorkflowRun {
    pub id: String,
    pub workflow_id: String,
    pub status: String,
    pub started_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<String>,
    /// The run of the workflow that started this one as a sub-workflow.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_run_id: Option<String>,
    /// Why the run was paused or stopped (e.g. `restart`, `kill_switch`, `quiet_hours`, `battery`, `daily_budget`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pause_reason: Option<String>,
    /// Human-readable explanation of why the run is paused or stopped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pause_text: Option<String>,
    pub steps: Vec<WorkflowStepRun>,
}

// ---------------------------------------------------------------- checkpoints

/// What a rewind of a run would do: the originals saved before the run overwrote files, and the
/// files the run created. Paths are relative to `root` (the workspace of the run).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CheckpointInfo {
    pub run_id: String,
    /// Workspace root of the run; absent for a checkpoint made before rewind existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root: Option<String>,
    /// Files that would be put back to their original content.
    pub restore: Vec<String>,
    /// Files the run created, that would be deleted.
    pub delete: Vec<String>,
    /// Files outside the workspace (or of a checkpoint without a root): listed, never touched.
    pub external: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RewindResult {
    pub run_id: String,
    pub restored: Vec<String>,
    pub deleted: Vec<String>,
    pub external: Vec<String>,
    /// Files that could not be restored or deleted, with the reason.
    pub failed: Vec<String>,
}

// ---------------------------------------------------------------- tools & MCP

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolInfo {
    pub name: String,
    pub description: String,
    /// builtin | mcp | internal. `internal` tools (todo, agent, skill, render_ui, code) are
    /// implemented by the agent loop itself: an agent profile can list them, but they have no
    /// on/off switch (`PUT /api/tools/{name}` answers 400) and the MCP server does not expose them.
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server: Option<String>,
    /// read | write | exec | network | computer
    pub risk: String,
    pub enabled: bool,
    pub available: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unavailable_reason: Option<String>,
    pub parameters: Value,
}

/// What the API shows instead of a secret (runtime settings, MCP headers and environment). A
/// client that sends it back means "keep the stored value".
pub const SECRET_MASK: &str = "••••••";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct McpServerConfig {
    #[serde(default)]
    pub id: String,
    pub name: String,
    /// stdio | http
    pub transport: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Environment of the `stdio` process. Reads show [`SECRET_MASK`] for the values that look like secrets.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<Map<String, Value>>,
    /// Extra HTTP headers for the `http` transport (e.g. `Authorization` for a paired device).
    /// Reads show [`SECRET_MASK`] for the values that look like secrets (see the engine).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headers: Option<Map<String, Value>>,
    #[serde(default = "yes")]
    pub enabled: bool,
    /// Lets the server ask the model of the run for completions (`sampling/createMessage`). Off by default.
    #[serde(default)]
    pub sampling: bool,
    /// Client id registered by hand with the authorization server (when it has no dynamic registration).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oauth_client_id: Option<String>,
    /// Isolation of a `stdio` server: `off` (it runs with the rights of the person, as before),
    /// `read-only` or `workspace-write` (see `aiw_tools::sandbox`). Servers stored before this field
    /// existed are `off`; the interface proposes `workspace-write` for new ones.
    #[serde(default = "sandbox_off")]
    pub sandbox: String,
    /// An isolated `stdio` server may use the network (most of them need it).
    #[serde(default = "yes")]
    pub sandbox_network: bool,
}

fn yes() -> bool {
    true
}

fn sandbox_off() -> String {
    "off".into()
}

/// What a connected MCP server offers.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct McpCapabilities {
    pub tools: bool,
    pub resources: bool,
    pub prompts: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpServerInfo {
    #[serde(flatten)]
    pub config: McpServerConfig,
    /// connected | connecting | reconnecting | unreachable | auth_required | disconnected (switched off)
    pub status: String,
    pub tools: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default)]
    pub capabilities: McpCapabilities,
    /// Reconnection attempt in progress (`status: "reconnecting"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempt: Option<u32>,
    /// OAuth tokens are stored for this server (their values are never returned).
    #[serde(default)]
    pub signed_in: bool,
    /// A `stdio` server whose command the person has not confirmed yet (or that changed since): it
    /// does not run until they do (`POST /api/mcp/servers/{id}/approve`).
    #[serde(default)]
    pub approval_required: bool,
    /// Hash to send back to approve exactly what the person was shown (set with `approval_required`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_hash: Option<String>,
    /// The command line to confirm, as the person reads it (set with `approval_required`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command_line: Option<String>,
}

/// Body of `POST /api/policy/analyze`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PolicyAnalyzeRequest {
    pub command: String,
}

/// How the policy reads a shell command line: the simple commands it is made of (see
/// `aiw_agent::shellparse`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CommandAnalysis {
    /// Commands that run: an `allow` rule applies only if every one of them is allowed.
    pub commands: Vec<String>,
    /// Other forms (wrappers, raw text) that only `deny` and `ask` rules look at.
    pub also: Vec<String>,
    /// False when part of the line could not be parsed with confidence: no `allow` rule applies.
    pub confident: bool,
}

/// Body of `POST /api/mcp/servers/{id}/approve`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpApproveRequest {
    /// The `approval_hash` of the server as the person saw it: it must still be the current one.
    pub hash: String,
}

/// A prompt a connected MCP server offers (`prompts/list`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct McpPromptInfo {
    pub server_id: String,
    pub server: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub arguments: Vec<McpPromptArgument>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct McpPromptArgument {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub required: bool,
}

/// Body of `POST /api/mcp/prompts/get`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpPromptGetRequest {
    pub server_id: String,
    pub name: String,
    #[serde(default)]
    pub arguments: Map<String, Value>,
}

/// The prompt of a server, rendered: `text` is what goes into the composer for the person to review.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct McpPromptResult {
    #[serde(default)]
    pub description: String,
    pub text: String,
}

/// A question an MCP server asks the person during a run (`elicitation/create`): a flat form.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct McpElicitation {
    pub id: String,
    pub run_id: String,
    pub server: String,
    pub message: String,
    /// Flat JSON schema: an object whose properties are string, number, integer, boolean or a string enum.
    pub schema: Value,
}

/// Body of `POST /api/mcp/elicitations/{id}`: `action` is accept | decline | cancel.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpElicitationAnswer {
    pub action: String,
    #[serde(default)]
    pub content: Map<String, Value>,
}

// ---------------------------------------------------------------- questions and secrets of the agent
//
// The tools `ask_user` and `aiw_secret_request` stop the run until the person answers. The shapes
// below are the ones of the events (`aiw.question`, `aiw.question_resolved`, `aiw.secret_request`,
// `aiw.secret_resolved`) and of the endpoints (`/api/questions`, `/api/secret-requests`): fields in
// snake_case, an absent value is an explicit `null`.

/// One option of a `choice` question.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct QuestionOption {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub description: Option<String>,
}

/// One field of a `form` question (`type`: string | number | integer | boolean | enum).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct QuestionField {
    pub name: String,
    pub label: String,
    #[serde(rename = "type")]
    pub kind: String,
    /// The values of an `enum` field.
    #[serde(default)]
    pub options: Vec<String>,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub placeholder: Option<String>,
}

/// A question the agent asks the person and waits for (`GET /api/questions`, event `aiw.question`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Question {
    pub id: String,
    pub run_id: String,
    /// choice | confirm | form | handover (the agent asks the person to do a step in the browser: log in, a
    /// verification code; the card shows the live view and ends with «done»)
    pub kind: String,
    #[serde(default)]
    pub title: Option<String>,
    pub message: String,
    #[serde(default)]
    pub options: Vec<QuestionOption>,
    #[serde(default)]
    pub multiple: bool,
    #[serde(default)]
    pub allow_other: bool,
    #[serde(default)]
    pub fields: Vec<QuestionField>,
    #[serde(default)]
    pub confirm_label: Option<String>,
    #[serde(default)]
    pub deny_label: Option<String>,
    /// When the engine stops waiting (RFC 3339).
    #[serde(default)]
    pub expires_at: Option<String>,
}

/// What the person answered: only the part that fits the kind of question is not `null`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct QuestionAnswer {
    /// Ids of the options chosen (`choice`).
    #[serde(default)]
    pub selected: Option<Vec<String>>,
    /// The free answer «Altro» (`choice` with `allow_other`).
    #[serde(default)]
    pub other: Option<String>,
    /// The yes or no of a `confirm`.
    #[serde(default)]
    pub confirmed: Option<bool>,
    /// The values of a `form`, by field name.
    #[serde(default)]
    pub values: Option<Map<String, Value>>,
}

/// Body of `POST /api/questions/{id}`: `action` is `answer` (with the fields of [`QuestionAnswer`],
/// any of which may be missing) or `decline`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct QuestionReply {
    pub action: String,
    #[serde(flatten)]
    pub answer: QuestionAnswer,
}

/// How a question ended (`outcome` of `aiw.question_resolved` and of the result of `ask_user`).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum QuestionOutcome {
    Answered,
    Declined,
    Timeout,
    Cancelled,
    /// The client of the run cannot show questions: the agent asks in plain text.
    Unsupported,
}

impl QuestionOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            QuestionOutcome::Answered => "answered",
            QuestionOutcome::Declined => "declined",
            QuestionOutcome::Timeout => "timeout",
            QuestionOutcome::Cancelled => "cancelled",
            QuestionOutcome::Unsupported => "unsupported",
        }
    }
}

/// A request for a secret the agent made and waits for (`GET /api/secret-requests`, event
/// `aiw.secret_request`). It never carries a value: the value goes only in the body of the answer.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SecretRequest {
    pub id: String,
    pub run_id: String,
    /// Where the secret goes, e.g. `provider_token:hf`: also the reference the model uses to name it.
    pub target: String,
    pub label: String,
    #[serde(default)]
    pub reason: Option<String>,
    /// Where the engine will write it, in words. Computed by the engine, never by the model.
    pub destination: String,
    #[serde(default)]
    pub expires_at: Option<String>,
}

/// Whether the secrets are encrypted on disk and what is known about it (`GET /api/security/secrets`, the `secrets` part of
/// the diagnostics, `aiw doctor`). Counts say how many secret values are stored sealed, plain or unreadable; no value is in it.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct SecretsAtRest {
    /// `active` (sealed with a key in the keychain), `off` (switched off by the setting), `unavailable` (there is a keychain
    /// but it cannot be used now), `key_lost` (sealed values exist and their key is not in the keychain), `not_used` (this
    /// build or process does not use a keychain).
    pub state: String,
    /// The keychain in words (`Portachiavi di macOS (Keychain)`), when one is used.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backend: Option<String>,
    /// Why it is `unavailable` or `not_used`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// Secret values stored sealed (and openable with the key).
    pub encrypted: u64,
    /// Secret values stored as they are.
    pub plain: u64,
    /// Sealed values that cannot be opened now: they are kept as they are and do not open (see `docs/segreti.md`).
    pub unreadable: u64,
}

/// Body of `POST /api/secret-requests/{id}`: `action` is `provide` (with the `value`) or `decline`.
/// It holds a secret, so it can be neither cloned nor serialised, and `Debug` hides the value.
#[derive(Deserialize)]
pub struct SecretAnswer {
    pub action: String,
    #[serde(default)]
    pub value: Option<String>,
}

impl std::fmt::Debug for SecretAnswer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SecretAnswer").field("action", &self.action).field("value", &self.value.as_ref().map(|_| SECRET_MASK)).finish()
    }
}

/// How a request for a secret ended (`outcome` of `aiw.secret_resolved` and of the result of `aiw_secret_request`).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SecretOutcome {
    Stored,
    Declined,
    Timeout,
    Cancelled,
    /// The client of the run cannot take a secret: the agent says it has to be entered in the app.
    Unsupported,
}

impl SecretOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            SecretOutcome::Stored => "stored",
            SecretOutcome::Declined => "declined",
            SecretOutcome::Timeout => "timeout",
            SecretOutcome::Cancelled => "cancelled",
            SecretOutcome::Unsupported => "unsupported",
        }
    }
}

/// Answer of `POST /api/mcp/servers/{id}/oauth/start`: the page the UI opens in the system browser.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct McpOAuthStart {
    pub authorization_url: String,
}

// ---------------------------------------------------------------- config & audit

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConfigLayerView {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    pub values: Map<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConfigView {
    pub layers: Vec<ConfigLayerView>,
    pub effective: Map<String, Value>,
    pub schema: SettingsSchema,
    /// Keys of the workspace layer (repository content) that are ignored because they would
    /// loosen security or set machine-level options.
    #[serde(default)]
    pub ignored_workspace_keys: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AuditEntry {
    pub id: String,
    pub ts: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    /// agent | user | workflow | system
    pub actor: String,
    pub action: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    /// allow | ask | deny | approved | rejected
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<String>,
    pub detail: String,
}

// ---------------------------------------------------------------------------------- proactive assistant

/// `proposals.kind`: something to approve (`proposal`) or a read-only summary of the morning (`briefing`).
pub const PROPOSAL_KINDS: [&str; 2] = ["proposal", "briefing"];
/// `proposals.status`.
pub const PROPOSAL_STATUSES: [&str; 5] = ["open", "approved", "dismissed", "expired", "done"];

/// What the proactive assistant noticed and what it would do about it. It never acts by itself:
/// approving it starts a normal run of `agent_id` with `instruction`, under the agent's usual policy.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Proposal {
    pub id: String,
    /// proposal | briefing
    pub kind: String,
    pub title: String,
    /// What was noticed, in plain words.
    pub noticed: String,
    /// What the assistant would do, as a ready-to-run instruction (empty for a briefing).
    pub instruction: String,
    /// Where it came from: `reminder:<id>`, `workflow_failed:<run>`, `files:<folder>`, `approval:<id>`, `briefing:<date>`…
    pub source: String,
    /// The agent that would run the instruction.
    pub agent_id: String,
    /// open | approved | dismissed | expired | done
    pub status: String,
    pub created_at: String,
    pub expires_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_at: Option<String>,
    /// The run (and session) an approval started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
}

/// Body of `POST /api/proposals/{id}/approve`: the instruction may be edited first.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ProposalApprove {
    #[serde(default)]
    pub instruction: Option<String>,
}

/// What one heartbeat did.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TickResult {
    /// interval | briefing | reminder | manual
    pub wake: String,
    /// proposed | nothing | skipped
    pub outcome: String,
    /// Why nothing happened (skipped, or nothing worth doing), in Italian.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Ids of the proposals this tick created.
    #[serde(default)]
    pub proposals: Vec<String>,
    /// Whether a model was asked (an empty context never calls one).
    #[serde(default)]
    pub model_called: bool,
    /// Why the model step was left out although there was something to look at (no model on this device and
    /// no paired device answering), in Italian. The parts that need no model were done anyway.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_skipped: Option<String>,
    /// Name of the paired device that answered the filter question instead of a model on this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delegated_to: Option<String>,
    pub at: String,
}

/// `POST /api/proactive/background-tick` and the plugin command of the mobile shells: one short check with a hard
/// time budget, woken by the operating system (WorkManager, BGTaskScheduler, a Shortcut).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct BackgroundRequest {
    /// interval | briefing | shortcut (default interval)
    #[serde(default)]
    pub reason: String,
    /// Hard time budget in seconds (default 25, between 5 and 600).
    #[serde(default)]
    pub budget_s: Option<u32>,
    /// The platform says whether the device is charging (`None`: unknown, the setting is ignored).
    #[serde(default)]
    pub on_power: Option<bool>,
}

/// A local notification ready to show.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LocalNotice {
    pub title: String,
    pub body: String,
}

/// What a background tick did, in a form small enough for a local notification or a Shortcuts answer.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct BackgroundSummary {
    /// interval | briefing | shortcut
    pub reason: String,
    /// proposed | nothing | skipped
    pub outcome: String,
    /// Proposals (not briefings) this check created.
    pub new_proposals: u32,
    /// Text of the briefing: the one this check wrote, or, for `briefing` and `shortcut`, today's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub briefing: Option<String>,
    /// ran | delegated | skipped | not_needed
    pub model_step: String,
    /// Why the model step was skipped, or the name of the device it was delegated to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_note: Option<String>,
    /// Why the whole check did not run (quiet hours, power, budget, level off…), in Italian.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skipped_reason: Option<String>,
    /// What to show as a local notification; `None` when there is nothing worth interrupting for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notification: Option<LocalNotice>,
    /// The time budget ran out before the check ended (what was done is kept).
    #[serde(default)]
    pub timed_out: bool,
    pub elapsed_ms: u64,
    pub at: String,
}

/// `GET /api/proactive/status`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ProactiveStatus {
    /// off | propose | act_readonly
    pub level: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_tick: Option<TickResult>,
    /// Why the last tick did nothing because it could not run (quiet hours, budget, power, kill switch…).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skipped_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_wake: Option<String>,
    pub budget_used_minutes: f64,
    pub budget_minutes: u32,
    pub open_proposals: u32,
    /// The kill switch stopped it; it starts again when the level is set again.
    pub stopped_by_kill_switch: bool,
    /// Power state when the platform reports it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_power: Option<bool>,
    /// Configured quiet hours range (e.g. `22:00-07:00`), when set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quiet_hours: Option<String>,
    /// Whether the current local time falls within `quiet_hours`.
    #[serde(default)]
    pub in_quiet_hours: bool,
    /// Whether background automation is restricted to AC power (`proactive.only_on_power`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub only_on_power: Option<bool>,
    /// Why the last scheduled workflow trigger was skipped by the shared safety gate, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow_skipped_reason: Option<String>,
}

// ---------------------------------------------------------------- background tasks

/// `BackgroundTask::status`. `queued` is the moment between the creation of a task and its first start.
pub const TASK_STATUSES: [&str; 6] = ["queued", "running", "paused", "succeeded", "failed", "cancelled"];

/// Why a task is paused (`BackgroundTask::pause_reason`): the person (`user`), one of the rules of the proactive
/// assistant (`quiet_hours`, `battery`, `daily_budget`), the budget of the task itself
/// (`task_budget`), the kill switch (`kill_switch`), a restart of the app (`restart`) or a run that could not start (`error`).
pub const TASK_PAUSE_REASONS: [&str; 8] =
    ["user", "quiet_hours", "battery", "daily_budget", "task_budget", "kill_switch", "restart", "error"];

/// What the person told a task to do while it was going on. It reaches the agent at its next step.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct TaskInstruction {
    pub id: String,
    pub text: String,
    /// user | voice (typed, or dictated and transcribed before it was sent).
    pub source: String,
    pub created_at: String,
    /// pending | delivered | blocked (a hook refused it).
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivered_at: Option<String>,
    /// The segment that was running when it was delivered (internal: an instruction delivered to a segment that a restart
    /// cut short goes back to `pending`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivered_in: Option<u32>,
    /// Why it was blocked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// One line of the history of a task (it survives a restart; the events of the runs do not).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct TaskNote {
    pub at: String,
    pub text: String,
}

/// What a task has done so far.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct TaskProgress {
    /// Model calls over every segment.
    pub turns: u32,
    pub tokens: u64,
    /// Time spent running, summed over the segments.
    pub seconds: u64,
    /// The tool the agent called last.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_tool: Option<String>,
    /// The last thing the agent said, shortened.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
}

/// A piece of work the assistant does while the person is elsewhere: what the approval of a proposal starts, or what the
/// person asks to be done in the background. It is a thin record on top of the runs of one session: pausing stops the
/// agent between two steps, resuming starts a new run in the same session, and what the agent had done is in the session.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct BackgroundTask {
    pub id: String,
    pub title: String,
    /// What the task has to do (the instruction that was approved, possibly edited).
    pub instruction: String,
    pub agent_id: String,
    pub session_id: String,
    /// proposal | user
    pub origin: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal_id: Option<String>,
    /// queued | running | paused | succeeded | failed | cancelled
    pub status: String,
    /// Why it is paused (see [`TASK_PAUSE_REASONS`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pause_reason: Option<String>,
    /// The same, in words for the person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pause_text: Option<String>,
    /// It goes on by itself when what stopped it ends (quiet hours, battery, the day's budget).
    #[serde(default)]
    pub auto_resume: bool,
    /// A stop was asked for and the task is finishing its current step.
    #[serde(default)]
    pub stopping: bool,
    /// The person resumed it «anyway»: quiet hours, the battery and the day's budget do not stop it until it pauses again.
    #[serde(default)]
    pub forced: bool,
    /// Set when the task is read (not stored): the confirmation of the agent it is waiting for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting_approval: Option<ApprovalRequest>,
    /// Runs started so far (a task is a chain of runs in one session).
    pub segments: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_run_id: Option<String>,
    #[serde(default)]
    pub run_ids: Vec<String>,
    /// What the whole task may use (all the segments together); a missing field is no limit.
    #[serde(default)]
    pub limits: BudgetLimits,
    #[serde(default)]
    pub progress: TaskProgress,
    #[serde(default)]
    pub instructions: Vec<TaskInstruction>,
    #[serde(default)]
    pub notes: Vec<TaskNote>,
    /// The agent's last answer, when the task ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// When the running segment started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub segment_started_at: Option<String>,
    /// Milliseconds the running segment spent waiting for the person's confirmations (internal: waiting is not working, so it
    /// counts neither against the limits of the task nor against the day's time).
    #[serde(default)]
    pub segment_wait_ms: u64,
    /// Seconds of the running segment already added to the day's time (internal: added at every turn, so that the day's
    /// time never counts a wait nor a step that has not ended).
    #[serde(default)]
    pub segment_billed_s: u64,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<String>,
}

/// Body of `POST /api/tasks`: a task the person asks for directly (the approval of a proposal makes one too).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct TaskStart {
    pub instruction: String,
    #[serde(default)]
    pub title: Option<String>,
    /// Defaults to `proactive.agent`.
    #[serde(default)]
    pub agent_id: Option<String>,
    /// Limits of the whole task; what is missing comes from the agent and the `agents.budget.*` settings.
    #[serde(default)]
    pub limits: Option<BudgetLimits>,
}

/// Body of `POST /api/tasks/{id}/instructions`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct TaskInstructionNew {
    pub text: String,
    /// user (default) | voice
    #[serde(default)]
    pub source: Option<String>,
}

/// Body of `POST /api/tasks/{id}/resume`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct TaskResume {
    /// Go on even in quiet hours, on battery or with the day's time used up.
    #[serde(default)]
    pub force: bool,
    /// More room for a task that used up its own limits (added to them).
    #[serde(default)]
    pub extend: Option<BudgetLimits>,
}

// ---------------------------------------------------------------- channels (Telegram, Slack, email)

/// Kinds of channel.
pub const CHANNEL_KINDS: [&str; 3] = ["telegram", "slack", "email"];

/// A way to talk to the assistant from outside the app. Stored with its secrets; the API shows
/// [`SECRET_MASK`] in their place (and receiving the mask back on save means "keep what is stored").
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Channel {
    pub id: String,
    /// telegram | slack | email
    pub kind: String,
    pub name: String,
    /// Off by default: nothing connects until the person turns a channel on.
    #[serde(default)]
    pub enabled: bool,
    /// The agent that answers.
    #[serde(default)]
    pub agent_id: String,
    /// `read_only` (default: the assistant can answer and read, never write or run commands) or
    /// `ask` (normal policy; every confirmation is asked in the app and in the channel).
    #[serde(default)]
    pub mode: String,
    /// Who may talk: Telegram user or chat ids, Slack user ids, email addresses. Anyone else is ignored.
    #[serde(default)]
    pub allowed: Vec<String>,
    /// The morning briefing is also sent here.
    #[serde(default)]
    pub briefing: bool,
    /// `bot_token`, `app_token`, `imap_password`, `smtp_password` (by kind).
    #[serde(default)]
    pub secrets: std::collections::BTreeMap<String, String>,
    /// Settings that are not secret (email servers, folder, limits…).
    #[serde(default)]
    pub settings: serde_json::Map<String, serde_json::Value>,
}

/// `state`: `off` | `connecting` | `connected` | `error` | `unavailable`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ChannelStatus {
    pub state: String,
    /// The reason, in plain words (an error, why it is unavailable, what it is doing).
    #[serde(default)]
    pub detail: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<String>,
    /// Messages from people who are not on the list: dropped and counted, never answered or shown to a model.
    #[serde(default)]
    pub ignored: u64,
    /// Messages handed to the assistant.
    #[serde(default)]
    pub handled: u64,
    #[serde(default)]
    pub conversations: u32,
}

/// What the API returns for a channel.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ChannelInfo {
    #[serde(flatten)]
    pub channel: Channel,
    pub status: ChannelStatus,
    /// The agent's own mode is `auto` or `yolo` and the channel is in `ask` mode: it runs as `ask`.
    #[serde(default)]
    pub downgraded: bool,
}

/// Body of `POST /api/channels`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ChannelCreate {
    pub kind: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub agent_id: Option<String>,
    #[serde(default)]
    pub mode: Option<String>,
    #[serde(default)]
    pub allowed: Vec<String>,
    #[serde(default)]
    pub secrets: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub settings: serde_json::Map<String, serde_json::Value>,
}

/// Body of `PATCH /api/channels/{id}`: only what is present changes. A secret sent as [`SECRET_MASK`] is kept,
/// sent empty it is removed.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ChannelPatch {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub agent_id: Option<String>,
    #[serde(default)]
    pub mode: Option<String>,
    #[serde(default)]
    pub allowed: Option<Vec<String>>,
    #[serde(default)]
    pub briefing: Option<bool>,
    #[serde(default)]
    pub secrets: Option<std::collections::BTreeMap<String, String>>,
    #[serde(default)]
    pub settings: Option<serde_json::Map<String, serde_json::Value>>,
}

/// `POST /api/channels/{id}/test`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ChannelTestResult {
    pub ok: bool,
    pub detail: String,
}

/// `POST /api/channels/{id}/pair`: the one-time code to send to the Telegram bot.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ChannelPairing {
    pub code: String,
    pub expires_at: String,
    /// The message to send to the bot, e.g. `/start 123456`.
    pub command: String,
}

// ---------------------------------------------------------------- shared contexts (one conversation, several channels)

/// One account that belongs to a shared context: a sender on the list of a channel (Telegram user id, Slack user id
/// or email address, written as on the list).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ContextMember {
    pub channel_id: String,
    pub sender: String,
}

/// A conversation that goes on across channels: the same person writes from Telegram, Slack or email and the
/// assistant answers in the same session, with the same history. Only the owner creates one, by naming the
/// accounts (never by guessing that two accounts are the same person), and it only applies to private
/// conversations (a direct chat, a direct message, a mail), never to groups or public channels.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ChannelContext {
    pub id: String,
    pub name: String,
    /// The assistant that answers on every channel of the context (the one all its channels use).
    pub agent_id: String,
    /// The session that holds the shared history; it is also listed in the chat of the app.
    pub session_id: String,
    /// At most one account per channel.
    #[serde(default)]
    pub members: Vec<ContextMember>,
    pub created_at: String,
}

/// A member as the API shows it, with the channel's name and why it does not work right now (if so).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ContextMemberInfo {
    pub channel_id: String,
    pub channel_name: String,
    /// telegram | slack | email
    pub kind: String,
    pub sender: String,
    /// In plain words: the channel is gone, the account is no longer on its list, the sender check of an email
    /// channel is off. Empty when everything is in order; a member with a problem is skipped, never merged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

/// What the API returns for a shared context.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ContextInfo {
    #[serde(flatten)]
    pub context: ChannelContext,
    pub members_info: Vec<ContextMemberInfo>,
    /// `read_only` when any channel of the context is read-only, otherwise `ask`: the context never has more
    /// freedom than its most restricted channel.
    pub mode: String,
    /// Title of the shared session, for the list.
    #[serde(default)]
    pub session_title: String,
}

/// Body of `POST /api/contexts`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ContextCreate {
    pub name: String,
    pub members: Vec<ContextMember>,
}

/// Body of `PATCH /api/contexts/{id}`: only what is present changes.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ContextPatch {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub members: Option<Vec<ContextMember>>,
}

// ---------------------------------------------------------------- email drafts (reviewed by the owner, sent only after approval)

/// States of a draft. `sending` and `uncertain` exist because an SMTP send cannot be undone: a failure after the
/// message was handed over is never retried on its own.
pub const DRAFT_STATUSES: [&str; 7] = ["draft", "sending", "sent", "failed", "uncertain", "rejected", "cancelled"];

/// A file attached to a draft. The bytes are copied when it is attached and kept with the draft: what is sent is
/// what was shown, even if the original changes afterwards.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct DraftAttachment {
    pub name: String,
    pub mime: String,
    pub size: u64,
    pub sha256: String,
    /// Where it came from, as written when it was attached (a path inside the workspace).
    #[serde(default)]
    pub source: String,
}

/// An email waiting for the owner's review. It is **not** a reply of an email channel (those are automatic and go
/// only to the people on the channel's list): a draft can have any recipient, and nothing leaves until the owner
/// approves exactly this content (`content_hash`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct EmailDraft {
    pub id: String,
    /// One of [`DRAFT_STATUSES`].
    pub status: String,
    /// The email channel whose SMTP server sends it (it has to be turned on).
    pub channel_id: String,
    /// The sender address, from that channel.
    #[serde(default)]
    pub from: String,
    #[serde(default)]
    pub to: Vec<String>,
    #[serde(default)]
    pub cc: Vec<String>,
    /// Hidden recipients: shown here for the review, never written in the headers of the message.
    #[serde(default)]
    pub bcc: Vec<String>,
    #[serde(default)]
    pub subject: String,
    #[serde(default)]
    pub body: String,
    /// `Message-ID` of the mail this one answers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub in_reply_to: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub references: Option<String>,
    #[serde(default)]
    pub attachments: Vec<DraftAttachment>,
    /// `assistant` | `user`.
    pub created_by: String,
    /// What it was prepared from: `mail:<message-id>`, `calendar:<event>`, `proposal:<id>`, `chat`, `user`…
    #[serde(default)]
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// SHA-256 of everything that goes on the wire (sender, recipients, subject, body, threading, attachments).
    /// To send, the owner sends it back as `approved_hash`: a draft changed after the review is refused.
    pub content_hash: String,
    /// Grows with every change of the content.
    pub revision: u32,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent_at: Option<String>,
    /// The `Message-ID` the message went out with (derived from the id of the draft: a second attempt carries the same one).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_id: Option<String>,
    /// Why it failed, or the reason of a refusal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Another draft with the same content that was not refused (a duplicate to look at before sending).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duplicate_of: Option<String>,
}

/// Body of `POST /api/email-drafts` (the owner writes a draft by hand).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct EmailDraftCreate {
    /// The email channel that sends it (default: the only one, or the first).
    #[serde(default)]
    pub channel_id: Option<String>,
    #[serde(default)]
    pub to: Vec<String>,
    #[serde(default)]
    pub cc: Vec<String>,
    #[serde(default)]
    pub bcc: Vec<String>,
    #[serde(default)]
    pub subject: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub in_reply_to: Option<String>,
    #[serde(default)]
    pub references: Option<String>,
    /// Paths inside the workspace, copied when the draft is saved.
    #[serde(default)]
    pub attachments: Vec<String>,
    #[serde(default)]
    pub source: Option<String>,
}

/// Body of `PATCH /api/email-drafts/{id}`: only what is present changes (only while the draft is waiting).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct EmailDraftPatch {
    #[serde(default)]
    pub channel_id: Option<String>,
    #[serde(default)]
    pub to: Option<Vec<String>>,
    #[serde(default)]
    pub cc: Option<Vec<String>>,
    #[serde(default)]
    pub bcc: Option<Vec<String>>,
    #[serde(default)]
    pub subject: Option<String>,
    #[serde(default)]
    pub body: Option<String>,
    /// Paths inside the workspace to attach.
    #[serde(default)]
    pub add_attachments: Vec<String>,
    /// Hashes (`sha256`) of the attachments to remove.
    #[serde(default)]
    pub remove_attachments: Vec<String>,
    /// The revision the editor was showing: a draft that changed since (the assistant revised it) is refused with a 409
    /// instead of being overwritten.
    #[serde(default)]
    pub expected_revision: Option<u32>,
}

/// Body of `POST /api/email-drafts/{id}/send`: the owner's approval of the content they saw.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct EmailDraftSend {
    /// The `content_hash` shown with the draft. A different one means the draft changed: nothing is sent.
    pub approved_hash: String,
    /// After an `uncertain` outcome (the server may have taken the message): send again anyway.
    #[serde(default)]
    pub resend: bool,
}

/// Body of `POST /api/email-drafts/{id}/reject`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct EmailDraftReject {
    #[serde(default)]
    pub reason: Option<String>,
}

/// An IMAP account of the mail connector, as the API shows it. The password is a secret: it is shown as
/// [`SECRET_MASK`] when one is stored.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct MailAccount {
    #[serde(default)]
    pub id: String,
    pub host: String,
    #[serde(default)]
    pub port: u16,
    pub username: String,
    #[serde(default)]
    pub password: String,
    /// Folders to read (empty = INBOX).
    #[serde(default)]
    pub folders: Vec<String>,
}

/// `POST /api/connectors/mail/test`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MailAccountTest {
    pub ok: bool,
    pub detail: String,
    /// Messages of the last seven days, per folder.
    #[serde(default)]
    pub folders: Vec<MailFolderCount>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MailFolderCount {
    pub name: String,
    pub recent: u32,
}

// ---------------------------------------------------------------- API tokens and TLS

/// An access token as the API lists it: never the secret, only what identifies and dates it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ApiTokenInfo {
    pub id: String,
    pub name: String,
    /// `owner` (this computer's own UI and CLI) | `device` (a paired phone or computer) | `gateway` (an app of the person).
    pub kind: String,
    /// The paired device the token belongs to (`kind: device`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_id: Option<String>,
    /// First characters of the token, to recognise it in the list.
    pub prefix: String,
    /// `full`, `device`, `gateway`, `a2a`, `mcp`.
    pub scopes: Vec<String>,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used_ip: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revoked_at: Option<String>,
}

/// A token right after it was created or rotated: the only time the secret is shown.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ApiTokenCreated {
    #[serde(flatten)]
    pub info: ApiTokenInfo,
    pub token: String,
}

/// `POST /api/tokens`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ApiTokenCreate {
    pub name: String,
    /// `gateway` (default) or `device`.
    #[serde(default)]
    pub kind: Option<String>,
    /// Days until the token stops working; absent = it does not expire.
    #[serde(default)]
    pub expires_in_days: Option<u32>,
    /// Extra scopes for a `gateway` token: `a2a`, `mcp`.
    #[serde(default)]
    pub scopes: Option<Vec<String>>,
}

/// A certificate that is chosen but not served yet (see [`TlsStatus::pending`]).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TlsPending {
    pub fingerprint: String,
    /// `ca` | `certificate`.
    pub fingerprint_of: String,
    #[serde(default)]
    pub names: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
}

/// `GET /api/tls`: how this device is served.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TlsStatus {
    /// What `server.tls` asks for: `off` | `self_signed` | `files`.
    pub mode: String,
    /// The listener of this process answers over TLS.
    pub active: bool,
    /// The listener is reachable beyond this computer (`server.lan`).
    pub lan: bool,
    pub port: u16,
    /// SHA-256 of the certificate a paired device pins, as `AB:CD:…`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<String>,
    /// What the fingerprint is the fingerprint of: `ca` | `certificate`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint_of: Option<String>,
    /// Names and addresses the certificate is valid for.
    #[serde(default)]
    pub names: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
    /// The certificate of the saved setting, when the listener is still serving another one: it takes over at the
    /// restart. The fields above stay those of the certificate in use.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending: Option<TlsPending>,
    /// A problem to show the person (missing files, certificate that does not load…).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The CA certificate can be downloaded (`GET /api/tls/ca.pem`). It is the one of the saved setting: with `pending`,
    /// its fingerprint is the one in there.
    pub ca_available: bool,
    /// Plain HTTP beyond this computer: the warning of the Security page.
    pub warning: bool,
}

// ------------------------------------------------------------------ containers

/// One container engine found (or not) on this computer: Docker or Podman. Read-only facts, never an action.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContainerEngine {
    /// `docker` | `podman`
    pub engine: String,
    /// The command-line client answers (`--version`).
    pub installed: bool,
    pub version: Option<String>,
    /// The engine itself answers (Docker daemon up; Podman machine started on macOS/Windows).
    pub running: bool,
    /// `docker compose` / `podman compose` available.
    pub compose: bool,
    /// Runs without root privileges (Podman rootless). `None` when the engine does not say.
    #[serde(default)]
    pub rootless: Option<bool>,
    /// CPUs and memory the engine can use (on macOS/Windows: the VM of Docker Desktop / the Podman machine).
    #[serde(default)]
    pub cpus: Option<u32>,
    #[serde(default)]
    pub memory_mb: Option<u64>,
}

/// What this computer can do about containers. `state` is the one thing a screen needs:
/// `ready` (an engine runs and has compose) | `compose_missing` | `engine_stopped` | `not_installed` | `unsupported`
/// (phones: no container engine). `engine` is the one to use when `state` is `ready`; `hint` names, in a stable code
/// the UI turns into words, the one next step (`install_docker` | `start_docker` | `install_compose` | `none`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContainerStatus {
    pub state: String,
    pub engine: Option<String>,
    pub hint: String,
    pub engines: Vec<ContainerEngine>,
    /// `macos` | `windows` | `linux` | `ios` | `android`: the install page differs.
    pub os: String,
}

/// The container that is one agent's computer (its browser, for now): see `aiw_engine::agent_computer`.
/// `state`: `absent` (never started) | `starting` (image being built or container starting) | `running` | `stopped` | `error`
/// (`detail` says why, in words). `cdp_url` is the loopback address of the browser's debugging port while it runs.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentComputer {
    pub agent_id: String,
    pub project: String,
    pub state: String,
    #[serde(default)]
    pub engine: Option<String>,
    #[serde(default)]
    pub cdp_url: Option<String>,
    #[serde(default)]
    pub detail: Option<String>,
}

// ---------------------------------------------------------------- saved prompt library

/// A personal saved prompt template stored in SQLite (`documents` with `kind = "prompt"`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedPrompt {
    pub id: String,
    pub slug: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    pub body: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub pinned: bool,
    pub updated_at: String,
}

/// Body of `POST /api/prompts`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedPromptCreate {
    pub slug: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    pub body: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub pinned: bool,
}

/// Body of `PATCH /api/prompts/{id}`: only present fields are updated.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedPromptPatch {
    #[serde(default)]
    pub slug: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub tags: Option<Vec<String>>,
    #[serde(default)]
    pub pinned: Option<bool>,
}

/// One harness (see `aiw_engine::harness`): `scope` is `agent` | `domain`; `active` is the active version, if any.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HarnessSummary {
    pub id: String,
    pub scope: String,
    pub agent_id: Option<String>,
    pub domain: Option<String>,
    pub active: Option<u32>,
    pub versions: Vec<u32>,
}

/// A version of a harness, named by harness and number (the parent of a new version).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HarnessRefInfo {
    pub harness_id: String,
    pub version: u32,
}

/// The files of one version (without `HARNESS.toml`), by relative path.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HarnessVersionFiles {
    pub n: u32,
    pub files: std::collections::BTreeMap<String, String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn pull_request_takes_the_first_shape_that_matches() {
        let p = |v: Value| serde_json::from_value::<PullRequest>(v);
        assert_eq!(
            p(json!({"provider": "hf", "model": "Qwen/Qwen3-4B-GGUF", "variant": "Q4_K_M", "revision": "abc"})).unwrap(),
            PullRequest::Hub {
                provider: "hf".into(),
                model: "Qwen/Qwen3-4B-GGUF".into(),
                variant: "Q4_K_M".into(),
                revision: Some("abc".into())
            }
        );
        // No variant: the recommended one.
        assert_eq!(
            p(json!({"provider": "ollama", "model": "qwen3"})).unwrap(),
            PullRequest::Hub { provider: "ollama".into(), model: "qwen3".into(), variant: String::new(), revision: None }
        );
        assert_eq!(p(json!({"id": "qwen3-4b"})).unwrap(), PullRequest::Catalog { id: "qwen3-4b".into() });
        assert_eq!(p(json!({"repo": "a/b", "file": "c.gguf"})).unwrap(), PullRequest::HfFile { repo: "a/b".into(), file: "c.gguf".into() });
        assert_eq!(
            p(json!({"url": "https://x/y.gguf", "sha256": "ab"})).unwrap(),
            PullRequest::Url { url: "https://x/y.gguf".into(), file_name: None, sha256: Some("ab".into()) }
        );
        // Order: Hub wins over Catalog when both would match.
        assert!(matches!(p(json!({"provider": "hf", "model": "a/b", "variant": "Q4", "id": "x"})).unwrap(), PullRequest::Hub { .. }));
        assert!(p(json!({"nonsense": 1})).is_err());
        assert!(p(json!({"provider": "hf"})).is_err());
    }

    #[test]
    fn model_types_stay_compatible_with_v03_payloads() {
        // Payloads written before the hub (no new fields) still parse, with defaults.
        let m: LocalModel = serde_json::from_value(
            json!({"id": "a", "name": "A", "format": "gguf", "size_bytes": 1, "capabilities": ["chat"], "runtimes": ["llama-server"]}),
        )
        .unwrap();
        assert_eq!((m.origin.as_str(), m.removable, m.runtime_compat.len(), m.fit.as_str()), ("", false, 0, ""));
        let d: DownloadProgress =
            serde_json::from_value(json!({"id": "d", "model_id": "m", "file": "f", "received": 1, "total": 2, "status": "running"}))
                .unwrap();
        assert_eq!((d.files_total, d.files_done, d.speed_bps, d.provider.as_str()), (0, 0, 0, ""));
        let c = serde_json::to_value(RuntimeCompat { id: "x".into(), name: "X".into(), available: false, reason: "da installare".into() })
            .unwrap();
        assert_eq!(c, json!({"id": "x", "name": "X", "available": false, "reason": "da installare"}));
        // Optional fields are omitted, not null, on the wire.
        let v = serde_json::to_value(SearchPage { items: vec![], next_cursor: None }).unwrap();
        assert_eq!(v, json!({"items": []}));
        let r = serde_json::to_value(DownloadProgress { status: "queued".into(), ..Default::default() }).unwrap();
        assert!(r.get("error").is_none());
        for k in ["provider", "model_ref", "variant", "files_total", "files_done", "speed_bps", "dest"] {
            assert!(r.get(k).is_some(), "{k}");
        }
    }

    #[test]
    fn workflow_steps_roundtrip_with_ui_shape() {
        let v = json!({
            "id": "wf", "name": "Test", "enabled": true,
            "trigger": {"kind": "cron", "expr": "0 8 * * 1-5"},
            "inputs": {"folder": "~/Downloads"},
            "steps": [
                {"id": "scan", "kind": "tool", "tool": "list_dir", "args": {"path": "{{inputs.folder}}"}},
                {"id": "ok", "kind": "approval", "message": "Procedo?"},
                {"id": "c", "kind": "condition", "if": "x contains y", "then": ["scan"]}
            ]
        });
        let wf: WorkflowDef = serde_json::from_value(v.clone()).unwrap();
        assert_eq!(wf.steps.len(), 3);
        assert_eq!(wf.steps[2].id(), "c");
        let back = serde_json::to_value(&wf).unwrap();
        assert_eq!(back["steps"][2]["if"], "x contains y");
        assert_eq!(back["trigger"]["kind"], "cron");
    }

    #[test]
    fn mcp_server_info_is_flat() {
        let info = McpServerInfo {
            config: McpServerConfig {
                id: "m".into(),
                name: "fs".into(),
                transport: "stdio".into(),
                command: Some("npx".into()),
                args: None,
                url: None,
                env: None,
                headers: None,
                enabled: true,
                sampling: false,
                oauth_client_id: None,
                sandbox: "off".into(),
                sandbox_network: true,
            },
            status: "connected".into(),
            tools: vec!["read".into()],
            error: None,
            capabilities: McpCapabilities::default(),
            attempt: None,
            signed_in: false,
            approval_required: false,
            approval_hash: None,
            command_line: None,
        };
        let v = serde_json::to_value(info).unwrap();
        assert_eq!(v["name"], "fs");
        assert_eq!(v["status"], "connected");
    }

    #[test]
    fn thinking_is_lowercase_optional_and_absent_from_old_profiles() {
        let old: InferenceParams = serde_json::from_value(serde_json::json!({"temperature": 0.6, "context": 8192})).unwrap();
        assert_eq!((old.thinking, old.thinking_budget), (None, None));
        let v = serde_json::to_value(&old).unwrap();
        assert!(v.get("thinking").is_none() && v.get("thinking_budget").is_none(), "{v}");
        let new: InferenceParams = serde_json::from_value(serde_json::json!({"thinking": "deep", "thinking_budget": 4096})).unwrap();
        assert_eq!((new.thinking, new.thinking_budget), (Some(ThinkingMode::Deep), Some(4096)));
        assert_eq!(serde_json::to_value(&new).unwrap()["thinking"], "deep");
        for (m, s) in [(ThinkingMode::Off, "off"), (ThinkingMode::Auto, "auto"), (ThinkingMode::Deep, "deep")] {
            assert_eq!(serde_json::to_value(m).unwrap(), s);
        }
        assert!(serde_json::from_value::<InferenceParams>(serde_json::json!({"thinking": "tanto"})).is_err());
    }
}
