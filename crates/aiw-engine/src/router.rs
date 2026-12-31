//! The automatic runtime router: which runtime should run a model on this device, with which
//! acceleration and which context, and what to try when it does not work.
//!
//! [`rank`] is pure: it takes the model ([`ModelSpec`]), the device and the live state of the
//! runtimes ([`RouteInput`]) and returns the ordered candidates, each with the reason for its rank,
//! plus the runtimes that were left out, each with the reason. [`Engine::route`] feeds it with the
//! real state; an inference profile with `runtime_id: "auto"` (and the `auto:*` profiles of the
//! adviser) is resolved through it when a run starts, and the next candidates are the fallbacks of
//! that run (see `Engine::routed_backend`).
//!
//! ## What a candidate needs
//! * the manifest handles the model's format (`formats`) on this OS and CPU (`status` is not
//!   `unsupported`) and chats (`capabilities` has `chat`);
//! * it is installed and reachable: `running`, or `available` (AIW starts it);
//! * it has not failed on this model a moment ago (see [`FailureMemory`]);
//! * the model fits: weights × 1.1 + 700 MB + the KV cache of the context, against the free memory
//!   of the device (`aiw_models::min_memory_mb`). When it does not fit, the context is halved, down
//!   to 2048, before the candidate is given up. A runtime that already serves the model has it in
//!   memory and is not asked for more.
//!
//! ## Order
//! 1. **Where it runs**, best first: the whole model on a native GPU API (Metal, CUDA, ROCm) 60;
//!    on a portable one (Vulkan, SYCL, OpenCL, DirectML) or an NPU 50; split between GPU and RAM 30;
//!    CPU 10. The accelerator must be in the manifest's `accelerators` *and* on the device (the
//!    in-process engine only counts the ones it was compiled with). A runtime on another device
//!    comes after every local one, and only when the profile allows it (`allow_remote`).
//! 2. **Ready first**: running (or built in) before one AIW has to start.
//! 3. **`route_priority`** of the manifest (lower first; +25 for a format that is not the first the
//!    manifest lists, so vLLM, made for safetensors, comes after llama-server for GGUF), then the
//!    order of the manifest.
//!
//! The result per device class, with the manifests as shipped (a runtime that is not installed is
//! excluded, so the table assumes everything is installed):
//!
//! | device | model | first choices |
//! |--------|-------|---------------|
//! | Apple Silicon | GGUF | `llama-embedded` (Metal, built in), `llama-server`, `ollama`, `lmstudio`… |
//! | Apple Silicon | MLX | `mlx-lm`, then `lmstudio`, `nexa`, `exo` (`mlx-swift` is not implemented yet) |
//! | NVIDIA, Linux or Windows | GGUF | `llama-server` (CUDA), `ollama`, `lmstudio`, `mistralrs`; `vllm` last (Linux) |
//! | NVIDIA, Linux | safetensors | `vllm`, `sglang`, `trtllm`, `mistralrs` |
//! | NVIDIA, Windows | ONNX | `ort-genai` (CUDA or DirectML), `foundry-local` |
//! | CPU only | GGUF | `llama-server`, `ollama`, `llamafile`…; everything on the CPU |
//! | phone | GGUF | `llama-embedded` (sidecars are not available) |
//! | system model | `system` | only the platform runtime (Apple Foundation Models…), then the smallest local GGUF |
//!
//! Limits: for runtimes that expose a `gpu_layers` setting (sidecars and `llama-embedded`), the
//! planned offload (`gpu_layers`) is enforced at launch and stepped down on out-of-memory failures;
//! runtimes without that setting still use their own offload defaults. A candidate on a paired
//! device is checked against the memory that device reported when it was paired (total, not free);
//! a plain remote server reports nothing, and the check is skipped, with a note.

use aiw_core::api::{
    AdviserTask, ApprovalOutcome, ApprovalRequest, DeviceProfile, InferenceProfile, LocalModel, PeerDevice, RouteCandidate, RouteDecision,
    RouteExclusion, RuntimeInfo,
};
use aiw_core::config::RoutingMode;
use aiw_core::ids::new_id;
use aiw_core::{Error, Result};
use aiw_runtimes::ChatBackend;
use serde_json::json;
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Smallest context the router offers.
pub const MIN_CONTEXT: u32 = 2048;
/// Fallbacks a run may use after its first choice.
pub const MAX_FALLBACKS: usize = 2;
/// Most in-place OOM step-down retries (`gpu_layers` + context halving) on a single candidate.
pub const MAX_IN_PLACE_RETRIES: usize = 24;
/// Added to the priority of a runtime for a format that is not the first of its manifest's `formats`.
pub const NON_NATIVE_PENALTY: u32 = 25;
/// How long a failed candidate is skipped.
pub const FAILURE_TTL: Duration = Duration::from_secs(10 * 60);

/// Effective routing and cloud-egress policy resolved once for a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionRoutingPolicy {
    /// Effective routing mode after applying any tighten-only per-session override.
    pub mode: RoutingMode,
    /// Workspace/global `privacy.allow_cloud_models` switch.
    pub allow_cloud_models: bool,
}

impl SessionRoutingPolicy {
    /// Whether remote/cloud endpoints (cloud APIs, paired peers, remote subagents) are allowed.
    pub fn allows_remote(self) -> bool {
        self.mode.allows_remote() && self.allow_cloud_models
    }

    /// Whether remote/cloud calls require explicit user confirmation (`hybrid_ask`).
    pub fn requires_confirmation(self) -> bool {
        self.allows_remote() && self.mode.requires_confirmation()
    }

    /// Effective mode string (`local_only` | `hybrid_ask` | `hybrid_auto`).
    pub fn mode_str(self) -> &'static str {
        self.mode.as_str()
    }
}

/// The model to run, as far as the router needs to know it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ModelSpec {
    pub id: String,
    /// `gguf`, `mlx`, `safetensors`, `onnx`…, `system` for a platform model; empty when unknown
    /// (a name served by a running server, like an Ollama tag).
    pub format: String,
    pub size_bytes: u64,
    pub quant: Option<String>,
    /// KV cache per token of context, when the model header gives the shape.
    pub kv_bytes_per_token: Option<u64>,
    /// Number of transformer blocks (layers), when the model header exposes it (GGUF `*.block_count`).
    pub block_count: Option<u32>,
    /// Longest context the model supports.
    pub native_context: Option<u64>,
    /// The only runtime that serves a system model.
    pub system_runtime: Option<String>,
}

impl ModelSpec {
    pub fn from_local(m: &LocalModel, kv_bytes_per_token: Option<u64>, block_count: Option<u32>) -> Self {
        Self {
            id: m.id.clone(),
            format: m.format.clone(),
            size_bytes: m.size_bytes,
            quant: m.quant.clone(),
            kv_bytes_per_token,
            block_count,
            native_context: m.context_length,
            system_runtime: (m.format == "system").then(|| m.runtimes.first().cloned()).flatten(),
        }
    }
}

/// A paired device, with what it told about itself.
#[derive(Debug, Clone, PartialEq)]
pub struct RemotePeer {
    pub name: String,
    pub memory_mb: u64,
    pub vram_mb: u64,
    pub unified: bool,
    /// Memory is known (it was reported when the device was paired).
    pub known: bool,
    pub models: Vec<String>,
}

impl RemotePeer {
    pub fn from_device(p: &PeerDevice) -> Self {
        let hw = p.hardware.as_ref();
        Self {
            name: p.name.clone(),
            memory_mb: hw.map(|h| h.memory_mb).unwrap_or(0),
            vram_mb: hw.map(|h| h.vram_mb).unwrap_or(0),
            unified: hw.is_some_and(|h| h.unified_memory),
            known: hw.is_some(),
            models: p.shared_runtimes.clone(),
        }
    }
    fn budget_mb(&self) -> u64 {
        if self.unified {
            aiw_hw::unified_budget_mb(self.memory_mb)
        } else {
            self.vram_mb.max(self.memory_mb / 2)
        }
    }
}

/// How a candidate failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureKind {
    /// Did not start, or died while starting.
    Start,
    /// Started but never became healthy.
    Health,
    /// Out of memory.
    Memory,
    /// The binary or the model file is missing.
    Missing,
    /// The runtime cannot read the model (format, architecture).
    Format,
    /// The request exceeded the runtime/model context window.
    ContextOverflow,
    /// The model or runtime does not support a required capability (vision, tools…).
    UnsupportedCapability,
    /// Anything else (a refused request…): never a reason to change runtime.
    Other,
}

impl FailureKind {
    /// Reads the kind from the text of an error.
    pub fn classify(error: &str) -> Self {
        let e = error.to_lowercase();
        let has = |needles: &[&str]| needles.iter().any(|n| e.contains(n));
        if has(&[
            "out of memory",
            "outofmemory",
            "oom",
            "cudamalloc",
            "failed to allocate",
            "not enough memory",
            "insufficient memory",
            "memoria insufficiente",
            "memoria esaurita",
            "cannot allocate",
        ]) {
            Self::Memory
        } else if has(&[
            "context length",
            "context_length",
            "context_length_exceeded",
            "context window",
            "context size",
            "maximum context",
            "exceeds the available context",
            "exceeds context",
            "too many tokens",
            "token limit",
            "n_ctx",
            "prompt is too long",
            "prompt too long",
            "input is too long",
            "contesto troppo lungo",
            "prompt troppo lungo",
            "supera il contesto",
        ]) {
            Self::ContextOverflow
        } else if has(&[
            "does not support vision",
            "does not support image",
            "does not support images",
            "image input is not supported",
            "image input not supported",
            "images are not supported",
            "vision is not supported",
            "multimodal is not supported",
            "mmproj",
            "does not support tools",
            "tool use is not supported",
            "tools are not supported",
            "function calling is not supported",
            "does not support function",
            "unsupported capability",
            "capability not supported",
            "non supporta le immagini",
            "non supporta gli strumenti",
            "non supporta la visione",
        ]) {
            Self::UnsupportedCapability
        } else if has(&[
            "unknown model architecture",
            "unsupported model",
            "invalid magic",
            "failed to load model",
            "formato non supportato",
            "unsupported format",
        ]) {
            Self::Format
        } else if has(&[
            "impossibile avviare",
            "no such file",
            "non è stato trovato",
            "not found",
            "serve il plugin",
            "non è installato",
            "non ha una ricetta",
        ]) {
            Self::Missing
        } else if has(&["non è pronto", "ready", "health"]) {
            Self::Health
        } else if has(&["si è chiuso durante l", "non è partito", "exited", "spawn"]) {
            Self::Start
        } else {
            Self::Other
        }
    }

    /// Whether this failure indicates the runtime could not load/start the model (recorded in `FailureMemory`).
    pub fn is_load_error(self) -> bool {
        matches!(self, Self::Start | Self::Health | Self::Memory | Self::Missing | Self::Format)
    }

    /// Whether this request-level failure can switch to an explicit fallback profile step.
    pub fn allows_profile_fallback(self) -> bool {
        matches!(self, Self::ContextOverflow | Self::UnsupportedCapability)
    }

    /// Whether the next candidate should be tried after this failure (load errors, context overflow,
    /// or unsupported capability).
    pub fn should_fallback(self) -> bool {
        !matches!(self, Self::Other)
    }
}

/// A candidate that failed recently.
#[derive(Debug, Clone, PartialEq)]
pub struct Skip {
    pub runtime_id: String,
    pub kind: FailureKind,
    /// Context it failed with (memory failures).
    pub context: Option<u32>,
    /// GPU layer count it failed with (memory failures).
    pub gpu_layers: Option<i32>,
    pub detail: String,
}

/// Failures of the last minutes, in memory only: a runtime that failed to start a model is not
/// tried again for it until the failure expires. Memory failures do not exclude the runtime: they
/// cap its GPU offload and context below the ones that failed.
pub struct FailureMemory {
    ttl: Duration,
    seen: Mutex<HashMap<(String, String), (Instant, Skip)>>,
}

impl FailureMemory {
    pub fn new(ttl: Duration) -> Self {
        Self { ttl, seen: Mutex::new(HashMap::new()) }
    }

    pub fn record(&self, runtime_id: &str, model: &str, kind: FailureKind, context: Option<u32>, gpu_layers: Option<i32>, detail: &str) {
        self.record_at(Instant::now(), runtime_id, model, kind, context, gpu_layers, detail);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn record_at(
        &self,
        now: Instant,
        runtime_id: &str,
        model: &str,
        kind: FailureKind,
        context: Option<u32>,
        gpu_layers: Option<i32>,
        detail: &str,
    ) {
        let skip = Skip { runtime_id: runtime_id.into(), kind, context, gpu_layers, detail: detail.chars().take(200).collect() };
        self.seen.lock().unwrap().insert((runtime_id.into(), model.into()), (now, skip));
    }

    /// What is still remembered about `model`.
    pub fn skips(&self, model: &str) -> Vec<Skip> {
        self.skips_at(Instant::now(), model)
    }

    pub fn skips_at(&self, now: Instant, model: &str) -> Vec<Skip> {
        let mut seen = self.seen.lock().unwrap();
        seen.retain(|_, (at, _)| now.saturating_duration_since(*at) < self.ttl);
        let mut v: Vec<Skip> = seen.iter().filter(|((_, m), _)| m == model).map(|(_, (_, s))| s.clone()).collect();
        v.sort_by(|a, b| a.runtime_id.cmp(&b.runtime_id));
        v
    }

    pub fn clear(&self) {
        self.seen.lock().unwrap().clear();
    }
}

impl Default for FailureMemory {
    fn default() -> Self {
        Self::new(FAILURE_TTL)
    }
}

pub struct RouteInput<'a> {
    pub model: &'a ModelSpec,
    /// Context window wanted.
    pub want_context: u32,
    pub device: &'a DeviceProfile,
    pub runtimes: &'a [RuntimeInfo],
    pub peers: &'a [RemotePeer],
    pub allow_remote: bool,
    /// Optional adviser task (`auto:<task>`) used to select task-mapped remote cloud models.
    pub task: Option<AdviserTask>,
    /// True when the turn or task requires image/vision support.
    pub require_vision: bool,
    pub skips: &'a [Skip],
    /// Accelerators the in-process engine was compiled with.
    pub embedded_accelerators: &'a [&'a str],
}

fn need_mb(spec: &ModelSpec, ctx: u32) -> (u64, u64, bool) {
    aiw_models::memory_need_mb(spec.size_bytes, spec.kv_bytes_per_token, ctx)
}

fn gb(mb: u64) -> String {
    format!("{:.1} GB", mb as f64 / 1024.0)
}

/// Descending contexts to try: the wanted one, then halves down to [`MIN_CONTEXT`].
fn context_ladder(want: u32, floor: u32) -> Vec<u32> {
    let mut v = vec![want.max(MIN_CONTEXT)];
    while let Some(&last) = v.last() {
        let next = last / 2;
        if next < floor.max(MIN_CONTEXT) {
            break;
        }
        v.push(next);
    }
    v
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    /// Whole model on a native GPU API.
    NativeGpu,
    /// Whole model on a portable GPU API or an NPU.
    PortableGpu,
    /// GPU and RAM.
    Split,
    Cpu,
}

impl Place {
    fn score(self) -> u32 {
        match self {
            Place::NativeGpu => 60,
            Place::PortableGpu => 50,
            Place::Split => 30,
            Place::Cpu => 10,
        }
    }
}

fn is_native_gpu(kind: &str) -> bool {
    matches!(kind, "metal" | "cuda" | "rocm")
}

fn is_gpu_like(kind: &str) -> bool {
    is_native_gpu(kind) || matches!(kind, "vulkan" | "sycl" | "opencl" | "directml" | "webgpu" | "npu" | "coreml" | "qnn")
}

fn accel_label(kind: &str) -> String {
    match kind {
        "metal" => "Metal".into(),
        "cuda" => "CUDA".into(),
        "rocm" => "ROCm".into(),
        "vulkan" => "Vulkan".into(),
        "sycl" => "SYCL".into(),
        "opencl" => "OpenCL".into(),
        "directml" => "DirectML".into(),
        "npu" => "NPU".into(),
        "cpu" => "CPU".into(),
        other => other.to_string(),
    }
}

struct Placement {
    place: Place,
    accelerator: String,
    context: u32,
    need: u64,
    kv: u64,
    kv_estimated: bool,
    gpu_layers: Option<i32>,
}

/// Next lower GPU layer count to try after a memory failure (`None` when already CPU-only at 0).
/// Full offload (`-1`) steps to half of `block_count` when known, or `0` otherwise; positive
/// counts halve toward `0` so CPU-only is always tried as the last offload step.
pub(crate) fn next_gpu_layers(current: i32, block_count: Option<u32>) -> Option<i32> {
    if current == 0 {
        None
    } else if current < 0 {
        Some(block_count.filter(|&b| b > 1).map(|b| (b / 2) as i32).unwrap_or(0))
    } else {
        Some(current / 2)
    }
}

/// Bounded GPU layer count for a split GPU+RAM placement. Falls back to `0` when the model
/// format does not expose `block_count` so a split launch never defaults to an unbounded `999`.
fn split_gpu_layers(spec: &ModelSpec, vram_mb: u64, need_mb: u64, cap: Option<i32>) -> i32 {
    let Some(blocks) = spec.block_count.filter(|&b| b > 0) else {
        return 0;
    };
    const OVERHEAD_MB: u64 = 700;
    let usable_vram = vram_mb.saturating_sub(OVERHEAD_MB);
    let model_mem = need_mb.saturating_sub(OVERHEAD_MB);
    if usable_vram == 0 || model_mem == 0 {
        return 0;
    }
    let est = ((usable_vram as u128 * blocks as u128) / model_mem as u128) as u32;
    let max_partial = if blocks > 1 { blocks - 1 } else { blocks };
    let mut layers = est.min(max_partial) as i32;
    if let Some(c) = cap {
        layers = layers.min(c.max(0));
    }
    layers
}

/// Where a model of `spec` fits on `device` with the accelerators `accels` (those of the runtime
/// that the device has, best first), at the largest context ≤ `want`.
fn place(
    spec: &ModelSpec,
    device: &DeviceProfile,
    accels: &[String],
    cpu_ok: bool,
    want: u32,
    cap: Option<u32>,
    gpu_layers_cap: Option<i32>,
) -> std::result::Result<Placement, ExclusionReason> {
    let ram_free = if device.available_memory_mb > 0 { device.available_memory_mb } else { device.memory_mb };
    let want = want.min(cap.unwrap_or(u32::MAX)).max(MIN_CONTEXT);
    let vram = device.vram_mb();
    let unified = device.unified_memory();
    let gpus: Vec<&String> = accels.iter().filter(|a| is_gpu_like(a)).collect();
    let mk = |place, accel: &str, ctx, need, kv, est, layers| Placement {
        place,
        accelerator: accel.into(),
        context: ctx,
        need,
        kv,
        kv_estimated: est,
        gpu_layers: layers,
    };
    // Whole model on the accelerator, keeping at least 4096 tokens of context.
    if let Some(g) = gpus.first() {
        let cap_full = if unified { aiw_hw::model_budget_mb(device).min(ram_free) } else { vram };
        if gpu_layers_cap.is_none() {
            let place = if is_native_gpu(g) { Place::NativeGpu } else { Place::PortableGpu };
            for ctx in context_ladder(want, want.min(4096)) {
                let (need, kv, est) = need_mb(spec, ctx);
                if cap_full > 0 && need <= cap_full {
                    return Ok(mk(place, g, ctx, need, kv, est, Some(-1)));
                }
            }
        }
        // Split between GPU and RAM: the memory the GPU has plus 60 % of the free RAM.
        // Skip GPU completely when a prior OOM capped offload to 0 (CPU-only).
        if gpu_layers_cap != Some(0) && (!unified || gpu_layers_cap.is_some()) {
            let split_cap = if unified { cap_full } else { vram + ram_free * 6 / 10 };
            for ctx in context_ladder(want, MIN_CONTEXT) {
                let (need, kv, est) = need_mb(spec, ctx);
                if need <= split_cap {
                    let layers =
                        if unified { gpu_layers_cap.unwrap_or(0).max(0) } else { split_gpu_layers(spec, vram, need, gpu_layers_cap) };
                    return Ok(mk(Place::Split, g, ctx, need, kv, est, Some(layers)));
                }
            }
        }
    }
    if cpu_ok {
        let cpu_cap = if unified { aiw_hw::model_budget_mb(device).min(ram_free) } else { ram_free };
        for ctx in context_ladder(want, MIN_CONTEXT) {
            let (need, kv, est) = need_mb(spec, ctx);
            if need <= cpu_cap {
                return Ok(mk(Place::Cpu, "cpu", ctx, need, kv, est, Some(0)));
            }
        }
    }
    let (need, _, _) = need_mb(spec, MIN_CONTEXT);
    let have = if gpus.is_empty() || !unified && vram == 0 {
        ram_free
    } else if unified {
        aiw_hw::model_budget_mb(device).min(ram_free)
    } else {
        vram + ram_free * 6 / 10
    };
    Err(ExclusionReason::with_params(
        format!("memoria insufficiente: servono ~{} anche con contesto {MIN_CONTEXT}, ne restano ~{}", gb(need), gb(have)),
        "router.insufficient_memory",
        json!({ "need_mb": need, "have_mb": have, "min_context": MIN_CONTEXT }),
    ))
}

struct ExclusionReason {
    reason: String,
    code: Option<&'static str>,
    params: Option<serde_json::Value>,
}

impl ExclusionReason {
    fn plain(reason: impl Into<String>) -> Self {
        Self { reason: reason.into(), code: None, params: None }
    }
    fn coded(reason: impl Into<String>, code: &'static str) -> Self {
        Self { reason: reason.into(), code: Some(code), params: None }
    }
    fn with_params(reason: impl Into<String>, code: &'static str, params: serde_json::Value) -> Self {
        Self { reason: reason.into(), code: Some(code), params: Some(params) }
    }
}

enum Eval {
    /// Not relevant to this model (another format, no chat): not listed.
    Irrelevant,
    Out(ExclusionReason),
    /// The candidate, whether it satisfies vision requirements, its placement score, and its priority (lower is better).
    In(Box<RouteCandidate>, bool, u32, u32),
}

fn reason_for(r: &RuntimeInfo, p: &Placement, ready: bool, resident: bool, want: u32) -> String {
    let where_ = match p.place {
        Place::NativeGpu | Place::PortableGpu => format!("tutto il modello su {}", accel_label(&p.accelerator)),
        Place::Split => format!("diviso tra {} e RAM", accel_label(&p.accelerator)),
        Place::Cpu => "sulla CPU".to_string(),
    };
    let state = if resident {
        "ha già il modello in memoria"
    } else if ready && r.kind == "embedded" {
        "integrato nell'app"
    } else if ready {
        "già in esecuzione"
    } else {
        "AIW lo avvia"
    };
    let ctx = if p.context < want {
        format!("contesto ridotto da {want} a {} per la memoria (KV cache ~{} MB)", p.context, p.kv)
    } else {
        format!("contesto {}", p.context)
    };
    format!("{where_}; {state}; {ctx}")
}

fn evaluate(r: &RuntimeInfo, input: &RouteInput) -> Eval {
    let spec = input.model;
    let want = input.want_context;
    if r.api == "none" || !r.capabilities.iter().any(|c| c == "chat") {
        return Eval::Irrelevant;
    }
    let remote = r.is_external;
    let serves_by_name = r.status == "running" && !spec.id.is_empty() && r.loaded_models.iter().any(|m| m == &spec.id);
    // Which runtimes are relevant at all.
    if let Some(sys) = &spec.system_runtime {
        if &r.id != sys {
            return Eval::Irrelevant;
        }
    } else if remote {
        if !input.allow_remote {
            return Eval::Out(ExclusionReason::coded(
                "è un altro dispositivo o un server remoto: il profilo non lo consente",
                "router.remote_disallowed",
            ));
        }
    } else if spec.format.is_empty() || spec.format == "system" {
        if !serves_by_name {
            return Eval::Irrelevant;
        }
    } else if !r.formats.iter().any(|f| f == &spec.format) && !serves_by_name {
        return Eval::Irrelevant;
    }
    if crate::models::MANIFEST_ONLY.contains(&r.id.as_str()) {
        return Eval::Out(ExclusionReason::coded("non ancora implementato in questa versione", "router.not_implemented"));
    }
    match r.status.as_str() {
        "running" | "available" | "starting" => {}
        "unsupported" => {
            return Eval::Out(match r.status_detail.as_deref().filter(|d| !d.is_empty()) {
                Some(d) => ExclusionReason::with_params(d, "router.unsupported_detail", json!({ "detail": d })),
                None => ExclusionReason::coded("non supportato su questo sistema", "router.unsupported"),
            });
        }
        "installable" if matches!(r.kind.as_str(), "embedded" | "system") => {
            return Eval::Out(ExclusionReason::coded("serve il plugin nativo dell'app", "router.native_plugin_required"));
        }
        "installable" => {
            return Eval::Out(match r.install_hint.as_deref().filter(|h| !h.is_empty()) {
                Some(h) => ExclusionReason::with_params(format!("non installato ({h})"), "router.not_installed_hint", json!({ "hint": h })),
                None => ExclusionReason::coded("non installato", "router.not_installed"),
            });
        }
        "stopped" => {
            return Eval::Out(match r.status_detail.as_deref().filter(|d| !d.is_empty()) {
                Some(d) => ExclusionReason::with_params(d, "router.stopped_detail", json!({ "detail": d })),
                None => ExclusionReason::coded("non raggiungibile", "router.unreachable"),
            });
        }
        "error" => {
            return Eval::Out(match r.status_detail.as_deref().filter(|d| !d.is_empty()) {
                Some(d) => ExclusionReason::with_params(d, "router.error_detail", json!({ "detail": d })),
                None => ExclusionReason::coded("in errore", "router.error"),
            });
        }
        other => return Eval::Out(ExclusionReason::plain(other)),
    }
    let mut cap = None;
    let mut gpu_layers_cap = None;
    if let Some(skip) = input.skips.iter().find(|s| s.runtime_id == r.id) {
        if skip.kind == FailureKind::Memory {
            let next_gpu = skip.gpu_layers.and_then(|g| next_gpu_layers(g, spec.block_count));
            if let Some(g) = next_gpu {
                gpu_layers_cap = Some(g);
            } else if let Some(c) = skip.context.filter(|c| c / 2 >= MIN_CONTEXT) {
                cap = Some(c / 2);
                if skip.gpu_layers == Some(0) {
                    gpu_layers_cap = Some(0);
                }
            } else {
                return Eval::Out(ExclusionReason::with_params(
                    format!("ha già fallito da poco con questo modello: {}", skip.detail),
                    "router.recent_failure",
                    json!({ "detail": skip.detail }),
                ));
            }
        } else {
            return Eval::Out(ExclusionReason::with_params(
                format!("ha già fallito da poco con questo modello: {}", skip.detail),
                "router.recent_failure",
                json!({ "detail": skip.detail }),
            ));
        }
    }
    let ready = r.status == "running";
    let want_vision = input.require_vision || input.task == Some(AdviserTask::Vision);
    let vision_ok = !want_vision || r.capabilities.iter().any(|c| c == "vision");
    // A runtime whose manifest lists the format after others is not at home with it (vLLM and GGUF).
    let priority =
        r.route_priority + if r.formats.iter().position(|f| f == &spec.format).is_some_and(|i| i > 0) { NON_NATIVE_PENALTY } else { 0 };
    if remote {
        return evaluate_remote(r, input, ready, vision_ok);
    }
    if spec.system_runtime.is_some() {
        let c = RouteCandidate {
            rank: 0,
            runtime_id: r.id.clone(),
            runtime_name: r.name.clone(),
            model: String::new(),
            accelerator: r.accelerators.first().cloned().unwrap_or_else(|| "npu".into()),
            offload: "all".into(),
            gpu_layers: None,
            context: want,
            need_mb: 0,
            kv_mb: 0,
            kv_estimated: false,
            remote: false,
            ready,
            reason: "modello del sistema: nessuna memoria da caricare; ".to_string()
                + if ready { "integrato nell'app" } else { "disponibile" },
        };
        return Eval::In(Box::new(c), vision_ok, Place::NativeGpu.score() + 5, r.route_priority);
    }
    // Accelerators this runtime can use here.
    let mut manifest_accels: Vec<String> = r.accelerators.clone();
    if r.id == "llama-embedded" {
        manifest_accels.retain(|a| input.embedded_accelerators.contains(&a.as_str()));
    }
    let device_kinds: Vec<&str> = input.device.accelerators.iter().map(|a| a.kind.as_str()).collect();
    let mut usable: Vec<String> =
        manifest_accels.iter().filter(|a| a.as_str() != "cpu" && device_kinds.contains(&a.as_str())).cloned().collect();
    usable.sort_by_key(|a| std::cmp::Reverse(if is_native_gpu(a) { 2 } else { 1 }));
    let cpu_ok = r.accelerators.is_empty() || manifest_accels.iter().any(|a| a == "cpu");
    if usable.is_empty() && !cpu_ok {
        let want_kinds = r.accelerators.iter().map(|a| accel_label(a)).collect::<Vec<_>>().join(", ");
        let have = device_kinds.iter().filter(|k| **k != "cpu").map(|k| accel_label(k)).collect::<Vec<_>>();
        return Eval::Out(if have.is_empty() {
            ExclusionReason::with_params(
                format!("serve {want_kinds}, che qui non c'è"),
                "router.missing_accelerator",
                json!({ "required": want_kinds }),
            )
        } else {
            let available = have.join(", ");
            ExclusionReason::with_params(
                format!("serve {want_kinds}, che qui non è tra quelli presenti ({available})"),
                "router.incompatible_accelerator",
                json!({ "required": want_kinds, "available": available }),
            )
        });
    }
    if serves_by_name {
        // Already loaded: the memory is spent, there is nothing more to ask of the device.
        let (need, kv, est) = need_mb(spec, want);
        let accel = usable.first().cloned().unwrap_or_else(|| "cpu".into());
        let place = if let Some(a) = usable.first() {
            if is_native_gpu(a) {
                Place::NativeGpu
            } else {
                Place::PortableGpu
            }
        } else {
            Place::Cpu
        };
        let p = Placement { place, accelerator: accel.clone(), context: want, need, kv, kv_estimated: est, gpu_layers: None };
        let c = candidate(r, &p, ready, true, want);
        return Eval::In(Box::new(c), vision_ok, place.score(), priority);
    }
    match place(spec, input.device, &usable, cpu_ok, want, cap, gpu_layers_cap) {
        Ok(p) => {
            let place = p.place;
            let c = candidate(r, &p, ready, false, want);
            Eval::In(Box::new(c), vision_ok, place.score(), priority)
        }
        Err(e) => Eval::Out(e),
    }
}

fn candidate(r: &RuntimeInfo, p: &Placement, ready: bool, resident: bool, want: u32) -> RouteCandidate {
    let offload = match p.place {
        Place::NativeGpu | Place::PortableGpu => "all",
        Place::Split => "partial",
        Place::Cpu => "none",
    };
    // Only runtimes with a `gpu_layers` setting take it.
    let has_layers = r.settings_schema.properties.contains_key("gpu_layers");
    RouteCandidate {
        rank: 0,
        runtime_id: r.id.clone(),
        runtime_name: r.name.clone(),
        model: String::new(),
        accelerator: p.accelerator.clone(),
        offload: offload.into(),
        gpu_layers: if has_layers { p.gpu_layers } else { None },
        context: p.context,
        need_mb: p.need,
        kv_mb: p.kv,
        kv_estimated: p.kv_estimated,
        remote: false,
        ready,
        reason: reason_for(r, p, ready, resident, want),
    }
}

/// Whether a capability error specifically indicates missing image/vision support.
fn is_vision_capability_error(error: &str) -> bool {
    let e = error.to_lowercase();
    [
        "does not support vision",
        "does not support image",
        "does not support images",
        "image input is not supported",
        "image input not supported",
        "images are not supported",
        "vision is not supported",
        "multimodal is not supported",
        "mmproj",
        "non supporta le immagini",
        "non supporta la visione",
        "vision / multimodal",
    ]
    .iter()
    .any(|n| e.contains(n))
}

/// Whether a request error indicates the local model lacks a required capability (vision) or
/// exceeded its context window — a reason to fall back to a remote/cloud step if one is in the plan.
pub fn is_capability_or_context_error(error: &str) -> bool {
    let e = error.to_lowercase();
    [
        "vision",
        "image input",
        "does not support image",
        "images are not supported",
        "multimodal",
        "mmproj",
        "context length",
        "context window",
        "context size",
        "maximum context",
        "too many tokens",
        "prompt troppo lungo",
        "prompt is too long",
    ]
    .iter()
    .any(|n| e.contains(n))
}

/// Resolves the configured cloud model id for a remote OpenAI-compatible runtime from its settings
/// (`plan_model`, `reasoning_model`, `vision_model`, `long_context_model`, `default_model`) or
/// advertised `loaded_models`. Never returns a local GGUF model id.
pub fn cloud_model_for(r: &RuntimeInfo, task_hint: Option<&str>) -> Option<String> {
    let setting = |key: &str| r.settings.get(key).and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty()).map(String::from);
    let task_keys: &[&str] = match task_hint {
        Some("plan" | "reasoning") => &["plan_model", "reasoning_model"],
        Some("vision") => &["vision_model"],
        Some("long_context") => &["long_context_model"],
        Some("chat") => &["chat_model"],
        Some("agent") => &["agent_model"],
        _ => &[],
    };
    task_keys
        .iter()
        .find_map(|k| setting(k))
        .or_else(|| setting("default_model"))
        .or_else(|| r.loaded_models.iter().find(|m| !m.trim().is_empty() && !crate::defaults::looks_like_embedding_model(m)).cloned())
}

/// Maximum context window declared for a remote runtime (from settings or manifest metadata).
pub fn remote_max_context(r: &RuntimeInfo) -> Option<u32> {
    r.settings.get("max_context").and_then(|v| v.as_u64()).and_then(|n| u32::try_from(n).ok()).filter(|n| *n > 0).or(r.max_context)
}

/// Resolves the target cloud model identifier for `remote-openai` from its task-specific mapping,
/// `default_model`, or probed `loaded_models`. Returns `None` when no valid cloud model identifier
/// is configured or discovered, so raw local GGUF stems are never forwarded to a remote endpoint.
pub(crate) fn resolve_remote_openai_model(r: &RuntimeInfo, task: Option<AdviserTask>, spec: &ModelSpec) -> Option<String> {
    let setting = |key: &str| r.settings.get(key).and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    let task_keys: &[&str] = match task {
        Some(AdviserTask::Chat) => &["chat_model"],
        Some(AdviserTask::Agent) => &["agent_model"],
        Some(AdviserTask::Reasoning) => &["reasoning_model", "plan_model"],
        Some(AdviserTask::Vision) => &["vision_model"],
        Some(AdviserTask::Embeddings) | None => &[],
    };
    if let Some(m) = task_keys.iter().find_map(|k| setting(k)) {
        return Some(m);
    }
    if let Some(m) = setting("default_model") {
        return Some(m);
    }
    if !spec.id.is_empty() && !crate::defaults::looks_like_embedding_model(&spec.id) && r.loaded_models.iter().any(|m| m.trim() == spec.id)
    {
        return Some(spec.id.clone());
    }
    r.loaded_models.iter().map(|m| m.trim()).find(|m| !m.is_empty() && !crate::defaults::looks_like_embedding_model(m)).map(str::to_string)
}

fn evaluate_remote(r: &RuntimeInfo, input: &RouteInput, ready: bool, vision_ok: bool) -> Eval {
    let spec = input.model;
    let want = input.want_context;
    let (need, kv, est) = need_mb(spec, want);
    let reason;
    let mut model = String::new();
    let mut checked = false;
    let mut ctx = want;
    if r.id == "aiw-peer" {
        let peers: Vec<&RemotePeer> =
            input.peers.iter().filter(|p| p.models.is_empty() || p.models.iter().any(|m| m == &spec.id)).collect();
        if input.peers.is_empty() {
            return Eval::Out(ExclusionReason::coded("nessun dispositivo accoppiato", "router.no_paired_devices"));
        }
        if peers.is_empty() {
            return Eval::Out(ExclusionReason::coded(
                "nessun dispositivo accoppiato offre questo modello",
                "router.no_paired_device_for_model",
            ));
        }
        let known: Vec<&&RemotePeer> = peers.iter().filter(|p| p.known).collect();
        if known.is_empty() {
            reason = "dispositivo accoppiato; memoria del dispositivo non nota: stima non fatta".into();
        } else if let Some(p) = known.iter().find(|p| p.budget_mb() >= need) {
            checked = true;
            reason = format!("dispositivo accoppiato «{}»; servono ~{} (KV cache ~{} MB), ne ha ~{} (non è memoria libera: è il totale riferito all'accoppiamento)", p.name, gb(need), kv, gb(p.budget_mb()));
        } else {
            let best = known.iter().map(|p| p.budget_mb()).max().unwrap_or(0);
            return Eval::Out(ExclusionReason::with_params(
                format!("nessun dispositivo accoppiato ha memoria per il modello: servono ~{}, il maggiore ne ha ~{}", gb(need), gb(best)),
                "router.peer_insufficient_memory",
                json!({ "need_mb": need, "best_mb": best }),
            ));
        }
    } else if r.id == "remote-openai" {
        let Some(cloud_model) = resolve_remote_openai_model(r, input.task, spec) else {
            return Eval::Out(ExclusionReason::coded(
                "nessun modello remoto configurato o rilevato sull'endpoint",
                "router.no_remote_model",
            ));
        };
        if let Some(max_ctx) = remote_max_context(r) {
            ctx = want.min(max_ctx);
        }
        reason = format!("modello remoto «{cloud_model}»; nessun dato sulla sua memoria: stima non fatta");
        model = cloud_model;
    } else {
        if let Some(m) = cloud_model_for(r, None) {
            model = m;
        }
        if let Some(max_ctx) = remote_max_context(r) {
            ctx = want.min(max_ctx);
        }
        reason = if model.is_empty() {
            "server remoto; nessun dato sulla sua memoria: stima non fatta".into()
        } else {
            format!("server remoto (modello «{model}»); nessun dato sulla sua memoria: stima non fatta")
        };
    }
    let c = RouteCandidate {
        rank: 0,
        runtime_id: r.id.clone(),
        runtime_name: r.name.clone(),
        model,
        accelerator: "remoto".into(),
        offload: "all".into(),
        gpu_layers: None,
        context: ctx,
        need_mb: need,
        kv_mb: kv,
        kv_estimated: est,
        remote: true,
        ready,
        reason,
    };
    // A device whose memory was checked comes before a server about which nothing is known.
    Eval::In(Box::new(c), vision_ok, u32::from(checked), r.route_priority)
}

/// Ranks the runtimes for a model. See the module documentation for the order.
pub fn rank(input: &RouteInput) -> RouteDecision {
    let mut found: Vec<(RouteCandidate, bool, u32, u32, usize)> = Vec::new();
    let mut excluded = Vec::new();
    for (i, r) in input.runtimes.iter().enumerate() {
        match evaluate(r, input) {
            Eval::Irrelevant => {}
            Eval::Out(ex) => excluded.push(RouteExclusion {
                runtime_id: r.id.clone(),
                runtime_name: r.name.clone(),
                reason: ex.reason,
                reason_code: ex.code.map(str::to_string),
                reason_params: ex.params,
                remote: r.is_external,
            }),
            Eval::In(c, vision_ok, score, priority) => found.push((*c, vision_ok, score, priority, i)),
        }
    }
    found.sort_by(|a, b| {
        (!b.0.remote)
            .cmp(&!a.0.remote)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| b.2.cmp(&a.2))
            .then_with(|| b.0.ready.cmp(&a.0.ready))
            .then_with(|| a.3.cmp(&b.3))
            .then_with(|| a.4.cmp(&b.4))
    });
    let candidates: Vec<RouteCandidate> = found
        .into_iter()
        .enumerate()
        .map(|(i, (mut c, ..))| {
            c.rank = i as u32 + 1;
            if i > 0 {
                c.reason = format!("{} (alternativa)", c.reason);
            }
            c
        })
        .collect();
    let mut notes = Vec::new();
    let spec = input.model;
    if spec.kv_bytes_per_token.is_none() && spec.system_runtime.is_none() {
        notes.push("La KV cache è una stima approssimata: il modello non dice la sua struttura.".to_string());
    }
    let hidden = input
        .runtimes
        .iter()
        .filter(|r| r.api != "none" && r.capabilities.iter().any(|c| c == "chat") && !r.is_external)
        .filter(|r| !spec.format.is_empty() && spec.system_runtime.is_none() && !r.formats.iter().any(|f| f == &spec.format))
        .count();
    if hidden > 0 {
        notes.push(format!("Altri {hidden} runtime non leggono il formato {}.", spec.format));
    }
    if candidates.iter().any(|c: &RouteCandidate| c.remote && c.runtime_id != "aiw-peer") {
        notes.push("Per un server remoto non ci sono dati sulla memoria: la stima non è fatta.".to_string());
    }
    RouteDecision { model: spec.id.clone(), wanted_context: input.want_context, candidates, excluded, notes }
}

// ------------------------------------------------------------------------------------- engine

/// The choice made when a run starts, and what to try if it does not work.
#[derive(Debug, Clone)]
pub struct RoutePlan {
    pub decision: RouteDecision,
    /// Up to `1 + MAX_FALLBACKS` local steps, plus up to 1 reserved remote escalation step at the end.
    pub steps: Vec<RouteStep>,
    /// Model layer count (from GGUF `*.block_count`), used to step down full GPU offload (`-1`).
    pub block_count: Option<u32>,
    /// Why the initial route escalated directly to a remote cloud model, when applicable.
    pub escalation_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RouteStep {
    pub runtime_id: String,
    pub runtime_name: String,
    pub model: String,
    pub context: u32,
    pub gpu_layers: Option<i32>,
    pub remote: bool,
    /// True when this step was appended from an explicit fallback profile (`fallback_profile_id`
    /// or `routing.cloud_fallback_profile`), preserved outside the `MAX_FALLBACKS` local cap.
    pub fallback_profile: bool,
    /// True when this step's runtime declares the `"vision"` capability.
    pub supports_vision: bool,
}

impl RoutePlan {
    pub fn from_decision(decision: RouteDecision, model: &str, extra: Vec<RouteStep>) -> Option<Self> {
        Self::from_decision_with_fallback(decision, model, extra, None)
    }

    pub fn from_decision_with_fallback(
        decision: RouteDecision,
        model: &str,
        extra: Vec<RouteStep>,
        fallback: Option<RouteStep>,
    ) -> Option<Self> {
        let mut all_steps: Vec<RouteStep> = decision
            .candidates
            .iter()
            .filter_map(|c| {
                // Never forward a raw local GGUF stem to a remote OpenAI endpoint.
                if c.runtime_id == "remote-openai" && c.model.trim().is_empty() {
                    return None;
                }
                Some(RouteStep {
                    runtime_id: c.runtime_id.clone(),
                    runtime_name: c.runtime_name.clone(),
                    model: if c.model.is_empty() { model.to_string() } else { c.model.clone() },
                    context: c.context,
                    gpu_layers: c.gpu_layers,
                    remote: c.remote,
                    fallback_profile: false,
                    supports_vision: false,
                })
            })
            .collect();
        all_steps.extend(extra);
        let (mut local_steps, mut remote_steps): (Vec<RouteStep>, Vec<RouteStep>) = all_steps.into_iter().partition(|s| !s.remote);
        let mut steps = if !local_steps.is_empty() {
            local_steps.truncate(1 + MAX_FALLBACKS);
            if let Some(remote_escalation) = remote_steps.into_iter().next() {
                local_steps.push(remote_escalation);
            }
            local_steps
        } else {
            remote_steps.truncate(1 + MAX_FALLBACKS);
            remote_steps
        };
        if let Some(fb) = fallback {
            if let Some(existing) = steps.iter_mut().find(|s| s.runtime_id == fb.runtime_id && s.model == fb.model) {
                existing.fallback_profile = true;
            } else {
                steps.push(fb);
            }
        }
        let escalation_reason = if steps.first().is_some_and(|s| s.remote) {
            let local_excluded: Vec<String> =
                decision.excluded.iter().filter(|e| !e.remote).take(3).map(|e| format!("{}: {}", e.runtime_name, e.reason)).collect();
            if local_excluded.is_empty() {
                None
            } else {
                Some(format!("nessun runtime locale utilizzabile ({})", local_excluded.join("; ")))
            }
        } else {
            None
        };
        (!steps.is_empty()).then_some(Self { decision, steps, block_count: None, escalation_reason })
    }

    pub fn with_block_count(mut self, block_count: Option<u32>) -> Self {
        self.block_count = block_count;
        self
    }
}

/// The wording of a switch, for the run note: «llama-server non è partito: uso il motore interno».
pub fn fallback_note(from: &str, kind: FailureKind, to: &str) -> String {
    let what = match kind {
        FailureKind::Start => "non è partito",
        FailureKind::Health => "non ha risposto in tempo",
        FailureKind::Memory => "non ha abbastanza memoria",
        FailureKind::Missing => "non è disponibile",
        FailureKind::Format => "non legge questo modello",
        FailureKind::ContextOverflow => "ha superato il limite di contesto",
        FailureKind::UnsupportedCapability => "non supporta questa capacità",
        FailureKind::Other => "non ha funzionato",
    };
    format!("{from} {what}: uso {to}")
}

impl crate::Engine {
    /// The model as the router needs it, from the models known now.
    pub(crate) fn model_spec(&self, id: &str) -> ModelSpec {
        let local = self.live_local_models();
        match local.iter().find(|m| m.id == id) {
            Some(m) => {
                let gguf = if m.format == "gguf" {
                    m.path.as_deref().and_then(|p| aiw_models::gguf_info_cached(std::path::Path::new(p)))
                } else {
                    None
                };
                let kv = gguf.as_ref().and_then(|i| i.kv_cache_bytes(1024)).map(|b| b / 1024);
                let block_count = gguf.as_ref().and_then(|i| i.block_count());
                ModelSpec::from_local(m, kv, block_count)
            }
            None => {
                let size_bytes = self.0.runtimes.info("ollama").ok().and_then(|r| r.loaded_model_sizes.get(id).copied()).unwrap_or(0);
                ModelSpec { id: id.into(), size_bytes, ..Default::default() }
            }
        }
    }

    /// Effective hybrid routing policy for this workspace (`defaults → global → device → workspace`).
    pub fn routing_mode(&self) -> RoutingMode {
        self.0.config.get_str("routing.mode").as_deref().map(RoutingMode::parse).unwrap_or_default()
    }

    /// Effective hybrid routing policy for a session. A per-chat override can only tighten the
    /// effective mode (global, then workspace): it never loosens `local_only`.
    pub fn routing_mode_for_session(&self, session_id: Option<&str>) -> RoutingMode {
        let effective = self.routing_mode();
        let session = session_id.and_then(|id| self.session_routing_mode(id)).and_then(|s| RoutingMode::parse_strict(&s));
        session.map(|s| s.min(effective)).unwrap_or(effective)
    }

    /// Unified session routing and cloud-egress policy resolved once from `routing_mode_for_session`
    /// and `privacy.allow_cloud_models`.
    pub fn session_routing_policy(&self, session_id: Option<&str>) -> SessionRoutingPolicy {
        SessionRoutingPolicy { mode: self.routing_mode_for_session(session_id), allow_cloud_models: self.allow_cloud_models() }
    }

    /// The ranked runtimes for `model` on this device (`GET /api/route`).
    pub fn route(&self, model: &str, context: Option<u32>, allow_remote: bool) -> RouteDecision {
        let spec = self.model_spec(model);
        self.route_spec(&spec, context, allow_remote, None, false)
    }

    /// Whether remote cloud runtimes (`kind == "remote"`) are allowed by `privacy.allow_cloud_models`.
    pub(crate) fn allow_cloud_models(&self) -> bool {
        self.0.config.get("privacy.allow_cloud_models").and_then(|v| v.as_bool()).unwrap_or(true)
    }

    /// True when `runtime_id` sends prompts off the local device (a `remote` runtime without a
    /// loopback endpoint, or a `sidecar` targeting a non-loopback endpoint).
    pub(crate) fn is_remote_runtime(&self, runtime_id: &str) -> bool {
        self.0.runtimes.is_external_runtime(runtime_id)
    }

    /// Clear localized error returned when `privacy.allow_cloud_models` or `routing.mode = "local_only"` blocks a remote runtime.
    pub(crate) fn cloud_egress_blocked_error(&self, runtime_id: &str) -> Error {
        let locale = crate::current_request_locale().unwrap_or_else(|| self.resolve_locale(None));
        let msg = match locale {
            aiw_core::Locale::En => format!(
                "Remote cloud models are blocked (Local only is on): runtime \"{runtime_id}\" would send this conversation off your device. Switch to a local model or allow cloud models in Settings → Privacy and control."
            ),
            aiw_core::Locale::It => format!(
                "I modelli remoti sono bloccati («Solo locale» attivo): il runtime «{runtime_id}» invierebbe la conversazione fuori dal dispositivo. Passa a un modello locale oppure consenti i modelli remoti in Impostazioni → Privacy e controllo."
            ),
        };
        let mut params = serde_json::Map::new();
        params.insert("runtime_id".into(), serde_json::Value::String(runtime_id.to_string()));
        Error::Denied(msg).with_code("cloud_egress_blocked", params)
    }

    /// Clear localized error returned when `routing.mode = "hybrid_ask"` blocks a remote runtime
    /// on a non-interactive endpoint (such as the stateless `/v1/*` gateway or a background run).
    pub(crate) fn remote_confirmation_unavailable_error(&self, runtime_id: &str) -> Error {
        if self.0.config.get_str("ui.language").as_deref() == Some("en") {
            Error::Denied(format!(
                "Remote runtime \"{runtime_id}\" requires interactive confirmation (routing.mode is \"hybrid_ask\"), which is not available on this endpoint."
            ))
        } else {
            Error::Denied(format!(
                "Il runtime remoto «{runtime_id}» richiede una conferma interattiva (routing.mode = \"hybrid_ask\"), non disponibile su questo endpoint."
            ))
        }
    }

    /// Enforces `privacy.allow_cloud_models` and `routing.mode` for `runtime_id`.
    /// Any runtime whose manifest declares `kind == "remote"` is rejected with `Error::Denied`
    /// under `RoutingMode::LocalOnly` (or when cloud models are disabled), and also under
    /// `RoutingMode::HybridAsk` when `interactive_confirm_available` is false.
    pub(crate) fn ensure_runtime_allowed(&self, runtime_id: &str, interactive_confirm_available: bool) -> Result<()> {
        self.ensure_runtime_allowed_with_mode(runtime_id, self.routing_mode(), interactive_confirm_available)
    }

    /// Like [`Engine::ensure_runtime_allowed`], using an explicit effective [`RoutingMode`]
    /// (for example a per-session mode already clamped against workspace/global policy).
    pub(crate) fn ensure_runtime_allowed_with_mode(
        &self,
        runtime_id: &str,
        mode: RoutingMode,
        interactive_confirm_available: bool,
    ) -> Result<()> {
        if !self.is_remote_runtime(runtime_id) {
            return Ok(());
        }
        if !self.allow_cloud_models() || !mode.allows_remote() {
            return Err(self.cloud_egress_blocked_error(runtime_id));
        }
        if mode.requires_confirmation() && !interactive_confirm_available {
            return Err(self.remote_confirmation_unavailable_error(runtime_id));
        }
        Ok(())
    }

    pub(crate) fn route_spec(
        &self,
        spec: &ModelSpec,
        context: Option<u32>,
        allow_remote: bool,
        task: Option<AdviserTask>,
        require_vision: bool,
    ) -> RouteDecision {
        let want = context
            .filter(|c| *c > 0)
            .or_else(|| self.saved_context(&spec.id))
            .unwrap_or(8192)
            .min(spec.native_context.map(|c| c.min(u32::MAX as u64) as u32).unwrap_or(u32::MAX));
        let peers: Vec<RemotePeer> = self.peers().iter().map(RemotePeer::from_device).collect();
        let skips = self.0.route_failures.skips(&spec.id);
        let compiled = aiw_runtimes::embedded_accelerators();
        let allow_remote = allow_remote && self.allow_cloud_models() && self.routing_mode().allows_remote();
        rank(&RouteInput {
            model: spec,
            want_context: want,
            device: &self.device(),
            runtimes: &self.0.runtimes.list(),
            peers: &peers,
            allow_remote,
            task,
            require_vision: require_vision || task == Some(AdviserTask::Vision),
            skips: &skips,
            embedded_accelerators: &compiled,
        })
    }

    fn route_step_for_profile(&self, p: &InferenceProfile, fallback_profile: bool) -> RouteStep {
        let runtime_name = self.0.runtimes.manifest(&p.runtime_id).map(|m| m.name).unwrap_or_else(|_| p.runtime_id.clone());
        let remote = self.is_remote_runtime(&p.runtime_id);
        let supports_vision = self.runtime_supports_vision(&p.runtime_id).unwrap_or(false);
        RouteStep {
            runtime_id: p.runtime_id.clone(),
            runtime_name,
            model: p.model.clone(),
            // The saved load settings belong to the models of this device.
            context: p.params.context.filter(|c| *c > 0).or_else(|| self.saved_context(&p.model).filter(|_| !remote)).unwrap_or(8192),
            gpu_layers: None,
            remote,
            fallback_profile,
            supports_vision,
        }
    }

    fn resolve_fallback_step(&self, profile: &InferenceProfile) -> Result<Option<RouteStep>> {
        let explicit = profile.params.fallback_profile_id.as_deref().map(str::trim).filter(|s| !s.is_empty());
        let target = if let Some(fb_id) = explicit {
            if fb_id == profile.id || crate::adviser::parse_auto_profile(fb_id).is_some() {
                None
            } else {
                self.0.store.get_doc::<InferenceProfile>("profile", fb_id)?.filter(|p| p.runtime_id != "auto")
            }
        } else if profile.runtime_id == "auto" {
            self.cloud_fallback_profile()?.filter(|fb| fb.id != profile.id)
        } else {
            None
        };
        Ok(target.map(|fb| self.route_step_for_profile(&fb, true)))
    }

    /// Resolves a profile whose runtime is `auto`, or builds a fallback plan when an explicit
    /// profile links to a `fallback_profile_id`. Other profiles come back as they are, with no plan.
    pub(crate) fn resolve_runtime(&self, p: InferenceProfile) -> Result<(InferenceProfile, Option<RoutePlan>)> {
        self.resolve_runtime_with_mode(p, self.routing_mode())
    }

    /// Resolves a profile whose runtime is `auto`, using an explicit effective [`RoutingMode`]
    /// (a per-session override already clamped so it cannot loosen `local_only`).
    pub(crate) fn resolve_runtime_with_mode(
        &self,
        p: InferenceProfile,
        mode: RoutingMode,
    ) -> Result<(InferenceProfile, Option<RoutePlan>)> {
        self.resolve_runtime_with_options(p, mode, false)
    }

    /// Like [`Engine::resolve_runtime_with_mode`], additionally taking whether the turn requires
    /// vision support so vision-capable runtimes rank ahead of text-only ones.
    pub(crate) fn resolve_runtime_with_options(
        &self,
        mut p: InferenceProfile,
        mode: RoutingMode,
        require_vision: bool,
    ) -> Result<(InferenceProfile, Option<RoutePlan>)> {
        let allow_cloud = mode.allows_remote() && self.allow_cloud_models();
        let fallback_step = self.resolve_fallback_step(&p)?;
        if p.runtime_id != "auto" {
            let explicit_remote = self.is_remote_runtime(&p.runtime_id);
            if explicit_remote {
                self.ensure_runtime_allowed_with_mode(&p.runtime_id, mode, true)?;
            }
            if explicit_remote && mode.requires_confirmation() {
                let mut primary = self.route_step_for_profile(&p, false);
                primary.remote = true;
                let decision = RouteDecision {
                    model: p.model.clone(),
                    wanted_context: primary.context,
                    candidates: vec![],
                    excluded: vec![],
                    notes: vec![],
                };
                let mut steps = vec![primary];
                if let Some(fb) = fallback_step.filter(|fb| allow_cloud || !(fb.remote || self.is_remote_runtime(&fb.runtime_id))) {
                    if fb.runtime_id != steps[0].runtime_id || fb.model != steps[0].model {
                        steps.push(fb);
                    }
                }
                let reason = Some("profilo remoto scelto esplicitamente".to_string());
                return Ok((p, Some(RoutePlan { decision, steps, block_count: None, escalation_reason: reason })));
            }
            if let Some(fb) = fallback_step.filter(|fb| allow_cloud || !(fb.remote || self.is_remote_runtime(&fb.runtime_id))) {
                let primary = self.route_step_for_profile(&p, false);
                if primary.runtime_id != fb.runtime_id || primary.model != fb.model {
                    let decision = RouteDecision {
                        model: p.model.clone(),
                        wanted_context: primary.context,
                        candidates: vec![],
                        excluded: vec![],
                        notes: vec![],
                    };
                    return Ok((p, Some(RoutePlan { decision, steps: vec![primary, fb], block_count: None, escalation_reason: None })));
                }
            }
            return Ok((p, None));
        }
        if p.model.is_empty() {
            return Err(Error::Invalid(format!(
                "Il profilo \"{}\" ha il runtime automatico ma non un modello: sceglilo in Agenti → Profili.",
                p.name
            )));
        }
        let task = crate::adviser::parse_auto_profile(&p.id);
        let requested_remote = p.params.allow_remote;
        // `local_only` wins over a profile flag: a chat cannot be sent off the device until the mode allows it.
        let allow_remote = mode.allows_remote() && (task.is_some() || p.params.allow_remote);
        p.params.allow_remote = allow_remote;
        let spec = self.model_spec(&p.model);
        let decision = self.route_spec(&spec, p.params.context, allow_remote, task, require_vision || task == Some(AdviserTask::Vision));
        let mut extra = Vec::new();
        // A system model that fails continues on the smallest local model.
        if spec.system_runtime.is_some() {
            if let Some(local) = self.local_fallback_model() {
                // An automatic profile computed its context for the system model, not for this one.
                let ctx = task.and_then(|_| self.saved_context(&local)).or(p.params.context);
                let alt = self.route(&local, ctx, false);
                extra.extend(alt.candidates.iter().take(1).map(|c| RouteStep {
                    runtime_id: c.runtime_id.clone(),
                    runtime_name: c.runtime_name.clone(),
                    model: local.clone(),
                    context: c.context,
                    gpu_layers: c.gpu_layers,
                    remote: false,
                    fallback_profile: false,
                    supports_vision: self.runtime_supports_vision(&c.runtime_id).unwrap_or(false),
                }));
            }
        }
        let fallback_step = fallback_step.filter(|fb| allow_cloud || !(fb.remote || self.is_remote_runtime(&fb.runtime_id)));
        let Some(mut plan) = RoutePlan::from_decision_with_fallback(decision.clone(), &p.model, extra, fallback_step)
            .map(|pl| pl.with_block_count(spec.block_count))
        else {
            if !allow_cloud && requested_remote {
                if let Some(blocked) = decision.excluded.iter().find(|e| self.is_remote_runtime(&e.runtime_id)) {
                    return Err(self.cloud_egress_blocked_error(&blocked.runtime_id));
                }
            }
            let why = decision.excluded.iter().take(4).map(|e| format!("{}: {}", e.runtime_name, e.reason)).collect::<Vec<_>>().join("; ");
            return Err(Error::Conflict(format!(
                "Nessun runtime può eseguire «{}» su questo dispositivo{}",
                p.model,
                if why.is_empty() { ".".to_string() } else { format!(": {why}.") }
            )));
        };
        for step in &mut plan.steps {
            step.supports_vision = self.runtime_supports_vision(&step.runtime_id).unwrap_or(false);
        }
        if plan.steps[0].remote && plan.escalation_reason.is_none() {
            plan.escalation_reason = Some(match task {
                Some(AdviserTask::Vision) => "nessun modello locale installato supporta le immagini; escalation al modello remoto".into(),
                Some(t) => format!("nessun modello locale adatto per {} su questo dispositivo; escalation al modello remoto", t.as_str()),
                None => "nessun runtime locale disponibile; escalation al modello remoto".into(),
            });
        }
        let first = &plan.steps[0];
        if !allow_cloud && (first.remote || self.is_remote_runtime(&first.runtime_id)) {
            return Err(self.cloud_egress_blocked_error(&first.runtime_id));
        }
        p.runtime_id = first.runtime_id.clone();
        p.model = first.model.clone();
        p.params.context = Some(first.context);
        Ok((p, Some(plan)))
    }
}

/// Run event that says which runtime the router chose (and, later, when it moved on).
pub const RUNTIME_EVENT: &str = "aiw.runtime";

/// Run event carrying count-only cloud privacy telemetry (masked PII, redacted secrets, image counts).
pub const PRIVACY_EVENT: &str = "aiw.privacy";

/// Payload of [`RUNTIME_EVENT`]. `switch`: the note of a fallback (`from`, `to`, `note`).
pub fn runtime_event(plan: &RoutePlan, switch: Option<(&RouteStep, &str, &str)>) -> serde_json::Value {
    use serde_json::json;
    let (step, note, from) = match switch {
        Some((to, note, from)) => (to, Some(note), Some(from)),
        None => (&plan.steps[0], None, None),
    };
    let reason = plan.decision.candidates.iter().find(|c| c.runtime_id == step.runtime_id).map(|c| c.reason.clone()).unwrap_or_default();
    let escalation_reason = if step.remote {
        note.map(str::to_string).or_else(|| plan.escalation_reason.clone()).or_else(|| (!reason.is_empty()).then(|| reason.clone()))
    } else {
        None
    };
    json!({
        "requested": "auto",
        "runtime": step.runtime_id,
        "name": step.runtime_name,
        "model": step.model,
        "context": step.context,
        "gpu_layers": step.gpu_layers,
        "remote": step.remote,
        "escalated": step.remote,
        "escalation_reason": escalation_reason,
        "reason": reason,
        "alternatives": plan.decision.candidates.iter().filter(|c| c.runtime_id != step.runtime_id)
            .map(|c| json!({"runtime": c.runtime_id, "name": c.runtime_name, "reason": c.reason})).collect::<Vec<_>>(),
        "excluded": plan.decision.excluded.iter().map(|e| {
            let mut obj = json!({"runtime": e.runtime_id, "name": e.runtime_name, "reason": e.reason});
            if let Some(code) = &e.reason_code {
                obj["reason_code"] = json!(code);
            }
            if let Some(params) = &e.reason_params {
                obj["reason_params"] = params.clone();
            }
            obj
        }).collect::<Vec<_>>(),
        "fallback": note.map(|n| json!({"from": from, "note": n})),
    })
}

type Starter = Box<
    dyn Fn(&RouteStep, u32, Option<i32>, aiw_runtimes::RestartPolicy) -> futures::future::BoxFuture<'static, Result<Arc<dyn ChatBackend>>>
        + Send
        + Sync,
>;
type Notifier = Box<dyn Fn(&RouteStep, &str, &str) + Send + Sync>;
type RemoteConfirmer = Box<dyn Fn(&RouteStep, &str) -> futures::future::BoxFuture<'static, Result<()>> + Send + Sync>;

/// What the start of a plan needs from the outside, so that it can be scripted in tests.
pub(crate) struct RouteEnv {
    /// Starts `runtime` for `model` with the context and GPU offload given (the runtime registry, in the engine).
    pub starter: Starter,
    pub memory: Arc<FailureMemory>,
    /// Tells the person (run event): the step now used, who failed, and the note.
    pub notify: Notifier,
    /// Optional confirmation gate before invoking a remote step (`routing.mode == "hybrid_ask"`).
    pub confirm_remote: Option<RemoteConfirmer>,
}

fn in_place_oom_note(runtime_name: &str, gpu_retry: bool, ctx_retry: bool, gpu_layers: Option<i32>, ctx: u32) -> String {
    match (gpu_retry, ctx_retry, gpu_layers) {
        (true, true, Some(0)) => {
            format!("{runtime_name} non ha abbastanza memoria: uso solo CPU e contesto {ctx}")
        }
        (true, true, Some(g)) => {
            format!("{runtime_name} non ha abbastanza memoria: uso {g} layer GPU e contesto {ctx}")
        }
        (true, false, Some(0)) => {
            format!("{runtime_name} non ha abbastanza memoria su GPU: uso solo CPU")
        }
        (true, false, Some(g)) => {
            format!("{runtime_name} non ha abbastanza memoria su GPU: uso {g} layer GPU")
        }
        _ => format!("{runtime_name} non ha abbastanza memoria con il contesto richiesto: uso contesto {ctx}"),
    }
}

/// Starts the first step of `plan`, from `from` on, that works. A step that fails is remembered (so
/// that it is skipped for a while); a memory failure first steps down `gpu_layers` toward zero
/// (CPU-only) and then halves the context before failing over to the next candidate. Returns the
/// index of the step that started, the effective step parameters used, and its backend.
pub(crate) async fn start_chain(
    plan: &RoutePlan,
    from: usize,
    mut failed: Option<(String, FailureKind)>,
    env: &RouteEnv,
) -> Result<(usize, RouteStep, Arc<dyn ChatBackend>)> {
    let mut last = Error::Runtime("nessun runtime disponibile".into());
    for (i, step) in plan.steps.iter().enumerate().skip(from) {
        if step.remote {
            if let Some(confirm) = &env.confirm_remote {
                let reason = match &failed {
                    Some((name, kind)) => fallback_note(name, *kind, &step.runtime_name),
                    None => plan.escalation_reason.clone().unwrap_or_else(|| "escalation al modello remoto".into()),
                };
                confirm(step, &reason).await?;
            }
        }
        let mut ctx = step.context;
        let mut gpu_layers = step.gpu_layers;
        let mut ctx_retry = false;
        let mut gpu_retry = false;
        loop {
            let policy =
                if gpu_retry || ctx_retry { aiw_runtimes::RestartPolicy::OomRecovery } else { aiw_runtimes::RestartPolicy::Normal };
            match (env.starter)(step, ctx, gpu_layers, policy).await {
                Ok(b) => {
                    let effective = RouteStep { context: ctx, gpu_layers, ..step.clone() };
                    if let Some((name, kind)) = failed.take() {
                        (env.notify)(&effective, &name, &fallback_note(&name, kind, &step.runtime_name));
                    } else if gpu_retry || ctx_retry {
                        let note = in_place_oom_note(&step.runtime_name, gpu_retry, ctx_retry, gpu_layers, ctx);
                        (env.notify)(&effective, &step.runtime_name, &note);
                    }
                    return Ok((i, effective, b));
                }
                Err(e) => {
                    let text = e.to_string();
                    let kind = FailureKind::classify(&text);
                    tracing::warn!("runtime {} non è utilizzabile per {}: {text}", step.runtime_id, step.model);
                    if kind.is_load_error() {
                        env.memory.record(&step.runtime_id, &step.model, kind, Some(ctx), gpu_layers, &text);
                    }
                    if kind == FailureKind::Memory {
                        if let Some(next_g) = gpu_layers.and_then(|g| next_gpu_layers(g, plan.block_count)) {
                            gpu_retry = true;
                            gpu_layers = Some(next_g);
                            continue;
                        }
                        if !ctx_retry && ctx / 2 >= MIN_CONTEXT {
                            ctx_retry = true;
                            ctx /= 2;
                            continue;
                        }
                    }
                    if matches!(e, Error::Cancelled) || e.is_denied() {
                        // Not a problem of the runtime: do not hide it behind another one.
                        return Err(e);
                    }
                    failed = Some((step.runtime_name.clone(), if kind == FailureKind::Other { FailureKind::Start } else { kind }));
                    last = e;
                    break;
                }
            }
        }
    }
    Err(last)
}

struct ActiveRouteState {
    step: RouteStep,
    gpu_retry: bool,
    ctx_retry: bool,
}

/// The backend of a run whose runtime was chosen by the router: the first candidate that starts,
/// and, if it fails on the first request with a memory error, steps down `gpu_layers` and halves
/// `context` in place before moving on to the next candidates (up to the remaining steps in the
/// plan, never once the reply has started, and never a remote device unless hybrid routing /
/// profile policy allows it).
pub(crate) async fn build_routed(plan: &RoutePlan, env: Arc<RouteEnv>) -> Result<Arc<dyn ChatBackend>> {
    let (index, active_step, backend) = start_chain(plan, 0, None, &env).await?;
    let cursor = Arc::new(AtomicUsize::new(index));
    let state = Arc::new(Mutex::new(ActiveRouteState { step: active_step, gpu_retry: false, ctx_retry: false }));
    let plan = Arc::new(plan.clone());
    let left = plan.steps.len().saturating_sub(index + 1);
    let resolver: aiw_runtimes::FallbackResolver = {
        let (plan, env) = (plan.clone(), env.clone());
        Arc::new(move |attempt| {
            let (plan, env, cursor, state) = (plan.clone(), env.clone(), cursor.clone(), state.clone());
            Box::pin(async move {
                let kind = FailureKind::classify(&attempt.error);
                let cap_or_ctx = matches!(kind, FailureKind::ContextOverflow | FailureKind::UnsupportedCapability)
                    || is_capability_or_context_error(&attempt.error);
                if !kind.should_fallback() && !cap_or_ctx {
                    return None;
                }
                let current = cursor.load(Ordering::SeqCst);
                let (step, mut gpu_retry, mut ctx_retry) = {
                    let g = state.lock().unwrap();
                    (g.step.clone(), g.gpu_retry, g.ctx_retry)
                };
                let capability = kind.allows_profile_fallback() || cap_or_ctx;
                if kind.is_load_error() {
                    env.memory.record(&step.runtime_id, &step.model, kind, Some(step.context), step.gpu_layers, &attempt.error);
                }

                // Handle request-time memory errors in place: step down gpu_layers toward 0
                // (CPU-only) and then halve context down to MIN_CONTEXT before switching runtimes.
                if kind == FailureKind::Memory {
                    let mut ctx = step.context;
                    let mut gpu_layers = step.gpu_layers;
                    loop {
                        if let Some(next_g) = gpu_layers.and_then(|g| next_gpu_layers(g, plan.block_count)) {
                            gpu_retry = true;
                            gpu_layers = Some(next_g);
                        } else if ctx / 2 >= MIN_CONTEXT {
                            ctx_retry = true;
                            ctx /= 2;
                        } else {
                            break;
                        }
                        match (env.starter)(&step, ctx, gpu_layers, aiw_runtimes::RestartPolicy::OomRecovery).await {
                            Ok(backend) => {
                                let effective = RouteStep { context: ctx, gpu_layers, ..step.clone() };
                                {
                                    let mut g = state.lock().unwrap();
                                    g.step = effective.clone();
                                    g.gpu_retry = gpu_retry;
                                    g.ctx_retry = ctx_retry;
                                }
                                let note = in_place_oom_note(&effective.runtime_name, gpu_retry, ctx_retry, gpu_layers, ctx);
                                let env_notify = env.clone();
                                let state_notify = state.clone();
                                let effective_notify = effective.clone();
                                let on_success: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
                                    (env_notify.notify)(&effective_notify, &effective_notify.runtime_name, &note);
                                    let mut g = state_notify.lock().unwrap();
                                    g.gpu_retry = false;
                                    g.ctx_retry = false;
                                });
                                return Some(aiw_runtimes::Fallback {
                                    backend,
                                    model: effective.model,
                                    prefix: None,
                                    in_place: true,
                                    on_success: Some(on_success),
                                });
                            }
                            Err(e) => {
                                let text = e.to_string();
                                let start_kind = FailureKind::classify(&text);
                                tracing::warn!("runtime {} non è utilizzabile per {}: {text}", step.runtime_id, step.model);
                                if start_kind.is_load_error() {
                                    env.memory.record(&step.runtime_id, &step.model, start_kind, Some(ctx), gpu_layers, &text);
                                }
                                if matches!(e, Error::Cancelled) || e.is_denied() {
                                    return None;
                                }
                                if start_kind == FailureKind::Memory {
                                    continue;
                                }
                                break;
                            }
                        }
                    }
                }

                // A missing capability (vision, tools) is usually a property of the model, so
                // another local runtime of the same model is skipped. However, if the current local
                // runtime itself does not declare `"vision"` (e.g. `llama-embedded` rejecting image
                // parts), try a subsequent sibling local runtime that declares `"vision"` before
                // jumping to `fallback_profile` or a `remote` step. A context overflow is never a
                // model-only limit: the next local candidate may have a larger window and must be
                // tried before any cloud step.
                let next_from = if !step.remote && matches!(kind, FailureKind::UnsupportedCapability) {
                    let runtime_vision_fallback = if !step.supports_vision && is_vision_capability_error(&attempt.error) {
                        plan.steps.iter().enumerate().skip(current + 1).find(|(_, s)| !s.remote && !s.fallback_profile && s.supports_vision)
                    } else {
                        None
                    };
                    runtime_vision_fallback
                        .or_else(|| plan.steps.iter().enumerate().skip(current + 1).find(|(_, s)| s.fallback_profile))
                        .or_else(|| plan.steps.iter().enumerate().skip(current + 1).find(|(_, s)| s.remote))
                        .map(|(i, _)| i)?
                } else if kind.should_fallback() || capability {
                    current + 1
                } else {
                    return None;
                };
                if next_from >= plan.steps.len() {
                    return None;
                }
                let (i, next_step, backend) = start_chain(&plan, next_from, Some((step.runtime_name.clone(), kind)), &env).await.ok()?;
                cursor.store(i, Ordering::SeqCst);
                *state.lock().unwrap() = ActiveRouteState { step: next_step, gpu_retry: false, ctx_retry: false };
                Some(aiw_runtimes::Fallback {
                    backend,
                    model: plan.steps[i].model.clone(),
                    prefix: None,
                    in_place: false,
                    on_success: None,
                })
            })
        })
    };
    Ok(Arc::new(
        aiw_runtimes::FallbackBackend::new(backend, resolver).with_max_fallbacks(left).with_max_in_place_retries(MAX_IN_PLACE_RETRIES),
    ))
}

impl crate::Engine {
    /// The per-run web search choice actually applied: `on`, `auto`, and `None` all coerce to `off`
    /// when the session routes «Solo locale», cloud models are blocked, or workspace privacy is `strict`
    /// (web search sends the query off the device). `on` never grants the tool by itself either: the
    /// agent must already list `web_search`.
    pub(crate) fn effective_web_search(
        &self,
        session_id: Option<&str>,
        requested: Option<aiw_core::api::WebSearchMode>,
    ) -> Option<aiw_core::api::WebSearchMode> {
        use aiw_core::api::WebSearchMode;
        if requested == Some(WebSearchMode::Off) {
            return Some(WebSearchMode::Off);
        }
        let strict = self.privacy_defaults().mode == aiw_runtimes::PrivacyMode::Strict;
        if strict || !self.allow_cloud_models() || self.routing_mode_for_session(session_id) == RoutingMode::LocalOnly {
            return Some(WebSearchMode::Off);
        }
        requested
    }

    /// Layered workspace/global cloud privacy defaults (`privacy.cloud_masking_mode`, `privacy.cloud_image_policy`).
    pub(crate) fn privacy_defaults(&self) -> aiw_runtimes::PrivacyDefaults {
        let mode = self
            .0
            .config
            .get("privacy.cloud_masking_mode")
            .and_then(|v| v.as_str().and_then(aiw_runtimes::PrivacyMode::parse))
            .unwrap_or(aiw_runtimes::PrivacyMode::Mask);
        let image_policy = self
            .0
            .config
            .get("privacy.cloud_image_policy")
            .and_then(|v| v.as_str().and_then(aiw_runtimes::ImagePolicy::parse))
            .unwrap_or(aiw_runtimes::ImagePolicy::Ask);
        aiw_runtimes::PrivacyDefaults { mode, image_policy }
    }

    /// Builds per-run privacy hooks that emit structured `aiw.privacy` telemetry events and, under
    /// `image_policy == "ask"`, pause for one-click user confirmation (`cloud_image_consent`) before
    /// sending attached images to a non-loopback endpoint.
    pub(crate) fn privacy_hooks(
        &self,
        run_id: &str,
        session_id: Option<String>,
        deny_approvals: bool,
        approval_timeout: Option<Duration>,
    ) -> aiw_runtimes::PrivacyHooks {
        let engine_ev = self.clone();
        let rid_ev = run_id.to_string();
        let event_sink: aiw_runtimes::PrivacyEventSink = Arc::new(move |ev: aiw_runtimes::PrivacyEvent| {
            let value = serde_json::to_value(ev).unwrap_or(serde_json::Value::Null);
            engine_ev.emit(&rid_ev, aiw_core::events::AgEvent::Custom { name: PRIVACY_EVENT.into(), value });
        });

        let engine_img = self.clone();
        let rid_img = run_id.to_string();
        let image_consent: aiw_runtimes::ImageConsentHandler = Arc::new(move |consent_req: aiw_runtimes::ImageConsentRequest| {
            let (engine, rid, session_id) = (engine_img.clone(), rid_img.clone(), session_id.clone());
            Box::pin(async move {
                if deny_approvals {
                    return Ok(std::collections::HashMap::new());
                }
                let cancel = engine.run_cancel_token(&rid);
                let _gate_guard = if let Some(sid) = session_id.as_deref() {
                    let gate = engine.session_approval_gate(sid, "cloud_image_consent");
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
                if cancel.as_ref().is_some_and(tokio_util::sync::CancellationToken::is_cancelled) {
                    return Err(Error::Cancelled);
                }
                if let Some(sid) = session_id.as_deref() {
                    if engine.session_allow(sid).lock().unwrap().contains("cloud_image_consent") {
                        let decisions = consent_req.image_fingerprints.into_iter().map(|fp| (fp, true)).collect();
                        return Ok(decisions);
                    }
                }
                let cache_scope = session_id.clone().unwrap_or_else(|| rid.clone());
                let cache = engine.session_image_consent(&cache_scope);
                let mut decisions = std::collections::HashMap::with_capacity(consent_req.image_fingerprints.len());
                let mut undecided = Vec::new();
                {
                    let guard = cache.lock().unwrap();
                    for fp in &consent_req.image_fingerprints {
                        if let Some(allowed) = guard.get(&consent_req.runtime_id, fp) {
                            decisions.insert(fp.clone(), allowed);
                        } else if !undecided.contains(fp) {
                            undecided.push(fp.clone());
                        }
                    }
                }
                if undecided.is_empty() {
                    return Ok(decisions);
                }

                let undecided_count = undecided.len();
                let runtime_name =
                    engine.0.runtimes.manifest(&consent_req.runtime_id).map(|m| m.name).unwrap_or_else(|_| consent_req.runtime_id.clone());
                let req = ApprovalRequest {
                    id: new_id("apr"),
                    run_id: rid.clone(),
                    tool: "cloud_image_consent".into(),
                    args: serde_json::json!({
                        "runtime": consent_req.runtime_id,
                        "runtime_name": runtime_name,
                        "model": consent_req.model,
                        "image_count": undecided_count,
                    }),
                    reason: if undecided_count == 1 {
                        format!(
                            "1 immagine allegata trattenuta dalla policy privacy cloud prima dell'invio a {} ({})",
                            consent_req.runtime_id, consent_req.model
                        )
                    } else {
                        format!(
                            "{} immagini allegate trattenute dalla policy privacy cloud prima dell'invio a {} ({})",
                            undecided_count, consent_req.runtime_id, consent_req.model
                        )
                    },
                    risk: "medium".into(),
                };
                let req_id = req.id.clone();
                engine.emit(&rid, aiw_core::events::AgEvent::approval_request(&req));
                let outcome = engine.wait_approval_outcome(req, session_id, approval_timeout.or_else(|| engine.approval_timeout())).await;
                let allowed = outcome == ApprovalOutcome::Allowed;
                engine.emit(&rid, aiw_core::events::AgEvent::approval_resolved(&req_id, allowed));
                if !allowed && cancel.as_ref().is_some_and(tokio_util::sync::CancellationToken::is_cancelled) {
                    return Err(Error::Cancelled);
                }
                for fp in &undecided {
                    decisions.insert(fp.clone(), allowed);
                }
                if outcome != ApprovalOutcome::TimedOut {
                    let mut guard = cache.lock().unwrap();
                    for fp in undecided {
                        guard.insert(consent_req.runtime_id.clone(), fp, allowed);
                    }
                }
                Ok(decisions)
            })
        });

        aiw_runtimes::PrivacyHooks { event_sink: Some(event_sink), image_consent: Some(image_consent) }
    }

    /// The backend of a run on `auto`, with the real runtime registry (see [`build_routed`]).
    pub(crate) async fn routed_backend(
        &self,
        plan: &RoutePlan,
        params: &aiw_core::api::InferenceParams,
        run_id: &str,
        session_id: Option<String>,
        deny_approvals: bool,
        approval_timeout: Option<Duration>,
    ) -> Result<Arc<dyn ChatBackend>> {
        let adapters = params.adapters.clone();
        let profile_load = aiw_runtimes::LoadOverrides::from_inference_params(params);
        let engine = self.clone();
        let hooks = self.privacy_hooks(run_id, session_id.clone(), deny_approvals, approval_timeout);
        let starter = {
            let engine = engine.clone();
            let session_for_starter = session_id.clone();
            let hooks = hooks.clone();
            let profile_load = profile_load.clone();
            Box::new(
                move |step: &RouteStep,
                      ctx: u32,
                      gpu_layers: Option<i32>,
                      policy: aiw_runtimes::RestartPolicy|
                      -> futures::future::BoxFuture<'static, Result<Arc<dyn ChatBackend>>> {
                    let (engine, step, adapters, session_for_starter, hooks, profile_load) =
                        (engine.clone(), step.clone(), adapters.clone(), session_for_starter.clone(), hooks.clone(), profile_load.clone());
                    Box::pin(async move {
                        if step.remote || engine.is_remote_runtime(&step.runtime_id) {
                            let mode = engine.routing_mode_for_session(session_for_starter.as_deref());
                            engine.ensure_runtime_allowed_with_mode(&step.runtime_id, mode, !deny_approvals)?;
                        }
                        let model = (!step.model.is_empty()).then_some(step.model.as_str());
                        let step_adapters = if step.remote || step.fallback_profile { &[][..] } else { &adapters[..] };
                        let mut load =
                            if step.remote || step.fallback_profile { aiw_runtimes::LoadOverrides::default() } else { profile_load };
                        load.ctx_size = Some(ctx);
                        if let Some(routed_gpu) = gpu_layers {
                            // Preserve OOM backoff step-down while honoring any lower explicit profile/model cap.
                            let explicit = load
                                .gpu_layers
                                .or_else(|| model.and_then(|m| engine.model_load_config(m).ok().flatten()).and_then(|c| c.gpu_layers));
                            load.gpu_layers = Some(match explicit {
                                Some(cap) if cap >= 0 => {
                                    if routed_gpu < 0 {
                                        cap
                                    } else {
                                        routed_gpu.min(cap)
                                    }
                                }
                                _ => routed_gpu,
                            });
                            load.cap_gpu_layers = explicit.is_none();
                        }
                        engine
                            .open_backend_with_privacy(
                                &step.runtime_id,
                                model,
                                aiw_runtimes::BackendOptions { load, adapters: step_adapters, hooks, restart_policy: policy },
                            )
                            .await
                    })
                },
            )
        };
        let (plan2, rid) = (plan.clone(), run_id.to_string());
        let notify = {
            let engine = engine.clone();
            Box::new(move |to: &RouteStep, from: &str, note: &str| {
                engine.emit(
                    &rid,
                    aiw_core::events::AgEvent::Custom { name: RUNTIME_EVENT.into(), value: runtime_event(&plan2, Some((to, note, from))) },
                );
                engine.emit(
                    &rid,
                    aiw_core::events::AgEvent::StateSnapshot {
                        snapshot: aiw_core::api::RunState {
                            runtime: Some(to.runtime_id.clone()),
                            model: (!to.model.is_empty()).then(|| to.model.clone()),
                            todos: None,
                            usage: None,
                            shared: None,
                        },
                    },
                );
            })
        };
        let confirm_remote: Option<RemoteConfirmer> = if self.routing_mode_for_session(session_id.as_deref()).requires_confirmation() {
            let engine = engine.clone();
            let rid = run_id.to_string();
            Some(Box::new(move |step: &RouteStep, reason: &str| {
                let (engine, rid, session_id) = (engine.clone(), rid.clone(), session_id.clone());
                let (step, reason) = (step.clone(), reason.to_string());
                Box::pin(async move {
                    // A background run cannot confirm, and a remembered "allow for this chat"
                    // must not skip that refusal.
                    if deny_approvals {
                        return Err(Error::Denied("conferma per l'escalation verso il cloud non disponibile in questo run".into()));
                    }
                    let privacy = engine.0.runtimes.effective_privacy_config(&step.runtime_id);
                    let args = serde_json::json!({
                        "runtime": step.runtime_id,
                        "runtime_name": step.runtime_name,
                        "model": step.model,
                        "reason": reason,
                        "privacy_mode": privacy.mode.as_str(),
                        "image_policy": privacy.image_policy.as_str(),
                    });
                    let prompt_reason =
                        format!("Invio della richiesta al modello remoto «{}» ({}): {}", step.model, step.runtime_name, reason);
                    engine
                        .confirm_cloud_escalation(&rid, session_id, args, prompt_reason, approval_timeout, |id, ev| engine.emit(id, ev))
                        .await
                })
            }))
        } else {
            None
        };
        build_routed(plan, Arc::new(RouteEnv { starter, memory: self.0.route_failures.clone(), notify, confirm_remote })).await
    }
}
