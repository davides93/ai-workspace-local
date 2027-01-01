//! The runtime router: ranking per device class, exclusions with reasons, `auto` resolution, the
//! fallback path with scripted runtimes, and the memory of failures.

use super::router::*;
use super::tests::wait_finished;
use super::*;
use aiw_core::api::{Accelerator, CpuInfo, PeerHardware, RuntimeInfo};
use aiw_runtimes::{ChatDelta, ChatRequest, DeltaStream, RuntimeRegistry, ScriptedBackend};
use std::sync::Mutex;

fn accel(kind: &str, mem: Option<u64>) -> Accelerator {
    Accelerator {
        kind: kind.into(),
        name: kind.into(),
        vendor: None,
        memory_mb: mem,
        memory_used_mb: None,
        memory_free_mb: None,
        driver: None,
        details: None,
    }
}

fn device(os: &str, arch: &str, ram_gb: u64, free_gb: u64, accels: Vec<Accelerator>) -> DeviceProfile {
    DeviceProfile {
        id: "d".into(),
        name: "d".into(),
        os: os.into(),
        os_version: String::new(),
        arch: arch.into(),
        form_factor: "desktop".into(),
        cpu: CpuInfo { brand: "cpu".into(), cores: 8, threads: 16, features: vec![] },
        memory_mb: ram_gb * 1024,
        available_memory_mb: free_gb * 1024,
        accelerators: [vec![accel("cpu", None)], accels].concat(),
        tier: String::new(),
    }
}

fn mac(ram_gb: u64) -> DeviceProfile {
    device("macos", "aarch64", ram_gb, ram_gb * 3 / 4, vec![accel("metal", None)])
}
fn nvidia(os: &str, vram_gb: u64) -> DeviceProfile {
    device(os, "x86_64", 32, 24, vec![accel("cuda", Some(vram_gb * 1024))])
}
fn cpu_only() -> DeviceProfile {
    device("linux", "x86_64", 16, 12, vec![])
}
fn phone() -> DeviceProfile {
    device("android", "aarch64", 8, 4, vec![])
}

/// The real manifests as the registry shows them on `os`/`arch`: every runtime this device can run
/// is "installable" except the ones named in `available` and `running`.
fn fleet(os: &str, arch: &str, available: &[&str], running: &[&str]) -> Vec<RuntimeInfo> {
    let dir = tempfile::tempdir().unwrap();
    let reg = RuntimeRegistry::new(os, None, vec![], dir.path().to_path_buf());
    reg.set_arch(arch);
    reg.list()
        .into_iter()
        .map(|mut r| {
            if r.status != "unsupported" {
                r.status = if running.contains(&r.id.as_str()) {
                    "running"
                } else if available.contains(&r.id.as_str()) {
                    "available"
                } else {
                    "installable"
                }
                .into();
            }
            r
        })
        .collect()
}

fn gguf(gb: f64) -> ModelSpec {
    ModelSpec {
        id: "m".into(),
        format: "gguf".into(),
        size_bytes: (gb * 1024.0 * 1024.0 * 1024.0) as u64,
        // 32 layers, 8 KV heads, 128 dim, f16: 128 KiB per token.
        kv_bytes_per_token: Some(128 * 1024),
        ..Default::default()
    }
}

fn route(model: &ModelSpec, device: &DeviceProfile, runtimes: &[RuntimeInfo], ctx: u32) -> aiw_core::api::RouteDecision {
    rank(&RouteInput {
        model,
        want_context: ctx,
        device,
        runtimes,
        peers: &[],
        allow_remote: false,
        task: None,
        require_vision: false,
        skips: &[],
        embedded_accelerators: &["cpu", "metal"],
    })
}

fn ids(d: &aiw_core::api::RouteDecision) -> Vec<&str> {
    d.candidates.iter().map(|c| c.runtime_id.as_str()).collect()
}

fn why<'a>(d: &'a aiw_core::api::RouteDecision, id: &str) -> &'a str {
    &d.excluded.iter().find(|e| e.runtime_id == id).unwrap_or_else(|| panic!("{id} is not excluded: {:?}", d.excluded)).reason
}

const ALL_GGUF: &[&str] = &["llama-server", "ollama", "lmstudio", "mistralrs", "koboldcpp", "llamafile", "localai", "nexa", "lemonade"];

#[test]
fn apple_silicon_prefers_the_built_in_engine_on_metal_then_the_servers() {
    let d = mac(16);
    let rts = fleet("macos", "aarch64", ALL_GGUF, &["llama-embedded"]);
    let r = route(&gguf(4.9), &d, &rts, 8192);
    assert_eq!(&ids(&r)[..3], ["llama-embedded", "llama-server", "ollama"], "{:?}", ids(&r));
    let first = &r.candidates[0];
    assert_eq!((first.accelerator.as_str(), first.offload.as_str(), first.context, first.rank), ("metal", "all", 8192, 1));
    assert!(first.ready && first.reason.contains("Metal") && first.reason.contains("integrato nell'app"), "{}", first.reason);
    assert!(
        r.candidates[1].reason.contains("AIW lo avvia") && r.candidates[1].reason.contains("alternativa"),
        "{}",
        r.candidates[1].reason
    );
    // Everything that reads GGUF is either ranked or excluded with a reason; the rest is only counted.
    assert!(!why(&r, "vllm").is_empty());
    assert!(r.notes.iter().any(|n| n.contains("non leggono il formato gguf")), "{:?}", r.notes);
}

#[test]
fn apple_silicon_runs_mlx_repositories_on_mlx_lm() {
    let mlx =
        ModelSpec { id: "q".into(), format: "mlx".into(), size_bytes: 2 << 30, kv_bytes_per_token: Some(100_000), ..Default::default() };
    let rts = fleet("macos", "aarch64", &["mlx-lm", "lmstudio"], &[]);
    let r = route(&mlx, &mac(16), &rts, 8192);
    assert_eq!(ids(&r)[..2], ["mlx-lm", "lmstudio"]);
    assert_eq!(why(&r, "mlx-swift"), "non ancora implementato in questa versione");
    // An Intel Mac has no MLX at all: the runtime is not even a candidate to exclude.
    let intel = fleet("macos", "x86_64", &["mlx-lm"], &[]);
    let r = route(&mlx, &device("macos", "x86_64", 16, 12, vec![accel("metal", Some(2048))]), &intel, 8192);
    assert!(!ids(&r).contains(&"mlx-lm"));
    assert!(why(&r, "mlx-lm").contains("non supportato"), "{}", why(&r, "mlx-lm"));
}

#[test]
fn nvidia_prefers_llama_server_on_cuda_and_puts_vllm_last_for_gguf() {
    for os in ["linux", "windows"] {
        let rts = fleet(os, "x86_64", ALL_GGUF, &[]);
        let r = route(&gguf(4.9), &nvidia(os, 12), &rts, 8192);
        assert_eq!(r.candidates[0].runtime_id, "llama-server", "{os}");
        assert_eq!((r.candidates[0].accelerator.as_str(), r.candidates[0].offload.as_str()), ("cuda", "all"), "{os}");
        assert_eq!(r.candidates[0].gpu_layers, Some(-1));
        // The built-in engine of this build has no CUDA: not ranked as a GPU engine (and not available here at all).
        assert!(why(&r, "llama-embedded").contains("plugin nativo"));
    }
    // Linux also has vLLM, with a lower priority for GGUF; safetensors is its home.
    let rts = fleet("linux", "x86_64", &["llama-server", "vllm", "sglang", "mistralrs", "trtllm"], &[]);
    let r = route(&gguf(4.9), &nvidia("linux", 12), &rts, 8192);
    assert_eq!(ids(&r), ["llama-server", "mistralrs", "vllm"]);
    let st = ModelSpec {
        id: "s".into(),
        format: "safetensors".into(),
        size_bytes: 6 << 30,
        kv_bytes_per_token: Some(131072),
        ..Default::default()
    };
    let r = route(&st, &nvidia("linux", 24), &rts, 8192);
    assert_eq!(ids(&r)[..2], ["vllm", "sglang"]);
    // Windows has neither vLLM nor SGLang.
    let r = route(&st, &nvidia("windows", 24), &fleet("windows", "x86_64", &["trtllm", "mistralrs"], &[]), 8192);
    assert!(!ids(&r).contains(&"vllm"));
}

#[test]
fn cpu_only_machines_run_everything_on_the_cpu() {
    let rts = fleet("linux", "x86_64", ALL_GGUF, &[]);
    let r = route(&gguf(2.5), &cpu_only(), &rts, 8192);
    assert_eq!(&ids(&r)[..3], ["llama-server", "ollama", "lmstudio"]);
    assert!(r.candidates.iter().all(|c| c.accelerator == "cpu" && c.offload == "none"), "{:?}", r.candidates);
    assert_eq!(r.candidates[0].gpu_layers, Some(0));
    // A runtime that needs a GPU says so.
    let r = route(
        &ModelSpec { id: "t".into(), format: "exl2".into(), size_bytes: 3 << 30, ..Default::default() },
        &cpu_only(),
        &fleet("linux", "x86_64", &["tabbyapi"], &[]),
        4096,
    );
    assert!(why(&r, "tabbyapi").contains("serve CUDA"), "{}", why(&r, "tabbyapi"));
}

#[test]
fn a_phone_has_only_the_built_in_engine() {
    let rts = fleet("android", "aarch64", &[], &["llama-embedded"]);
    let r = route(&gguf(1.0), &phone(), &rts, 4096);
    assert_eq!(ids(&r), ["llama-embedded"]);
    assert_eq!(r.candidates[0].accelerator, "cpu");
    // The sidecars do not exist there: they are not offered, and say why when listed.
    assert!(r.excluded.iter().all(|e| e.runtime_id != "llama-server") || why(&r, "llama-server").contains("non supportato"));
}

#[test]
fn system_models_are_served_by_their_platform_runtime_only() {
    let sys =
        ModelSpec { id: "apple-fm-system".into(), format: "system".into(), system_runtime: Some("apple-fm".into()), ..Default::default() };
    let rts = fleet("macos", "aarch64", ALL_GGUF, &["apple-fm", "llama-embedded"]);
    let r = route(&sys, &mac(16), &rts, 4096);
    assert_eq!(ids(&r), ["apple-fm"]);
    assert_eq!(r.candidates[0].need_mb, 0);
    assert!(r.notes.is_empty(), "no KV estimate for a system model: {:?}", r.notes);
    // Not available (no native plugin registered): excluded with the reason.
    let r = route(&sys, &mac(16), &fleet("macos", "aarch64", &[], &[]), 4096);
    assert!(r.candidates.is_empty());
    assert!(why(&r, "apple-fm").contains("plugin nativo"));
}

#[test]
fn exclusions_say_why() {
    let rts = fleet("linux", "x86_64", &["llama-server"], &[]);
    let r = route(&gguf(4.9), &cpu_only(), &rts, 8192);
    assert!(why(&r, "ollama").starts_with("non installato"), "{}", why(&r, "ollama"));
    assert!(why(&r, "llama-embedded").contains("plugin nativo"));
    let mut rts = rts;
    rts.iter_mut().find(|x| x.id == "ollama").unwrap().status = "stopped".into();
    rts.iter_mut().find(|x| x.id == "lmstudio").unwrap().status = "error".into();
    rts.iter_mut().find(|x| x.id == "lmstudio").unwrap().status_detail = Some("si è chiuso".into());
    let r = route(&gguf(4.9), &cpu_only(), &rts, 8192);
    assert_eq!(why(&r, "ollama"), "non raggiungibile");
    assert_eq!(why(&r, "lmstudio"), "si è chiuso");
    // Remote runtimes need the profile's consent.
    assert!(why(&r, "aiw-peer").contains("il profilo non lo consente"));
}

#[test]
fn memory_decides_the_context_the_offload_and_the_exclusion() {
    let rts = fleet("linux", "x86_64", &["llama-server"], &[]);
    // 8 GB free, a 4.9 GB model: weights ~6.1 GB + KV. 32768 tokens of KV is 4 GB: halved until it fits.
    let d = device("linux", "x86_64", 16, 8, vec![]);
    let r = route(&gguf(4.9), &d, &rts, 32768);
    let c = &r.candidates[0];
    assert!(c.context < 32768 && c.context >= 2048, "{}", c.context);
    assert!(c.need_mb <= 8 * 1024, "{}", c.need_mb);
    assert!(c.reason.contains("contesto ridotto da 32768"), "{}", c.reason);
    assert!(!c.kv_estimated);
    // Too big even at 2048: excluded, with the numbers.
    let tiny = device("linux", "x86_64", 4, 3, vec![]);
    let r = route(&gguf(8.0), &tiny, &rts, 8192);
    assert!(r.candidates.is_empty());
    assert!(why(&r, "llama-server").starts_with("memoria insufficiente: servono ~"), "{}", why(&r, "llama-server"));
    // GPU too small for the whole model: split between GPU and RAM.
    // Without block_count, split placement falls back to safe 0 layers instead of unbounded 999.
    let r = route(&gguf(10.0), &nvidia("linux", 8), &rts, 4096);
    assert_eq!((r.candidates[0].offload.as_str(), r.candidates[0].gpu_layers), ("partial", Some(0)));
    // With block_count present, split placement computes a positive bounded layer count (< block_count).
    let mut with_blocks = gguf(10.0);
    with_blocks.block_count = Some(32);
    let r = route(&with_blocks, &nvidia("linux", 8), &rts, 4096);
    let split_layers = r.candidates[0].gpu_layers.expect("split placement computes concrete gpu_layers");
    assert_eq!(r.candidates[0].offload, "partial");
    assert!(split_layers > 0 && split_layers < 32, "expected 0 < gpu_layers < 32, got {split_layers}");
    // A GPU that holds it all is better than a context at full size on the CPU.
    let r = route(&gguf(4.0), &nvidia("linux", 8), &rts, 8192);
    assert_eq!(r.candidates[0].offload, "all");
    // KV unknown: estimated and said so.
    let mut unknown = gguf(4.0);
    unknown.kv_bytes_per_token = None;
    let r = route(&unknown, &nvidia("linux", 8), &rts, 8192);
    assert!(r.candidates[0].kv_estimated && r.notes.iter().any(|n| n.contains("stima approssimata")));
}

#[test]
fn a_runtime_that_already_serves_the_model_is_not_asked_for_more_memory() {
    let mut rts = fleet("linux", "x86_64", &[], &["ollama"]);
    rts.iter_mut().find(|x| x.id == "ollama").unwrap().loaded_models = vec!["m".into()];
    // The model would not fit in the 3 GB that are free, but it is already loaded.
    let r = route(&gguf(8.0), &device("linux", "x86_64", 16, 3, vec![]), &rts, 8192);
    assert_eq!(ids(&r), ["ollama"]);
    assert!(r.candidates[0].reason.contains("ha già il modello in memoria"));
    // A name nobody has on disk (an Ollama tag) is routed only to the server that lists it.
    let tag = ModelSpec { id: "qwen3:4b".into(), ..Default::default() };
    let mut rts = fleet("linux", "x86_64", &["llama-server"], &["ollama"]);
    rts.iter_mut().find(|x| x.id == "ollama").unwrap().loaded_models = vec!["qwen3:4b".into()];
    assert_eq!(ids(&route(&tag, &cpu_only(), &rts, 8192)), ["ollama"]);
}

#[test]
fn remote_candidates_come_last_and_only_when_allowed() {
    let mut rts = fleet("linux", "x86_64", &["llama-server"], &["aiw-peer", "remote-openai"]);
    rts.iter_mut().find(|r| r.id == "remote-openai").unwrap().settings.insert("default_model".into(), json!("gpt-4o-mini"));
    let peers = [
        RemotePeer { name: "Mac studio".into(), memory_mb: 96 * 1024, vram_mb: 0, unified: true, known: true, models: vec![] },
        RemotePeer { name: "Telefono".into(), memory_mb: 0, vram_mb: 0, unified: false, known: false, models: vec!["altro".into()] },
    ];
    let spec = gguf(40.0);
    let cpu = cpu_only();
    let input = |allow| RouteInput {
        model: &spec,
        want_context: 8192,
        device: &cpu,
        runtimes: &rts,
        peers: &peers,
        allow_remote: allow,
        task: None,
        require_vision: false,
        skips: &[],
        embedded_accelerators: &["cpu"],
    };
    let off = rank(&input(false));
    assert!(off.candidates.is_empty(), "40 GB does not fit this device: {:?}", off.candidates);
    let on = rank(&input(true));
    assert_eq!(ids(&on), ["aiw-peer", "remote-openai"]);
    assert!(on.candidates.iter().all(|c| c.remote));
    assert!(on.candidates[0].reason.contains("Mac studio") && on.candidates[0].reason.contains("KV cache"), "{}", on.candidates[0].reason);
    assert!(on.candidates[1].reason.contains("nessun dato sulla sua memoria"));
    // A local candidate always precedes the remote ones.
    let small = gguf(2.0);
    let r = rank(&RouteInput { model: &small, ..input(true) });
    assert_eq!(ids(&r)[0], "llama-server");
    // A device that is too small for the model is not offered; no data = no estimate, said so.
    let weak = [RemotePeer { name: "Piccolo".into(), memory_mb: 8 * 1024, vram_mb: 0, unified: false, known: true, models: vec![] }];
    let r = rank(&RouteInput { peers: &weak, ..input(true) });
    assert!(why(&r, "aiw-peer").contains("nessun dispositivo accoppiato ha memoria"), "{}", why(&r, "aiw-peer"));
    let unknown = [RemotePeer { name: "Ignoto".into(), memory_mb: 0, vram_mb: 0, unified: false, known: false, models: vec![] }];
    let r = rank(&RouteInput { peers: &unknown, ..input(true) });
    assert!(r.candidates.iter().find(|c| c.runtime_id == "aiw-peer").unwrap().reason.contains("memoria del dispositivo non nota"));
    assert!(
        RemotePeer::from_device(&aiw_core::api::PeerDevice {
            id: "p".into(),
            name: "p".into(),
            os: "macos".into(),
            address: String::new(),
            status: "online".into(),
            shared_runtimes: vec![],
            hardware: Some(PeerHardware {
                arch: "aarch64".into(),
                tier: "l".into(),
                memory_mb: 32768,
                vram_mb: 0,
                accelerators: vec![],
                unified_memory: true
            }),
        })
        .known
    );
}

#[test]
fn route_step_and_runtime_event_preserve_gpu_layers_across_placements() {
    let rts = fleet("linux", "x86_64", &["llama-server"], &[]);
    // Full GPU placement -> Some(-1)
    let full_dec = route(&gguf(4.0), &nvidia("linux", 12), &rts, 8192);
    let full_plan = RoutePlan::from_decision(full_dec, "m", vec![]).unwrap();
    assert_eq!(full_plan.steps[0].gpu_layers, Some(-1));
    assert_eq!(runtime_event(&full_plan, None)["gpu_layers"], json!(-1));
    // Split GPU+RAM placement with block_count -> bounded positive Some(n)
    let mut split_model = gguf(10.0);
    split_model.block_count = Some(32);
    let split_dec = route(&split_model, &nvidia("linux", 8), &rts, 4096);
    let split_plan = RoutePlan::from_decision(split_dec, "m", vec![]).unwrap();
    let n = split_plan.steps[0].gpu_layers.expect("split step carries gpu_layers");
    assert!(n > 0 && n < 32, "expected 0 < gpu_layers < 32, got {n}");
    assert_eq!(runtime_event(&split_plan, None)["gpu_layers"], json!(n));
    // CPU-only placement -> Some(0)
    let cpu_dec = route(&gguf(2.5), &cpu_only(), &rts, 8192);
    let cpu_plan = RoutePlan::from_decision(cpu_dec, "m", vec![]).unwrap();
    assert_eq!(cpu_plan.steps[0].gpu_layers, Some(0));
    assert_eq!(runtime_event(&cpu_plan, None)["gpu_layers"], json!(0));
}

#[test]
fn failed_candidates_are_skipped_and_memory_failures_cap_the_context() {
    let rts = fleet("linux", "x86_64", &["llama-server", "ollama"], &[]);
    let skip = |kind, ctx, gpu_layers| Skip { runtime_id: "llama-server".into(), kind, context: ctx, gpu_layers, detail: "boom".into() };
    let with = |skips: &[Skip]| {
        rank(&RouteInput {
            model: &gguf(2.0),
            want_context: 8192,
            device: &cpu_only(),
            runtimes: &rts,
            peers: &[],
            allow_remote: false,
            task: None,
            require_vision: false,
            skips,
            embedded_accelerators: &["cpu"],
        })
    };
    let r = with(&[skip(FailureKind::Start, None, None)]);
    assert_eq!(ids(&r), ["ollama"]);
    assert_eq!(why(&r, "llama-server"), "ha già fallito da poco con questo modello: boom");
    let r = with(&[skip(FailureKind::Memory, Some(8192), None)]);
    assert_eq!(r.candidates[0].runtime_id, "llama-server");
    assert_eq!(r.candidates[0].context, 4096, "below the context that ran out of memory");
    // Failed at the smallest context already: nothing left to reduce.
    assert_eq!(ids(&with(&[skip(FailureKind::Memory, Some(2048), None)])), ["ollama"]);
    // Memory failure with gpu_layers caps subsequent routes below the failing offload level.
    let mut m32 = gguf(4.0);
    m32.block_count = Some(32);
    let r_gpu = rank(&RouteInput {
        model: &m32,
        want_context: 8192,
        device: &nvidia("linux", 12),
        runtimes: &rts,
        peers: &[],
        allow_remote: false,
        task: None,
        require_vision: false,
        skips: &[skip(FailureKind::Memory, Some(8192), Some(-1))],
        embedded_accelerators: &["cpu"],
    });
    let llama = r_gpu.candidates.iter().find(|c| c.runtime_id == "llama-server").unwrap();
    assert_eq!(llama.offload, "partial");
    assert_eq!(llama.gpu_layers, Some(16), "capped below failing full offload");
    // Memory failure at 1 layer caps subsequent route to CPU-only (0 layers).
    let r_cpu = rank(&RouteInput {
        model: &m32,
        want_context: 8192,
        device: &nvidia("linux", 12),
        runtimes: &rts,
        peers: &[],
        allow_remote: false,
        task: None,
        require_vision: false,
        skips: &[skip(FailureKind::Memory, Some(8192), Some(1))],
        embedded_accelerators: &["cpu"],
    });
    let llama = r_cpu.candidates.iter().find(|c| c.runtime_id == "llama-server").unwrap();
    assert_eq!((llama.offload.as_str(), llama.gpu_layers), ("none", Some(0)));
}

#[test]
fn failures_are_forgotten_after_the_ttl() {
    let mem = FailureMemory::new(Duration::from_secs(60));
    let t0 = Instant::now();
    mem.record_at(t0, "llama-server", "m", FailureKind::Start, None, None, "boom");
    mem.record_at(t0 + Duration::from_secs(30), "ollama", "m", FailureKind::Memory, Some(8192), Some(16), "oom");
    mem.record_at(t0, "ollama", "other", FailureKind::Start, None, None, "x");
    let at = |s| mem.skips_at(t0 + Duration::from_secs(s), "m").into_iter().map(|k| k.runtime_id).collect::<Vec<_>>();
    assert_eq!(at(10), ["llama-server", "ollama"]);
    assert_eq!(at(59), ["llama-server", "ollama"]);
    assert_eq!(at(61), ["ollama"], "the first one expired, the second is 31 seconds old");
    assert!(at(95).is_empty());
    // The same candidate failing again renews the entry instead of piling up.
    mem.record_at(t0 + Duration::from_secs(100), "ollama", "m", FailureKind::Start, None, None, "again");
    assert_eq!(mem.skips_at(t0 + Duration::from_secs(110), "m").len(), 1);
    mem.clear();
    assert!(mem.skips_at(t0, "m").is_empty());
}

#[test]
fn errors_are_classified_by_what_they_say() {
    use FailureKind::*;
    for (text, kind) in [
        ("CUDA error: out of memory", Memory),
        ("failed to allocate buffer", Memory),
        ("llama-server non è pronto dopo 180 s", Health),
        ("llama-server si è chiuso durante l’avvio (exit status: 1)", Start),
        ("impossibile avviare /usr/bin/llama-server: No such file or directory", Missing),
        ("unknown model architecture: 'foo'", Format),
        ("HTTP 400: prompt troppo lungo", ContextOverflow),
        ("request exceeds the available context size", ContextOverflow),
        ("maximum context length exceeded", ContextOverflow),
        ("maximum context length is 8192 tokens", ContextOverflow),
        ("model does not support tools", UnsupportedCapability),
        ("image input is not supported by this model", UnsupportedCapability),
        ("this model does not support vision inputs", UnsupportedCapability),
        ("HTTP 400: richiesta non valida", Other),
    ] {
        assert_eq!(FailureKind::classify(text), kind, "{text}");
    }
    assert!(Memory.is_load_error() && !ContextOverflow.is_load_error() && !UnsupportedCapability.is_load_error() && !Other.is_load_error());
    assert!(
        ContextOverflow.allows_profile_fallback() && UnsupportedCapability.allows_profile_fallback() && !Other.allows_profile_fallback()
    );
    assert!(ContextOverflow.should_fallback() && !ContextOverflow.is_load_error());
    assert!(UnsupportedCapability.should_fallback() && !UnsupportedCapability.is_load_error());
    assert!(!Other.should_fallback());
}

// ----------------------------------------------------------------------------- the start chain

fn plan(runtimes: &[&str]) -> RoutePlan {
    let d = aiw_core::api::RouteDecision {
        model: "m".into(),
        wanted_context: 8192,
        candidates: runtimes
            .iter()
            .enumerate()
            .map(|(i, r)| aiw_core::api::RouteCandidate {
                rank: i as u32 + 1,
                runtime_id: r.to_string(),
                runtime_name: r.to_string(),
                model: String::new(),
                accelerator: "cpu".into(),
                offload: "none".into(),
                gpu_layers: None,
                context: 8192,
                need_mb: 1000,
                kv_mb: 100,
                kv_estimated: false,
                remote: false,
                ready: true,
                reason: format!("motivo {r}"),
            })
            .collect(),
        excluded: vec![],
        notes: vec![],
    };
    RoutePlan::from_decision(d, "m", vec![]).unwrap()
}

type Script = Arc<Mutex<Vec<(String, u32)>>>;

/// An environment whose runtimes behave as `behaviour` says: `Ok(text)` serves it, `Err(start)` fails to
/// start, `Load(text)` starts and fails on the first request, `Late` produces a token and then fails.
#[derive(Clone)]
enum Behaviour {
    Serves(&'static str),
    FailsToStart(&'static str),
    FailsOnFirstRequest(&'static str),
    FailsAfterAToken,
    /// Out of memory above this context, serves below.
    MemoryAbove(u32),
}

struct Failing(String);
#[async_trait::async_trait]
impl ChatBackend for Failing {
    async fn list_models(&self) -> Result<Vec<String>> {
        Ok(vec![])
    }
    async fn chat(&self, _: ChatRequest, _: CancellationToken) -> Result<DeltaStream> {
        Err(Error::Runtime(self.0.clone()))
    }
}
struct Breaks;
#[async_trait::async_trait]
impl ChatBackend for Breaks {
    async fn list_models(&self) -> Result<Vec<String>> {
        Ok(vec![])
    }
    async fn chat(&self, _: ChatRequest, _: CancellationToken) -> Result<DeltaStream> {
        use futures::StreamExt;
        Ok(futures::stream::iter(vec![Ok(ChatDelta::Text("inizio".into())), Err(Error::Runtime("out of memory".into()))]).boxed())
    }
}

fn scripted(behaviours: Vec<(&'static str, Behaviour)>) -> (Arc<RouteEnv>, Script, Arc<Mutex<Vec<String>>>) {
    let starts: Script = Default::default();
    let notes: Arc<Mutex<Vec<String>>> = Default::default();
    let (s2, n2) = (starts.clone(), notes.clone());
    let env = RouteEnv {
        starter: Box::new(move |step, ctx, _gpu_layers, _policy| {
            s2.lock().unwrap().push((step.runtime_id.clone(), ctx));
            let b = behaviours.iter().find(|(id, _)| *id == step.runtime_id).map(|(_, b)| b.clone()).unwrap();
            Box::pin(async move {
                match b {
                    Behaviour::Serves(t) => Ok(Arc::new(ScriptedBackend::new(vec![ScriptedBackend::text_turn(t)])) as Arc<dyn ChatBackend>),
                    Behaviour::FailsToStart(e) => Err(Error::Runtime(e.into())),
                    Behaviour::FailsOnFirstRequest(e) => Ok(Arc::new(Failing(e.into())) as Arc<dyn ChatBackend>),
                    Behaviour::FailsAfterAToken => Ok(Arc::new(Breaks) as Arc<dyn ChatBackend>),
                    Behaviour::MemoryAbove(limit) if ctx > limit => Err(Error::Runtime("CUDA error: out of memory".into())),
                    Behaviour::MemoryAbove(_) => {
                        Ok(Arc::new(ScriptedBackend::new(vec![ScriptedBackend::text_turn(&format!("ctx {ctx}"))])) as Arc<dyn ChatBackend>)
                    }
                }
            })
        }),
        memory: Arc::new(FailureMemory::default()),
        notify: Box::new(move |to, _from, note| n2.lock().unwrap().push(format!("{}: {note}", to.runtime_id))),
        confirm_remote: None,
    };
    (Arc::new(env), starts, notes)
}

async fn said(b: &Arc<dyn ChatBackend>) -> Result<String> {
    use futures::StreamExt;
    let mut s = b.chat(ChatRequest { model: "m".into(), ..Default::default() }, CancellationToken::new()).await?;
    let mut out = String::new();
    while let Some(d) = s.next().await {
        if let ChatDelta::Text(t) = d? {
            out.push_str(&t);
        }
    }
    Ok(out)
}

#[tokio::test]
async fn the_first_runtime_that_works_is_used_without_a_word() {
    let (env, starts, notes) = scripted(vec![("a", Behaviour::Serves("da a")), ("b", Behaviour::Serves("da b"))]);
    let b = build_routed(&plan(&["a", "b"]), env).await.unwrap();
    assert_eq!(said(&b).await.unwrap(), "da a");
    assert_eq!(starts.lock().unwrap().len(), 1);
    assert!(notes.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_runtime_that_does_not_start_hands_over_to_the_next_with_a_note() {
    let (env, _starts, notes) = scripted(vec![
        ("llama-server", Behaviour::FailsToStart("llama-server si è chiuso durante l’avvio (exit status: 1)")),
        ("llama-embedded", Behaviour::Serves("motore interno")),
    ]);
    let mem = env.memory.clone();
    let b = build_routed(&plan(&["llama-server", "llama-embedded"]), env).await.unwrap();
    assert_eq!(said(&b).await.unwrap(), "motore interno");
    assert_eq!(notes.lock().unwrap().as_slice(), ["llama-embedded: llama-server non è partito: uso llama-embedded"]);
    // Remembered: the next resolution of the same model leaves it out.
    let skips = mem.skips("m");
    assert_eq!(skips.len(), 1);
    assert_eq!((skips[0].runtime_id.as_str(), skips[0].kind), ("llama-server", FailureKind::Start));
}

#[tokio::test]
async fn a_failed_health_check_is_a_start_failure_too() {
    let (env, _s, notes) = scripted(vec![("a", Behaviour::FailsToStart("A non è pronto dopo 180 s")), ("b", Behaviour::Serves("b"))]);
    let b = build_routed(&plan(&["a", "b"]), env).await.unwrap();
    assert_eq!(said(&b).await.unwrap(), "b");
    assert!(notes.lock().unwrap()[0].contains("a non ha risposto in tempo: uso b"), "{:?}", notes.lock().unwrap());
}

#[tokio::test]
async fn a_load_error_on_the_first_request_moves_on() {
    let (env, starts, notes) =
        scripted(vec![("a", Behaviour::FailsOnFirstRequest("unknown model architecture: 'x'")), ("b", Behaviour::Serves("da b"))]);
    let b = build_routed(&plan(&["a", "b"]), env).await.unwrap();
    assert_eq!(said(&b).await.unwrap(), "da b");
    assert_eq!(starts.lock().unwrap().iter().map(|s| s.0.as_str()).collect::<Vec<_>>(), ["a", "b"]);
    assert!(notes.lock().unwrap()[0].contains("a non legge questo modello: uso b"));
    // An error that is not a load error (a refused request) is not a reason to change runtime.
    let (env, starts, _n) = env_one("a", Behaviour::FailsOnFirstRequest("HTTP 400: richiesta non valida"));
    let b = build_routed(&plan(&["a", "b"]), env).await.unwrap();
    assert!(said(&b).await.unwrap_err().to_string().contains("richiesta non valida"));
    assert_eq!(starts.lock().unwrap().len(), 1);
}

fn env_one(first: &'static str, b: Behaviour) -> (Arc<RouteEnv>, Script, Arc<Mutex<Vec<String>>>) {
    scripted(vec![(first, b), ("b", Behaviour::Serves("da b"))])
}

#[tokio::test]
async fn memory_failures_reduce_the_context_before_the_next_runtime_is_tried() {
    let (env, starts, notes) = scripted(vec![("a", Behaviour::MemoryAbove(2048 * 2)), ("b", Behaviour::Serves("da b"))]);
    let b = build_routed(&plan(&["a", "b"]), env).await.unwrap();
    // 8192 fails, the retry at 4096 works.
    assert_eq!(said(&b).await.unwrap(), "ctx 4096");
    assert_eq!(starts.lock().unwrap().as_slice(), [("a".to_string(), 8192), ("a".to_string(), 4096)]);
    assert!(notes.lock().unwrap()[0].contains("non ha abbastanza memoria con il contesto richiesto: uso contesto 4096"));
    // Too little even at half: the next runtime.
    let (env, starts, notes) = scripted(vec![("a", Behaviour::MemoryAbove(1024)), ("b", Behaviour::Serves("da b"))]);
    let b = build_routed(&plan(&["a", "b"]), env).await.unwrap();
    assert_eq!(said(&b).await.unwrap(), "da b");
    assert_eq!(starts.lock().unwrap().len(), 3);
    assert!(notes.lock().unwrap()[0].contains("a non ha abbastanza memoria: uso b"));
}

#[tokio::test]
async fn start_chain_steps_down_gpu_layers_on_oom_and_records_offload_cap() {
    let mut p = plan(&["llama-server", "ollama"]).with_block_count(Some(32));
    p.steps[0].gpu_layers = Some(-1);
    p.steps[1].gpu_layers = None;
    type StartAttempts = Arc<Mutex<Vec<(String, u32, Option<i32>)>>>;
    type NotifyLog = Arc<Mutex<Vec<(Option<i32>, u32, String)>>>;
    let attempts: StartAttempts = Default::default();
    let notified: NotifyLog = Default::default();
    let (a2, n2) = (attempts.clone(), notified.clone());
    let mem = Arc::new(FailureMemory::default());
    // Fails with OOM whenever gpu_layers is full (-1) or > 8; succeeds at 8 layers.
    let env = Arc::new(RouteEnv {
        starter: Box::new(move |step, ctx, gpu_layers, _policy| {
            a2.lock().unwrap().push((step.runtime_id.clone(), ctx, gpu_layers));
            Box::pin(async move {
                if matches!(gpu_layers, Some(g) if !(0..=8).contains(&g)) {
                    return Err(Error::Runtime("CUDA error: out of memory".into()));
                }
                Ok(Arc::new(ScriptedBackend::new(vec![ScriptedBackend::text_turn(&format!("gpu={gpu_layers:?},ctx={ctx}"))]))
                    as Arc<dyn ChatBackend>)
            })
        }),
        memory: mem.clone(),
        notify: Box::new(move |to, _from, note| n2.lock().unwrap().push((to.gpu_layers, to.context, note.to_string()))),
        confirm_remote: None,
    });
    let b = build_routed(&p, env).await.unwrap();
    assert_eq!(said(&b).await.unwrap(), "gpu=Some(8),ctx=8192");
    assert_eq!(
        attempts.lock().unwrap().as_slice(),
        [("llama-server".into(), 8192, Some(-1)), ("llama-server".into(), 8192, Some(16)), ("llama-server".into(), 8192, Some(8)),]
    );
    assert_eq!(notified.lock().unwrap().len(), 1);
    assert_eq!(notified.lock().unwrap()[0].0, Some(8));
    // FailureMemory recorded the last failing offload ceiling (16).
    let skips = mem.skips("m");
    assert_eq!(skips.len(), 1);
    assert_eq!((skips[0].runtime_id.as_str(), skips[0].kind, skips[0].gpu_layers), ("llama-server", FailureKind::Memory, Some(16)));

    // Now test stepping all the way down to CPU (0) and halving context before succeeding.
    let mut p2 = plan(&["llama-server", "ollama"]);
    p2.steps[0].gpu_layers = Some(4);
    let attempts2: StartAttempts = Default::default();
    let a3 = attempts2.clone();
    let mem2 = Arc::new(FailureMemory::default());
    let env2 = Arc::new(RouteEnv {
        starter: Box::new(move |step, ctx, gpu_layers, _policy| {
            a3.lock().unwrap().push((step.runtime_id.clone(), ctx, gpu_layers));
            Box::pin(async move {
                if gpu_layers != Some(0) || ctx > 4096 {
                    return Err(Error::Runtime("CUDA error: out of memory".into()));
                }
                Ok(Arc::new(ScriptedBackend::new(vec![ScriptedBackend::text_turn("cpu-4096")])) as Arc<dyn ChatBackend>)
            })
        }),
        memory: mem2.clone(),
        notify: Box::new(|_, _, _| {}),
        confirm_remote: None,
    });
    let b2 = build_routed(&p2, env2).await.unwrap();
    assert_eq!(said(&b2).await.unwrap(), "cpu-4096");
    assert_eq!(
        attempts2.lock().unwrap().as_slice(),
        [
            ("llama-server".into(), 8192, Some(4)),
            ("llama-server".into(), 8192, Some(2)),
            ("llama-server".into(), 8192, Some(1)),
            ("llama-server".into(), 8192, Some(0)),
            ("llama-server".into(), 4096, Some(0)),
        ]
    );
    let skips2 = mem2.skips("m");
    assert_eq!((skips2[0].context, skips2[0].gpu_layers), (Some(8192), Some(0)));
}

#[tokio::test]
async fn there_is_no_fallback_once_the_reply_has_started() {
    let (env, starts, notes) = scripted(vec![("a", Behaviour::FailsAfterAToken), ("b", Behaviour::Serves("da b"))]);
    let b = build_routed(&plan(&["a", "b"]), env).await.unwrap();
    let err = said(&b).await.unwrap_err();
    assert!(err.to_string().contains("out of memory"), "{err}");
    assert_eq!(starts.lock().unwrap().len(), 1, "b was never started");
    assert!(notes.lock().unwrap().is_empty());
}

#[tokio::test]
async fn at_most_two_fallbacks_and_then_the_error_of_the_last_one() {
    let (env, starts, _n) = scripted(vec![
        ("a", Behaviour::FailsToStart("a non è partito")),
        ("b", Behaviour::FailsToStart("b non è partito")),
        ("c", Behaviour::FailsToStart("c non è partito")),
        ("d", Behaviour::Serves("da d")),
    ]);
    // The plan itself holds the first choice and two fallbacks: `d` is not part of it.
    let p = plan(&["a", "b", "c", "d"]);
    assert_eq!(p.steps.len(), 1 + MAX_FALLBACKS);
    let err = build_routed(&p, env).await.err().unwrap();
    assert!(err.to_string().contains("c non è partito"), "{err}");
    assert_eq!(starts.lock().unwrap().iter().map(|s| s.0.as_str()).collect::<Vec<_>>(), ["a", "b", "c"]);
    // A start failure uses up one of the two fallbacks: a then fails on the first request, b serves.
    let (env, _s, _n) = scripted(vec![
        ("a", Behaviour::FailsToStart("a non è partito")),
        ("b", Behaviour::FailsOnFirstRequest("failed to load model")),
        ("c", Behaviour::Serves("da c")),
    ]);
    let b = build_routed(&plan(&["a", "b", "c"]), env).await.unwrap();
    assert_eq!(said(&b).await.unwrap(), "da c");
}

// --------------------------------------------------------------------------------- the engine

fn local(id: &str, gb: f64) -> LocalModel {
    serde_json::from_value(json!({
        "id": id, "name": id, "path": format!("/models/{id}.gguf"), "format": "gguf",
        "size_bytes": (gb * 1024.0 * 1024.0 * 1024.0) as u64, "context_length": 40960,
        "capabilities": ["chat", "tools"], "runtimes": ["llama-embedded"], "params_b": 4.0,
    }))
    .unwrap()
}

async fn engine_on(device: DeviceProfile) -> (Engine, tempfile::TempDir, tempfile::TempDir) {
    let data = tempfile::tempdir().unwrap();
    let ws = tempfile::tempdir().unwrap();
    let e = Engine::new(EngineOptions {
        data_dir: Some(data.path().to_path_buf()),
        workspace_root: Some(ws.path().to_path_buf()),
        mode: "embedded".into(),
        device: Some(device),
        extra_bin_dirs: vec![],
        offline: true,
        ..Default::default()
    })
    .await
    .unwrap();
    (e, data, ws)
}

fn auto_profile(model: &str) -> InferenceProfile {
    InferenceProfile {
        id: "auto-test".into(),
        name: "Automatico".into(),
        description: None,
        runtime_id: "auto".into(),
        model: model.into(),
        params: InferenceParams { context: Some(8192), ..Default::default() },
    }
}

#[tokio::test]
async fn an_auto_profile_is_saved_and_resolved_when_used() {
    let (e, _d, _w) = engine_on(cpu_only()).await;
    e.register_native_runtime("llama-embedded", Arc::new(ScriptedBackend::new(vec![])));
    *e.0.models.write().unwrap() = vec![local("qwen", 2.5)];
    e.save_profile(auto_profile("qwen")).unwrap();
    // Stored as `auto`, resolved on use.
    assert_eq!(e.profiles().unwrap().iter().find(|p| p.id == "auto-test").unwrap().runtime_id, "auto");
    let (p, plan) = e.profile_routed("auto-test").unwrap();
    assert_eq!((p.runtime_id.as_str(), p.model.as_str()), ("llama-embedded", "qwen"));
    assert!(plan.unwrap().decision.candidates[0].reason.contains("sulla CPU"));
    assert_eq!(e.profile("auto-test").unwrap().runtime_id, "llama-embedded");
    // Explicit profiles are untouched.
    assert!(e.profile_routed("default").unwrap().1.is_none());
    // Needs a model; adapters need a real runtime; and a model no runtime can run is a clear conflict.
    assert!(e.save_profile(InferenceProfile { model: String::new(), ..auto_profile("") }).is_err());
    let mut with_adapter = auto_profile("qwen");
    with_adapter.params.adapters = vec![aiw_core::api::AdapterRef { path: "/x.gguf".into(), scale: None }];
    assert!(e.save_profile(with_adapter).is_err());
    *e.0.models.write().unwrap() = vec![local("huge", 200.0)];
    e.save_profile(auto_profile("huge")).unwrap();
    let err = e.profile("auto-test").unwrap_err();
    assert!(matches!(err, Error::Conflict(_)), "{err}");
    // The API view of the same decision.
    let d = e.route("qwen", Some(4096), false);
    assert_eq!((d.model.as_str(), d.wanted_context), ("qwen", 4096));
}

#[tokio::test]
async fn a_run_on_auto_announces_the_choice_and_falls_back_with_a_note() {
    let (e, _d, _w) = engine_on(cpu_only()).await;
    // The first choice cannot load the model; the second one answers.
    e.register_native_runtime("llama-embedded", Arc::new(Failing("failed to load model: out of memory".into())));
    e.register_native_runtime("koboldcpp", Arc::new(ScriptedBackend::new(vec![ScriptedBackend::text_turn("risposta di kobold")])));
    *e.0.models.write().unwrap() = vec![local("qwen", 2.5)];
    e.save_profile(auto_profile("qwen")).unwrap();
    let base = e.agent("operator").unwrap();
    e.save_agent(AgentProfile { id: "auto-agent".into(), inference_profile: "auto-test".into(), ..base }).unwrap();
    let s = e.create_session("auto-agent", None).unwrap();
    let run = e.start_run(&s.id, "ciao".into()).await.unwrap();
    wait_finished(&e, &run).await;
    let events: Vec<serde_json::Value> = e
        .run_events(&run)
        .iter()
        .filter_map(|ev| match &ev.event.event {
            AgEvent::Custom { name, value } if name == RUNTIME_EVENT => Some(value.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(events.len(), 2, "{events:?}");
    assert_eq!((events[0]["requested"].as_str(), events[0]["runtime"].as_str()), (Some("auto"), Some("llama-embedded")));
    assert!(events[0]["reason"].as_str().unwrap().contains("sulla CPU"));
    assert!(events[0]["alternatives"].as_array().unwrap().iter().any(|a| a["runtime"] == "koboldcpp"));
    assert_eq!(events[1]["runtime"], "koboldcpp");
    let note = events[1]["fallback"]["note"].as_str().unwrap();
    assert!(note.contains("non ha abbastanza memoria: uso") && note.contains("KoboldCpp"), "{note}");
    let answer = e.messages(&s.id).unwrap().into_iter().rev().find(|m| m.role == "assistant").unwrap().content;
    assert!(answer.contains("risposta di kobold"), "{answer}");
    // The failure is remembered: the next route leaves the first runtime out, with the reason.
    let again = e.route("qwen", Some(8192), false);
    assert!(
        again.excluded.iter().any(|x| x.runtime_id == "llama-embedded" && x.reason.contains("già fallito"))
            || again.candidates[0].runtime_id == "llama-embedded" && again.candidates[0].context < 8192
    );
}

#[tokio::test]
async fn cloud_egress_gate_blocks_remote_runtimes_in_router_and_host_backend() {
    use aiw_agent::RunHost;
    use aiw_core::config::Layer;

    let (e, _d, _w) = engine_on(cpu_only()).await;
    e.register_native_runtime("remote-openai", Arc::new(ScriptedBackend::new(vec![])));
    e.register_native_runtime("aiw-peer", Arc::new(ScriptedBackend::new(vec![])));
    e.update_runtime_settings("remote-openai", serde_json::from_value(json!({"default_model": "gpt-4.1-mini"})).unwrap()).unwrap();

    let remote_openai = InferenceProfile {
        id: "cloud-openai".into(),
        name: "Cloud OpenAI".into(),
        description: None,
        runtime_id: "remote-openai".into(),
        model: "gpt-4.1-mini".into(),
        params: InferenceParams::default(),
    };
    let remote_peer = InferenceProfile {
        id: "cloud-peer".into(),
        name: "Peer".into(),
        description: None,
        runtime_id: "aiw-peer".into(),
        model: "qwen".into(),
        params: InferenceParams::default(),
    };
    let mut auto_remote = auto_profile("gpt-4.1-mini");
    auto_remote.params.allow_remote = true;

    // Default routing is local_only, even when privacy still allows cloud models: no remote path.
    assert!(e.allow_cloud_models());
    assert_eq!(e.routing_mode(), aiw_core::config::RoutingMode::LocalOnly);
    assert!(e.resolve_runtime(remote_openai.clone()).as_ref().err().is_some_and(is_denied));
    assert!(e.resolve_runtime(remote_peer.clone()).as_ref().err().is_some_and(is_denied));
    assert!(e.resolve_runtime(auto_remote.clone()).as_ref().err().is_some_and(is_denied));
    assert!(e.route("gpt-4.1-mini", Some(8192), true).candidates.iter().all(|c| c.runtime_id != "remote-openai"));

    // hybrid_auto is the explicit choice that may use a remote profile.
    e.0.config.set(Layer::Global, "routing.mode", serde_json::json!("hybrid_auto")).unwrap();
    assert!(e.resolve_runtime(remote_openai.clone()).is_ok());
    assert!(e.resolve_runtime(remote_peer.clone()).is_ok());
    assert!(e.route("gpt-4.1-mini", Some(8192), true).candidates.iter().any(|c| c.runtime_id == "remote-openai"));

    // Turn Local only on (`privacy.allow_cloud_models = false`): every remote path is rejected.
    e.0.config.set(Layer::Global, "privacy.allow_cloud_models", serde_json::json!(false)).unwrap();
    assert!(!e.allow_cloud_models());

    // 1. route_spec excludes remote runtimes even when profile asks for allow_remote = true.
    let decision = e.route("gpt-4.1-mini", Some(8192), true);
    assert!(decision.candidates.iter().all(|c| c.runtime_id != "remote-openai" && c.runtime_id != "aiw-peer"));
    assert!(decision.excluded.iter().any(|x| x.runtime_id == "remote-openai"));

    // 2. resolve_runtime blocks explicit remote profiles and auto profiles with actionable localized error.
    let err_openai = e.resolve_runtime(remote_openai.clone()).unwrap_err();
    assert_eq!(err_openai.status(), 403, "{err_openai}");
    assert_eq!(err_openai.code(), Some("cloud_egress_blocked"));
    assert_eq!(err_openai.params().and_then(|p| p.get("runtime_id")).and_then(|v| v.as_str()), Some("remote-openai"));
    assert!(err_openai.to_string().contains("modello locale") && err_openai.to_string().contains("remote-openai"), "{err_openai}");

    let err_peer = e.resolve_runtime(remote_peer.clone()).unwrap_err();
    assert_eq!(err_peer.status(), 403, "{err_peer}");
    assert_eq!(err_peer.code(), Some("cloud_egress_blocked"));
    assert!(err_peer.to_string().contains("aiw-peer"), "{err_peer}");

    let err_auto = e.resolve_runtime(auto_remote.clone()).unwrap_err();
    assert_eq!(err_auto.status(), 403, "{err_auto}");
    assert_eq!(err_auto.code(), Some("cloud_egress_blocked"));

    // 3. EngineHost::backend also blocks direct calls to remote runtimes.
    let host = crate::host::EngineHost::new(e.clone(), None, None);
    let err_backend = host.backend(&remote_openai).await.err().expect("remote backend must be rejected");
    assert_eq!(err_backend.status(), 403, "{err_backend}");
    assert_eq!(err_backend.code(), Some("cloud_egress_blocked"));

    // 3b. English localization when request locale is English under ui.language = "auto".
    let err_req_en =
        crate::with_request_locale(aiw_core::Locale::En, async { e.resolve_runtime(remote_openai.clone()).unwrap_err() }).await;
    assert_eq!(err_req_en.code(), Some("cloud_egress_blocked"));
    assert!(err_req_en.to_string().contains("Switch to a local model"), "{err_req_en}");

    // 4. English localization when ui.language = "en".
    e.0.config.set(Layer::Global, "ui.language", serde_json::json!("en")).unwrap();
    let err_en = e.resolve_runtime(remote_openai.clone()).unwrap_err();
    assert!(err_en.to_string().contains("Switch to a local model") && err_en.to_string().contains("allow cloud models"), "{err_en}");

    // 5. Restoring `privacy.allow_cloud_models = true` re-enables remote runtimes.
    e.0.config.set(Layer::Global, "privacy.allow_cloud_models", serde_json::json!(true)).unwrap();
    assert!(e.resolve_runtime(remote_openai).is_ok());
    assert!(e.resolve_runtime(auto_remote).is_ok());
}

// ----------------------------------------------------------------------------- hybrid routing & cloud escalation

struct RecordingBackend {
    models_seen: Arc<Mutex<Vec<String>>>,
    reply: String,
}

#[async_trait::async_trait]
impl ChatBackend for RecordingBackend {
    async fn list_models(&self) -> Result<Vec<String>> {
        Ok(vec![])
    }
    async fn chat(&self, req: ChatRequest, _: CancellationToken) -> Result<DeltaStream> {
        self.models_seen.lock().unwrap().push(req.model);
        let text = self.reply.clone();
        use futures::StreamExt;
        Ok(futures::stream::iter(vec![Ok(ChatDelta::Text(text))]).boxed())
    }
}

#[test]
fn remote_openai_requires_mapped_or_loaded_model_and_never_uses_local_stem() {
    let mut rts = fleet("linux", "x86_64", &["llama-server"], &["remote-openai"]);
    let spec = gguf(2.0);
    let cpu = cpu_only();
    let run = |rts: &[RuntimeInfo], task: Option<AdviserTask>| {
        rank(&RouteInput {
            model: &spec,
            want_context: 8192,
            device: &cpu,
            runtimes: rts,
            peers: &[],
            allow_remote: true,
            task,
            require_vision: false,
            skips: &[],
            embedded_accelerators: &["cpu"],
        })
    };

    // Unconfigured remote-openai (no mapping and no loaded_models) is excluded.
    let d = run(&rts, Some(AdviserTask::Agent));
    assert!(!ids(&d).contains(&"remote-openai"));
    assert!(why(&d, "remote-openai").contains("nessun modello remoto"));

    // Probed loaded_models skips embedding models and picks a valid chat model.
    let remote = rts.iter_mut().find(|r| r.id == "remote-openai").unwrap();
    remote.loaded_models = vec!["text-embedding-3-small".into(), "gpt-4o-mini".into()];
    let d = run(&rts, Some(AdviserTask::Chat));
    let rc = d.candidates.iter().find(|c| c.runtime_id == "remote-openai").unwrap();
    assert_eq!(rc.model, "gpt-4o-mini");

    // Task-specific mapping overrides default_model and loaded_models.
    let remote = rts.iter_mut().find(|r| r.id == "remote-openai").unwrap();
    remote.settings.insert("default_model".into(), json!("gpt-4.1-mini"));
    remote.settings.insert("vision_model".into(), json!("gpt-4o-vision"));
    remote.settings.insert("reasoning_model".into(), json!("o3-mini"));
    let d_vision = run(&rts, Some(AdviserTask::Vision));
    assert_eq!(d_vision.candidates.iter().find(|c| c.runtime_id == "remote-openai").unwrap().model, "gpt-4o-vision");
    let d_reason = run(&rts, Some(AdviserTask::Reasoning));
    assert_eq!(d_reason.candidates.iter().find(|c| c.runtime_id == "remote-openai").unwrap().model, "o3-mini");
    let d_chat = run(&rts, Some(AdviserTask::Chat));
    assert_eq!(d_chat.candidates.iter().find(|c| c.runtime_id == "remote-openai").unwrap().model, "gpt-4.1-mini");

    // Defense in depth: RoutePlan::from_decision never substitutes a raw local GGUF stem for remote-openai.
    let raw = aiw_core::api::RouteDecision {
        model: "qwen3-8b-q4_k_m".into(),
        wanted_context: 8192,
        candidates: vec![aiw_core::api::RouteCandidate {
            rank: 1,
            runtime_id: "remote-openai".into(),
            runtime_name: "Endpoint compatibile OpenAI".into(),
            model: String::new(),
            accelerator: "remoto".into(),
            offload: "all".into(),
            gpu_layers: None,
            context: 8192,
            need_mb: 0,
            kv_mb: 0,
            kv_estimated: false,
            remote: true,
            ready: true,
            reason: "test".into(),
        }],
        excluded: vec![],
        notes: vec![],
    };
    assert!(RoutePlan::from_decision(raw, "qwen3-8b-q4_k_m", vec![]).is_none());
}

#[test]
fn route_plan_reserves_one_remote_escalation_step_even_with_three_local_runtimes() {
    let mut rts = fleet("linux", "x86_64", &["llama-server", "ollama", "lmstudio", "koboldcpp"], &["remote-openai"]);
    rts.iter_mut().find(|r| r.id == "remote-openai").unwrap().settings.insert("agent_model".into(), json!("gpt-4o"));
    let d = rank(&RouteInput {
        model: &gguf(2.0),
        want_context: 8192,
        device: &cpu_only(),
        runtimes: &rts,
        peers: &[],
        allow_remote: true,
        task: Some(AdviserTask::Agent),
        require_vision: false,
        skips: &[],
        embedded_accelerators: &["cpu"],
    });
    assert!(d.candidates.iter().filter(|c| !c.remote).count() >= 3);
    let plan = RoutePlan::from_decision(d, "qwen3-4b-q4_k_m", vec![]).unwrap();
    // 3 local steps (1 + MAX_FALLBACKS) + 1 reserved remote escalation step.
    assert_eq!(plan.steps.len(), 1 + MAX_FALLBACKS + 1);
    assert!(plan.steps[..3].iter().all(|s| !s.remote && s.model == "qwen3-4b-q4_k_m"));
    let last = plan.steps.last().unwrap();
    assert!(last.remote);
    assert_eq!(last.runtime_id, "remote-openai");
    assert_eq!(last.model, "gpt-4o");
}

#[tokio::test]
async fn build_routed_triggers_fallback_on_context_overflow_and_unsupported_capability() {
    let make_plan = || {
        let d = aiw_core::api::RouteDecision {
            model: "local-gguf".into(),
            wanted_context: 8192,
            candidates: vec![
                aiw_core::api::RouteCandidate {
                    rank: 1,
                    runtime_id: "local".into(),
                    runtime_name: "Local".into(),
                    model: String::new(),
                    accelerator: "cpu".into(),
                    offload: "none".into(),
                    gpu_layers: None,
                    context: 8192,
                    need_mb: 1000,
                    kv_mb: 100,
                    kv_estimated: false,
                    remote: false,
                    ready: true,
                    reason: "locale".into(),
                },
                aiw_core::api::RouteCandidate {
                    rank: 2,
                    runtime_id: "remote-openai".into(),
                    runtime_name: "Cloud".into(),
                    model: "gpt-4o".into(),
                    accelerator: "remoto".into(),
                    offload: "all".into(),
                    gpu_layers: None,
                    context: 32768,
                    need_mb: 0,
                    kv_mb: 0,
                    kv_estimated: false,
                    remote: true,
                    ready: true,
                    reason: "remoto".into(),
                },
            ],
            excluded: vec![],
            notes: vec![],
        };
        RoutePlan::from_decision(d, "local-gguf", vec![]).unwrap()
    };

    // Context overflow escalates to cloud without poisoning FailureMemory.
    let (env, _starts, notes) = scripted(vec![
        ("local", Behaviour::FailsOnFirstRequest("HTTP 400: prompt exceeds the available context size")),
        ("remote-openai", Behaviour::Serves("cloud-ctx")),
    ]);
    let mem = env.memory.clone();
    let b = build_routed(&make_plan(), env).await.unwrap();
    assert_eq!(said(&b).await.unwrap(), "cloud-ctx");
    assert!(notes.lock().unwrap()[0].contains("ha superato il limite di contesto: uso Cloud"));
    assert!(mem.skips("local-gguf").is_empty(), "context overflow must not poison FailureMemory");

    // Unsupported capability (vision) escalates to cloud without poisoning FailureMemory.
    let (env, _starts, notes) = scripted(vec![
        ("local", Behaviour::FailsOnFirstRequest("this model does not support vision")),
        ("remote-openai", Behaviour::Serves("cloud-vision")),
    ]);
    let mem = env.memory.clone();
    let b = build_routed(&make_plan(), env).await.unwrap();
    assert_eq!(said(&b).await.unwrap(), "cloud-vision");
    assert!(notes.lock().unwrap()[0].contains("non supporta questa capacità: uso Cloud"));
    assert!(mem.skips("local-gguf").is_empty(), "capability error must not poison FailureMemory");
}

#[tokio::test]
async fn workspace_local_only_excludes_remote_for_all_auto_profiles() {
    let (e, _d, ws) = engine_on(cpu_only()).await;
    let seen = Arc::new(Mutex::new(Vec::new()));
    e.register_native_runtime("llama-embedded", Arc::new(ScriptedBackend::new(vec![])));
    e.register_native_runtime("remote-openai", Arc::new(RecordingBackend { models_seen: seen.clone(), reply: "cloud".into() }));
    e.update_runtime_settings(
        "remote-openai",
        serde_json::from_value(json!({"default_model": "gpt-4o-mini", "vision_model": "gpt-4o", "agent_model": "gpt-4o"})).unwrap(),
    )
    .unwrap();
    *e.0.models.write().unwrap() = vec![local("qwen", 2.5)];

    // Default mode is local_only; a workspace config attempting to loosen it is ignored.
    std::fs::create_dir_all(ws.path().join(".aiw")).unwrap();
    std::fs::write(ws.path().join(".aiw/config.json"), r#"{"routing.mode":"hybrid_auto"}"#).unwrap();
    e.0.config.set_workspace_root(Some(ws.path()));
    assert_eq!(e.routing_mode(), aiw_core::config::RoutingMode::LocalOnly);

    // auto:vision fails with Conflict (no local vision model, remote excluded).
    assert!(matches!(e.profile_routed("auto:vision"), Err(Error::Conflict(_))));
    // auto:agent runs locally and excludes remote-openai & aiw-peer.
    let (p, plan) = e.profile_routed("auto:agent").unwrap();
    assert_eq!(p.runtime_id, "llama-embedded");
    let plan = plan.unwrap();
    assert!(plan.steps.iter().all(|s| !s.remote));
    assert!(plan.decision.excluded.iter().any(|x| x.runtime_id == "remote-openai"));
    assert!(plan.decision.excluded.iter().any(|x| x.runtime_id == "aiw-peer"));
    assert!(seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn hybrid_auto_routes_auto_vision_to_cloud_and_emits_escalation_event() {
    let (e, _d, _w) = engine_on(cpu_only()).await;
    let seen = Arc::new(Mutex::new(Vec::new()));
    e.register_native_runtime("llama-embedded", Arc::new(ScriptedBackend::new(vec![])));
    e.register_native_runtime(
        "remote-openai",
        Arc::new(RecordingBackend { models_seen: seen.clone(), reply: "analisi immagine cloud".into() }),
    );
    e.update_runtime_settings(
        "remote-openai",
        serde_json::from_value(json!({"default_model": "gpt-4o-mini", "vision_model": "gpt-4o-vision"})).unwrap(),
    )
    .unwrap();
    e.set_config("global", "routing.mode", json!("hybrid_auto")).unwrap();
    // Only a non-vision local model is installed.
    *e.0.models.write().unwrap() = vec![local("qwen", 2.5)];

    let (p, plan) = e.profile_routed("auto:vision").unwrap();
    assert_eq!((p.runtime_id.as_str(), p.model.as_str()), ("remote-openai", "gpt-4o-vision"));
    assert!(plan.as_ref().unwrap().steps[0].remote);

    let base = e.agent("operator").unwrap();
    e.save_agent(AgentProfile { id: "vision-agent".into(), inference_profile: "auto:vision".into(), ..base }).unwrap();
    let s = e.create_session("vision-agent", None).unwrap();
    let run = e.start_run(&s.id, "descrivi l'immagine".into()).await.unwrap();
    wait_finished(&e, &run).await;

    assert_eq!(seen.lock().unwrap().as_slice(), ["gpt-4o-vision"]);
    let events: Vec<serde_json::Value> = e
        .run_events(&run)
        .iter()
        .filter_map(|ev| match &ev.event.event {
            AgEvent::Custom { name, value } if name == RUNTIME_EVENT => Some(value.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0]["runtime"], "remote-openai");
    assert_eq!(events[0]["model"], "gpt-4o-vision");
    assert_eq!(events[0]["remote"], true);
    assert_eq!(events[0]["escalated"], true);
    assert!(events[0]["escalation_reason"].as_str().is_some_and(|r| !r.is_empty()), "{:?}", events[0]);
}

#[tokio::test]
async fn hybrid_auto_falls_back_from_local_overflow_to_mapped_cloud_model() {
    let (e, _d, _w) = engine_on(cpu_only()).await;
    let seen = Arc::new(Mutex::new(Vec::new()));
    e.register_native_runtime("llama-embedded", Arc::new(Failing("HTTP 400: maximum context length exceeded".into())));
    e.register_native_runtime(
        "remote-openai",
        Arc::new(RecordingBackend { models_seen: seen.clone(), reply: "risposta dal cloud".into() }),
    );
    e.update_runtime_settings("remote-openai", serde_json::from_value(json!({"agent_model": "gpt-4o-agent"})).unwrap()).unwrap();
    e.set_config("global", "routing.mode", json!("hybrid_auto")).unwrap();
    *e.0.models.write().unwrap() = vec![local("qwen-local-gguf", 2.5)];

    let s = e.create_session("operator", None).unwrap();
    let run = e.start_run(&s.id, "documento molto lungo".into()).await.unwrap();
    wait_finished(&e, &run).await;

    // Cloud endpoint received the mapped cloud model, never the raw local GGUF stem.
    assert_eq!(seen.lock().unwrap().as_slice(), ["gpt-4o-agent"]);
    let events: Vec<serde_json::Value> = e
        .run_events(&run)
        .iter()
        .filter_map(|ev| match &ev.event.event {
            AgEvent::Custom { name, value } if name == RUNTIME_EVENT => Some(value.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(events.len(), 2, "{events:?}");
    assert_eq!(events[0]["runtime"], "llama-embedded");
    assert_eq!(events[0]["escalated"], false);
    assert_eq!(events[1]["runtime"], "remote-openai");
    assert_eq!(events[1]["model"], "gpt-4o-agent");
    assert_eq!(events[1]["remote"], true);
    assert_eq!(events[1]["escalated"], true);
    let reason = events[1]["escalation_reason"].as_str().unwrap();
    assert!(reason.contains("ha superato il limite di contesto"), "{reason}");
    let answer = e.messages(&s.id).unwrap().into_iter().rev().find(|m| m.role == "assistant").unwrap().content;
    assert!(answer.contains("risposta dal cloud"), "{answer}");
}

#[tokio::test]
async fn hybrid_ask_pauses_and_requests_user_confirmation_before_cloud_escalation() {
    let (e, _d, _w) = engine_on(cpu_only()).await;
    let seen = Arc::new(Mutex::new(Vec::new()));
    e.register_native_runtime("llama-embedded", Arc::new(ScriptedBackend::new(vec![])));
    e.register_native_runtime("remote-openai", Arc::new(RecordingBackend { models_seen: seen.clone(), reply: "confermato cloud".into() }));
    e.update_runtime_settings("remote-openai", serde_json::from_value(json!({"vision_model": "gpt-4o-vision"})).unwrap()).unwrap();
    e.set_config("global", "routing.mode", json!("hybrid_ask")).unwrap();
    *e.0.models.write().unwrap() = vec![local("qwen", 2.5)];

    let base = e.agent("operator").unwrap();
    e.save_agent(AgentProfile { id: "vision-ask".into(), inference_profile: "auto:vision".into(), ..base }).unwrap();

    // Case 1: denied -> remote backend is never invoked.
    let s1 = e.create_session("vision-ask", None).unwrap();
    let run1 = e.start_run(&s1.id, "guarda questa foto".into()).await.unwrap();
    let req1 = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(a) = e.approvals().into_iter().find(|a| a.run_id == run1) {
                break a;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("approval request for cloud escalation");
    assert_eq!(req1.tool, "cloud_escalation");
    assert_eq!(req1.args["privacy_mode"], "mask");
    assert_eq!(req1.args["image_policy"], "ask");
    assert!(seen.lock().unwrap().is_empty(), "remote backend must not be called before confirmation");
    e.respond_approval(&req1.id, false, false).unwrap();
    wait_finished(&e, &run1).await;
    assert!(seen.lock().unwrap().is_empty(), "remote backend must not be called after denial");

    // Case 2: approved -> remote backend is invoked with the mapped model and succeeds.
    let s2 = e.create_session("vision-ask", None).unwrap();
    let run2 = e.start_run(&s2.id, "guarda questa foto".into()).await.unwrap();
    let req2 = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(a) = e.approvals().into_iter().find(|a| a.run_id == run2) {
                break a;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("approval request for cloud escalation");
    assert_eq!(req2.tool, "cloud_escalation");
    assert_eq!(req2.args["model"], "gpt-4o-vision");
    assert_eq!(req2.args["privacy_mode"], "mask");
    assert_eq!(req2.args["image_policy"], "ask");
    e.respond_approval(&req2.id, true, false).unwrap();
    wait_finished(&e, &run2).await;
    assert_eq!(seen.lock().unwrap().as_slice(), ["gpt-4o-vision"]);
    let answer = e.messages(&s2.id).unwrap().into_iter().rev().find(|m| m.role == "assistant").unwrap().content;
    assert!(answer.contains("confermato cloud"), "{answer}");

    // Case 3: workspace defaults and per-runtime overrides are reflected in cloud_escalation args.
    e.set_config("global", "privacy.cloud_masking_mode", json!("strict")).unwrap();
    e.set_config("global", "privacy.cloud_image_policy", json!("strip")).unwrap();
    let s3 = e.create_session("vision-ask", None).unwrap();
    let run3 = e.start_run(&s3.id, "guarda questa foto".into()).await.unwrap();
    let req3 = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(a) = e.approvals().into_iter().find(|a| a.run_id == run3) {
                break a;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("approval request for cloud escalation with workspace defaults");
    assert_eq!(req3.tool, "cloud_escalation");
    assert_eq!(req3.args["privacy_mode"], "strict");
    assert_eq!(req3.args["image_policy"], "block");
    e.respond_approval(&req3.id, false, false).unwrap();
    wait_finished(&e, &run3).await;

    // Per-runtime override takes precedence over workspace defaults.
    e.update_runtime_settings("remote-openai", serde_json::from_value(json!({"privacy_mode": "mask", "image_policy": "strip"})).unwrap())
        .unwrap();
    let s4 = e.create_session("vision-ask", None).unwrap();
    let run4 = e.start_run(&s4.id, "guarda questa foto".into()).await.unwrap();
    let req4 = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(a) = e.approvals().into_iter().find(|a| a.run_id == run4) {
                break a;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("approval request for cloud escalation with per-runtime override");
    assert_eq!(req4.tool, "cloud_escalation");
    assert_eq!(req4.args["privacy_mode"], "mask");
    assert_eq!(req4.args["image_policy"], "strip");
    e.respond_approval(&req4.id, false, false).unwrap();
    wait_finished(&e, &run4).await;
}

// ----------------------------------------------------------------------------- explicit cloud fallback profile

struct ModelEchoBackend;
#[async_trait::async_trait]
impl ChatBackend for ModelEchoBackend {
    async fn list_models(&self) -> Result<Vec<String>> {
        Ok(vec![])
    }
    async fn chat(&self, req: ChatRequest, _: CancellationToken) -> Result<DeltaStream> {
        use futures::StreamExt;
        Ok(futures::stream::iter(vec![
            Ok(ChatDelta::Text(format!("model:{}", req.model))),
            // Cloud providers report the tokens they used: that sends one more state snapshot.
            Ok(ChatDelta::Usage(aiw_runtimes::TokenUsage { prompt_tokens: 7, completion_tokens: 3, ..Default::default() })),
            Ok(ChatDelta::Done { finish_reason: Some("stop".into()) }),
        ])
        .boxed())
    }
}

fn cloud_profile(id: &str, model: &str) -> InferenceProfile {
    InferenceProfile {
        id: id.into(),
        name: "Cloud OpenAI".into(),
        description: None,
        runtime_id: "remote-openai".into(),
        model: model.into(),
        params: InferenceParams { context: Some(128_000), ..Default::default() },
    }
}

#[test]
fn route_plan_preserves_cloud_fallback_outside_local_cap() {
    let base = plan(&["a", "b", "c", "d"]);
    assert_eq!(base.steps.len(), 1 + MAX_FALLBACKS);
    let fb = RouteStep {
        runtime_id: "remote-openai".into(),
        runtime_name: "OpenAI / compatibile".into(),
        model: "gpt-4o-mini".into(),
        context: 128_000,
        gpu_layers: None,
        remote: true,
        fallback_profile: true,
        supports_vision: true,
    };
    let with_fb = RoutePlan::from_decision_with_fallback(base.decision.clone(), "local-qwen.gguf", vec![], Some(fb.clone())).unwrap();
    assert_eq!(with_fb.steps.len(), 1 + MAX_FALLBACKS + 1);
    let last = with_fb.steps.last().unwrap();
    assert_eq!(
        (last.runtime_id.as_str(), last.model.as_str(), last.remote, last.fallback_profile),
        ("remote-openai", "gpt-4o-mini", true, true)
    );
    // Without a fallback step, zero remote steps exist.
    base.steps.iter().for_each(|s| assert!(!s.remote));
}

#[tokio::test]
async fn build_routed_switches_to_fallback_profile_on_context_overflow_and_unsupported_capability() {
    let fb_step = RouteStep {
        runtime_id: "remote-openai".into(),
        runtime_name: "Cloud".into(),
        model: "gpt-4o".into(),
        context: 128_000,
        gpu_layers: None,
        remote: true,
        fallback_profile: true,
        supports_vision: true,
    };
    let p = RoutePlan::from_decision_with_fallback(plan(&["a", "b", "c"]).decision, "local-qwen", vec![], Some(fb_step)).unwrap();
    assert_eq!(p.steps.len(), 4);

    // Context overflow tries the next local candidate before the reserved cloud profile.
    let (env, starts, notes) = scripted(vec![
        ("a", Behaviour::FailsOnFirstRequest("HTTP 400: request exceeds the available context size")),
        ("b", Behaviour::Serves("dal locale")),
        ("c", Behaviour::Serves("should not be called")),
        ("remote-openai", Behaviour::Serves("should not be called")),
    ]);
    let b = build_routed(&p, env).await.unwrap();
    assert_eq!(said(&b).await.unwrap(), "dal locale");
    assert_eq!(starts.lock().unwrap().iter().map(|s| s.0.as_str()).collect::<Vec<_>>(), ["a", "b"]);
    assert!(notes.lock().unwrap()[0].contains("ha superato il limite di contesto: uso b"), "{:?}", notes.lock().unwrap());

    // Unsupported capability also jumps directly to the cloud fallback profile.
    let (env, starts, notes) = scripted(vec![
        ("a", Behaviour::FailsOnFirstRequest("model does not support tools")),
        ("b", Behaviour::Serves("should not be called")),
        ("c", Behaviour::Serves("should not be called")),
        ("remote-openai", Behaviour::Serves("tools dal cloud")),
    ]);
    let b = build_routed(&p, env).await.unwrap();
    assert_eq!(said(&b).await.unwrap(), "tools dal cloud");
    assert_eq!(starts.lock().unwrap().iter().map(|s| s.0.as_str()).collect::<Vec<_>>(), ["a", "remote-openai"]);
    assert!(notes.lock().unwrap()[0].contains("non supporta questa capacità: uso Cloud"), "{:?}", notes.lock().unwrap());

    // All three local runtimes failing on load still reach the 4th cloud fallback step.
    let (env, starts, _notes) = scripted(vec![
        ("a", Behaviour::FailsToStart("a non è partito")),
        ("b", Behaviour::FailsToStart("b non è partito")),
        ("c", Behaviour::FailsOnFirstRequest("failed to load model")),
        ("remote-openai", Behaviour::Serves("ultimo step cloud")),
    ]);
    let b = build_routed(&p, env).await.unwrap();
    assert_eq!(said(&b).await.unwrap(), "ultimo step cloud");
    assert_eq!(starts.lock().unwrap().iter().map(|s| s.0.as_str()).collect::<Vec<_>>(), ["a", "b", "c", "remote-openai"]);

    // A generic refused request (`Other`) does not trigger cloud fallback.
    let (env, starts, _notes) = scripted(vec![
        ("a", Behaviour::FailsOnFirstRequest("HTTP 400: richiesta non valida")),
        ("remote-openai", Behaviour::Serves("should not be called")),
    ]);
    let b = build_routed(&p, env).await.unwrap();
    assert!(said(&b).await.unwrap_err().to_string().contains("richiesta non valida"));
    assert_eq!(starts.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn save_profile_validates_fallback_profile_id_chains_and_references() {
    let (e, _d, _w) = engine_on(cpu_only()).await;
    e.save_profile(cloud_profile("cloud", "gpt-4o")).unwrap();

    // Nonexistent target rejected.
    let mut bad = auto_profile("qwen");
    bad.params.fallback_profile_id = Some("missing-profile".into());
    assert!(matches!(e.save_profile(bad), Err(Error::Invalid(_))));

    // Self-reference rejected.
    let mut self_ref = cloud_profile("cloud", "gpt-4o");
    self_ref.params.fallback_profile_id = Some("cloud".into());
    assert!(matches!(e.save_profile(self_ref), Err(Error::Invalid(_))));

    // auto:* target rejected.
    let mut auto_ref = auto_profile("qwen");
    auto_ref.params.fallback_profile_id = Some("auto:agent".into());
    assert!(matches!(e.save_profile(auto_ref), Err(Error::Invalid(_))));

    // Valid one-hop fallback accepted.
    let mut local_p = auto_profile("qwen");
    local_p.params.fallback_profile_id = Some("cloud".into());
    e.save_profile(local_p).unwrap();

    // Two-hop chain (`hop2 -> auto-test -> cloud`) rejected.
    let mut hop2 = auto_profile("qwen");
    hop2.id = "hop2".into();
    hop2.params.fallback_profile_id = Some("auto-test".into());
    assert!(matches!(e.save_profile(hop2), Err(Error::Invalid(_))));

    // Circular / reverse chain (`cloud -> auto-test` when `auto-test -> cloud` exists) rejected.
    let mut circular = cloud_profile("cloud", "gpt-4o");
    circular.params.fallback_profile_id = Some("auto-test".into());
    assert!(matches!(e.save_profile(circular), Err(Error::Invalid(_))));
}

#[tokio::test]
async fn auto_profile_retains_cloud_fallback_and_switches_on_context_overflow_end_to_end() {
    let (e, _d, _w) = engine_on(cpu_only()).await;
    // Register 3 local runtimes plus the remote-openai runtime echoing the exact requested model.
    let overflow = "HTTP 400: prompt exceeds the available context size";
    e.register_native_runtime("llama-embedded", Arc::new(Failing(overflow.into())));
    e.register_native_runtime("koboldcpp", Arc::new(Failing(overflow.into())));
    e.register_native_runtime("llamafile", Arc::new(Failing(overflow.into())));
    e.register_native_runtime("remote-openai", Arc::new(ModelEchoBackend));
    *e.0.models.write().unwrap() = vec![local("qwen3-4b-q4_k_m", 2.5)];

    e.save_profile(cloud_profile("my-cloud", "gpt-4o-mini")).unwrap();
    e.set_config("global", "routing.cloud_fallback_profile", json!("my-cloud")).unwrap();
    // Default routing.mode is local_only: the configured cloud profile must not enter the plan.
    let (_p, locked) = e.profile_routed("auto:agent").unwrap();
    assert!(locked.unwrap().steps.iter().all(|s| !s.remote), "local_only must ignore routing.cloud_fallback_profile");
    e.set_config("global", "routing.mode", json!("hybrid_auto")).unwrap();

    // RoutePlan for `auto:agent` keeps all 3 local runtimes AND appends the cloud fallback as the 4th step.
    let (_p, plan) = e.profile_routed("auto:agent").unwrap();
    let plan = plan.unwrap();
    assert_eq!(plan.steps.len(), 4, "{:?}", plan.steps);
    let last = plan.steps.last().unwrap();
    assert_eq!(
        (last.runtime_id.as_str(), last.model.as_str(), last.remote, last.fallback_profile),
        ("remote-openai", "gpt-4o-mini", true, true)
    );

    // Running an `auto:agent` session switches to `remote-openai` with exact model `gpt-4o-mini` and emits `aiw.runtime`.
    let s = e.create_session("operator", None).unwrap();
    let run = e.start_run(&s.id, "ciao".into()).await.unwrap();
    wait_finished(&e, &run).await;
    let events: Vec<serde_json::Value> = e
        .run_events(&run)
        .iter()
        .filter_map(|ev| match &ev.event.event {
            AgEvent::Custom { name, value } if name == RUNTIME_EVENT => Some(value.clone()),
            _ => None,
        })
        .collect();
    assert!(events.iter().any(|ev| ev["runtime"] == "llama-embedded"), "{events:?}");
    assert!(events.iter().any(|ev| ev["runtime"] == "koboldcpp"), "context overflow must try the next local runtime: {events:?}");
    let last = events.last().unwrap();
    assert_eq!(last["runtime"], "remote-openai");
    assert_eq!(last["model"], "gpt-4o-mini");
    assert!(last["fallback"]["note"].as_str().unwrap_or("").contains("ha superato il limite di contesto"), "{last}");
    // Fallback notifier must also emit an updated StateSnapshot with the remote runtime/model.
    let snaps: Vec<aiw_core::api::RunState> = e
        .run_events(&run)
        .iter()
        .filter_map(|ev| match &ev.event.event {
            AgEvent::StateSnapshot { snapshot } => Some(snapshot.clone()),
            _ => None,
        })
        .collect();
    assert!(
        snaps.iter().any(|st| st.runtime.as_deref() == Some("remote-openai") && st.model.as_deref() == Some("gpt-4o-mini")),
        "expected StateSnapshot with remote fallback runtime/model, got: {snaps:?}"
    );
    // The snapshots that follow (token usage) must not put the badge back on the local runtime.
    assert!(snaps.iter().any(|st| st.usage.is_some()), "the backend reports usage: {snaps:?}");
    let last_named = snaps.iter().rev().find(|st| st.runtime.is_some()).unwrap();
    assert_eq!((last_named.runtime.as_deref(), last_named.model.as_deref()), (Some("remote-openai"), Some("gpt-4o-mini")), "{snaps:?}");
    // Persisted history must contain the cloud escalation audit message before the assistant reply,
    // and LLM prompt history (to_msgs) must omit it on subsequent turns.
    let persisted = e.messages(&s.id).unwrap();
    let notice_idx = persisted
        .iter()
        .position(|m| m.role == "system" && m.name.as_deref() == Some(aiw_core::api::CLOUD_NOTICE_MESSAGE))
        .expect("expected persisted aiw.cloud_notice system message");
    let assistant_idx = persisted.iter().position(|m| m.role == "assistant").expect("expected assistant message");
    assert!(notice_idx < assistant_idx, "cloud notice must precede the assistant reply: {persisted:?}");
    let notice_json: serde_json::Value = serde_json::from_str(&persisted[notice_idx].content).unwrap();
    assert_eq!(notice_json["runtime"], "remote-openai");
    assert_eq!(notice_json["model"], "gpt-4o-mini");
    assert_eq!(persisted[assistant_idx].content, "model:gpt-4o-mini");
    assert!(
        aiw_agent::to_msgs(&persisted).iter().all(|m| m.role != "system"),
        "stored audit system messages must never enter LLM prompt history"
    );

    // When cloud fallback is cleared, zero remote steps appear in the plan.
    e.set_config("global", "routing.cloud_fallback_profile", json!("")).unwrap();
    let (_p, local_only_plan) = e.profile_routed("auto:agent").unwrap();
    assert!(local_only_plan.unwrap().steps.iter().all(|s| !s.remote));
}

#[tokio::test]
async fn privacy_and_escalation_audit_messages_are_count_only_and_excluded_from_llm_history() {
    let (e, _d, _w) = engine_on(cpu_only()).await;
    let s = e.create_session("operator", None).unwrap();
    let rid = e.insert_test_active_run(&s.id);
    // Simulate a run that escalated pre-turn and masked secrets/PII before producing an assistant reply.
    e.emit(
        &rid,
        AgEvent::Custom {
            name: aiw_agent::ESCALATION_EVENT.into(),
            value: json!({
                "reason": "long_context",
                "runtime": "remote-openai",
                "model": "gpt-4o",
                "raw_secret_should_not_persist": "sk-live-secret-1234567890",
            }),
        },
    );
    e.emit(
        &rid,
        AgEvent::Custom {
            name: crate::router::PRIVACY_EVENT.into(),
            value: json!({
                "mode": "mask",
                "image_policy": "ask",
                "redacted_secrets": 1,
                "masked_pii": 2,
                "stripped_images": 0,
                "sent_images": 1,
                "runtime": "remote-openai",
                "model": "gpt-4o",
                "raw_pii": "alice@example.com",
            }),
        },
    );
    // Zero-count privacy event must be ignored.
    e.emit(
        &rid,
        AgEvent::Custom {
            name: crate::router::PRIVACY_EVENT.into(),
            value: json!({
                "mode": "mask",
                "image_policy": "ask",
                "redacted_secrets": 0,
                "masked_pii": 0,
                "stripped_images": 0,
                "sent_images": 0,
            }),
        },
    );
    e.emit(&rid, AgEvent::TextMessageStart { message_id: "msg_a1".into(), role: "assistant".into() });
    e.emit(&rid, AgEvent::RunFinished { thread_id: s.id.clone(), run_id: rid.clone(), result: None });

    let audits = e.run_audit_messages(&rid);
    assert_eq!(audits.len(), 2, "{audits:?}");
    assert_eq!(audits[0].0.as_deref(), Some("msg_a1"));
    assert_eq!(audits[0].1.name.as_deref(), Some(aiw_core::api::CLOUD_NOTICE_MESSAGE));
    assert!(!audits[0].1.content.contains("sk-live-secret"), "must never persist raw secret fields");
    assert_eq!(audits[1].0.as_deref(), Some("msg_a1"));
    assert_eq!(audits[1].1.name.as_deref(), Some(aiw_core::api::PRIVACY_NOTICE_MESSAGE));
    assert!(!audits[1].1.content.contains("alice@example.com"), "must never persist raw PII fields");
    let pv: serde_json::Value = serde_json::from_str(&audits[1].1.content).unwrap();
    assert_eq!(pv["redacted_secrets"], 1);
    assert_eq!(pv["masked_pii"], 2);
    assert_eq!(pv["sent_images"], 1);

    let assistant_msg = aiw_core::api::ChatMessage {
        id: "msg_a1".into(),
        role: "assistant".into(),
        content: "Done.".into(),
        reasoning: None,
        tool_calls: None,
        tool_call_id: None,
        name: None,
        attachments: None,
        error_code: None,
        error_params: None,
        created_at: aiw_core::now_rfc3339(),
    };
    let spliced = crate::splice_audit_messages(vec![assistant_msg], audits);
    assert_eq!(spliced.len(), 3);
    assert_eq!(spliced[0].name.as_deref(), Some(aiw_core::api::CLOUD_NOTICE_MESSAGE));
    assert_eq!(spliced[1].name.as_deref(), Some(aiw_core::api::PRIVACY_NOTICE_MESSAGE));
    assert_eq!(spliced[2].id, "msg_a1");

    // Outbound LLM history must contain only the assistant message, never the audit system messages.
    let llm_msgs = aiw_agent::to_msgs(&spliced);
    assert_eq!(llm_msgs.len(), 1);
    assert_eq!(llm_msgs[0].role, "assistant");
}

#[tokio::test]
async fn cloud_budget_audit_message_is_extracted_and_spliced_without_reaching_llm() {
    let (e, _d, _w) = engine_on(cpu_only()).await;
    let s = e.create_session("operator", None).unwrap();
    let rid = e.insert_test_active_run(&s.id);

    e.emit(
        &rid,
        AgEvent::Custom {
            name: aiw_agent::CLOUD_BUDGET_EVENT.into(),
            value: json!({
                "used": 1200,
                "limit": 1000,
                "role": "vision",
                "fallback": "local",
                "message": "Budget cloud esaurito (1200/1000 token): il turno vision resta sul modello locale.",
                "secret": "sk-must-not-persist",
            }),
        },
    );
    // Malformed event with neither used/limit nor message must be ignored.
    e.emit(
        &rid,
        AgEvent::Custom {
            name: aiw_agent::CLOUD_BUDGET_EVENT.into(),
            value: json!({
                "role": "vision",
                "fallback": "local",
            }),
        },
    );
    e.emit(&rid, AgEvent::TextMessageStart { message_id: "msg_a2".into(), role: "assistant".into() });
    e.emit(&rid, AgEvent::RunFinished { thread_id: s.id.clone(), run_id: rid.clone(), result: None });

    let audits = e.run_audit_messages(&rid);
    assert_eq!(audits.len(), 1, "{audits:?}");
    assert_eq!(audits[0].0.as_deref(), Some("msg_a2"));
    assert_eq!(audits[0].1.role, "system");
    assert_eq!(audits[0].1.name.as_deref(), Some(aiw_core::api::CLOUD_BUDGET_NOTICE_MESSAGE));
    assert!(!audits[0].1.content.contains("sk-must-not-persist"), "must never persist unknown fields");
    let cb: serde_json::Value = serde_json::from_str(&audits[0].1.content).unwrap();
    assert_eq!(cb["used"], 1200);
    assert_eq!(cb["limit"], 1000);
    assert_eq!(cb["role"], "vision");
    assert_eq!(cb["fallback"], "local");
    assert_eq!(cb["message"], "Budget cloud esaurito (1200/1000 token): il turno vision resta sul modello locale.");

    let assistant_msg = aiw_core::api::ChatMessage {
        id: "msg_a2".into(),
        role: "assistant".into(),
        content: "Handled locally.".into(),
        reasoning: None,
        tool_calls: None,
        tool_call_id: None,
        name: None,
        attachments: None,
        error_code: None,
        error_params: None,
        created_at: aiw_core::now_rfc3339(),
    };
    let spliced = crate::splice_audit_messages(vec![assistant_msg], audits);
    assert_eq!(spliced.len(), 2);
    assert_eq!(spliced[0].name.as_deref(), Some(aiw_core::api::CLOUD_BUDGET_NOTICE_MESSAGE));
    assert_eq!(spliced[1].id, "msg_a2");

    // Outbound LLM history must exclude the system cloud budget notice.
    let llm_msgs = aiw_agent::to_msgs(&spliced);
    assert_eq!(llm_msgs.len(), 1);
    assert_eq!(llm_msgs[0].role, "assistant");
}

#[tokio::test]
async fn capability_error_skips_other_local_runtimes_directly_to_remote() {
    let cap_plan = RoutePlan::from_decision(
        aiw_core::api::RouteDecision {
            model: "local-gguf".into(),
            wanted_context: 8192,
            candidates: vec![
                aiw_core::api::RouteCandidate {
                    rank: 1,
                    runtime_id: "a".into(),
                    runtime_name: "a".into(),
                    model: "local-gguf".into(),
                    accelerator: "cpu".into(),
                    offload: "none".into(),
                    gpu_layers: None,
                    context: 8192,
                    need_mb: 1000,
                    kv_mb: 100,
                    kv_estimated: false,
                    remote: false,
                    ready: true,
                    reason: "locale".into(),
                },
                aiw_core::api::RouteCandidate {
                    rank: 2,
                    runtime_id: "b".into(),
                    runtime_name: "b".into(),
                    model: "local-gguf".into(),
                    accelerator: "cpu".into(),
                    offload: "none".into(),
                    gpu_layers: None,
                    context: 8192,
                    need_mb: 1000,
                    kv_mb: 100,
                    kv_estimated: false,
                    remote: false,
                    ready: true,
                    reason: "locale".into(),
                },
                aiw_core::api::RouteCandidate {
                    rank: 3,
                    runtime_id: "remote-openai".into(),
                    runtime_name: "Endpoint remoto".into(),
                    model: "gpt-4o".into(),
                    accelerator: "remote".into(),
                    offload: "none".into(),
                    gpu_layers: None,
                    context: 128_000,
                    need_mb: 0,
                    kv_mb: 0,
                    kv_estimated: false,
                    remote: true,
                    ready: true,
                    reason: "cloud".into(),
                },
            ],
            excluded: vec![],
            notes: vec![],
        },
        "local-gguf",
        vec![],
    )
    .unwrap();
    let (env, starts, _notes) = scripted(vec![
        ("a", Behaviour::FailsOnFirstRequest("this model does not support vision")),
        ("b", Behaviour::Serves("should not be called")),
        ("remote-openai", Behaviour::Serves("risposta cloud")),
    ]);
    let b = build_routed(&cap_plan, env).await.unwrap();
    assert_eq!(said(&b).await.unwrap(), "risposta cloud");
    assert_eq!(starts.lock().unwrap().iter().map(|s| s.0.as_str()).collect::<Vec<_>>(), ["a", "remote-openai"]);
}

#[tokio::test]
async fn context_overflow_tries_the_next_local_candidate_before_cloud() {
    let plan = RoutePlan::from_decision(
        aiw_core::api::RouteDecision {
            model: "local-gguf".into(),
            wanted_context: 8192,
            candidates: vec![
                aiw_core::api::RouteCandidate {
                    rank: 1,
                    runtime_id: "a".into(),
                    runtime_name: "a".into(),
                    model: "local-gguf".into(),
                    accelerator: "cpu".into(),
                    offload: "none".into(),
                    gpu_layers: None,
                    context: 4096,
                    need_mb: 1000,
                    kv_mb: 100,
                    kv_estimated: false,
                    remote: false,
                    ready: true,
                    reason: "locale".into(),
                },
                aiw_core::api::RouteCandidate {
                    rank: 2,
                    runtime_id: "b".into(),
                    runtime_name: "b".into(),
                    model: "local-gguf".into(),
                    accelerator: "cpu".into(),
                    offload: "none".into(),
                    gpu_layers: None,
                    context: 8192,
                    need_mb: 1000,
                    kv_mb: 100,
                    kv_estimated: false,
                    remote: false,
                    ready: true,
                    reason: "locale più ampio".into(),
                },
                aiw_core::api::RouteCandidate {
                    rank: 3,
                    runtime_id: "remote-openai".into(),
                    runtime_name: "Endpoint remoto".into(),
                    model: "gpt-4o".into(),
                    accelerator: "remote".into(),
                    offload: "none".into(),
                    gpu_layers: None,
                    context: 128_000,
                    need_mb: 0,
                    kv_mb: 0,
                    kv_estimated: false,
                    remote: true,
                    ready: true,
                    reason: "cloud".into(),
                },
            ],
            excluded: vec![],
            notes: vec![],
        },
        "local-gguf",
        vec![],
    )
    .unwrap();
    let (env, starts, _notes) = scripted(vec![
        ("a", Behaviour::FailsOnFirstRequest("HTTP 400: maximum context length exceeded")),
        ("b", Behaviour::Serves("risposta locale")),
        ("remote-openai", Behaviour::Serves("non dovevo")),
    ]);
    let b = build_routed(&plan, env).await.unwrap();
    assert_eq!(said(&b).await.unwrap(), "risposta locale");
    assert_eq!(starts.lock().unwrap().iter().map(|s| s.0.as_str()).collect::<Vec<_>>(), ["a", "b"]);
}

#[tokio::test]
async fn hybrid_ask_remember_for_session_skips_repeat_cloud_escalation_prompts() {
    let (e, _d, _w) = engine_on(cpu_only()).await;
    let seen = Arc::new(Mutex::new(Vec::new()));
    e.register_native_runtime("llama-embedded", Arc::new(ScriptedBackend::new(vec![])));
    e.register_native_runtime("remote-openai", Arc::new(RecordingBackend { models_seen: seen.clone(), reply: "ok cloud".into() }));
    e.update_runtime_settings("remote-openai", serde_json::from_value(json!({"vision_model": "gpt-4o-vision"})).unwrap()).unwrap();
    e.set_config("global", "routing.mode", json!("hybrid_ask")).unwrap();
    *e.0.models.write().unwrap() = vec![local("qwen", 2.5)];

    let base = e.agent("operator").unwrap();
    e.save_agent(AgentProfile { id: "vision-ask-session".into(), inference_profile: "auto:vision".into(), ..base }).unwrap();
    let s = e.create_session("vision-ask-session", None).unwrap();

    // First run: prompts, user approves with remember=true ("Allow for this chat").
    let run1 = e.start_run(&s.id, "prima immagine".into()).await.unwrap();
    let req1 = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(a) = e.approvals().into_iter().find(|a| a.run_id == run1) {
                break a;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("first approval request");
    assert_eq!(req1.tool, "cloud_escalation");
    e.respond_approval(&req1.id, true, true).unwrap();
    wait_finished(&e, &run1).await;
    assert_eq!(seen.lock().unwrap().as_slice(), ["gpt-4o-vision"]);

    // Second run in the same session: skips confirmation and succeeds directly.
    let run2 = e.start_run(&s.id, "seconda immagine".into()).await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), wait_finished(&e, &run2)).await.expect("second run finishes without waiting for approval");
    assert!(e.approvals().into_iter().all(|a| a.run_id != run2));
    assert_eq!(seen.lock().unwrap().as_slice(), ["gpt-4o-vision", "gpt-4o-vision"]);
}

#[tokio::test]
async fn session_routing_mode_override_applies_and_respects_workspace_tightening() {
    let (e, _d, ws) = engine_on(cpu_only()).await;
    let seen = Arc::new(Mutex::new(Vec::new()));
    e.register_native_runtime("llama-embedded", Arc::new(ScriptedBackend::new(vec![])));
    e.register_native_runtime("remote-openai", Arc::new(RecordingBackend { models_seen: seen.clone(), reply: "cloud".into() }));
    e.update_runtime_settings("remote-openai", serde_json::from_value(json!({"vision_model": "gpt-4o-vision"})).unwrap()).unwrap();
    e.set_config("global", "routing.mode", json!("hybrid_auto")).unwrap();
    *e.0.models.write().unwrap() = vec![local("qwen", 2.5)];

    let base = e.agent("operator").unwrap();
    e.save_agent(AgentProfile { id: "vision-override".into(), inference_profile: "auto:vision".into(), ..base }).unwrap();
    let s = e.create_session("vision-override", None).unwrap();
    assert_eq!(s.routing_mode, None);
    assert_eq!(e.routing_mode_for_session(Some(&s.id)), aiw_core::config::RoutingMode::HybridAuto);

    // Invalid mode is rejected.
    assert!(e.set_session_routing_mode(&s.id, Some("bogus")).is_err());

    // Override this sensitive chat to local_only -> auto:vision fails with Conflict (no cloud escalation).
    let s = e.set_session_routing_mode(&s.id, Some("local_only")).unwrap();
    assert_eq!(s.routing_mode.as_deref(), Some("local_only"));
    assert_eq!(e.routing_mode_for_session(Some(&s.id)), aiw_core::config::RoutingMode::LocalOnly);
    assert!(matches!(e.profile_routed_for_session("auto:vision", Some(&s.id)), Err(Error::Conflict(_))));

    // Clear override -> inherits hybrid_auto again.
    let s = e.set_session_routing_mode(&s.id, None).unwrap();
    assert_eq!(s.routing_mode, None);
    assert_eq!(e.routing_mode_for_session(Some(&s.id)), aiw_core::config::RoutingMode::HybridAuto);

    // Set session override to hybrid_auto, then tighten workspace config to local_only.
    let s = e.set_session_routing_mode(&s.id, Some("hybrid_auto")).unwrap();
    assert_eq!(s.routing_mode.as_deref(), Some("hybrid_auto"));
    std::fs::create_dir_all(ws.path().join(".aiw")).unwrap();
    std::fs::write(ws.path().join(".aiw/config.json"), r#"{"routing.mode":"local_only"}"#).unwrap();
    e.0.config.set_workspace_root(Some(ws.path()));

    // Runtime clamps the existing override to local_only, and new looser overrides are rejected.
    assert_eq!(e.routing_mode_for_session(Some(&s.id)), aiw_core::config::RoutingMode::LocalOnly);
    assert!(e.set_session_routing_mode(&s.id, Some("hybrid_ask")).is_err());
    assert!(e.set_session_routing_mode(&s.id, Some("hybrid_auto")).is_err());
    assert!(e.set_session_routing_mode(&s.id, Some("local_only")).is_ok());
}

#[tokio::test]
async fn session_routing_cannot_loosen_global_local_only() {
    let (e, _d, _w) = engine_on(cpu_only()).await;
    e.set_config("global", "routing.mode", json!("local_only")).unwrap();
    let s = e.create_session("operator", None).unwrap();
    assert!(e.set_session_routing_mode(&s.id, Some("hybrid_auto")).is_err());
    assert!(e.set_session_routing_mode(&s.id, Some("hybrid_ask")).is_err());
    assert_eq!(e.routing_mode_for_session(Some(&s.id)), aiw_core::config::RoutingMode::LocalOnly);
    e.0.store.put_doc("session_routing_mode", &s.id, &"hybrid_auto".to_string()).unwrap();
    assert_eq!(e.routing_mode_for_session(Some(&s.id)), aiw_core::config::RoutingMode::LocalOnly);
    assert!(matches!(e.profile_routed_for_session("auto:chat", Some(&s.id)), Err(Error::Conflict(_)) | Ok(_)));
    if let Ok((_, Some(plan))) = e.profile_routed_for_session("auto:chat", Some(&s.id)) {
        assert!(plan.steps.iter().all(|step| !step.remote), "a stored looser override must not add a remote step");
    }
}

#[tokio::test]
async fn remembered_cloud_approval_does_not_bypass_deny_approvals() {
    let (e, _d, _w) = engine_on(cpu_only()).await;
    let seen = Arc::new(Mutex::new(Vec::new()));
    e.register_native_runtime("remote-openai", Arc::new(RecordingBackend { models_seen: seen.clone(), reply: "cloud".into() }));
    e.set_config("global", "routing.mode", json!("hybrid_ask")).unwrap();
    let s = e.create_session("operator", None).unwrap();
    e.session_allow(&s.id).lock().unwrap().insert("cloud_escalation".into());
    let plan = RoutePlan {
        decision: aiw_core::api::RouteDecision {
            model: "gpt-4o".into(),
            wanted_context: 8192,
            candidates: vec![],
            excluded: vec![],
            notes: vec![],
        },
        steps: vec![RouteStep {
            runtime_id: "remote-openai".into(),
            runtime_name: "Cloud".into(),
            model: "gpt-4o".into(),
            context: 8192,
            gpu_layers: None,
            remote: true,
            fallback_profile: false,
            supports_vision: true,
        }],
        block_count: None,
        escalation_reason: Some("test".into()),
    };
    let denied =
        e.routed_backend(&plan, &InferenceParams::default(), "run-bg", Some(s.id.clone()), true, Some(Duration::from_millis(20))).await;
    assert!(denied.is_err(), "a background run must not escalate on a remembered approval");
    assert!(seen.lock().unwrap().is_empty(), "the remote runtime must not be started");
    let allowed = e.routed_backend(&plan, &InferenceParams::default(), "run-fg", Some(s.id), false, Some(Duration::from_millis(20))).await;
    assert!(allowed.is_ok(), "{}", allowed.as_ref().err().map(|e| e.to_string()).unwrap_or_default());
    let backend = allowed.unwrap();
    let _ = backend.chat(ChatRequest { model: "gpt-4o".into(), ..Default::default() }, CancellationToken::new()).await.unwrap();
    assert_eq!(seen.lock().unwrap().as_slice(), ["gpt-4o"]);
}

#[tokio::test]
async fn explicit_remote_profile_follows_local_only_and_hybrid_ask() {
    let (e, _d, _w) = engine_on(cpu_only()).await;
    e.register_native_runtime("remote-openai", Arc::new(ScriptedBackend::new(vec![])));
    let remote = InferenceProfile {
        id: "cloud-openai".into(),
        name: "Cloud OpenAI".into(),
        description: None,
        runtime_id: "remote-openai".into(),
        model: "gpt-4.1-mini".into(),
        params: InferenceParams::default(),
    };
    // Default `local_only`: explicit remote profiles are rejected with Error::Denied.
    let err_local = e.resolve_runtime(remote.clone()).unwrap_err();
    assert!(is_denied(&err_local), "{err_local}");
    // `hybrid_ask`: the same profile gets a one-step remote plan, so the run asks before sending.
    e.set_config("global", "routing.mode", json!("hybrid_ask")).unwrap();
    let (_, plan) = e.resolve_runtime(remote.clone()).unwrap();
    let plan = plan.expect("hybrid_ask needs a plan to confirm the remote step");
    assert!(plan.steps[0].remote && plan.steps[0].runtime_id == "remote-openai");
    // `hybrid_auto`: the explicit remote profile is allowed without a confirmation plan.
    e.set_config("global", "routing.mode", json!("hybrid_auto")).unwrap();
    let (_, plan) = e.resolve_runtime(remote.clone()).unwrap();
    assert!(plan.is_none());
    // Remote models switched off: refused with the message that names the switch that unblocks it.
    e.set_config("global", "privacy.allow_cloud_models", json!(false)).unwrap();
    let err = e.resolve_runtime(remote).unwrap_err();
    assert_eq!(err.status(), 403, "{err}");
    assert_eq!(err.code(), Some("cloud_egress_blocked"), "{err}");
}

#[tokio::test]
async fn centralized_egress_guard_blocks_gateway_proactive_and_workflow_paths() {
    use aiw_workflow::WorkflowHost;

    struct HangingBackend;
    #[async_trait::async_trait]
    impl ChatBackend for HangingBackend {
        async fn list_models(&self) -> Result<Vec<String>> {
            Ok(vec![])
        }
        async fn chat(&self, _req: ChatRequest, cancel: CancellationToken) -> Result<DeltaStream> {
            use futures::StreamExt;
            Ok(futures::stream::once(async move {
                cancel.cancelled().await;
                Err(Error::Cancelled)
            })
            .boxed())
        }
    }

    let (e, _d, _w) = engine_on(cpu_only()).await;
    e.register_native_runtime("remote-openai", Arc::new(ScriptedBackend::new(vec![])));
    e.register_native_runtime("aiw-peer", Arc::new(ScriptedBackend::new(vec![])));
    e.register_native_runtime("llama-embedded", Arc::new(HangingBackend));

    let remote_prof = InferenceProfile {
        id: "cloud-gw".into(),
        name: "Cloud GW".into(),
        description: None,
        runtime_id: "remote-openai".into(),
        model: "gpt-4o".into(),
        params: InferenceParams::default(),
    };
    let local_prof = InferenceProfile {
        id: "local-gw".into(),
        name: "Local GW".into(),
        description: None,
        runtime_id: "llama-embedded".into(),
        model: "local-m".into(),
        params: InferenceParams::default(),
    };
    e.save_profile(remote_prof.clone()).unwrap();
    e.save_profile(local_prof).unwrap();
    // Point `default` at the remote profile to verify fallback_profile skips it when blocked.
    let mut default_remote = remote_prof.clone();
    default_remote.id = "default".into();
    e.save_profile(default_remote).unwrap();

    // 1. With privacy.allow_cloud_models = false:
    e.set_config("global", "routing.mode", json!("hybrid_auto")).unwrap();
    e.set_config("global", "privacy.allow_cloud_models", json!(false)).unwrap();

    // Gateway by remote profile id -> Error::Denied
    let err = e.gateway_backend("cloud-gw").await.err().expect("remote profile must be blocked");
    assert!(is_denied(&err), "{err}");

    // Gateway by `remote-openai/...` -> Error::Denied
    let err = e.gateway_backend("remote-openai/gpt-4o").await.err().expect("remote-openai/... must be blocked");
    assert!(is_denied(&err), "{err}");

    // Gateway fallback fails closed when explicit `default` is remote, and skips remote profiles when `default` is absent
    let err = e.gateway_backend("unknown-model").await.err().expect("remote default profile must fail closed");
    assert!(is_denied(&err), "{err}");
    e.0.store.delete_doc("profile", "default").unwrap();
    let (_, fallback_model) = e.gateway_backend("unknown-model").await.expect("fallback must pick local profile");
    assert_eq!(fallback_model, "local-m");

    // Proactive ask_once -> Error::Denied
    let err = e
        .ask_once(&remote_prof, vec![aiw_runtimes::Msg::user("ping")], &CancellationToken::new())
        .await
        .expect_err("ask_once must block remote profile");
    assert!(is_denied(&err), "{err}");

    // WorkflowHost::complete with remote profile -> Error::Denied
    let wf_cancel = CancellationToken::new();
    let host = crate::host::EngineHost::new(e.clone(), None, None).with_cancel(wf_cancel.clone());
    let err = host.complete("run-1", "cloud-gw", "hello").await.expect_err("workflow complete must block remote");
    assert!(is_denied(&err), "{err}");

    // WorkflowHost::complete with local profile cancels immediately when self.cancel fires (Kill Switch)
    let cancel_trigger = wf_cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(25)).await;
        cancel_trigger.cancel();
    });
    let res = tokio::time::timeout(Duration::from_secs(2), host.complete("run-2", "local-gw", "hello"))
        .await
        .expect("workflow complete must stop promptly on cancel");
    assert!(matches!(res, Err(Error::Cancelled)), "{res:?}");

    // 2. proactive_filter_model skips aiw-peer when allow_cloud_models = false or routing.mode = local_only.
    let (e2, _d2, _w2) = engine_on(cpu_only()).await;
    e2.0.store
        .put_doc(
            "peer",
            "peer-1",
            &aiw_core::api::PeerDevice {
                id: "peer-1".into(),
                name: "PeerBox".into(),
                os: "linux".into(),
                address: "http://192.0.2.1:7777".into(),
                status: "online".into(),
                shared_runtimes: vec!["qwen3-8b".into()],
                hardware: Some(aiw_core::api::PeerHardware {
                    arch: "x86_64".into(),
                    tier: "xl".into(),
                    memory_mb: 65536,
                    vram_mb: 24576,
                    accelerators: vec![],
                    unified_memory: false,
                }),
            },
        )
        .unwrap();
    let mut peer_settings = serde_json::Map::new();
    peer_settings.insert("base_url".into(), json!("http://192.0.2.1:7777/v1"));
    peer_settings.insert("api_key".into(), json!("x"));
    e2.update_runtime_settings("aiw-peer", peer_settings).unwrap();
    // allow_cloud_models = false, routing.mode = hybrid_auto -> skipped
    e2.set_config("global", "routing.mode", json!("hybrid_auto")).unwrap();
    e2.set_config("global", "privacy.allow_cloud_models", json!(false)).unwrap();
    assert!(e2.proactive_filter_model().await.is_err());
    // allow_cloud_models = true, routing.mode = local_only -> skipped
    e2.set_config("global", "privacy.allow_cloud_models", json!(true)).unwrap();
    e2.set_config("global", "routing.mode", json!("local_only")).unwrap();
    assert!(e2.proactive_filter_model().await.is_err());
    // allow_cloud_models = true, routing.mode = hybrid_auto -> allowed
    e2.set_config("global", "routing.mode", json!("hybrid_auto")).unwrap();
    let (picked, peer_name) = e2.proactive_filter_model().await.expect("peer should be allowed when hybrid + cloud enabled");
    assert_eq!(picked.runtime_id, "aiw-peer");
    assert_eq!(peer_name.as_deref(), Some("PeerBox"));
}

#[tokio::test]
async fn gateway_backend_and_models_enforce_routing_mode_and_hide_secrets() {
    let (e, _d, _w) = engine_on(cpu_only()).await;
    e.register_native_runtime("llama-embedded", Arc::new(ScriptedBackend::new(vec![])));
    e.register_native_runtime("remote-openai", Arc::new(ScriptedBackend::new(vec![])));
    e.register_native_runtime("aiw-peer", Arc::new(ScriptedBackend::new(vec![])));

    let sentinel_key = "sk-canary-secret-value-never-leak";
    let sentinel_url = "https://secret-endpoint.example.invalid/v1";
    e.update_runtime_settings(
        "remote-openai",
        serde_json::from_value(json!({
            "base_url": sentinel_url,
            "api_key": sentinel_key,
            "default_model": "gpt-4.1-mini"
        }))
        .unwrap(),
    )
    .unwrap();

    let local_profile = InferenceProfile {
        id: "local-qwen".into(),
        name: "Local Qwen".into(),
        description: None,
        runtime_id: "llama-embedded".into(),
        model: "qwen".into(),
        params: InferenceParams::default(),
    };
    let remote_openai = InferenceProfile {
        id: "cloud-openai".into(),
        name: "Cloud OpenAI".into(),
        description: None,
        runtime_id: "remote-openai".into(),
        model: "gpt-4.1-mini".into(),
        params: InferenceParams::default(),
    };
    let remote_peer = InferenceProfile {
        id: "cloud-peer".into(),
        name: "Cloud Peer".into(),
        description: None,
        runtime_id: "aiw-peer".into(),
        model: "peer-model".into(),
        params: InferenceParams::default(),
    };
    e.save_profile(local_profile).unwrap();
    e.save_profile(remote_openai.clone()).unwrap();
    e.save_profile(remote_peer.clone()).unwrap();
    // Point `default` at a remote profile to also exercise `fallback_profile()`.
    e.save_profile(InferenceProfile { id: "default".into(), ..remote_openai }).unwrap();

    for mode in ["local_only", "hybrid_ask"] {
        e.set_config("global", "routing.mode", json!(mode)).unwrap();

        let models = e.gateway_models();
        assert!(models.contains(&"local-qwen".to_string()), "local profile missing under {mode}: {models:?}");
        assert!(!models.contains(&"cloud-openai".to_string()), "remote profile leaked under {mode}: {models:?}");
        assert!(!models.contains(&"cloud-peer".to_string()), "peer profile leaked under {mode}: {models:?}");
        assert!(!models.contains(&"default".to_string()), "remote default profile leaked under {mode}: {models:?}");

        for target in ["remote-openai/x", "aiw-peer/x", "cloud-openai", "cloud-peer", "unknown-falls-back-to-default"] {
            let err = e.gateway_backend(target).await.err().unwrap_or_else(|| panic!("{target} must be denied under {mode}"));
            assert!(is_denied(&err), "{target} under {mode}: {err}");
            let msg = err.to_string();
            assert!(!msg.contains(sentinel_key), "error leaked api_key: {msg}");
            assert!(!msg.contains(sentinel_url), "error leaked base_url: {msg}");
        }

        // Local gateway profiles remain usable under both local_only and hybrid_ask.
        let (_backend, model) = e.gateway_backend("local-qwen").await.unwrap();
        assert_eq!(model, "qwen");
    }

    // Under hybrid_auto, remote profiles and runtime/model gateway targets are allowed.
    e.set_config("global", "routing.mode", json!("hybrid_auto")).unwrap();
    let models = e.gateway_models();
    assert!(models.contains(&"cloud-openai".to_string()), "{models:?}");
    assert!(models.contains(&"cloud-peer".to_string()), "{models:?}");
    assert_eq!(e.gateway_backend("remote-openai/x").await.unwrap().1, "x");
    assert_eq!(e.gateway_backend("aiw-peer/x").await.unwrap().1, "x");
    assert_eq!(e.gateway_backend("cloud-openai").await.unwrap().1, "gpt-4.1-mini");
    assert_eq!(e.gateway_backend("unknown-falls-back-to-default").await.unwrap().1, "gpt-4.1-mini");
}

#[tokio::test]
async fn gateway_embeddings_enforce_routing_mode_and_cloud_egress() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct CountingEmbedBackend {
        calls: Arc<AtomicUsize>,
    }

    #[async_trait::async_trait]
    impl ChatBackend for CountingEmbedBackend {
        async fn list_models(&self) -> Result<Vec<String>> {
            Ok(vec![])
        }
        async fn chat(&self, _req: ChatRequest, _cancel: CancellationToken) -> Result<DeltaStream> {
            Err(Error::Unsupported("solo embedding".into()))
        }
        async fn embed(&self, _model: &str, texts: &[String]) -> Result<Vec<Vec<f32>>> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(texts.iter().map(|t| vec![t.len() as f32, 1.0]).collect())
        }
    }

    let (e, _d, _w) = engine_on(cpu_only()).await;
    let remote_calls = Arc::new(AtomicUsize::new(0));
    let peer_calls = Arc::new(AtomicUsize::new(0));
    e.register_native_runtime("remote-openai", Arc::new(CountingEmbedBackend { calls: remote_calls.clone() }));
    e.register_native_runtime("aiw-peer", Arc::new(CountingEmbedBackend { calls: peer_calls.clone() }));

    let remote_embed_profile = InferenceProfile {
        id: "cloud-embed".into(),
        name: "Cloud Embed".into(),
        description: None,
        runtime_id: "remote-openai".into(),
        model: "text-embedding-3-small".into(),
        params: InferenceParams::default(),
    };
    e.save_profile(remote_embed_profile).unwrap();

    let input = vec!["routing-policy-canary".to_string()];

    for mode in ["local_only", "hybrid_ask"] {
        e.set_config("global", "routing.mode", json!(mode)).unwrap();
        e.set_config("global", "privacy.allow_cloud_models", json!(true)).unwrap();

        for target in ["remote-openai/text-embedding-3-small", "aiw-peer/text-embedding-3-small", "cloud-embed"] {
            let err = e.embed_texts(target, &input).await.err().unwrap_or_else(|| panic!("{target} must be denied under {mode}"));
            assert!(is_denied(&err), "{target} under {mode}: {err}");
            assert_eq!(err.status(), 403, "{target} under {mode}: {err}");
        }

        // Unrecognized bare OpenAI model name falls back to local Auto (None -> 503), never remote.
        assert!(e.embed_texts("text-embedding-3-small", &input).await.unwrap().is_none());
        assert_eq!(remote_calls.load(Ordering::SeqCst), 0, "remote backend must not be called under {mode}");
        assert_eq!(peer_calls.load(Ordering::SeqCst), 0, "peer backend must not be called under {mode}");
    }

    // Under hybrid_auto with allow_cloud_models = false: still denied.
    e.set_config("global", "routing.mode", json!("hybrid_auto")).unwrap();
    e.set_config("global", "privacy.allow_cloud_models", json!(false)).unwrap();
    for target in ["remote-openai/text-embedding-3-small", "aiw-peer/text-embedding-3-small", "cloud-embed"] {
        let err = e.embed_texts(target, &input).await.err().unwrap_or_else(|| panic!("{target} must be denied when cloud is off"));
        assert!(is_denied(&err), "{target}: {err}");
        assert_eq!(err.status(), 403, "{target}: {err}");
    }
    assert_eq!(remote_calls.load(Ordering::SeqCst), 0);
    assert_eq!(peer_calls.load(Ordering::SeqCst), 0);

    // Under hybrid_auto with allow_cloud_models = true: allowed.
    e.set_config("global", "privacy.allow_cloud_models", json!(true)).unwrap();
    let (m1, v1) = e.embed_texts("remote-openai/text-embedding-3-small", &input).await.unwrap().expect("remote-openai allowed");
    assert_eq!((m1.as_str(), v1.len()), ("text-embedding-3-small", 1));
    let (m2, v2) = e.embed_texts("aiw-peer/text-embedding-3-small", &input).await.unwrap().expect("aiw-peer allowed");
    assert_eq!((m2.as_str(), v2.len()), ("text-embedding-3-small", 1));
    let (m3, v3) = e.embed_texts("cloud-embed", &input).await.unwrap().expect("cloud-embed profile allowed");
    assert_eq!((m3.as_str(), v3.len()), ("text-embedding-3-small", 1));
    assert_eq!(remote_calls.load(Ordering::SeqCst), 2);
    assert_eq!(peer_calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn workspace_tightened_local_only_blocks_remote_profiles_auto_and_host() {
    use aiw_agent::RunHost;
    use aiw_workflow::WorkflowHost;

    let (e, _d, ws) = engine_on(cpu_only()).await;
    e.register_native_runtime("remote-openai", Arc::new(ScriptedBackend::new(vec![ScriptedBackend::text_turn("cloud ok")])));
    e.register_native_runtime("aiw-peer", Arc::new(ScriptedBackend::new(vec![])));
    e.update_runtime_settings("remote-openai", serde_json::from_value(json!({"default_model": "gpt-4.1-mini"})).unwrap()).unwrap();

    let remote_openai = InferenceProfile {
        id: "cloud-openai".into(),
        name: "Cloud OpenAI".into(),
        description: None,
        runtime_id: "remote-openai".into(),
        model: "gpt-4.1-mini".into(),
        params: InferenceParams::default(),
    };
    e.save_profile(remote_openai.clone()).unwrap();

    let mut auto_remote = auto_profile("gpt-4.1-mini");
    auto_remote.params.allow_remote = true;
    let auto_local_only = auto_profile("gpt-4.1-mini");

    // Global hybrid_auto allows direct remote and custom auto with allow_remote=true,
    // while respecting allow_remote=false on custom auto profiles.
    e.set_config("global", "routing.mode", json!("hybrid_auto")).unwrap();
    assert!(e.resolve_runtime(remote_openai.clone()).is_ok());
    assert!(e.resolve_runtime(auto_remote.clone()).is_ok());
    assert!(e.resolve_runtime(auto_local_only.clone()).is_err(), "custom auto with allow_remote=false must not escalate");

    // Workspace tightens routing.mode to local_only via .aiw/config.json.
    std::fs::create_dir_all(ws.path().join(".aiw")).unwrap();
    std::fs::write(ws.path().join(".aiw/config.json"), r#"{"routing.mode":"local_only"}"#).unwrap();
    e.0.config.set_workspace_root(Some(ws.path()));
    assert_eq!(e.routing_mode(), aiw_core::config::RoutingMode::LocalOnly);

    // Direct remote profile and custom auto with allow_remote=true are blocked.
    assert!(e.resolve_runtime(remote_openai.clone()).as_ref().err().is_some_and(is_denied));
    assert!(e.resolve_runtime(auto_remote.clone()).as_ref().err().is_some_and(is_denied));

    // EngineHost::backend and WorkflowHost::complete also fail closed under local_only.
    let host = crate::host::EngineHost::new(e.clone(), None, None);
    let err_backend = host.backend(&remote_openai).await.err().expect("Host::backend must deny remote under local_only");
    assert!(is_denied(&err_backend), "{err_backend}");
    let err_complete = host.complete("run-1", "cloud-openai", "ping").await.unwrap_err();
    assert!(is_denied(&err_complete), "{err_complete}");

    // Under workspace-tightened hybrid_ask, direct non-interactive host calls also fail closed.
    std::fs::write(ws.path().join(".aiw/config.json"), r#"{"routing.mode":"hybrid_ask"}"#).unwrap();
    e.0.config.set_workspace_root(Some(ws.path()));
    assert_eq!(e.routing_mode(), aiw_core::config::RoutingMode::HybridAsk);
    let err_backend_ask = host.backend(&remote_openai).await.err().expect("direct Host::backend must deny remote under hybrid_ask");
    assert!(is_denied(&err_backend_ask), "{err_backend_ask}");
    let err_complete_ask = host.complete("run-2", "cloud-openai", "ping").await.unwrap_err();
    assert!(is_denied(&err_complete_ask), "{err_complete_ask}");

    // Removing the workspace tightening restores hybrid_auto and allows Host::complete.
    std::fs::write(ws.path().join(".aiw/config.json"), "{}").unwrap();
    e.0.config.set_workspace_root(Some(ws.path()));
    assert_eq!(e.routing_mode(), aiw_core::config::RoutingMode::HybridAuto);
    let text = host.complete("run-3", "cloud-openai", "ping").await.unwrap();
    assert_eq!(text, "cloud ok");
}

#[tokio::test]
async fn auto_vision_image_triggers_consent_under_ask_and_privacy_notice_under_strip() {
    use aiw_core::api::AttachmentUpload;
    use aiw_runtimes::privacy::IMAGE_STRIPPED_NOTICE;
    use aiw_runtimes::{ContentPart, MsgContent};
    use base64::Engine as _;
    use futures::StreamExt as _;

    // Minimal valid 1x1 PNG bytes.
    const PNG_1X1: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00,
        0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90, 0x77, 0x53, 0xDE, 0x00, 0x00, 0x00, 0x0C, 0x49, 0x44, 0x41, 0x54, 0x08, 0xD7, 0x63,
        0xF8, 0xCF, 0xC0, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xDD, 0x8D, 0xB0, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE,
        0x42, 0x60, 0x82,
    ];

    struct CapturingCloudBackend {
        requests: Arc<Mutex<Vec<aiw_runtimes::ChatRequest>>>,
    }
    #[async_trait::async_trait]
    impl ChatBackend for CapturingCloudBackend {
        async fn list_models(&self) -> Result<Vec<String>> {
            Ok(vec!["gpt-4o-vision".into()])
        }
        async fn chat(&self, req: aiw_runtimes::ChatRequest, _: CancellationToken) -> Result<aiw_runtimes::DeltaStream> {
            self.requests.lock().unwrap().push(req);
            Ok(futures::stream::iter(vec![
                Ok(aiw_runtimes::ChatDelta::Text("fatto".into())),
                Ok(aiw_runtimes::ChatDelta::Done { finish_reason: Some("stop".into()) }),
            ])
            .boxed())
        }
    }

    let (e, _d, _w) = engine_on(cpu_only()).await;
    let captured = Arc::new(Mutex::new(Vec::new()));
    e.register_native_runtime("llama-embedded", Arc::new(ScriptedBackend::new(vec![])));
    e.register_native_runtime("remote-openai", Arc::new(CapturingCloudBackend { requests: captured.clone() }));
    e.update_runtime_settings(
        "remote-openai",
        serde_json::from_value(json!({"default_model": "gpt-4o-mini", "vision_model": "gpt-4o-vision"})).unwrap(),
    )
    .unwrap();
    e.set_config("global", "routing.mode", json!("hybrid_auto")).unwrap();
    *e.0.models.write().unwrap() = vec![local("qwen", 2.5)];
    let base = e.agent("operator").unwrap();
    e.save_agent(AgentProfile { id: "vision-consent".into(), inference_profile: "auto:vision".into(), ..base }).unwrap();

    let img_upload = || AttachmentUpload {
        name: "screen.png".into(),
        mime: "image/png".into(),
        data: base64::engine::general_purpose::STANDARD.encode(PNG_1X1),
    };

    // 1. Default `ask` policy: triggers `cloud_image_consent`; allowing once sends the image.
    let s1 = e.create_session("vision-consent", None).unwrap();
    let run1 =
        e.start_run_attach(&s1.id, "Analizza lo screenshot per alice@example.com".into(), None, None, vec![img_upload()]).await.unwrap();
    let req1 = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(a) = e.approvals().into_iter().find(|a| a.run_id == run1) {
                break a;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("cloud_image_consent approval under ask policy");
    assert_eq!(req1.tool, "cloud_image_consent");
    assert_eq!(req1.args["image_count"], 1);
    e.respond_approval(&req1.id, true, false).unwrap();
    wait_finished(&e, &run1).await;

    let sent1 = captured.lock().unwrap().pop().expect("request sent after allow once");
    let has_img1 = sent1
        .messages
        .iter()
        .any(|m| matches!(&m.content, Some(MsgContent::Parts(parts)) if parts.iter().any(|p| matches!(p, ContentPart::ImageUrl { .. }))));
    assert!(has_img1, "image should be sent when user clicks Allow image once");
    let priv1: Vec<serde_json::Value> = e
        .run_events(&run1)
        .iter()
        .filter_map(|ev| match &ev.event.event {
            AgEvent::Custom { name, value } if name == PRIVACY_EVENT => Some(value.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(priv1.len(), 1);
    assert_eq!(priv1[0]["sent_images"], 1);
    assert_eq!(priv1[0]["stripped_images"], 0);
    // At least the e-mail in the prompt; on Windows the count is 2 (something else in the request also matches), so no exact value.
    assert!(priv1[0]["masked_pii"].as_u64().unwrap_or(0) >= 1, "{}", priv1[0]);
    assert!(!serde_json::to_string(&priv1[0]).unwrap().contains("alice@example.com"));

    // 2. Under `ask` policy, denying ("Keep stripped") strips the image and emits aiw.privacy with stripped_images = 1.
    let s2 = e.create_session("vision-consent", None).unwrap();
    let run2 = e.start_run_attach(&s2.id, "Descrivi la schermata".into(), None, None, vec![img_upload()]).await.unwrap();
    let req2 = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(a) = e.approvals().into_iter().find(|a| a.run_id == run2) {
                break a;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("cloud_image_consent approval");
    e.respond_approval(&req2.id, false, false).unwrap();
    wait_finished(&e, &run2).await;

    let sent2 = captured.lock().unwrap().pop().expect("request sent with stripped image");
    let sent2_str = serde_json::to_string(&sent2).unwrap();
    assert!(sent2_str.contains(IMAGE_STRIPPED_NOTICE));
    assert!(!sent2_str.contains("data:image/png"));
    let priv2: Vec<serde_json::Value> = e
        .run_events(&run2)
        .iter()
        .filter_map(|ev| match &ev.event.event {
            AgEvent::Custom { name, value } if name == PRIVACY_EVENT => Some(value.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(priv2[0]["stripped_images"], 1);
    assert_eq!(priv2[0]["sent_images"], 0);

    // 3. Under `strip` policy: no consent prompt, strips image and emits aiw.privacy notice.
    e.set_config("global", "privacy.cloud_image_policy", json!("strip")).unwrap();
    let s3 = e.create_session("vision-consent", None).unwrap();
    let run3 = e.start_run_attach(&s3.id, "Guarda questa immagine".into(), None, None, vec![img_upload()]).await.unwrap();
    wait_finished(&e, &run3).await;
    assert!(e.approvals().into_iter().all(|a| a.run_id != run3));
    let priv3: Vec<serde_json::Value> = e
        .run_events(&run3)
        .iter()
        .filter_map(|ev| match &ev.event.event {
            AgEvent::Custom { name, value } if name == PRIVACY_EVENT => Some(value.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(priv3.len(), 1);
    assert_eq!(priv3[0]["image_policy"], "strip");
    assert_eq!(priv3[0]["stripped_images"], 1);
    assert_eq!(priv3[0]["sent_images"], 0);
}

#[tokio::test]
async fn non_loopback_sidecar_enforces_solo_locale_local_only_and_hybrid_ask() {
    use aiw_agent::RunHost as _;

    // 1. Router `rank` / `evaluate` excludes a non-loopback sidecar when allow_remote is false,
    //    and includes it as a remote candidate when allow_remote is true.
    let mut rts = fleet("linux", "x86_64", &[], &["ollama"]);
    let ollama = rts.iter_mut().find(|r| r.id == "ollama").unwrap();
    ollama.is_external = true;
    ollama.endpoint = Some("http://192.0.2.50:11434".into());
    ollama.loaded_models = vec!["qwen2.5:7b".into()];

    let d = cpu_only();
    let spec = gguf(4.0);
    let blocked = rank(&RouteInput {
        model: &spec,
        want_context: 8192,
        device: &d,
        runtimes: &rts,
        peers: &[],
        allow_remote: false,
        task: None,
        require_vision: false,
        skips: &[],
        embedded_accelerators: &["cpu"],
    });
    assert!(!ids(&blocked).contains(&"ollama"), "external sidecar must not be ranked when allow_remote=false");
    assert!(why(&blocked, "ollama").contains("server remoto"), "external sidecar must be excluded as remote: {}", why(&blocked, "ollama"));
    assert!(blocked.excluded.iter().find(|e| e.runtime_id == "ollama").unwrap().remote);

    let allowed = rank(&RouteInput {
        model: &spec,
        want_context: 8192,
        device: &d,
        runtimes: &rts,
        peers: &[],
        allow_remote: true,
        task: None,
        require_vision: false,
        skips: &[],
        embedded_accelerators: &["cpu"],
    });
    let cand = allowed.candidates.iter().find(|c| c.runtime_id == "ollama").expect("external sidecar ranked when allow_remote=true");
    assert!(cand.remote, "external sidecar candidate must be marked remote");
    assert!(
        allowed.notes.iter().any(|n| n.contains("server remoto")),
        "external sidecar should emit remote memory note: {:?}",
        allowed.notes
    );

    // 2. Engine-level checks: Solo locale (`privacy.allow_cloud_models = false`) blocks
    //    resolve_runtime_with_mode, EngineHost::backend, and resolve_auto_profile_with_mode default fallback.
    let (e, _d, _w) = engine_on(cpu_only()).await;
    e.register_native_runtime("ollama", Arc::new(ScriptedBackend::new(vec![ScriptedBackend::text_turn("ok")])));
    e.update_runtime_settings("ollama", serde_json::from_value(json!({"base_url": "http://192.0.2.50:11434"})).unwrap()).unwrap();
    assert!(e.is_remote_runtime("ollama"));

    let sidecar_profile = defaults::profile("Remote Ollama".to_string(), "ollama", "qwen2.5:7b", 8192, false);
    e.save_profile(InferenceProfile { id: "default".into(), ..sidecar_profile.clone() }).unwrap();

    e.set_config("global", "privacy.allow_cloud_models", json!(false)).unwrap();
    let err = e.resolve_runtime_with_mode(sidecar_profile.clone(), aiw_core::config::RoutingMode::HybridAuto).unwrap_err();
    assert!(is_denied(&err), "Solo locale must block explicit external sidecar: {err:?}");

    let host = crate::host::EngineHost::new(e.clone(), None, None);
    assert!(host.is_remote_runtime("ollama"));
    let host_err = host.backend(&sidecar_profile).await.err().expect("EngineHost::backend must block external sidecar");
    assert!(is_denied(&host_err), "expected Denied, got {host_err:?}");

    // Default fallback in resolve_auto_profile_with_mode must also skip the non-loopback sidecar.
    let auto_err = e.resolve_auto_profile_with_mode(AdviserTask::Chat, aiw_core::config::RoutingMode::HybridAuto).unwrap_err();
    assert!(matches!(auto_err, Error::Conflict(_)), "external sidecar default must not be used under Solo locale: {auto_err:?}");

    // 3. Re-enable cloud models and set hybrid_ask: explicit external sidecar requires cloud_escalation confirmation.
    e.set_config("global", "privacy.allow_cloud_models", json!(true)).unwrap();
    e.set_config("global", "routing.mode", json!("hybrid_ask")).unwrap();
    let (resolved, plan) = e.resolve_runtime_with_mode(sidecar_profile.clone(), aiw_core::config::RoutingMode::HybridAsk).unwrap();
    assert_eq!(resolved.runtime_id, "ollama");
    let plan = plan.expect("hybrid_ask on explicit external sidecar must produce a RoutePlan");
    assert!(plan.steps[0].remote, "primary step for external sidecar must have remote=true");

    let base = e.agent("operator").unwrap();
    e.save_agent(AgentProfile { id: "ext-ollama".into(), inference_profile: "default".into(), ..base }).unwrap();
    let ses = e.create_session("ext-ollama", None).unwrap();
    let run_id = e.start_run(&ses.id, "ciao".into()).await.unwrap();
    let req = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(a) = e.approvals().into_iter().find(|a| a.run_id == run_id) {
                break a;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("cloud_escalation approval must be requested for external sidecar under hybrid_ask");
    assert_eq!(req.tool, "cloud_escalation");
    assert_eq!(req.args["runtime"], "ollama");
    e.respond_approval(&req.id, true, false).unwrap();
    wait_finished(&e, &run_id).await;

    // 4. Loopback sidecar (`127.0.0.1`) runs locally without blocks or prompts even under Solo locale.
    e.update_runtime_settings("ollama", serde_json::from_value(json!({"base_url": "http://127.0.0.1:11434"})).unwrap()).unwrap();
    assert!(!e.is_remote_runtime("ollama"));
    assert!(!host.is_remote_runtime("ollama"));
    e.set_config("global", "privacy.allow_cloud_models", json!(false)).unwrap();
    let (local_prof, local_plan) = e.resolve_runtime_with_mode(sidecar_profile.clone(), aiw_core::config::RoutingMode::LocalOnly).unwrap();
    assert_eq!(local_prof.runtime_id, "ollama");
    assert!(local_plan.is_none());
    assert!(host.backend(&sidecar_profile).await.is_ok());
    let auto_local = e.resolve_auto_profile_with_mode(AdviserTask::Chat, aiw_core::config::RoutingMode::LocalOnly).unwrap();
    assert_eq!(auto_local.runtime_id, "ollama");
}

#[tokio::test]
async fn single_candidate_lazy_embedded_steps_down_gpu_and_context_on_request_oom() {
    struct LazyEmbedded {
        ctx: u32,
        gpu_layers: Option<i32>,
        fail_above_gpu: i32,
        fail_above_ctx: u32,
    }
    #[async_trait::async_trait]
    impl ChatBackend for LazyEmbedded {
        async fn list_models(&self) -> Result<Vec<String>> {
            Ok(vec![])
        }
        fn served_context(&self) -> Option<u32> {
            Some(self.ctx)
        }
        async fn chat(&self, _: ChatRequest, _: CancellationToken) -> Result<DeltaStream> {
            use futures::StreamExt;
            let gpu_oom = matches!(self.gpu_layers, Some(g) if g < 0 || g > self.fail_above_gpu);
            if gpu_oom || self.ctx > self.fail_above_ctx {
                return Ok(futures::stream::iter(vec![Err(Error::Runtime(
                    "allocazione contesto fallita: memoria insufficiente: null return from llama cpp".into(),
                ))])
                .boxed());
            }
            let reply = format!("ok gpu={:?} ctx={}", self.gpu_layers, self.ctx);
            Ok(futures::stream::iter(vec![Ok(ChatDelta::Text(reply)), Ok(ChatDelta::Done { finish_reason: Some("stop".into()) })]).boxed())
        }
    }

    type AttemptLog = Arc<Mutex<Vec<(String, u32, Option<i32>)>>>;
    type NoteLog = Arc<Mutex<Vec<(Option<i32>, u32, String)>>>;

    let mut p = plan(&["llama-embedded"]).with_block_count(Some(8));
    p.steps[0].gpu_layers = Some(-1);
    let attempts: AttemptLog = Default::default();
    let notified: NoteLog = Default::default();
    let (a2, n2) = (attempts.clone(), notified.clone());
    let mem = Arc::new(FailureMemory::default());
    let env = Arc::new(RouteEnv {
        starter: Box::new(move |step, ctx, gpu_layers, _policy| {
            a2.lock().unwrap().push((step.runtime_id.clone(), ctx, gpu_layers));
            Box::pin(async move {
                Ok(Arc::new(LazyEmbedded { ctx, gpu_layers, fail_above_gpu: 0, fail_above_ctx: 4096 }) as Arc<dyn ChatBackend>)
            })
        }),
        memory: mem.clone(),
        notify: Box::new(move |to, _from, note| n2.lock().unwrap().push((to.gpu_layers, to.context, note.to_string()))),
        confirm_remote: None,
    });

    let b = build_routed(&p, env).await.unwrap();
    assert_eq!(b.served_context(), Some(8192));
    assert_eq!(said(&b).await.unwrap(), "ok gpu=Some(0) ctx=4096");
    // After request-time step-down, served_context() reflects the reduced context window.
    assert_eq!(b.served_context(), Some(4096));
    assert_eq!(
        attempts.lock().unwrap().as_slice(),
        [
            ("llama-embedded".into(), 8192, Some(-1)),
            ("llama-embedded".into(), 8192, Some(4)),
            ("llama-embedded".into(), 8192, Some(2)),
            ("llama-embedded".into(), 8192, Some(1)),
            ("llama-embedded".into(), 8192, Some(0)),
            ("llama-embedded".into(), 4096, Some(0)),
        ]
    );
    // Exactly one aiw.runtime notification emitted when the stepped-down attempt succeeds.
    let notes = notified.lock().unwrap();
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert_eq!(notes[0].0, Some(0));
    assert_eq!(notes[0].1, 4096);
    assert!(notes[0].2.contains("uso solo CPU e contesto 4096"), "{:?}", notes[0].2);
    // FailureMemory recorded the last failing ceiling (8192, CPU-only) even for a single-candidate plan.
    let skips = mem.skips("m");
    assert_eq!(skips.len(), 1);
    assert_eq!(
        (skips[0].runtime_id.as_str(), skips[0].kind, skips[0].context, skips[0].gpu_layers),
        ("llama-embedded", FailureKind::Memory, Some(8192), Some(0))
    );
}

#[tokio::test]
async fn multi_candidate_lazy_embedded_exhausts_gpu_and_context_before_switching_runtime() {
    struct AlwaysOomStream;
    #[async_trait::async_trait]
    impl ChatBackend for AlwaysOomStream {
        async fn list_models(&self) -> Result<Vec<String>> {
            Ok(vec![])
        }
        async fn chat(&self, _: ChatRequest, _: CancellationToken) -> Result<DeltaStream> {
            use futures::StreamExt;
            Ok(futures::stream::iter(vec![Err(Error::Runtime(
                "caricamento di /models/qwen.gguf fallito: memoria insufficiente: null result from llama cpp".into(),
            ))])
            .boxed())
        }
    }

    type AttemptLog = Arc<Mutex<Vec<(String, u32, Option<i32>)>>>;
    let mut p = plan(&["llama-embedded", "ollama"]).with_block_count(Some(8));
    p.steps[0].gpu_layers = Some(-1);
    p.steps[1].gpu_layers = None;
    let attempts: AttemptLog = Default::default();
    let notified: Arc<Mutex<Vec<(String, String)>>> = Default::default();
    let (a2, n2) = (attempts.clone(), notified.clone());
    let mem = Arc::new(FailureMemory::default());
    let env = Arc::new(RouteEnv {
        starter: Box::new(move |step, ctx, gpu_layers, _policy| {
            a2.lock().unwrap().push((step.runtime_id.clone(), ctx, gpu_layers));
            let rt = step.runtime_id.clone();
            Box::pin(async move {
                if rt == "llama-embedded" {
                    Ok(Arc::new(AlwaysOomStream) as Arc<dyn ChatBackend>)
                } else {
                    Ok(Arc::new(ScriptedBackend::new(vec![ScriptedBackend::text_turn("da ollama")])) as Arc<dyn ChatBackend>)
                }
            })
        }),
        memory: mem.clone(),
        notify: Box::new(move |to, _from, note| n2.lock().unwrap().push((to.runtime_id.clone(), note.to_string()))),
        confirm_remote: None,
    });

    let b = build_routed(&p, env).await.unwrap();
    assert_eq!(said(&b).await.unwrap(), "da ollama");
    assert_eq!(
        attempts.lock().unwrap().as_slice(),
        [
            ("llama-embedded".into(), 8192, Some(-1)),
            ("llama-embedded".into(), 8192, Some(4)),
            ("llama-embedded".into(), 8192, Some(2)),
            ("llama-embedded".into(), 8192, Some(1)),
            ("llama-embedded".into(), 8192, Some(0)),
            ("llama-embedded".into(), 4096, Some(0)),
            ("llama-embedded".into(), 2048, Some(0)),
            ("ollama".into(), 8192, None),
        ]
    );
    // Only the cross-runtime switch notification is emitted (no spurious in-place notifications).
    let notes = notified.lock().unwrap();
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert_eq!(notes[0].0, "ollama");
    assert!(notes[0].1.contains("non ha abbastanza memoria: uso ollama"), "{:?}", notes[0].1);
    let skips = mem.skips("m");
    assert_eq!(skips.len(), 1);
    assert_eq!((skips[0].context, skips[0].gpu_layers), (Some(MIN_CONTEXT), Some(0)));
}

#[tokio::test]
async fn single_candidate_mid_stream_oom_never_retries() {
    let mut p = plan(&["llama-embedded"]).with_block_count(Some(8));
    p.steps[0].gpu_layers = Some(-1);
    let (env, starts, notes) = scripted(vec![("llama-embedded", Behaviour::FailsAfterAToken)]);
    let b = build_routed(&p, env).await.unwrap();
    let err = said(&b).await.unwrap_err();
    assert!(err.to_string().contains("out of memory"), "{err}");
    assert_eq!(starts.lock().unwrap().len(), 1, "mid-stream OOM must not retry");
    assert!(notes.lock().unwrap().is_empty());
}

#[tokio::test]
async fn request_time_oom_backoff_stops_immediately_when_cancelled() {
    type AttemptLog = Arc<Mutex<Vec<(u32, Option<i32>)>>>;
    let cancel = CancellationToken::new();
    let cancel_in_starter = cancel.clone();
    let mut p = plan(&["llama-embedded"]).with_block_count(Some(8));
    p.steps[0].gpu_layers = Some(-1);
    let attempts: AttemptLog = Default::default();
    let a2 = attempts.clone();
    let env = Arc::new(RouteEnv {
        starter: Box::new(move |_step, ctx, gpu_layers, _policy| {
            let count = {
                let mut g = a2.lock().unwrap();
                g.push((ctx, gpu_layers));
                g.len()
            };
            if count == 2 {
                // Cancel as soon as the first step-down attempt is created.
                cancel_in_starter.cancel();
            }
            Box::pin(async move { Ok(Arc::new(Failing("out of memory".into())) as Arc<dyn ChatBackend>) })
        }),
        memory: Arc::new(FailureMemory::default()),
        notify: Box::new(|_, _, _| {}),
        confirm_remote: None,
    });

    let b = build_routed(&p, env).await.unwrap();
    let err = b.chat(ChatRequest { model: "m".into(), ..Default::default() }, cancel).await.err().expect("cancelled run must fail");
    assert!(err.to_string().contains("out of memory"), "{err}");
    // Initial start (-1) + first step-down (4), then stopped immediately on cancellation before trying 2/1/0/context halving.
    assert_eq!(attempts.lock().unwrap().as_slice(), [(8192, Some(-1)), (8192, Some(4))]);
}

async fn spawn_sidecar_http_server(
    oom_above_ctx: u32,
    served_ctx: Arc<std::sync::atomic::AtomicU32>,
) -> (String, tokio::task::JoinHandle<()>) {
    use axum::{
        http::StatusCode,
        response::IntoResponse,
        routing::{get, post},
        Json, Router,
    };
    let ctx_for_chat = served_ctx.clone();
    let app = Router::new()
        .route("/models", get(|| async { Json(serde_json::json!({"data": [{"id": "m"}]})) }))
        .route(
            "/chat/completions",
            post(move || {
                let ctx_now = ctx_for_chat.load(std::sync::atomic::Ordering::SeqCst);
                async move {
                    if ctx_now > oom_above_ctx {
                        return (
                            StatusCode::INTERNAL_SERVER_ERROR,
                            Json(serde_json::json!({"error": {"message": "CUDA error: out of memory allocating KV cache"}})),
                        )
                            .into_response();
                    }
                    let sse = format!(
                        "data: {{\"choices\":[{{\"delta\":{{\"content\":\"ok ctx={ctx_now}\"}}}}]}}\n\ndata: {{\"choices\":[{{\"delta\":{{}},\"finish_reason\":\"stop\"}}]}}\n\ndata: [DONE]\n\n"
                    );
                    (StatusCode::OK, [("content-type", "text/event-stream")], sse).into_response()
                }
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (format!("http://{addr}"), handle)
}

#[tokio::test]
async fn running_sidecar_oom_halving_restarts_via_registry_and_records_only_real_ceiling() {
    use aiw_runtimes::{BackendOptions, RestartPolicy};
    use std::sync::atomic::{AtomicU32, Ordering};

    let dir = tempfile::tempdir().unwrap();
    let reg = Arc::new(RuntimeRegistry::new("linux", None, vec![], dir.path().to_path_buf()));
    let fake_bin = dir.path().join("llama-server");
    std::fs::write(&fake_bin, b"").unwrap();
    let fake_model = dir.path().join("m.gguf");
    std::fs::write(&fake_model, b"").unwrap();
    reg.update_settings("llama-server", serde_json::json!({"binary": fake_bin.display().to_string()}).as_object().unwrap().clone())
        .unwrap();
    let model_path = fake_model.clone();
    reg.set_model_resolver(Arc::new(move |_| Some(model_path.clone())));

    let served_ctx = Arc::new(AtomicU32::new(8192));
    let (ep, server_handle) = spawn_sidecar_http_server(4096, served_ctx.clone()).await;

    type RestartLog = Arc<Mutex<Vec<(Option<u32>, Option<u32>)>>>;
    let restarts: RestartLog = Default::default();
    let restarts_hook = restarts.clone();
    let served_ctx_hook = served_ctx.clone();
    let ep_hook = ep.clone();
    reg.set_start_hook_for_test(Arc::new(move |_id, _model, ctx, gpu| {
        restarts_hook.lock().unwrap().push((ctx, gpu));
        if let Some(c) = ctx {
            served_ctx_hook.store(c, Ordering::SeqCst);
        }
        Ok(ep_hook.clone())
    }));

    // Sidecar is already running at ctx=8192, gpu_layers=0 (idle).
    reg.register_running_sidecar_with_params_for_test("llama-server", &ep, Some("m"), Some(8192), Some(0)).await;

    let mut p = plan(&["llama-server"]);
    p.steps[0].gpu_layers = Some(0);
    let notified: Arc<Mutex<Vec<(u32, String)>>> = Default::default();
    let n2 = notified.clone();
    let mem = Arc::new(FailureMemory::default());
    let reg_starter = reg.clone();
    let env = Arc::new(RouteEnv {
        starter: Box::new(move |step, ctx, gpu_layers, policy| {
            let reg = reg_starter.clone();
            let rt = step.runtime_id.clone();
            let model = step.model.clone();
            Box::pin(async move {
                reg.backend_for_with_privacy(
                    &rt,
                    Some(&model),
                    BackendOptions {
                        load: aiw_runtimes::LoadOverrides::with_ctx_and_gpu(Some(ctx), gpu_layers),
                        restart_policy: policy,
                        ..Default::default()
                    },
                )
                .await
            })
        }),
        memory: mem.clone(),
        notify: Box::new(move |to, _from, note| n2.lock().unwrap().push((to.context, note.to_string()))),
        confirm_remote: None,
    });

    let b = build_routed(&p, env).await.unwrap();
    assert_eq!(b.served_context(), Some(8192));
    assert_eq!(said(&b).await.unwrap(), "ok ctx=4096");
    assert_eq!(b.served_context(), Some(4096));
    assert_eq!(restarts.lock().unwrap().as_slice(), &[(Some(4096), Some(0))]);

    {
        let notes = notified.lock().unwrap();
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert_eq!(notes[0].0, 4096);
        assert!(notes[0].1.contains("uso contesto 4096"), "{:?}", notes[0].1);
    }

    // FailureMemory records only the real failing ceiling (8192, CPU-only), not 4096.
    let skips = mem.skips("m");
    assert_eq!(skips.len(), 1, "{skips:?}");
    assert_eq!(
        (skips[0].runtime_id.as_str(), skips[0].kind, skips[0].context, skips[0].gpu_layers),
        ("llama-server", FailureKind::Memory, Some(8192), Some(0))
    );

    // Sanity check: a subsequent normal request asking for an even smaller context reuses 4096.
    let reused = reg
        .backend_for_with_privacy(
            "llama-server",
            Some("m"),
            BackendOptions {
                load: aiw_runtimes::LoadOverrides::with_ctx_and_gpu(Some(2048), Some(0)),
                restart_policy: RestartPolicy::Normal,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(reused.served_context(), Some(4096));
    assert_eq!(restarts.lock().unwrap().len(), 1);

    server_handle.abort();
}

#[tokio::test]
async fn running_sidecar_oom_recovery_busy_skips_in_place_halving_and_falls_back_without_false_memory() {
    use aiw_runtimes::BackendOptions;
    use std::sync::atomic::{AtomicU32, Ordering};

    let dir = tempfile::tempdir().unwrap();
    let reg = Arc::new(RuntimeRegistry::new("linux", None, vec![], dir.path().to_path_buf()));
    let served_ctx = Arc::new(AtomicU32::new(8192));
    let (ep, server_handle) = spawn_sidecar_http_server(4096, served_ctx).await;

    // Sidecar is running at ctx=8192, gpu_layers=0 with another request in flight (`busy == 1`).
    reg.register_running_sidecar_with_params_for_test("llama-server", &ep, Some("m"), Some(8192), Some(0)).await;
    let inflight = reg.inflight_counter_for_test("llama-server");
    inflight.fetch_add(1, Ordering::SeqCst);

    let mut p = plan(&["llama-server", "ollama"]);
    p.steps[0].gpu_layers = Some(0);
    p.steps[1].gpu_layers = None;

    let attempts: Arc<Mutex<Vec<(String, u32, aiw_runtimes::RestartPolicy)>>> = Default::default();
    let a2 = attempts.clone();
    let mem = Arc::new(FailureMemory::default());
    let reg_starter = reg.clone();
    let env = Arc::new(RouteEnv {
        starter: Box::new(move |step, ctx, gpu_layers, policy| {
            a2.lock().unwrap().push((step.runtime_id.clone(), ctx, policy));
            let reg = reg_starter.clone();
            let rt = step.runtime_id.clone();
            let model = step.model.clone();
            Box::pin(async move {
                if rt == "llama-server" {
                    reg.backend_for_with_privacy(
                        &rt,
                        Some(&model),
                        BackendOptions {
                            load: aiw_runtimes::LoadOverrides::with_ctx_and_gpu(Some(ctx), gpu_layers),
                            restart_policy: policy,
                            ..Default::default()
                        },
                    )
                    .await
                } else {
                    Ok(Arc::new(ScriptedBackend::new(vec![ScriptedBackend::text_turn("da ollama")])) as Arc<dyn ChatBackend>)
                }
            })
        }),
        memory: mem.clone(),
        notify: Box::new(|_, _, _| {}),
        confirm_remote: None,
    });

    let b = build_routed(&p, env).await.unwrap();
    assert_eq!(said(&b).await.unwrap(), "da ollama");

    // Tried llama-server@8192 (Normal), attempted one OomRecovery@4096 which was refused due to busy > 0,
    // immediately stopped halving (never tried 2048), and fell back to ollama.
    assert_eq!(
        attempts.lock().unwrap().as_slice(),
        &[
            ("llama-server".into(), 8192, aiw_runtimes::RestartPolicy::Normal),
            ("llama-server".into(), 4096, aiw_runtimes::RestartPolicy::OomRecovery),
            ("ollama".into(), 8192, aiw_runtimes::RestartPolicy::Normal),
        ]
    );
    // FailureMemory recorded only the real 8192 OOM, never false entries for halved contexts.
    let skips = mem.skips("m");
    assert_eq!(skips.len(), 1, "{skips:?}");
    assert_eq!(
        (skips[0].runtime_id.as_str(), skips[0].kind, skips[0].context, skips[0].gpu_layers),
        ("llama-server", FailureKind::Memory, Some(8192), Some(0))
    );
    // The busy sidecar remained running for the active sibling request.
    assert_eq!(reg.serving_model("llama-server").await.as_deref(), Some("m"));

    inflight.fetch_sub(1, Ordering::SeqCst);
    server_handle.abort();
}

#[tokio::test]
async fn cloud_image_consent_cached_by_digest_across_tool_steps_and_followup_turns() {
    use aiw_core::api::AttachmentUpload;
    use aiw_runtimes::privacy::IMAGE_STRIPPED_NOTICE;
    use aiw_runtimes::{ContentPart, MsgContent};
    use base64::Engine as _;
    use futures::StreamExt as _;
    use std::sync::atomic::{AtomicUsize, Ordering};

    // Two distinct valid 1x1 PNG payloads (red vs green pixel).
    const PNG_A: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00,
        0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90, 0x77, 0x53, 0xDE, 0x00, 0x00, 0x00, 0x0C, 0x49, 0x44, 0x41, 0x54, 0x08, 0xD7, 0x63,
        0xF8, 0xCF, 0xC0, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xDD, 0x8D, 0xB0, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE,
        0x42, 0x60, 0x82,
    ];
    const PNG_B: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00,
        0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90, 0x77, 0x53, 0xDE, 0x00, 0x00, 0x00, 0x0C, 0x49, 0x44, 0x41, 0x54, 0x08, 0xD7, 0x63,
        0x60, 0xF8, 0xCF, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xDD, 0x8D, 0xB0, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE,
        0x42, 0x60, 0x82,
    ];

    struct MultiStepCloudBackend {
        calls: AtomicUsize,
        requests: Arc<Mutex<Vec<aiw_runtimes::ChatRequest>>>,
    }
    #[async_trait::async_trait]
    impl ChatBackend for MultiStepCloudBackend {
        async fn list_models(&self) -> Result<Vec<String>> {
            Ok(vec!["gpt-4o-vision".into()])
        }
        async fn chat(&self, req: aiw_runtimes::ChatRequest, _: CancellationToken) -> Result<aiw_runtimes::DeltaStream> {
            let n = self.calls.fetch_add(1, Ordering::SeqCst);
            self.requests.lock().unwrap().push(req);
            // Call 0 triggers a read-only tool step so AgentRunner executes a second LLM call with the same messages.
            if n == 0 {
                Ok(futures::stream::iter(vec![
                    Ok(aiw_runtimes::ChatDelta::ToolCall {
                        index: 0,
                        id: Some("call_1".into()),
                        name: Some("list_dir".into()),
                        arguments: r#"{"path":"."}"#.into(),
                    }),
                    Ok(aiw_runtimes::ChatDelta::Done { finish_reason: Some("tool_calls".into()) }),
                ])
                .boxed())
            } else {
                Ok(futures::stream::iter(vec![
                    Ok(aiw_runtimes::ChatDelta::Text(format!("risposta {n}"))),
                    Ok(aiw_runtimes::ChatDelta::Done { finish_reason: Some("stop".into()) }),
                ])
                .boxed())
            }
        }
    }

    let (e, _d, _w) = engine_on(cpu_only()).await;
    let captured = Arc::new(Mutex::new(Vec::new()));
    e.register_native_runtime("llama-embedded", Arc::new(ScriptedBackend::new(vec![])));
    e.register_native_runtime("remote-openai", Arc::new(MultiStepCloudBackend { calls: AtomicUsize::new(0), requests: captured.clone() }));
    e.update_runtime_settings(
        "remote-openai",
        serde_json::from_value(json!({"default_model": "gpt-4o-mini", "vision_model": "gpt-4o-vision"})).unwrap(),
    )
    .unwrap();
    e.set_config("global", "routing.mode", json!("hybrid_auto")).unwrap();
    *e.0.models.write().unwrap() = vec![local("qwen", 2.5)];
    let base = e.agent("operator").unwrap();
    e.save_agent(AgentProfile { id: "vision-cache".into(), inference_profile: "auto:vision".into(), ..base }).unwrap();

    let upload_a = || AttachmentUpload {
        name: "a.png".into(),
        mime: "image/png".into(),
        data: base64::engine::general_purpose::STANDARD.encode(PNG_A),
    };
    let upload_b = || AttachmentUpload {
        name: "b.png".into(),
        mime: "image/png".into(),
        data: base64::engine::general_purpose::STANDARD.encode(PNG_B),
    };
    let count_images_in = |req: &aiw_runtimes::ChatRequest| -> usize {
        req.messages
            .iter()
            .filter_map(|m| match &m.content {
                Some(MsgContent::Parts(parts)) => Some(parts.iter().filter(|p| matches!(p, ContentPart::ImageUrl { .. })).count()),
                _ => None,
            })
            .sum()
    };
    let consent_events = |run_id: &str| -> usize {
        e.run_events(run_id)
            .iter()
            .filter(|ev| matches!(&ev.event.event, AgEvent::Custom { name, value } if name == "aiw.approval_request" && value["tool"] == "cloud_image_consent"))
            .count()
    };
    let privacy_events = |run_id: &str| -> Vec<serde_json::Value> {
        e.run_events(run_id)
            .iter()
            .filter_map(|ev| match &ev.event.event {
                AgEvent::Custom { name, value } if name == PRIVACY_EVENT => Some(value.clone()),
                _ => None,
            })
            .collect()
    };

    // Turn 1: attach PNG_A, triggers 2 LLM steps (tool call + final reply).
    // Expect exactly ONE cloud_image_consent prompt; allowing it sends PNG_A on both steps.
    let s = e.create_session("vision-cache", None).unwrap();
    let run1 = e.start_run_attach(&s.id, "Analizza A".into(), None, None, vec![upload_a()]).await.unwrap();
    let req1 = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(a) = e.approvals().into_iter().find(|a| a.run_id == run1) {
                break a;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("cloud_image_consent approval for image A");
    assert_eq!(req1.tool, "cloud_image_consent");
    assert_eq!(req1.args["image_count"], 1);
    e.respond_approval(&req1.id, true, false).unwrap();
    wait_finished(&e, &run1).await;

    assert_eq!(consent_events(&run1), 1, "tool step must reuse cached allow decision for image A");
    let reqs_after_t1 = captured.lock().unwrap().len();
    assert_eq!(reqs_after_t1, 2, "turn 1 should execute 2 LLM calls (tool step + final reply)");
    assert_eq!(count_images_in(&captured.lock().unwrap()[0]), 1);
    assert_eq!(count_images_in(&captured.lock().unwrap()[1]), 1);
    let priv1 = privacy_events(&run1);
    assert_eq!(priv1.len(), 2);
    assert_eq!(priv1[0]["sent_images"], 1);
    assert_eq!(priv1[1]["sent_images"], 1);

    // Turn 2: text-only follow-up in the same session. History reloads PNG_A, zero consent prompts.
    let run2 = e.start_run(&s.id, "Continua su A".into()).await.unwrap();
    wait_finished(&e, &run2).await;
    assert_eq!(consent_events(&run2), 0, "follow-up turn must not re-prompt for already allowed image A");
    let priv2 = privacy_events(&run2);
    assert_eq!(priv2.len(), 1);
    assert_eq!(priv2[0]["sent_images"], 1);
    assert_eq!(priv2[0]["stripped_images"], 0);

    // Turn 3: attach NEW image PNG_B. History has PNG_A + new message has PNG_B.
    // Prompt must ask only for the 1 undecided image (PNG_B). User denies -> A sent, B stripped.
    let run3 = e.start_run_attach(&s.id, "Ora guarda B".into(), None, None, vec![upload_b()]).await.unwrap();
    let req3 = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(a) = e.approvals().into_iter().find(|a| a.run_id == run3) {
                break a;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("cloud_image_consent approval for new image B");
    assert_eq!(req3.tool, "cloud_image_consent");
    assert_eq!(req3.args["image_count"], 1, "must prompt only for the 1 new undecided image");
    e.respond_approval(&req3.id, false, false).unwrap();
    wait_finished(&e, &run3).await;

    assert_eq!(consent_events(&run3), 1);
    let sent3 = captured.lock().unwrap().last().cloned().expect("turn 3 request");
    assert_eq!(count_images_in(&sent3), 1, "image A stays allowed while image B is stripped");
    assert!(serde_json::to_string(&sent3).unwrap().contains(IMAGE_STRIPPED_NOTICE));
    let priv3 = privacy_events(&run3);
    assert_eq!(priv3.len(), 1);
    assert_eq!(priv3[0]["sent_images"], 1);
    assert_eq!(priv3[0]["stripped_images"], 1);

    // Turn 4: text-only follow-up reloads both PNG_A and PNG_B -> zero prompts, A sent, B still stripped.
    let run4 = e.start_run(&s.id, "Riassumi tutto".into()).await.unwrap();
    wait_finished(&e, &run4).await;
    assert_eq!(consent_events(&run4), 0, "follow-up turn must reuse both allow (A) and strip (B) decisions");
    let priv4 = privacy_events(&run4);
    assert_eq!(priv4.len(), 1);
    assert_eq!(priv4[0]["sent_images"], 1);
    assert_eq!(priv4[0]["stripped_images"], 1);
}

#[tokio::test]
async fn cloud_image_consent_cache_respects_deny_approvals_timeout_runtime_and_bound() {
    use aiw_runtimes::{image_fingerprint, ImageConsentRequest};

    let (e, _d, _w) = engine_on(cpu_only()).await;
    let s = e.create_session("operator", None).unwrap();
    let fp = image_fingerprint("data:image/png;base64,TESTIMAGE");

    // 1. deny_approvals = true strips (empty map) and does NOT cache the decision.
    let bg_hooks = e.privacy_hooks("run_bg", Some(s.id.clone()), true, None);
    let bg_handler = bg_hooks.image_consent.expect("image_consent handler");
    let bg_res = bg_handler(ImageConsentRequest {
        runtime_id: "remote-openai".into(),
        model: "gpt-4o".into(),
        image_count: 1,
        image_fingerprints: vec![fp.clone()],
    })
    .await
    .unwrap();
    assert!(bg_res.is_empty());
    assert!(
        e.session_image_consent(&s.id).lock().unwrap().get("remote-openai", &fp).is_none(),
        "deny_approvals must not populate the session consent cache"
    );

    // 2. Approval timeout strips for this call and does NOT cache the decision.
    let timeout_hooks = e.privacy_hooks("run_to", Some(s.id.clone()), false, Some(Duration::from_millis(30)));
    let timeout_handler = timeout_hooks.image_consent.expect("image_consent handler");
    let to_res = timeout_handler(ImageConsentRequest {
        runtime_id: "remote-openai".into(),
        model: "gpt-4o".into(),
        image_count: 1,
        image_fingerprints: vec![fp.clone()],
    })
    .await
    .unwrap();
    assert_eq!(to_res.get(&fp), Some(&false));
    assert!(
        e.session_image_consent(&s.id).lock().unwrap().get("remote-openai", &fp).is_none(),
        "ApprovalOutcome::TimedOut must not cache a permanent strip decision"
    );

    // 3. Interactive allow on remote-openai caches for remote-openai, NOT for remote-anthropic.
    let int_hooks = e.privacy_hooks("run_ok", Some(s.id.clone()), false, Some(Duration::from_secs(5)));
    let int_handler = int_hooks.image_consent.expect("image_consent handler");
    let e_resp = e.clone();
    let resp_task = tokio::spawn(async move {
        let req = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if let Some(a) = e_resp.approvals().into_iter().find(|a| a.run_id == "run_ok") {
                    break a;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("interactive consent prompt after timeout");
        e_resp.respond_approval(&req.id, true, false).unwrap();
    });
    let ok_res = int_handler(ImageConsentRequest {
        runtime_id: "remote-openai".into(),
        model: "gpt-4o".into(),
        image_count: 1,
        image_fingerprints: vec![fp.clone()],
    })
    .await
    .unwrap();
    resp_task.await.unwrap();
    assert_eq!(ok_res.get(&fp), Some(&true));

    // Same runtime_id -> instant cached allow (no approval created).
    let cached_res = int_handler(ImageConsentRequest {
        runtime_id: "remote-openai".into(),
        model: "gpt-4o".into(),
        image_count: 1,
        image_fingerprints: vec![fp.clone()],
    })
    .await
    .unwrap();
    assert_eq!(cached_res.get(&fp), Some(&true));

    // Different runtime_id -> must NOT reuse remote-openai consent; prompts again (here times out -> false).
    let other_rt_hooks = e.privacy_hooks("run_other_rt", Some(s.id.clone()), false, Some(Duration::from_millis(30)));
    let other_rt_handler = other_rt_hooks.image_consent.expect("image_consent handler");
    let other_res = other_rt_handler(ImageConsentRequest {
        runtime_id: "remote-anthropic".into(),
        model: "claude-sonnet".into(),
        image_count: 1,
        image_fingerprints: vec![fp.clone()],
    })
    .await
    .unwrap();
    assert_eq!(other_res.get(&fp), Some(&false), "consent for remote-openai must not apply to remote-anthropic");

    // 4. Cache is bounded to MAX_SESSION_IMAGE_CONSENT entries per session.
    let mut bounded = crate::SessionImageConsentCache::default();
    for i in 0..(crate::MAX_SESSION_IMAGE_CONSENT + 10) {
        bounded.insert("remote-openai".into(), format!("fp_{i}"), true);
    }
    assert_eq!(bounded.len(), crate::MAX_SESSION_IMAGE_CONSENT);
    assert!(bounded.get("remote-openai", "fp_0").is_none(), "oldest entry should be evicted");
    assert_eq!(bounded.get("remote-openai", &format!("fp_{}", crate::MAX_SESSION_IMAGE_CONSENT + 9)), Some(true));
}

/// An error is a denial, also when it carries a machine code (`Error::Coded` around `Error::Denied`).
fn is_denied(e: &Error) -> bool {
    match e {
        Error::Denied(_) => true,
        Error::Coded { inner, .. } => is_denied(inner),
        _ => false,
    }
}

#[test]
fn apple_silicon_routes_vision_turns_to_llama_server_and_keeps_embedded_for_text() {
    let d = mac(16);
    let rts = fleet("macos", "aarch64", ALL_GGUF, &["llama-embedded"]);
    let spec = gguf(4.9);

    // Text-only turn keeps llama-embedded first to avoid sidecar cold starts.
    let text_turn = rank(&RouteInput {
        model: &spec,
        want_context: 8192,
        device: &d,
        runtimes: &rts,
        peers: &[],
        allow_remote: false,
        task: None,
        require_vision: false,
        skips: &[],
        embedded_accelerators: &["cpu", "metal"],
    });
    assert_eq!(&ids(&text_turn)[..2], ["llama-embedded", "llama-server"]);

    // Vision-required turn ranks llama-server (declares "vision") ahead of llama-embedded.
    let vision_turn = rank(&RouteInput {
        model: &spec,
        want_context: 8192,
        device: &d,
        runtimes: &rts,
        peers: &[],
        allow_remote: false,
        task: None,
        require_vision: true,
        skips: &[],
        embedded_accelerators: &["cpu", "metal"],
    });
    assert_eq!(ids(&vision_turn)[0], "llama-server", "vision turn must pick llama-server first: {:?}", ids(&vision_turn));
    assert!(ids(&vision_turn).contains(&"llama-embedded"), "llama-embedded stays available as fallback");

    // AdviserTask::Vision also triggers vision-aware ranking even if require_vision is false.
    let vision_task = rank(&RouteInput {
        model: &spec,
        want_context: 8192,
        device: &d,
        runtimes: &rts,
        peers: &[],
        allow_remote: false,
        task: Some(AdviserTask::Vision),
        require_vision: false,
        skips: &[],
        embedded_accelerators: &["cpu", "metal"],
    });
    assert_eq!(ids(&vision_task)[0], "llama-server");

    // Embedded-only device (no local vision runtime installed): llama-embedded stays available as fallback.
    let embedded_only = fleet("macos", "aarch64", &[], &["llama-embedded"]);
    let fallback = rank(&RouteInput {
        model: &spec,
        want_context: 8192,
        device: &d,
        runtimes: &embedded_only,
        peers: &[],
        allow_remote: false,
        task: None,
        require_vision: true,
        skips: &[],
        embedded_accelerators: &["cpu", "metal"],
    });
    assert_eq!(ids(&fallback), ["llama-embedded"]);
}

#[test]
fn embedded_vision_unsupported_error_classifies_as_unsupported_capability() {
    let msg = aiw_runtimes::textproto::EMBEDDED_VISION_UNSUPPORTED;
    assert_eq!(FailureKind::classify(msg), FailureKind::UnsupportedCapability);
    assert!(is_capability_or_context_error(msg));
}

#[tokio::test]
async fn hybrid_config_and_vision_support_intersect_model_and_runtime_capabilities() {
    let (e, _d, _w) = engine_on(mac(16)).await;
    e.0.models.write().unwrap().push(aiw_core::api::LocalModel {
        id: "gemma3-vl-4b".into(),
        name: "Gemma3 VL 4B".into(),
        format: "gguf".into(),
        size_bytes: 3 << 30,
        quant: Some("Q4_K_M".into()),
        path: Some("/tmp/gemma3-vl-4b.gguf".into()),
        mmproj_path: Some("/tmp/mmproj-F16.gguf".into()),
        capabilities: vec!["chat".into(), "vision".into()],
        runtimes: vec!["llama-embedded".into(), "llama-server".into()],
        ..Default::default()
    });
    let policy = SessionRoutingPolicy { mode: aiw_core::config::RoutingMode::HybridAuto, allow_cloud_models: true };

    let embedded_profile = defaults::profile("Embedded".into(), "llama-embedded", "gemma3-vl-4b", 8192, false);
    assert_eq!(e.vision_support(&embedded_profile), Some(false));
    let hc_embedded = e.hybrid_config(&embedded_profile, policy).expect("hybrid config enabled");
    assert!(!hc_embedded.local_supports_vision, "llama-embedded lacks vision capability");

    let server_profile = defaults::profile("Server".into(), "llama-server", "gemma3-vl-4b", 8192, false);
    assert_eq!(e.vision_support(&server_profile), Some(true));
    let hc_server = e.hybrid_config(&server_profile, policy).expect("hybrid config enabled");
    assert!(hc_server.local_supports_vision, "llama-server + vision GGUF supports vision");
}

// ------------------------------------------------------------------ context saved per model

/// A runtime that records the context window it is asked to run with.
#[derive(Default)]
struct ContextRecorder(Arc<Mutex<Vec<u32>>>);

#[async_trait::async_trait]
impl aiw_runtimes::ChatBackend for ContextRecorder {
    async fn list_models(&self) -> Result<Vec<String>> {
        Ok(vec![])
    }

    async fn chat(&self, _req: ChatRequest, _cancel: tokio_util::sync::CancellationToken) -> Result<DeltaStream> {
        Ok(Box::pin(futures::stream::empty()))
    }

    fn with_context(&self, ctx: u32) -> Option<Arc<dyn aiw_runtimes::ChatBackend>> {
        self.0.lock().unwrap().push(ctx);
        None
    }
}

async fn engine_with_saved_contexts(saved: &[(&str, u32)]) -> (Engine, Arc<Mutex<Vec<u32>>>, tempfile::TempDir, tempfile::TempDir) {
    let (e, data, ws) = engine_on(mac(16)).await;
    let recorder = ContextRecorder::default();
    let seen = recorder.0.clone();
    e.register_native_runtime("llama-embedded", Arc::new(recorder));
    *e.0.models.write().unwrap() = saved.iter().map(|(id, _)| local(id, 2.5)).collect();
    for (id, ctx) in saved {
        let config = aiw_core::api::ModelLoadConfig { ctx_size: Some(*ctx), ..Default::default() };
        e.set_model_load_config(id, config).unwrap();
    }
    (e, seen, data, ws)
}

#[tokio::test]
async fn the_auto_runtime_uses_the_context_saved_for_the_model() {
    let (e, seen, _d, _w) = engine_with_saved_contexts(&[("qwen", 16384)]).await;
    let mut profile = auto_profile("qwen");
    profile.params.context = None;
    e.save_profile(profile).unwrap();

    let (p, plan) = e.profile_routed("auto-test").unwrap();
    let plan = plan.unwrap();
    assert_eq!((p.params.context, plan.steps[0].context), (Some(16384), 16384));
    assert_eq!(e.route("qwen", None, false).wanted_context, 16384);
    // The runtime is opened with it.
    let backend = e.routed_backend(&plan, &p.params, "run", None, false, None).await.unwrap();
    let _ = backend.chat(ChatRequest::default(), Default::default()).await.unwrap();
    assert_eq!(*seen.lock().unwrap(), vec![16384]);

    // A context written in the profile still wins.
    e.save_profile(auto_profile("qwen")).unwrap();
    assert_eq!(e.profile_routed("auto-test").unwrap().0.params.context, Some(8192));
}

#[tokio::test]
async fn fallback_profile_steps_use_the_context_saved_for_their_model() {
    let (e, _seen, _d, _w) = engine_with_saved_contexts(&[("qwen", 16384), ("gemma", 4096)]).await;
    let profile = |id: &str, model: &str, fallback: Option<&str>| InferenceProfile {
        id: id.into(),
        name: id.into(),
        description: None,
        runtime_id: "llama-embedded".into(),
        model: model.into(),
        params: InferenceParams { fallback_profile_id: fallback.map(String::from), ..Default::default() },
    };
    e.save_profile(profile("spare", "gemma", None)).unwrap();
    e.save_profile(profile("main", "qwen", Some("spare"))).unwrap();

    let (_p, plan) = e.profile_routed("main").unwrap();
    let plan = plan.unwrap();
    let steps: Vec<(&str, u32)> = plan.steps.iter().map(|s| (s.model.as_str(), s.context)).collect();
    assert_eq!(steps, [("qwen", 16384), ("gemma", 4096)]);
    assert_eq!(plan.decision.wanted_context, 16384);
}

#[tokio::test]
async fn automatic_task_profiles_use_the_context_saved_for_the_model() {
    let (e, _seen, _d, _w) = engine_with_saved_contexts(&[("qwen", 4096)]).await;
    let (routed, plan) = e.profile_routed("auto:chat").unwrap();
    assert_eq!((routed.model.as_str(), routed.params.context), ("qwen", Some(4096)));
    assert_eq!(plan.unwrap().steps[0].context, 4096);
    let resolved = e.resolve_auto_profile(aiw_core::api::AdviserTask::Chat).unwrap();
    // The answer still leaves room for the conversation in the saved window.
    assert_eq!((resolved.params.context, resolved.params.max_tokens), (Some(4096), Some(2048)));
}

#[tokio::test]
async fn the_local_fallback_of_a_system_model_uses_its_saved_context() {
    let (e, _seen, _d, _w) = engine_with_saved_contexts(&[]).await;
    e.register_native_runtime("apple-fm", Arc::new(ContextRecorder::default()));
    // The fallback is picked among the models really on disk.
    std::fs::create_dir_all(&e.0.models_dir).unwrap();
    std::fs::write(e.0.models_dir.join("qwen.gguf"), b"GGUF").unwrap();
    let local = e.local_fallback_model().unwrap();
    let config = aiw_core::api::ModelLoadConfig { ctx_size: Some(16384), ..Default::default() };
    e.set_model_load_config(&local, config).unwrap();

    let (routed, plan) = e.profile_routed("auto:chat").unwrap();
    assert_eq!(routed.model, "apple-fm-system");
    let step = plan.unwrap().steps.into_iter().find(|s| s.model == local).expect("local fallback step");
    assert_eq!(step.context, 16384);

    // A context written in a stored profile still wins.
    let mut stored = auto_profile("apple-fm-system");
    stored.params.context = Some(2048);
    e.save_profile(stored).unwrap();
    let plan = e.profile_routed("auto-test").unwrap().1.unwrap();
    assert_eq!(plan.steps.iter().find(|s| s.model == local).expect("local fallback step").context, 2048);
}

#[tokio::test]
async fn build_routed_falls_back_from_embedded_to_sibling_local_vision_runtime() {
    let make_plan = |with_remote: bool| {
        let mut steps = vec![
            RouteStep {
                runtime_id: "llama-embedded".into(),
                runtime_name: "llama.cpp (embedded)".into(),
                model: "gemma3-vl-4b".into(),
                context: 8192,
                gpu_layers: None,
                remote: false,
                fallback_profile: false,
                supports_vision: false,
            },
            RouteStep {
                runtime_id: "ort-genai".into(),
                runtime_name: "ONNX Runtime".into(),
                model: "gemma3-vl-4b".into(),
                context: 8192,
                gpu_layers: None,
                remote: false,
                fallback_profile: false,
                supports_vision: false,
            },
            RouteStep {
                runtime_id: "llama-server".into(),
                runtime_name: "llama.cpp server".into(),
                model: "gemma3-vl-4b".into(),
                context: 8192,
                gpu_layers: None,
                remote: false,
                fallback_profile: false,
                supports_vision: true,
            },
        ];
        if with_remote {
            steps.push(RouteStep {
                runtime_id: "remote-openai".into(),
                runtime_name: "Cloud".into(),
                model: "gpt-4o".into(),
                context: 128_000,
                gpu_layers: None,
                remote: true,
                fallback_profile: true,
                supports_vision: true,
            });
        }
        RoutePlan {
            decision: aiw_core::api::RouteDecision {
                model: "gemma3-vl-4b".into(),
                wanted_context: 8192,
                candidates: vec![],
                excluded: vec![],
                notes: vec![],
            },
            steps,
            block_count: None,
            escalation_reason: None,
        }
    };

    // With a cloud fallback_profile present: EMBEDDED_VISION_UNSUPPORTED skips text-only sibling
    // `ort-genai` and falls back to local vision-capable `llama-server` before `remote-openai`.
    let (env, starts, notes) = scripted(vec![
        ("llama-embedded", Behaviour::FailsOnFirstRequest(aiw_runtimes::textproto::EMBEDDED_VISION_UNSUPPORTED)),
        ("ort-genai", Behaviour::Serves("should be skipped")),
        ("llama-server", Behaviour::Serves("dal server locale")),
        ("remote-openai", Behaviour::Serves("should not escalate")),
    ]);
    let b = build_routed(&make_plan(true), env).await.unwrap();
    assert_eq!(said(&b).await.unwrap(), "dal server locale");
    assert_eq!(starts.lock().unwrap().iter().map(|s| s.0.as_str()).collect::<Vec<_>>(), ["llama-embedded", "llama-server"]);
    assert!(notes.lock().unwrap()[0].contains("uso llama.cpp server"), "{:?}", notes.lock().unwrap());

    // In local_only (no remote steps): still recovers locally on sibling `llama-server`.
    let (env, starts, _notes) = scripted(vec![
        ("llama-embedded", Behaviour::FailsOnFirstRequest(aiw_runtimes::textproto::EMBEDDED_VISION_UNSUPPORTED)),
        ("ort-genai", Behaviour::Serves("should be skipped")),
        ("llama-server", Behaviour::Serves("locale senza cloud")),
    ]);
    let b = build_routed(&make_plan(false), env).await.unwrap();
    assert_eq!(said(&b).await.unwrap(), "locale senza cloud");
    assert_eq!(starts.lock().unwrap().iter().map(|s| s.0.as_str()).collect::<Vec<_>>(), ["llama-embedded", "llama-server"]);
}

#[tokio::test]
async fn build_routed_model_level_unsupported_capability_skips_sibling_local_runtimes() {
    let p = RoutePlan {
        decision: aiw_core::api::RouteDecision {
            model: "qwen-text-only".into(),
            wanted_context: 8192,
            candidates: vec![],
            excluded: vec![],
            notes: vec![],
        },
        steps: vec![
            RouteStep {
                runtime_id: "llama-server".into(),
                runtime_name: "llama.cpp server".into(),
                model: "qwen-text-only".into(),
                context: 8192,
                gpu_layers: None,
                remote: false,
                fallback_profile: false,
                supports_vision: true,
            },
            RouteStep {
                runtime_id: "ollama".into(),
                runtime_name: "Ollama".into(),
                model: "qwen-text-only".into(),
                context: 8192,
                gpu_layers: None,
                remote: false,
                fallback_profile: false,
                supports_vision: true,
            },
            RouteStep {
                runtime_id: "remote-openai".into(),
                runtime_name: "Cloud".into(),
                model: "gpt-4o".into(),
                context: 128_000,
                gpu_layers: None,
                remote: true,
                fallback_profile: true,
                supports_vision: true,
            },
        ],
        block_count: None,
        escalation_reason: None,
    };

    // A vision-capable runtime failing with a model-level vision error skips sibling local
    // runtimes of the same model and jumps directly to `fallback_profile`.
    let (env, starts, _notes) = scripted(vec![
        ("llama-server", Behaviour::FailsOnFirstRequest("this model does not support vision")),
        ("ollama", Behaviour::Serves("should be skipped")),
        ("remote-openai", Behaviour::Serves("visione dal cloud")),
    ]);
    let b = build_routed(&p, env).await.unwrap();
    assert_eq!(said(&b).await.unwrap(), "visione dal cloud");
    assert_eq!(starts.lock().unwrap().iter().map(|s| s.0.as_str()).collect::<Vec<_>>(), ["llama-server", "remote-openai"]);
}

fn tiny_png_upload(name: &str) -> aiw_core::api::AttachmentUpload {
    use base64::Engine as _;
    const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 0];
    aiw_core::api::AttachmentUpload {
        name: name.into(),
        mime: "image/png".into(),
        data: base64::engine::general_purpose::STANDARD.encode(PNG),
    }
}

fn vision_gguf_model(id: &str) -> LocalModel {
    LocalModel {
        id: id.into(),
        name: id.into(),
        format: "gguf".into(),
        size_bytes: 2 << 30,
        quant: Some("Q4_K_M".into()),
        path: Some(format!("/tmp/{id}.gguf")),
        mmproj_path: Some("/tmp/mmproj-F16.gguf".into()),
        capabilities: vec!["chat".into(), "vision".into()],
        runtimes: vec!["llama-embedded".into(), "llama-server".into()],
        ..Default::default()
    }
}

fn has_image_part(msgs: &[aiw_runtimes::Msg]) -> bool {
    msgs.iter().any(|m| {
        matches!(
            &m.content,
            Some(aiw_runtimes::MsgContent::Parts(parts))
                if parts.iter().any(|p| matches!(p, aiw_runtimes::ContentPart::ImageUrl { .. }))
        )
    })
}

#[tokio::test]
async fn local_only_multiturn_vision_followup_stays_on_llama_server_and_returns_to_embedded_after_compaction() {
    let (e, _d, _w) = engine_on(cpu_only()).await;
    e.set_config("global", "routing.mode", json!("local_only")).unwrap();
    let embedded = ScriptedBackend::new(vec![ScriptedBackend::text_turn("embedded-post-compaction")]);
    let server = ScriptedBackend::new(vec![ScriptedBackend::text_turn("server-turn-1"), ScriptedBackend::text_turn("server-turn-2")]);
    e.register_native_runtime("llama-embedded", Arc::new(embedded.clone()));
    e.register_native_runtime("llama-server", Arc::new(server.clone()));
    // Mark `llama-server` as available (not yet running) so `llama-embedded` wins text-only turns
    // via `ready`, while `llama-server` wins vision turns via `vision_ok`.
    e.0.runtimes.set_status_for_test("llama-server", "available");
    *e.0.models.write().unwrap() = vec![vision_gguf_model("gemma3-vl-4b")];
    e.save_profile(auto_profile("gemma3-vl-4b")).unwrap();
    let mut agent = e.agent("operator").unwrap();
    agent.inference_profile = "auto-test".into();
    e.save_agent(agent).unwrap();

    let s = e.create_session("operator", None).unwrap();

    // Turn 1: image upload routes to llama-server.
    let run1 = e.start_run_attach(&s.id, "Descrivi questa foto".into(), None, None, vec![tiny_png_upload("foto.png")]).await.unwrap();
    crate::tests::wait_finished(&e, &run1).await;
    assert_eq!(server.requests.lock().unwrap().len(), 1, "Turn 1 must use llama-server");
    assert_eq!(embedded.requests.lock().unwrap().len(), 0);
    assert!(has_image_part(&server.requests.lock().unwrap()[0].messages));

    // Turn 2: text-only follow-up detects Turn 1 image in post-compaction history, stays on
    // llama-server, and replays the Turn 1 image part.
    let run2 = e.start_run(&s.id, "Che colore ha in alto a sinistra?".into()).await.unwrap();
    crate::tests::wait_finished(&e, &run2).await;
    assert_eq!(server.requests.lock().unwrap().len(), 2, "Turn 2 follow-up must stay on llama-server");
    assert_eq!(embedded.requests.lock().unwrap().len(), 0, "Turn 2 must not misroute to llama-embedded");
    assert!(has_image_part(&server.requests.lock().unwrap()[1].messages), "Turn 2 request to llama-server must include Turn 1 image part");

    // Compact past Turn 1 + Turn 2 so no post-compaction image remains.
    let max_seq = e.0.store.max_message_seq(&s.id).unwrap();
    e.0.store.upsert_compaction_checkpoint(&s.id, max_seq, "Riassunto della foto discussa").unwrap();

    // Turn 3: text-only follow-up after compaction no longer forces vision and returns to llama-embedded.
    let run3 = e.start_run(&s.id, "Grazie, cambiamo argomento.".into()).await.unwrap();
    crate::tests::wait_finished(&e, &run3).await;
    assert_eq!(server.requests.lock().unwrap().len(), 2, "post-compaction text turn should not force llama-server");
    assert_eq!(embedded.requests.lock().unwrap().len(), 1, "post-compaction text turn should return to llama-embedded");
}

#[tokio::test]
async fn hybrid_multiturn_vision_followup_stays_local_without_cloud_escalation() {
    let (e, _d, _w) = engine_on(cpu_only()).await;
    e.set_config("global", "routing.mode", json!("hybrid_auto")).unwrap();
    e.set_config("global", "privacy.allow_cloud_models", json!(true)).unwrap();
    e.set_config("global", "routing.cloud_roles", json!(["vision"])).unwrap();

    let embedded = ScriptedBackend::new(vec![]);
    let server =
        ScriptedBackend::new(vec![ScriptedBackend::text_turn("server-hybrid-turn-1"), ScriptedBackend::text_turn("server-hybrid-turn-2")]);
    let cloud = ScriptedBackend::new(vec![ScriptedBackend::text_turn("cloud-should-not-be-used")]);
    e.register_native_runtime("llama-embedded", Arc::new(embedded.clone()));
    e.register_native_runtime("llama-server", Arc::new(server.clone()));
    e.register_native_runtime("remote-openai", Arc::new(cloud.clone()));
    e.0.runtimes.set_status_for_test("llama-server", "available");
    e.update_runtime_settings(
        "remote-openai",
        serde_json::from_value(json!({"default_model": "gpt-4o-mini", "vision_model": "gpt-4o"})).unwrap(),
    )
    .unwrap();

    *e.0.models.write().unwrap() = vec![vision_gguf_model("gemma3-vl-4b")];
    e.save_profile(auto_profile("gemma3-vl-4b")).unwrap();
    let mut agent = e.agent("operator").unwrap();
    agent.inference_profile = "auto-test".into();
    e.save_agent(agent).unwrap();

    let s = e.create_session("operator", None).unwrap();

    // Turn 1: image upload runs locally on llama-server.
    let run1 = e.start_run_attach(&s.id, "Cosa vedi?".into(), None, None, vec![tiny_png_upload("foto.png")]).await.unwrap();
    crate::tests::wait_finished(&e, &run1).await;
    assert_eq!(server.requests.lock().unwrap().len(), 1);
    assert_eq!(cloud.requests.lock().unwrap().len(), 0);

    // Verify hybrid_config for the resolved Turn 2 profile sets local_supports_vision = true.
    let (resolved_turn2, _) = e.profile_routed_for_session_with_vision("auto-test", Some(&s.id), true).unwrap();
    assert_eq!(resolved_turn2.runtime_id, "llama-server");
    let policy = e.session_routing_policy(Some(&s.id));
    let hc = e.hybrid_config(&resolved_turn2, policy).expect("hybrid config enabled");
    assert!(hc.local_supports_vision, "Turn 2 resolved profile must report local_supports_vision = true");
    assert!(hc.vision_profile.is_some(), "cloud vision_profile is configured");

    // Turn 2: text-only follow-up stays on local llama-server and never escalates to cloud.
    let run2 = e.start_run(&s.id, "Quante persone ci sono?".into()).await.unwrap();
    crate::tests::wait_finished(&e, &run2).await;
    assert_eq!(server.requests.lock().unwrap().len(), 2, "Turn 2 must run locally on llama-server");
    assert_eq!(embedded.requests.lock().unwrap().len(), 0, "Turn 2 must not pick llama-embedded");
    assert_eq!(cloud.requests.lock().unwrap().len(), 0, "Turn 2 must not escalate to cloud vision_profile");
    assert!(has_image_part(&server.requests.lock().unwrap()[1].messages));
}
