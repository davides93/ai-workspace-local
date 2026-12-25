//! llama.cpp linked in-process (feature `llama-embedded`): no sidecar, no ports. This is the
//! default engine on Android and iOS, and an alternative to `llama-server` on desktop.
//!
//! Tool use goes through the text protocol (`<tool_call>{…}</tool_call>`): the built-in
//! llama.cpp template engine does not render OpenAI tool schemas, so tools are described in the
//! system message and the agent loop parses the calls.

use crate::registry::ModelResolver;
use crate::types::*;
use aiw_core::{Error, Result};
use async_trait::async_trait;
use llama_cpp_2::context::params::LlamaContextParams;
use llama_cpp_2::llama_backend::LlamaBackend;
use llama_cpp_2::llama_batch::LlamaBatch;
use llama_cpp_2::model::params::LlamaModelParams;
use llama_cpp_2::model::{LlamaChatMessage, LlamaChatTemplate, LlamaModel};
use llama_cpp_2::sampling::LlamaSampler;
use std::collections::HashMap;
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

static BACKEND: OnceLock<LlamaBackend> = OnceLock::new();
static BACKEND_INIT: Mutex<()> = Mutex::new(());

fn backend() -> Result<&'static LlamaBackend> {
    if let Some(b) = BACKEND.get() {
        return Ok(b);
    }
    let _guard = BACKEND_INIT.lock().unwrap();
    if let Some(b) = BACKEND.get() {
        return Ok(b);
    }
    let mut b = LlamaBackend::init().map_err(|e| Error::Runtime(format!("llama.cpp: {e}")))?;
    b.void_logs();
    let _ = BACKEND.set(b);
    Ok(BACKEND.get().expect("backend set"))
}

#[derive(Debug, Clone)]
pub struct EmbeddedSettings {
    pub ctx_size: u32,
    pub gpu_layers: u32,
    pub threads: Option<i32>,
}

impl Default for EmbeddedSettings {
    fn default() -> Self {
        Self { ctx_size: 8192, gpu_layers: 999, threads: None }
    }
}

pub struct EmbeddedLlama {
    inner: Arc<Inner>,
    /// Context window of the inference profile / model load default this view was made for (see
    /// [`ChatBackend::with_context`]); it wins over `EmbeddedSettings::ctx_size`.
    ctx_override: Option<u32>,
    /// GPU layer count of the routed request / model load default this view was made for (see
    /// [`ChatBackend::with_gpu_layers`]); it wins over `EmbeddedSettings::gpu_layers`.
    gpu_layers_override: Option<u32>,
    /// CPU thread count override of the profile / model load default this view was made for (see
    /// [`ChatBackend::with_threads`]); it wins over `EmbeddedSettings::threads`.
    threads_override: Option<i32>,
}

struct Inner {
    resolver: ModelResolver,
    settings: Mutex<EmbeddedSettings>,
    models: Mutex<HashMap<(PathBuf, u32), Arc<LlamaModel>>>,
    loaded_model_id: Mutex<Option<String>>,
    last_used: Mutex<Option<Instant>>,
}

impl EmbeddedLlama {
    pub fn new(resolver: ModelResolver, settings: EmbeddedSettings) -> Self {
        Self {
            inner: Arc::new(Inner {
                resolver,
                settings: Mutex::new(settings),
                models: Mutex::new(HashMap::new()),
                loaded_model_id: Mutex::new(None),
                last_used: Mutex::new(None),
            }),
            ctx_override: None,
            gpu_layers_override: None,
            threads_override: None,
        }
    }

    pub fn set_settings(&self, s: EmbeddedSettings) {
        *self.inner.settings.lock().unwrap() = s;
    }

    /// Drops the resident in-process model (if any) so RAM/VRAM is released.
    pub fn unload(&self) -> bool {
        let mut models = self.inner.models.lock().unwrap();
        let had_model = !models.is_empty();
        models.clear();
        *self.inner.loaded_model_id.lock().unwrap() = None;
        *self.inner.last_used.lock().unwrap() = None;
        had_model
    }

    /// How long the resident model has been idle (`None` if no model is loaded).
    pub fn idle_duration(&self) -> Option<Duration> {
        if self.inner.models.lock().unwrap().is_empty() {
            return None;
        }
        self.inner.last_used.lock().unwrap().map(|t| t.elapsed())
    }
}

/// Maps a routed GPU layer count (`-1` = full offload) into the embedded engine's `0..=999` range.
fn normalize_gpu_layers(gpu_layers: i32) -> u32 {
    if gpu_layers < 0 {
        999
    } else {
        (gpu_layers as u32).min(999)
    }
}

/// Settings of one generation: the runtime settings with per-model / profile / routed load
/// overrides applied over `ctx_size` (never below the 512 tokens `generate` needs), `gpu_layers`,
/// and `threads` (clamped to `1..=256`).
fn effective_settings(base: &EmbeddedSettings, overrides: &crate::supervisor::LoadOverrides) -> EmbeddedSettings {
    let mut s = base.clone();
    if let Some(c) = overrides.ctx_size {
        s.ctx_size = c.max(512);
    }
    if let Some(g) = overrides.gpu_layers {
        s.gpu_layers = normalize_gpu_layers(g);
    }
    if let Some(t) = overrides.threads {
        s.threads = Some(t.clamp(1, 256) as i32);
    }
    s
}

/// Resident single-slot model cache keyed by `(path, gpu_layers)`: hits when both match,
/// otherwise clears the previous resident entry before loading so VRAM is freed on OOM backoff.
fn cached_or_load<T: Clone>(
    cache: &Mutex<HashMap<(PathBuf, u32), T>>,
    path: PathBuf,
    gpu_layers: u32,
    load: impl FnOnce(&PathBuf, u32) -> Result<T>,
) -> Result<T> {
    let key = (path.clone(), gpu_layers);
    {
        let mut guard = cache.lock().unwrap();
        if let Some(m) = guard.get(&key) {
            return Ok(m.clone());
        }
        guard.clear(); // keep one model resident: mobile memory and VRAM are precious
    }
    let model = load(&path, gpu_layers)?;
    let mut guard = cache.lock().unwrap();
    guard.clear();
    guard.insert(key, model.clone());
    Ok(model)
}

/// Normalizes `llama.cpp` model-load errors so allocation failures (which `llama-cpp-2` surfaces
/// as `NullResult` / `null result`) are recognized as `FailureKind::Memory` by the router.
fn format_model_load_error(path: &std::path::Path, gpu_layers: u32, detail: &str) -> Error {
    let lower = detail.to_lowercase();
    let is_oom = [
        "null result",
        "null return",
        "out of memory",
        "outofmemory",
        "oom",
        "failed to allocate",
        "cannot allocate",
        "not enough memory",
        "insufficient memory",
        "memoria insufficiente",
        "memoria esaurita",
    ]
    .iter()
    .any(|needle| lower.contains(needle));
    if is_oom {
        Error::Runtime(format!("caricamento di {} fallito: memoria insufficiente (gpu_layers={gpu_layers}): {detail}", path.display()))
    } else {
        Error::Runtime(format!("caricamento di {}: {detail}", path.display()))
    }
}

/// Normalizes `llama.cpp` context/KV-cache creation errors so allocation failures (which
/// `llama-cpp-2` surfaces as `NullReturn` / `null return`) are recognized as `FailureKind::Memory`
/// by the router.
fn format_context_load_error(n_ctx: u32, gpu_layers: u32, detail: &str) -> Error {
    let lower = detail.to_lowercase();
    let is_oom = [
        "null return",
        "null result",
        "out of memory",
        "outofmemory",
        "oom",
        "failed to allocate",
        "cannot allocate",
        "not enough memory",
        "insufficient memory",
        "memoria insufficiente",
        "memoria esaurita",
    ]
    .iter()
    .any(|needle| lower.contains(needle));
    if is_oom {
        Error::Runtime(format!("allocazione contesto (n_ctx={n_ctx}, gpu_layers={gpu_layers}) fallita: memoria insufficiente: {detail}"))
    } else {
        Error::Runtime(format!("contesto: {detail}"))
    }
}

impl Inner {
    fn touch(&self) {
        *self.last_used.lock().unwrap() = Some(Instant::now());
    }

    fn load(&self, model_id: &str, gpu_layers: u32) -> Result<Arc<LlamaModel>> {
        let path =
            (self.resolver)(model_id).ok_or_else(|| Error::NotFound(format!("modello `{model_id}` non trovato: scaricalo da Modelli")))?;
        let model = cached_or_load(&self.models, path, gpu_layers, |path, gpu_layers| {
            let params = LlamaModelParams::default().with_n_gpu_layers(gpu_layers);
            let model = LlamaModel::load_from_file(backend()?, path, &params)
                .map_err(|e| format_model_load_error(path, gpu_layers, &e.to_string()))?;
            Ok(Arc::new(model))
        })?;
        *self.loaded_model_id.lock().unwrap() = Some(model_id.to_string());
        self.touch();
        Ok(model)
    }
}

/// Renders the conversation with the model's own chat template (falls back to ChatML).
pub fn render_prompt(model: &LlamaModel, req: &ChatRequest) -> Result<String> {
    crate::textproto::reject_embedded_images(req)?;
    let msgs = crate::textproto::chat_turns(req);
    let chat: Vec<LlamaChatMessage> = msgs
        .into_iter()
        .map(|(r, c)| LlamaChatMessage::new(r, c))
        .collect::<std::result::Result<_, _>>()
        .map_err(|e| Error::Invalid(e.to_string()))?;
    let template = model
        .chat_template(None)
        .or_else(|_| LlamaChatTemplate::new("chatml").map_err(|e| Error::Runtime(e.to_string())))
        .map_err(|e| Error::Runtime(format!("{e}")))?;
    model.apply_chat_template(&template, &chat, true).map_err(|e| Error::Runtime(format!("chat template: {e}")))
}

/// The grammar for the requested answer format. A schema the compiler cannot express leaves decoding
/// unconstrained; one over its limits is refused, so the caller learns why.
fn grammar_text(format: Option<&ResponseFormat>) -> Result<Option<String>> {
    let Some(format) = format else { return Ok(None) };
    match crate::grammar::response_format_to_gbnf(format) {
        Ok(grammar) => Ok(grammar),
        Err(e) if e.starts_with("minItems ") => Err(Error::Invalid(format!("response_format: {e}"))),
        Err(e) => {
            tracing::warn!("embedded llama grammar compilation failed, falling back to unconstrained decoding: {e}");
            Ok(None)
        }
    }
}

fn generate(
    model: Arc<LlamaModel>,
    settings: EmbeddedSettings,
    req: ChatRequest,
    tx: tokio::sync::mpsc::UnboundedSender<Result<ChatDelta>>,
    cancel: CancellationToken,
) -> Result<()> {
    let backend = backend()?;
    let prompt = render_prompt(&model, &req)?;
    let vocab = model.vocab();
    let bos_text = String::from_utf8_lossy(&vocab.token_to_piece(vocab.bos(), true, None)).into_owned();
    let add_bos = !bos_text.is_empty() && !prompt.starts_with(&bos_text);
    let tokens = vocab.tokenize(prompt.as_bytes(), add_bos, true);
    let n_ctx = settings.ctx_size.max(512);
    if tokens.len() as u32 + 16 >= n_ctx {
        return Err(Error::Invalid(format!(
            "prompt di {} token oltre il contesto di {n_ctx}: aumenta la finestra o compatta",
            tokens.len()
        )));
    }
    let n_batch: usize = 512;
    let mut ctx_params = LlamaContextParams::default().with_n_ctx(NonZeroU32::new(n_ctx)).with_n_batch(n_batch as u32);
    let threads = settings.threads.unwrap_or_else(|| std::thread::available_parallelism().map(|n| n.get() as i32).unwrap_or(4));
    ctx_params = ctx_params.with_n_threads(threads).with_n_threads_batch(threads);
    let mut ctx =
        model.new_context(backend, ctx_params).map_err(|e| format_context_load_error(n_ctx, settings.gpu_layers, &e.to_string()))?;
    let mut batch = LlamaBatch::new(n_batch, 1);
    let n_prompt = tokens.len();
    for (ci, chunk) in tokens.chunks(n_batch).enumerate() {
        batch.clear();
        for (j, t) in chunk.iter().enumerate() {
            let pos = ci * n_batch + j;
            batch.add(*t, pos as i32, &[0], pos + 1 == n_prompt).map_err(|e| Error::Runtime(e.to_string()))?;
        }
        ctx.decode(&mut batch).map_err(|e| Error::Runtime(format!("decode del prompt: {e}")))?;
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
    }
    let grammar_sampler = if req.tools.is_empty() {
        grammar_text(req.response_format.as_ref())?.and_then(|gbnf| match LlamaSampler::grammar(&model, &gbnf, "root") {
            Ok(s) => Some(s),
            Err(e) => {
                tracing::warn!("embedded llama grammar sampler failed, falling back to unconstrained decoding: {e}");
                None
            }
        })
    } else {
        None
    };
    let temp = req.temperature.unwrap_or(0.7) as f32;
    let mut samplers: Vec<LlamaSampler> = Vec::new();
    if let Some(g) = grammar_sampler {
        samplers.push(g);
    }
    if temp <= 0.0 {
        samplers.push(LlamaSampler::greedy());
    } else {
        samplers.push(LlamaSampler::top_k(40));
        samplers.push(LlamaSampler::top_p(req.top_p.unwrap_or(0.95) as f32, 1));
        samplers.push(LlamaSampler::temp(temp));
        samplers.push(LlamaSampler::dist(rand_seed()));
    }
    let mut sampler = LlamaSampler::chain_simple(samplers);
    let max_new = req.max_tokens.unwrap_or(2048).min(n_ctx.saturating_sub(n_prompt as u32 + 1));
    let started = Instant::now();
    let mut n_cur = n_prompt;
    let mut produced = 0u32;
    let mut pending: Vec<u8> = Vec::new();
    let mut text = String::new();
    let mut finish = "length";
    while produced < max_new {
        if cancel.is_cancelled() {
            finish = "cancelled";
            break;
        }
        // `sample` also accepts the token: accepting it again would move the grammar twice.
        let token = sampler.sample(&ctx, batch.n_tokens() - 1);
        if vocab.is_eog(token) {
            finish = "stop";
            break;
        }
        pending.extend(vocab.token_to_piece(token, false, None));
        let piece = crate::textproto::take_utf8(&mut pending);
        produced += 1;
        if !piece.is_empty() {
            text.push_str(&piece);
            if let Some(stop) = req.stop.iter().find(|s| !s.is_empty() && text.ends_with(s.as_str())) {
                let _ = stop;
                finish = "stop";
                break;
            }
            if tx.send(Ok(ChatDelta::Text(piece))).is_err() {
                return Ok(()); // receiver dropped
            }
        }
        batch.clear();
        batch.add(token, n_cur as i32, &[0], true).map_err(|e| Error::Runtime(e.to_string()))?;
        n_cur += 1;
        ctx.decode(&mut batch).map_err(|e| Error::Runtime(format!("decode: {e}")))?;
    }
    crate::textproto::emit_usage_and_done(&tx, started, n_prompt as u64, produced as u64, finish);
    Ok(())
}

fn rand_seed() -> u32 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(42)
}

#[async_trait]
impl ChatBackend for EmbeddedLlama {
    async fn list_models(&self) -> Result<Vec<String>> {
        Ok(vec![])
    }

    fn served_context(&self) -> Option<u32> {
        let overrides = crate::supervisor::LoadOverrides {
            ctx_size: self.ctx_override,
            gpu_layers: self.gpu_layers_override.map(|g| g as i32),
            threads: self.threads_override.map(|t| t as u32),
            ..Default::default()
        };
        let settings = effective_settings(&self.inner.settings.lock().unwrap(), &overrides);
        Some(settings.ctx_size.max(512))
    }

    /// Same engine and resident model, with the profile's context window instead of the
    /// `ctx_size` setting.
    fn with_context(&self, ctx: u32) -> Option<Arc<dyn ChatBackend>> {
        Some(Arc::new(EmbeddedLlama {
            inner: self.inner.clone(),
            ctx_override: Some(ctx),
            gpu_layers_override: self.gpu_layers_override,
            threads_override: self.threads_override,
        }))
    }

    /// Same engine, loading the model with the routed `gpu_layers` count instead of the runtime
    /// setting.
    fn with_gpu_layers(&self, gpu_layers: i32) -> Option<Arc<dyn ChatBackend>> {
        Some(Arc::new(EmbeddedLlama {
            inner: self.inner.clone(),
            ctx_override: self.ctx_override,
            gpu_layers_override: Some(normalize_gpu_layers(gpu_layers)),
            threads_override: self.threads_override,
        }))
    }

    /// Same engine, running generations with an explicit CPU thread count instead of the runtime
    /// setting.
    fn with_threads(&self, threads: u32) -> Option<Arc<dyn ChatBackend>> {
        Some(Arc::new(EmbeddedLlama {
            inner: self.inner.clone(),
            ctx_override: self.ctx_override,
            gpu_layers_override: self.gpu_layers_override,
            threads_override: Some(threads.clamp(1, 256) as i32),
        }))
    }

    fn unload(&self) -> bool {
        EmbeddedLlama::unload(self)
    }

    fn idle_duration(&self) -> Option<Duration> {
        EmbeddedLlama::idle_duration(self)
    }

    fn loaded_models(&self) -> Vec<String> {
        if self.inner.models.lock().unwrap().is_empty() {
            return Vec::new();
        }
        self.inner.loaded_model_id.lock().unwrap().iter().cloned().collect()
    }

    async fn chat(&self, req: ChatRequest, cancel: CancellationToken) -> Result<DeltaStream> {
        crate::textproto::reject_embedded_images(&req)?;
        let inner = self.inner.clone();
        let overrides = crate::supervisor::LoadOverrides {
            ctx_size: self.ctx_override,
            gpu_layers: self.gpu_layers_override.map(|g| g as i32),
            threads: self.threads_override.map(|t| t as u32),
            ..Default::default()
        };
        let settings = effective_settings(&inner.settings.lock().unwrap(), &overrides);
        // Model loading and generation run on a dedicated thread (blocking FFI).
        crate::textproto::spawn_delta_stream("aiw-llama", move |tx| {
            let result = inner.load(&req.model, settings.gpu_layers).and_then(|model| generate(model, settings, req, tx, cancel));
            inner.touch();
            result
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::StreamExt;

    #[test]
    fn profile_context_and_gpu_layers_override_the_runtime_settings() {
        let base = EmbeddedSettings { ctx_size: 8192, gpu_layers: 20, threads: Some(4) };
        let ov = crate::supervisor::LoadOverrides { ctx_size: Some(16384), ..Default::default() };
        let s = effective_settings(&base, &ov);
        assert_eq!((s.ctx_size, s.gpu_layers, s.threads), (16384, 20, Some(4)));
        assert_eq!(effective_settings(&base, &crate::supervisor::LoadOverrides::default()).ctx_size, 8192);
        let small = crate::supervisor::LoadOverrides { ctx_size: Some(100), ..Default::default() };
        assert_eq!(effective_settings(&base, &small).ctx_size, 512);
        let full =
            crate::supervisor::LoadOverrides { ctx_size: Some(12288), gpu_layers: Some(32), threads: Some(12), ..Default::default() };
        let s_full = effective_settings(&base, &full);
        assert_eq!((s_full.ctx_size, s_full.gpu_layers, s_full.threads), (12288, 32, Some(12)));
        let cpu = crate::supervisor::LoadOverrides { gpu_layers: Some(0), threads: Some(999), ..Default::default() };
        let s_cpu = effective_settings(&base, &cpu);
        assert_eq!((s_cpu.gpu_layers, s_cpu.threads), (0, Some(256)));
        // Per-run gpu_layers override wins over base settings and clamps to 0..=999.
        assert_eq!(
            effective_settings(&base, &crate::supervisor::LoadOverrides { gpu_layers: Some(0), ..Default::default() }).gpu_layers,
            0
        );
        assert_eq!(
            effective_settings(
                &base,
                &crate::supervisor::LoadOverrides { ctx_size: Some(4096), gpu_layers: Some(12), ..Default::default() }
            )
            .gpu_layers,
            12
        );
        assert_eq!(
            effective_settings(&base, &crate::supervisor::LoadOverrides { gpu_layers: Some(2000), ..Default::default() }).gpu_layers,
            999
        );
        assert_eq!(normalize_gpu_layers(-1), 999);
        assert_eq!(normalize_gpu_layers(0), 0);
        assert_eq!(normalize_gpu_layers(16), 16);
        assert_eq!(normalize_gpu_layers(2000), 999);
        // Views share the engine and preserve all overrides when chained.
        let engine = EmbeddedLlama::new(Arc::new(|_| None), base);
        assert_eq!(engine.served_context(), Some(8192));
        let view = engine.with_context(4096).expect("embedded engine supports per-profile context");
        assert_eq!(view.served_context(), Some(4096));
        let view = view.with_gpu_layers(8).expect("embedded engine supports per-run gpu_layers");
        assert_eq!(view.served_context(), Some(4096));
        let view = view.with_threads(6).expect("embedded engine supports per-run threads");
        assert_eq!(view.served_context(), Some(4096));
        assert_eq!(engine.with_context(100).unwrap().served_context(), Some(512));
        assert!(view.availability().is_ok());
    }

    #[test]
    fn normalizes_llama_cpp_null_allocation_errors_as_oom() {
        let model_err = format_model_load_error(std::path::Path::new("/models/qwen.gguf"), 999, "null result from llama cpp");
        assert!(model_err.to_string().contains("memoria insufficiente"), "{model_err}");
        let path_err = format_model_load_error(std::path::Path::new("/models/qwen.gguf"), 999, "nul error: interior nul byte");
        assert!(!path_err.to_string().contains("memoria insufficiente"), "{path_err}");
        let ctx_err = format_context_load_error(8192, 16, "null return from llama cpp");
        assert!(ctx_err.to_string().contains("memoria insufficiente"), "{ctx_err}");
    }

    #[test]
    fn resident_cache_reloads_when_gpu_layers_changes_for_same_model() {
        let cache: Mutex<HashMap<(PathBuf, u32), String>> = Mutex::new(HashMap::new());
        let path = PathBuf::from("/models/qwen.gguf");
        let mut loads = Vec::new();
        let m1 = cached_or_load(&cache, path.clone(), 999, |_, g| {
            loads.push(g);
            Ok(format!("loaded:{g}"))
        })
        .unwrap();
        assert_eq!(m1, "loaded:999");
        // Same path and gpu_layers hits the cache without reloading.
        let m2 = cached_or_load(&cache, path.clone(), 999, |_, g| {
            loads.push(g);
            Ok(format!("loaded:{g}"))
        })
        .unwrap();
        assert_eq!(m2, "loaded:999");
        assert_eq!(loads, vec![999]);
        // Changing gpu_layers for the same model path evicts the previous entry and reloads.
        let m3 = cached_or_load(&cache, path.clone(), 16, |_, g| {
            loads.push(g);
            Ok(format!("loaded:{g}"))
        })
        .unwrap();
        assert_eq!(m3, "loaded:16");
        assert_eq!(loads, vec![999, 16]);
        assert_eq!(cache.lock().unwrap().len(), 1);
        assert!(cache.lock().unwrap().contains_key(&(path, 16)));
    }

    #[tokio::test]
    async fn chat_rejects_image_requests_fail_closed() {
        let engine = EmbeddedLlama::new(Arc::new(|_| None), EmbeddedSettings::default());
        let req = ChatRequest {
            model: "vision-model".into(),
            messages: vec![Msg {
                role: "user".into(),
                content: Some(MsgContent::Parts(vec![
                    ContentPart::Text { text: "Descrivi".into() },
                    ContentPart::ImageUrl { image_url: ImageUrl { url: "data:image/png;base64,AAAA".into() } },
                ])),
                ..Default::default()
            }],
            ..Default::default()
        };
        let err = match engine.chat(req, CancellationToken::new()).await {
            Ok(_) => panic!("image requests must be rejected by EmbeddedLlama::chat"),
            Err(e) => e,
        };
        assert!(matches!(err, Error::Unsupported(_)), "expected Error::Unsupported, got {err:?}");
        let msg = err.to_string().to_lowercase();
        assert!(msg.contains("vision") && msg.contains("non supporta le immagini"), "{msg}");
    }

    /// Real model test: `AIW_TEST_GGUF=/path/model.gguf cargo test -p aiw-runtimes --features llama-embedded -- --ignored`
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn generates_with_a_real_gguf() {
        let Ok(path) = std::env::var("AIW_TEST_GGUF") else { return };
        let p = PathBuf::from(path);
        let engine =
            EmbeddedLlama::new(Arc::new(move |_| Some(p.clone())), EmbeddedSettings { ctx_size: 4096, gpu_layers: 0, threads: None });
        let req = ChatRequest {
            model: "test".into(),
            messages: vec![Msg::system("Rispondi in italiano, in una parola."), Msg::user("Qual è la capitale della Francia? /no_think")],
            temperature: Some(0.0),
            max_tokens: Some(64),
            ..Default::default()
        };
        let mut s = engine.chat(req, CancellationToken::new()).await.unwrap();
        let mut text = String::new();
        let mut usage = None;
        while let Some(d) = s.next().await {
            match d.unwrap() {
                ChatDelta::Text(t) => text.push_str(&t),
                ChatDelta::Usage(u) => usage = Some(u),
                _ => {}
            }
        }
        println!("output: {text:?} usage: {usage:?}");
        assert!(text.to_lowercase().contains("parigi"), "{text}");
        assert!(usage.unwrap().completion_tokens > 0);
    }

    #[test]
    fn a_schema_over_the_grammar_limits_is_refused_not_ignored() {
        let format = |schema| ResponseFormat::JsonSchema {
            json_schema: JsonSchemaFormat { name: "answer".into(), description: None, schema, strict: None },
        };
        let over = format(serde_json::json!({ "type": "array", "minItems": 100000 }));
        let err = grammar_text(Some(&over)).unwrap_err();
        assert!(matches!(&err, Error::Invalid(m) if m.contains("minItems 100000")), "{err:?}");
        // What the compiler cannot express still runs unconstrained, as before.
        let unsupported = format(serde_json::json!({ "type": "object", "properties": { "a": true } }));
        assert_eq!(grammar_text(Some(&unsupported)).unwrap(), None);
    }

    /// Real model test: the sampler accepts the token it returns, so the grammar must see it only once.
    /// Any small GGUF is enough, the grammar decides what can be written.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn constrained_generation_follows_the_grammar_with_a_real_gguf() {
        let Ok(path) = std::env::var("AIW_TEST_GGUF") else { return };
        let p = PathBuf::from(path);
        let engine =
            EmbeddedLlama::new(Arc::new(move |_| Some(p.clone())), EmbeddedSettings { ctx_size: 512, gpu_layers: 0, threads: None });
        let schema = serde_json::json!({ "enum": ["yes"] });
        let req = ChatRequest {
            model: "test".into(),
            messages: vec![Msg::user("?")],
            temperature: Some(0.0),
            max_tokens: Some(64),
            response_format: Some(ResponseFormat::JsonSchema {
                json_schema: JsonSchemaFormat { name: "answer".into(), description: None, schema, strict: Some(true) },
            }),
            ..Default::default()
        };
        let mut s = engine.chat(req, CancellationToken::new()).await.unwrap();
        let mut text = String::new();
        while let Some(d) = s.next().await {
            if let ChatDelta::Text(t) = d.unwrap() {
                text.push_str(&t);
            }
        }
        assert_eq!(text.trim(), "\"yes\"", "{text:?}");
    }
}
