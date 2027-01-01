use crate::install::{self, InstallJob, InstallPlan, InstallState};
use crate::manifest::{builtin, Launch, RuntimeManifest};
use crate::ollama::{self, OllamaBackend};
use crate::openai::OpenAiBackend;
use crate::privacy::{
    is_loopback_endpoint, PrivacyConfig, PrivacyDefaults, PrivacyDefaultsProvider, PrivacyHooks, PrivacyMaskingBackend, SecretsProvider,
};
use crate::supervisor::{find_binary, LaunchSpec, LoadOverrides, Supervisor};
use crate::trainer::{self, TrainerManifest};
use crate::types::ChatBackend;
use aiw_core::api::{AdapterRef, RuntimeInfo};
use aiw_core::{Error, Result};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex as StdMutex, RwLock};
use std::time::{Duration, Instant};

/// Why a sidecar runtime cannot be installed or launched by the Mac App Store build.
const SANDBOX_DETAIL: &str =
    "la versione Mac App Store (sandbox) non può installare né avviare programmi esterni: usa un server già attivo oppure la versione DMG";

/// Resolves a model id (as shown in the UI) to a file or directory path.
pub type ModelResolver = Arc<dyn Fn(&str) -> Option<PathBuf> + Send + Sync>;

/// Policy callback invoked before opening any `kind == "remote"` runtime backend.
/// Returns `Ok(())` to allow egress or `Err(Error::Denied(...))` to block it.
pub type EgressGuard = Arc<dyn Fn(&str) -> Result<()> + Send + Sync>;

/// Resolves a model id to its paired multimodal projector (`mmproj`) file path, if any.
pub type MmprojResolver = Arc<dyn Fn(&str) -> Option<PathBuf> + Send + Sync>;

#[derive(Debug, Clone, Default)]
struct Status {
    status: String,
    detail: Option<String>,
    endpoint: Option<String>,
    loaded: Vec<String>,
    loaded_sizes: BTreeMap<String, u64>,
    /// AIW holds the model itself (a process it started or an in-process engine), so it can unload it.
    managed: bool,
}

pub struct RuntimeRegistry {
    manifests: RwLock<Vec<RuntimeManifest>>,
    os: String,
    /// CPU architecture (`aarch64`, `x86_64`…), for manifests that gate on it (MLX).
    arch: RwLock<String>,
    supervisor: Supervisor,
    bridges: RwLock<HashMap<String, Arc<dyn ChatBackend>>>,
    overrides: RwLock<HashMap<String, Map<String, Value>>>,
    status: RwLock<HashMap<String, Status>>,
    http: reqwest::Client,
    bin_dirs: Vec<PathBuf>,
    models_dir: PathBuf,
    resolver: RwLock<Option<ModelResolver>>,
    mmproj_resolver: RwLock<Option<MmprojResolver>>,
    /// Exact known secrets loaded from the host engine for cloud privacy masking.
    secrets_provider: RwLock<Option<SecretsProvider>>,
    /// Policy callback gating any `kind == "remote"` backend creation (e.g. `privacy.allow_cloud_models`).
    egress_guard: RwLock<Option<EgressGuard>>,
    /// Workspace/global cloud privacy defaults (`privacy.cloud_masking_mode`, `privacy.cloud_image_policy`).
    privacy_defaults_provider: RwLock<Option<PrivacyDefaultsProvider>>,
    /// Single-flight lock per runtime id: check / stop / start of a sidecar never interleave.
    start_locks: StdMutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// Chat requests in flight per sidecar runtime (see [`Tracked`]).
    inflight: StdMutex<HashMap<String, Arc<AtomicUsize>>>,
    /// Holders of a runtime between requests (see [`ChatBackend::lease`]).
    leases: StdMutex<HashMap<String, Arc<AtomicUsize>>>,
    /// Python virtual environment AIW manages for pip-installed runtimes (MLX…).
    pyenv: RwLock<PathBuf>,
    /// Guided installations, one per runtime (the last one is kept for the UI).
    installs: StdMutex<HashMap<String, Arc<StdMutex<InstallJob>>>>,
    trainers: Vec<TrainerManifest>,
    /// Mac App Store build (App Sandbox): servers that already answer can be used, but nothing
    /// outside the app is installed or launched.
    sandboxed: AtomicBool,
}

impl RuntimeRegistry {
    /// Builds the registry from the built-in catalog plus `*.json` manifests in `user_dir`
    /// (a user manifest with the same id replaces the built-in one).
    pub fn new(os: impl Into<String>, user_dir: Option<&Path>, bin_dirs: Vec<PathBuf>, models_dir: PathBuf) -> Self {
        let mut manifests = builtin();
        if let Some(dir) = user_dir {
            for m in load_user_manifests(dir) {
                manifests.retain(|x| x.id != m.id);
                manifests.push(m);
            }
        }
        let http = reqwest::Client::builder().connect_timeout(Duration::from_millis(800)).build().expect("http client");
        let pyenv = models_dir.parent().unwrap_or(&models_dir).join("pyenv");
        Self {
            manifests: RwLock::new(manifests),
            os: os.into(),
            arch: RwLock::new(std::env::consts::ARCH.to_string()),
            supervisor: Supervisor::default(),
            bridges: RwLock::new(HashMap::new()),
            overrides: RwLock::new(HashMap::new()),
            status: RwLock::new(HashMap::new()),
            http,
            bin_dirs,
            models_dir,
            resolver: RwLock::new(None),
            mmproj_resolver: RwLock::new(None),
            secrets_provider: RwLock::new(None),
            egress_guard: RwLock::new(None),
            privacy_defaults_provider: RwLock::new(None),
            start_locks: StdMutex::new(HashMap::new()),
            inflight: StdMutex::new(HashMap::new()),
            leases: StdMutex::new(HashMap::new()),
            pyenv: RwLock::new(pyenv),
            installs: StdMutex::new(HashMap::new()),
            trainers: trainer::builtin(),
            sandboxed: AtomicBool::new(false),
        }
    }

    /// Marks this build as sandboxed (Mac App Store). Sidecars and trainers can then no longer be
    /// installed or launched; embedded, system and remote runtimes are unaffected.
    pub fn set_sandboxed(&self, on: bool) {
        self.sandboxed.store(on, Ordering::Relaxed);
    }

    pub fn sandboxed(&self) -> bool {
        self.sandboxed.load(Ordering::Relaxed)
    }

    /// Where the managed Python environment lives (default: next to the models folder).
    pub fn set_pyenv_dir(&self, dir: PathBuf) {
        *self.pyenv.write().unwrap() = dir;
    }

    /// Folders searched for runtime executables: the app's own, the managed Python environment
    /// and, on macOS and Linux, Homebrew's (a GUI app does not inherit the shell `PATH`).
    fn search_dirs(&self) -> Vec<PathBuf> {
        let mut dirs = self.bin_dirs.clone();
        dirs.push(install::venv_bin(&self.pyenv.read().unwrap()));
        if self.os != "windows" {
            dirs.extend(install::brew_dirs());
        }
        dirs
    }

    /// The first Python (managed environment, then the system one) that imports all `modules`.
    async fn python_with(&self, modules: &[String]) -> Option<PathBuf> {
        let managed = install::venv_python(&self.pyenv.read().unwrap());
        let mut candidates = Vec::new();
        if managed.is_file() {
            candidates.push(managed);
        }
        candidates.extend(install::system_python());
        for py in candidates {
            if python_has(&py, modules).await {
                return Some(py);
            }
        }
        None
    }

    pub fn os(&self) -> &str {
        &self.os
    }

    /// The executable of a sidecar runtime that is not a server (Piper): the `binary` setting, the
    /// PATH, then the folders of the app and of the managed environment.
    pub fn binary_for(&self, id: &str) -> Option<PathBuf> {
        let m = self.manifest(id).ok()?;
        if !self.supports(&m) {
            return None;
        }
        find_binary(&m, &self.settings(id).unwrap_or_default(), &self.search_dirs())
    }

    /// Overrides the CPU architecture (defaults to the one this binary was built for); the
    /// engine passes the one reported by the device profile.
    pub fn set_arch(&self, arch: &str) {
        *self.arch.write().unwrap() = arch.to_string();
    }

    /// Whether the manifest can run on this device: OS and, when the manifest gates on it, CPU
    /// architecture (an Intel Mac has no MLX).
    pub fn supports(&self, m: &RuntimeManifest) -> bool {
        m.supports_platform(&self.os) && m.supports_arch(&self.arch.read().unwrap())
    }

    fn unsupported_detail(&self, m: &RuntimeManifest) -> String {
        if !m.supports_platform(&self.os) {
            format!("disponibile su: {}", m.platforms.join(", "))
        } else if self.os == "macos" && m.arch.iter().any(|a| a == "aarch64") {
            "richiede un Mac con Apple Silicon".to_string()
        } else {
            format!("richiede un processore {}", m.arch.join("/"))
        }
    }

    pub fn set_model_resolver(&self, r: ModelResolver) {
        *self.resolver.write().unwrap() = Some(r);
    }

    pub fn set_mmproj_resolver(&self, r: MmprojResolver) {
        *self.mmproj_resolver.write().unwrap() = Some(r);
    }

    /// Registers a callback supplying exact stored secrets (e.g. `Engine::known_secrets`) for
    /// irreversible redaction on remote cloud backends.
    pub fn set_secrets_provider(&self, provider: SecretsProvider) {
        *self.secrets_provider.write().unwrap() = Some(provider);
    }

    /// Registers a policy callback invoked before opening any external runtime backend.
    pub fn set_egress_guard(&self, guard: EgressGuard) {
        *self.egress_guard.write().unwrap() = Some(guard);
    }

    /// Checks the registered egress policy for external runtimes.
    fn check_egress(&self, m: &RuntimeManifest) -> Result<()> {
        if !self.is_external_runtime(&m.id) {
            return Ok(());
        }
        let guard = self.egress_guard.read().unwrap().clone();
        if let Some(guard) = guard {
            guard(&m.id)?;
        }
        Ok(())
    }

    /// Registers a callback supplying workspace/global cloud privacy defaults
    /// (`privacy.cloud_masking_mode`, `privacy.cloud_image_policy`).
    pub fn set_privacy_defaults_provider(&self, provider: PrivacyDefaultsProvider) {
        *self.privacy_defaults_provider.write().unwrap() = Some(provider);
    }

    fn privacy_defaults(&self) -> PrivacyDefaults {
        self.privacy_defaults_provider.read().unwrap().as_ref().map(|f| f()).unwrap_or_default()
    }

    fn resolve_privacy_config(&self, m: &RuntimeManifest, settings: &Map<String, Value>) -> PrivacyConfig {
        let overrides = self.overrides.read().unwrap().get(&m.id).cloned();
        PrivacyConfig::resolve(&m.id, overrides.as_ref(), settings, self.privacy_defaults())
    }

    /// Resolves the effective privacy configuration (`privacy_mode`, `image_policy`, `embed_policy`)
    /// for runtime `id`, combining manifest defaults, per-runtime overrides, and workspace defaults.
    /// Falls back to workspace defaults when no manifest is registered for `id`.
    pub fn effective_privacy_config(&self, id: &str) -> PrivacyConfig {
        let settings = self.settings(id).unwrap_or_default();
        let overrides = self.overrides.read().unwrap().get(id).cloned();
        PrivacyConfig::resolve(id, overrides.as_ref(), &settings, self.privacy_defaults())
    }

    /// Wraps any non-loopback backend (`remote` or external `sidecar`) in [`PrivacyMaskingBackend`]
    /// unless the resolved privacy config is full passthrough (`mode = off`, `image_policy = allow`,
    /// `embed_policy = allow`). Loopback URLs and passthrough runtimes (such as unconfigured
    /// `aiw-peer` LAN peers by default) receive the bare backend unchanged. A loopback URL on
    /// `aiw-peer` is a tunnel to another device: an explicit privacy setting applies there too.
    fn wrap_remote_backend(
        &self,
        m: &RuntimeManifest,
        endpoint: &str,
        settings: &Map<String, Value>,
        inner: Arc<dyn ChatBackend>,
        hooks: PrivacyHooks,
    ) -> Arc<dyn ChatBackend> {
        if m.id != "aiw-peer" && is_loopback_endpoint(endpoint) {
            return inner;
        }
        let cfg = self.resolve_privacy_config(m, settings);
        if cfg.is_passthrough() {
            return inner;
        }
        let secrets_provider = self.secrets_provider.read().unwrap().clone();
        Arc::new(PrivacyMaskingBackend::new(inner, cfg, secrets_provider).with_runtime_id(m.id.clone()).with_hooks(hooks))
    }

    pub fn manifest(&self, id: &str) -> Result<RuntimeManifest> {
        self.manifests
            .read()
            .unwrap()
            .iter()
            .find(|m| m.id == id)
            .cloned()
            .ok_or_else(|| Error::NotFound(format!("runtime `{id}` non trovato")))
    }

    /// Can this runtime serve only one model at a time? True for a sidecar whose launch recipe
    /// names the model (switching restarts the process) and for in-process engines and system
    /// models (one model loaded); false for remote endpoints and for servers that load models on
    /// demand (Ollama-like sidecars). An unknown runtime counts as single-model: the safe side
    /// for the model roles, which must never make a runtime swap models back and forth.
    pub fn holds_one_model(&self, id: &str) -> bool {
        if self.bridges.read().unwrap().contains_key(id) {
            return true;
        }
        match self.manifest(id) {
            Ok(m) => match m.kind.as_str() {
                "remote" => false,
                "sidecar" => m.launch.as_ref().map(launch_uses_model).unwrap_or(true),
                _ => true,
            },
            Err(_) => true,
        }
    }

    /// The model a sidecar that AIW started is serving right now (`None`: not running, or not one of ours).
    pub async fn serving_model(&self, id: &str) -> Option<String> {
        if !self.supervisor.is_running(id).await {
            return None;
        }
        self.supervisor.endpoint(id).await.and_then(|(_, m)| m)
    }

    /// Registers a synthetic running sidecar for tests without spawning an external process.
    #[cfg(any(test, feature = "testing"))]
    pub async fn register_running_sidecar_for_test(&self, id: &str, endpoint: &str, model: Option<&str>) {
        self.register_running_sidecar_with_params_for_test(id, endpoint, model, None, None).await;
    }

    /// Registers a synthetic running sidecar with explicit context and GPU layer settings for tests.
    #[cfg(any(test, feature = "testing"))]
    pub async fn register_running_sidecar_with_params_for_test(
        &self,
        id: &str,
        endpoint: &str,
        model: Option<&str>,
        ctx: Option<u32>,
        gpu_layers: Option<u32>,
    ) {
        // Like a real launch, whatever is not given comes from the runtime settings.
        let mut load = match (self.manifest(id), self.settings(id)) {
            (Ok(m), Ok(settings)) => SidecarLoad::from_settings(&m, &settings),
            _ => SidecarLoad::default(),
        };
        load.model = model.map(String::from);
        load.ctx = ctx;
        load.gpu_layers = gpu_layers.or(load.gpu_layers);
        self.supervisor.insert_running_for_test(id, endpoint, load).await;
        self.status.write().unwrap().insert(
            id.to_string(),
            Status {
                status: "running".into(),
                endpoint: Some(endpoint.to_string()),
                loaded: model.map(|m| vec![m.to_string()]).unwrap_or_default(),
                managed: true,
                ..Default::default()
            },
        );
    }

    /// Exposes the per-runtime in-flight counter for tests.
    #[cfg(any(test, feature = "testing"))]
    pub fn inflight_counter_for_test(&self, id: &str) -> Arc<AtomicUsize> {
        self.inflight_counter(id)
    }

    /// Installs a synthetic sidecar start hook on the supervisor for tests.
    #[cfg(any(test, feature = "testing"))]
    pub fn set_start_hook_for_test(&self, hook: crate::supervisor::StartHook) {
        self.supervisor.set_start_hook_for_test(hook);
    }

    #[cfg(any(test, feature = "testing"))]
    pub async fn set_sidecar_last_used_for_test(&self, id: &str, at: Instant) {
        self.supervisor.set_last_used_for_test(id, at).await;
    }

    /// Overrides the reported status of a runtime in tests (e.g. marking a bridged runtime
    /// `"available"` so an already-`"running"` runtime outranks it on text-only turns).
    #[cfg(feature = "testing")]
    pub fn set_status_for_test(&self, id: &str, status: &str) {
        self.status.write().unwrap().insert(id.to_string(), Status { status: status.into(), ..Default::default() });
    }

    pub fn manifests(&self) -> Vec<RuntimeManifest> {
        self.manifests.read().unwrap().clone()
    }

    /// Registers an in-process backend (FFI engine or platform plugin) for an embedded/system runtime.
    pub fn register_bridge(&self, id: &str, backend: Arc<dyn ChatBackend>) {
        self.bridges.write().unwrap().insert(id.to_string(), backend);
        self.status.write().unwrap().insert(
            id.to_string(),
            Status { status: "running".into(), detail: Some("motore in-process".into()), managed: true, ..Default::default() },
        );
    }

    /// Loads persisted user settings (validated against each manifest schema).
    pub fn load_overrides(&self, all: HashMap<String, Map<String, Value>>) {
        *self.overrides.write().unwrap() = all;
    }

    /// Effective settings = schema defaults + user overrides.
    pub fn settings(&self, id: &str) -> Result<Map<String, Value>> {
        let m = self.manifest(id)?;
        let o = self.overrides.read().unwrap().get(id).cloned().unwrap_or_default();
        m.settings.resolve(&o).map_err(Error::Invalid)
    }

    /// Validates and stores new settings; returns the map to persist.
    pub fn update_settings(&self, id: &str, values: Map<String, Value>) -> Result<Map<String, Value>> {
        let m = self.manifest(id)?;
        let mut cur = self.overrides.read().unwrap().get(id).cloned().unwrap_or_default();
        for (k, v) in values {
            cur.insert(k, v);
        }
        m.settings.resolve(&cur).map_err(Error::Invalid)?;
        self.overrides.write().unwrap().insert(id.to_string(), cur.clone());
        Ok(cur)
    }

    fn external_endpoint(&self, m: &RuntimeManifest, settings: &Map<String, Value>) -> Option<String> {
        settings
            .get("base_url")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .or_else(|| m.external_endpoint.clone())
    }

    fn is_external_manifest(&self, m: &RuntimeManifest, probed_endpoint: Option<&str>, settings: &Map<String, Value>) -> bool {
        let probed = probed_endpoint.map(str::trim).filter(|s| !s.is_empty());
        let configured_owned = self.external_endpoint(m, settings);
        let configured = configured_owned.as_deref().map(str::trim).filter(|s| !s.is_empty());
        // A paired device is never the local device: a loopback endpoint on `aiw-peer` is a tunnel
        // to another machine, so the most restrictive privacy wins and it is always external.
        if m.id == "aiw-peer" {
            return true;
        }
        match m.kind.as_str() {
            "remote" => match (probed, configured) {
                (None, None) => true,
                (p, c) => p.is_some_and(|ep| !is_loopback_endpoint(ep)) || c.is_some_and(|ep| !is_loopback_endpoint(ep)),
            },
            "sidecar" => probed.is_some_and(|ep| !is_loopback_endpoint(ep)) || configured.is_some_and(|ep| !is_loopback_endpoint(ep)),
            _ => false,
        }
    }

    /// True when `id` sends prompts off the local device: a `remote` runtime without a loopback
    /// endpoint, or a `sidecar` with a non-loopback probed or configured endpoint.
    pub fn is_external_runtime(&self, id: &str) -> bool {
        let Ok(m) = self.manifest(id) else {
            return false;
        };
        let probed = self.status.read().unwrap().get(id).and_then(|s| s.endpoint.clone());
        let settings = self.settings(id).unwrap_or_default();
        self.is_external_manifest(&m, probed.as_deref(), &settings)
    }

    async fn probe_models(&self, endpoint: &str, api_key: Option<&str>) -> Option<Vec<String>> {
        let mut rb = self.http.get(format!("{}/models", endpoint.trim_end_matches('/'))).timeout(Duration::from_millis(900));
        if let Some(k) = api_key.filter(|k| !k.is_empty()) {
            rb = rb.bearer_auth(k);
        }
        let r = rb.send().await.ok()?;
        if !r.status().is_success() {
            return None;
        }
        let v: Value = r.json().await.ok()?;
        Some(v["data"].as_array().map(|a| a.iter().filter_map(|m| m["id"].as_str().map(String::from)).collect()).unwrap_or_default())
    }

    /// Models a running server exposes, plus their byte sizes when reported. Ollama lists the
    /// **installed** models (`/api/tags`), not only what `/v1/models` reports; every other runtime
    /// uses `/models`.
    async fn probe_loaded(
        &self,
        m: &RuntimeManifest,
        endpoint: &str,
        api_key: Option<&str>,
    ) -> Option<(Vec<String>, BTreeMap<String, u64>)> {
        if m.api == "ollama" {
            if let Some(tags) = ollama::list_installed(&self.http, endpoint, api_key, Duration::from_millis(900)).await {
                let mut names = Vec::with_capacity(tags.len());
                let mut sizes = BTreeMap::new();
                for t in tags {
                    if let Some(size) = t.size_bytes {
                        sizes.insert(t.name.clone(), size);
                    }
                    names.push(t.name);
                }
                return Some((names, sizes));
            }
        }
        self.probe_models(endpoint, api_key).await.map(|models| (models, BTreeMap::new()))
    }

    /// Readiness of a server that has no OpenAI `/models` (e.g. whisper-server): its health path.
    async fn probe_health(&self, endpoint: &str, m: &RuntimeManifest) -> bool {
        let path = m.launch.as_ref().map(|l| l.health.as_str()).filter(|h| *h != "tcp").unwrap_or("/");
        let url = format!("{}{path}", endpoint.trim_end_matches('/'));
        matches!(self.http.get(url).timeout(Duration::from_millis(900)).send().await, Ok(r) if r.status().is_success())
    }

    async fn compute_status(&self, m: &RuntimeManifest) -> Status {
        if !self.supports(m) {
            return Status { status: "unsupported".into(), detail: Some(self.unsupported_detail(m)), ..Default::default() };
        }
        let bridge = self.bridges.read().unwrap().get(&m.id).cloned();
        if let Some(b) = bridge {
            return match b.availability() {
                Ok(()) => Status {
                    status: "running".into(),
                    detail: Some("motore in-process".into()),
                    loaded: b.loaded_models(),
                    managed: true,
                    ..Default::default()
                },
                Err(why) => Status { status: "installable".into(), detail: Some(why), ..Default::default() },
            };
        }
        let settings = self.settings(&m.id).unwrap_or_default();
        if let Some((endpoint, model)) = self.supervisor.endpoint(&m.id).await {
            if self.supervisor.is_running(&m.id).await {
                let (loaded, loaded_sizes) =
                    self.probe_loaded(m, &endpoint, None).await.unwrap_or_else(|| (model.into_iter().collect(), BTreeMap::new()));
                return Status {
                    status: "running".into(),
                    detail: Some("avviato da AIW".into()),
                    endpoint: Some(endpoint),
                    loaded,
                    loaded_sizes,
                    managed: true,
                };
            }
        }
        match m.kind.as_str() {
            "sidecar" => {
                if let Some(ep) = self.external_endpoint(m, &settings) {
                    let probed = if m.api == "openai" || m.api == "ollama" {
                        self.probe_loaded(m, &ep, settings.get("api_key").and_then(|v| v.as_str())).await
                    } else {
                        self.probe_health(&ep, m).await.then(|| (Vec::new(), BTreeMap::new()))
                    };
                    if let Some((models, sizes)) = probed {
                        return Status {
                            status: "running".into(),
                            detail: Some("server già attivo".into()),
                            endpoint: Some(ep),
                            loaded: models,
                            loaded_sizes: sizes,
                            managed: false,
                        };
                    }
                }
                if self.sandboxed() {
                    return Status { status: "unsupported".into(), detail: Some(SANDBOX_DETAIL.into()), ..Default::default() };
                }
                if let Some(bin) = find_binary(m, &settings, &self.search_dirs()) {
                    return Status { status: "available".into(), detail: Some(bin.display().to_string()), ..Default::default() };
                }
                if !m.detect.python_modules.is_empty() && self.python_with(&m.detect.python_modules).await.is_some() {
                    // `start` can only run what it can launch: `python3 -m …` recipes, or a
                    // command found in PATH. A Python module without its CLI is not "available".
                    return match m.launch.as_ref().map(|l| l.command.as_str()) {
                        Some("python3") => {
                            Status { status: "available".into(), detail: Some("modulo Python presente".into()), ..Default::default() }
                        }
                        Some(cmd) => Status {
                            status: "installable".into(),
                            detail: Some(format!(
                                "modulo Python presente ma `{cmd}` non è nel PATH: indica il percorso dell'eseguibile nelle impostazioni"
                            )),
                            ..Default::default()
                        },
                        None => Status { status: "installable".into(), detail: m.install_hint(&self.os), ..Default::default() },
                    };
                }
                Status { status: "installable".into(), detail: m.install_hint(&self.os), ..Default::default() }
            }
            "remote" => {
                let ep = self.external_endpoint(m, &settings);
                match ep {
                    Some(ep) => match self.probe_models(&ep, settings.get("api_key").and_then(|v| v.as_str())).await {
                        Some(models) => Status {
                            status: "running".into(),
                            detail: Some("raggiungibile".into()),
                            endpoint: Some(ep),
                            loaded: models,
                            ..Default::default()
                        },
                        None => Status {
                            status: "stopped".into(),
                            detail: Some(format!("{ep} non raggiungibile")),
                            endpoint: Some(ep),
                            ..Default::default()
                        },
                    },
                    None => Status { status: "stopped".into(), detail: Some("configura l'endpoint".into()), ..Default::default() },
                }
            }
            // embedded / system without a registered bridge
            _ => Status {
                status: "installable".into(),
                detail: Some("serve il plugin nativo dell'app per questa piattaforma".into()),
                ..Default::default()
            },
        }
    }

    /// Re-detects every runtime (concurrently) and caches the result.
    pub async fn refresh(&self) {
        let ms = self.manifests();
        let futs = ms.iter().map(|m| async move { (m.id.clone(), self.compute_status(m).await) });
        let results = futures::future::join_all(futs).await;
        let mut st = self.status.write().unwrap();
        for (id, s) in results {
            st.insert(id, s);
        }
    }

    pub async fn refresh_one(&self, id: &str) -> Result<RuntimeInfo> {
        let m = self.manifest(id)?;
        let s = self.compute_status(&m).await;
        self.status.write().unwrap().insert(id.to_string(), s);
        self.info(id)
    }

    pub fn info(&self, id: &str) -> Result<RuntimeInfo> {
        self.info_for(id, aiw_core::Locale::It)
    }

    pub fn info_for(&self, id: &str, locale: aiw_core::Locale) -> Result<RuntimeInfo> {
        let m = self.manifest(id)?.localized(locale);
        let s =
            self.status.read().unwrap().get(id).cloned().unwrap_or(Status {
                status: if self.supports(&m) { "stopped".into() } else { "unsupported".into() },
                ..Default::default()
            });
        let settings = self.settings(id).unwrap_or_default();
        let max_context = settings.get("max_context").and_then(|v| v.as_u64()).and_then(|n| u32::try_from(n).ok()).or(m.max_context);
        let privacy =
            settings.get("privacy").and_then(|v| v.as_str()).filter(|s| !s.is_empty()).map(String::from).or_else(|| m.privacy.clone());
        let cost_tier =
            settings.get("cost_tier").and_then(|v| v.as_str()).filter(|s| !s.is_empty()).map(String::from).or_else(|| m.cost_tier.clone());
        let is_external = self.is_external_manifest(&m, s.endpoint.as_deref(), &settings);
        let cloud_masking = is_external.then(|| self.resolve_privacy_config(&m, &settings).mode.as_str().to_string());
        Ok(RuntimeInfo {
            id: m.id.clone(),
            name: m.name.clone(),
            vendor: m.vendor.clone(),
            kind: m.kind.clone(),
            description: m.description.clone(),
            platforms: m.platforms.clone(),
            accelerators: m.accelerators.clone(),
            formats: m.formats.clone(),
            api: m.api.clone(),
            capabilities: m.capabilities.clone(),
            status: s.status,
            status_detail: s.detail,
            endpoint: s.endpoint,
            loaded_models: s.loaded,
            loaded_model_sizes: s.loaded_sizes,
            settings_schema: m.settings.clone(),
            settings: redact(&m, settings),
            install_hint: m.install_hint(&self.os),
            install_auto: m.installer_for(&self.os).is_some(),
            homepage: m.homepage.clone(),
            adapter_format: m.adapters.as_ref().map(|a| a.format.clone()),
            route_priority: m.route_priority,
            max_context,
            privacy,
            cost_tier,
            is_external,
            cloud_masking,
            managed: s.managed,
        })
    }

    pub fn list(&self) -> Vec<RuntimeInfo> {
        self.list_for(aiw_core::Locale::It)
    }

    pub fn list_for(&self, locale: aiw_core::Locale) -> Vec<RuntimeInfo> {
        self.manifests().iter().filter_map(|m| self.info_for(&m.id, locale).ok()).collect()
    }

    /// Starts (or connects to) a runtime. `model` is a model id for runtimes that need one.
    pub async fn start(&self, id: &str, model: Option<String>) -> Result<RuntimeInfo> {
        self.start_with(id, model, None).await
    }

    /// Like [`start`](Self::start), for an inference profile: `ctx` is the profile's context
    /// window and overrides the runtime's own context setting (`ctx_size`, `max_model_len`,
    /// `OLLAMA_CONTEXT_LENGTH`…) for the process that is launched. A server that is already
    /// answering (started outside AIW) is reused as it is.
    pub async fn start_with(&self, id: &str, model: Option<String>, ctx: Option<u32>) -> Result<RuntimeInfo> {
        self.start_for(id, model, ctx, &[]).await
    }

    /// [`start_with`](Self::start_with) with the LoRA adapters of the profile: a sidecar that
    /// runs with other adapters is restarted.
    pub async fn start_for(&self, id: &str, model: Option<String>, ctx: Option<u32>, adapters: &[AdapterRef]) -> Result<RuntimeInfo> {
        let lock = self.start_lock(id);
        let _guard = lock.lock().await;
        // A healthy sidecar that already serves this model with enough context is reused: a
        // second concurrent start must not spawn (and then kill) another process.
        if self.supervisor.is_running(id).await {
            if let Ok(m) = self.manifest(id) {
                let (_, served) = self.supervisor.endpoint(id).await.unwrap_or_default();
                let served_load = SidecarLoad {
                    model: served.clone(),
                    ctx: self.supervisor.served_ctx(id).await,
                    gpu_layers: self.supervisor.served_gpu_layers(id).await,
                    flash_attn: self.supervisor.served_flash_attn(id).await,
                    cache_type: self.supervisor.served_cache_type(id).await,
                    threads: self.supervisor.served_threads(id).await,
                };
                let caps = RestartCaps::from_manifest(&m);
                let want = SidecarLoad { model: model.clone(), ctx, ..Default::default() };
                let adapters_changed = m.adapters.is_some() && self.supervisor.served_adapters(id).await != adapters;
                if !adapters_changed && !needs_restart(caps, &want, &served_load, RestartPolicy::Normal) {
                    return self.refresh_one(id).await;
                }
            }
        }
        self.start_unlocked(id, model, LoadOverrides::with_ctx(ctx), adapters).await
    }

    fn start_lock(&self, id: &str) -> Arc<tokio::sync::Mutex<()>> {
        self.start_locks.lock().unwrap().entry(id.to_string()).or_default().clone()
    }

    fn inflight_counter(&self, id: &str) -> Arc<AtomicUsize> {
        self.inflight.lock().unwrap().entry(id.to_string()).or_default().clone()
    }

    /// Number of chat/embedding requests currently in flight on `id`.
    fn lease_counter(&self, id: &str) -> Arc<AtomicUsize> {
        self.leases.lock().unwrap().entry(id.to_string()).or_default().clone()
    }

    fn leased(&self, id: &str) -> bool {
        self.lease_counter(id).load(Ordering::SeqCst) > 0
    }

    /// Counts work done on `id` outside its chat backends (a transcription) as a request in
    /// flight, until the returned guard is dropped.
    pub async fn hold_use(&self, id: &str) -> InflightGuard {
        let last_used = self.supervisor.last_used_handle(id).await;
        InflightGuard::new(&self.inflight_counter(id), &last_used)
    }

    pub fn inflight_count(&self, id: &str) -> usize {
        self.inflight.lock().unwrap().get(id).map(|c| c.load(Ordering::SeqCst)).unwrap_or(0)
    }

    /// How long a managed sidecar or in-process bridge has been idle (`None` if not running or no
    /// model is loaded).
    pub async fn idle_duration(&self, id: &str) -> Option<Duration> {
        if let Some(d) = self.supervisor.idle_duration(id).await {
            return Some(d);
        }
        let bridge = self.bridges.read().unwrap().get(id).cloned();
        bridge.and_then(|b| b.idle_duration())
    }

    /// The body of [`start_with`](Self::start_with); the caller holds the runtime's start lock.
    async fn start_unlocked(&self, id: &str, model: Option<String>, load: LoadOverrides, adapters: &[AdapterRef]) -> Result<RuntimeInfo> {
        let m = self.manifest(id)?;
        crate::adapters::validate(&m, adapters)?;
        if !self.supports(&m) {
            return Err(Error::Unsupported(if m.supports_platform(&self.os) {
                format!("{} {}", m.name, self.unsupported_detail(&m))
            } else {
                format!("{} non è disponibile su {}", m.name, self.os)
            }));
        }
        let settings = self.settings(id)?;
        match m.kind.as_str() {
            "sidecar" => {
                // An external server that already answers is reused as is.
                if let Some(ep) = self.external_endpoint(&m, &settings) {
                    if self.probe_models(&ep, None).await.is_some() && m.launch.as_ref().map(|l| !l.requires_model).unwrap_or(true) {
                        return self.refresh_one(id).await;
                    }
                }
                if self.sandboxed() {
                    return Err(Error::Unsupported(format!("{}: {SANDBOX_DETAIL}", m.name)));
                }
                let launch =
                    m.launch.as_ref().ok_or_else(|| Error::Unsupported(format!("{}: avvialo manualmente e AIW lo rileverà", m.name)))?;
                let python = if launch.command == "python3" {
                    match m.detect.python_modules.is_empty() {
                        true => install::system_python(),
                        false => self.python_with(&m.detect.python_modules).await.or_else(install::system_python),
                    }
                } else {
                    None
                };
                let binary = find_binary(&m, &settings, &self.search_dirs()).or(python).ok_or_else(|| {
                    Error::Unsupported(format!("{} non è installato. {}", m.name, m.install_hint(&self.os).unwrap_or_default()))
                })?;
                let model_path = match (&model, self.resolver.read().unwrap().as_ref()) {
                    (Some(mid), Some(r)) => r(mid),
                    _ => None,
                };
                let mmproj_path = match (&model, self.mmproj_resolver.read().unwrap().as_ref()) {
                    (Some(mid), Some(r)) => r(mid),
                    _ => None,
                };
                if launch.args.iter().any(|a| a.contains("{model_path}")) && model_path.is_none() {
                    return Err(Error::Invalid(format!(
                        "{} ha bisogno del file del modello: scaricalo da Modelli o indica un percorso",
                        m.name
                    )));
                }
                self.supervisor
                    .start(
                        LaunchSpec {
                            manifest: &m,
                            settings: &settings,
                            binary,
                            model: model.clone(),
                            model_path,
                            mmproj_path,
                            models_dir: self.models_dir.clone(),
                            load,
                            adapters,
                        },
                        &self.http,
                    )
                    .await?;
                self.refresh_one(id).await
            }
            "remote" => self.refresh_one(id).await,
            _ => {
                if self.bridges.read().unwrap().contains_key(id) {
                    self.refresh_one(id).await
                } else {
                    Err(Error::Unsupported(format!("{} richiede il plugin nativo dell'app su questo dispositivo", m.name)))
                }
            }
        }
    }

    /// What installing `id` here takes, and whether this machine has what it needs.
    pub async fn install_plan(&self, id: &str) -> Result<InstallPlan> {
        let m = self.manifest(id)?;
        let python_ok = match install::system_python() {
            Some(py) => python_recent_enough(&py).await,
            None => false,
        };
        let brew = self.os != "windows" && install::find_brew_path().is_some();
        Ok(install::plan(&m, &self.os, python_ok, brew))
    }

    /// Registers a guided installation and returns what the caller has to run
    /// ([`install::run`]). One installation per runtime at a time.
    pub async fn begin_install(&self, id: &str) -> Result<(Vec<install::Command>, Arc<StdMutex<InstallJob>>)> {
        let m = self.manifest(id)?;
        if !self.supports(&m) {
            return Err(Error::Unsupported(format!("{} {}", m.name, self.unsupported_detail(&m))));
        }
        let plan = self.install_plan(id).await?;
        self.begin_recipe(id, &m.name, plan, m.installer_for(&self.os)).await
    }

    /// The trainers AIW knows (see [`crate::trainer`]); never part of [`list`](Self::list).
    pub fn trainers(&self) -> Vec<TrainerManifest> {
        self.trainers.clone()
    }

    pub fn trainer(&self, id: &str) -> Result<TrainerManifest> {
        self.trainers.iter().find(|t| t.id == id).cloned().ok_or_else(|| Error::NotFound(format!("trainer `{id}` non trovato")))
    }

    /// The Python (managed environment first) that has everything trainer `id` needs, if any.
    pub async fn trainer_python(&self, id: &str) -> Option<PathBuf> {
        let t = self.trainer(id).ok()?;
        self.python_with(&t.detect.python_modules).await
    }

    /// What installing trainer `id` takes on this machine.
    pub async fn trainer_install_plan(&self, id: &str) -> Result<InstallPlan> {
        let t = self.trainer(id)?;
        let python_ok = match install::system_python() {
            Some(py) => python_recent_enough(&py).await,
            None => false,
        };
        let brew = self.os != "windows" && install::find_brew_path().is_some();
        Ok(install::plan_for(&t.id, &t.name, t.installer_for(&self.os), t.install_hint(&self.os), t.homepage.clone(), python_ok, brew))
    }

    /// [`begin_install`](Self::begin_install) for a trainer. The job is kept under `trainer:<id>`.
    pub async fn begin_trainer_install(&self, id: &str) -> Result<(Vec<install::Command>, Arc<StdMutex<InstallJob>>)> {
        let t = self.trainer(id)?;
        let plan = self.trainer_install_plan(id).await?;
        self.begin_recipe(&format!("trainer:{id}"), &t.name, plan, t.installer_for(&self.os)).await
    }

    pub fn trainer_install_job(&self, id: &str) -> Option<InstallJob> {
        self.install_job(&format!("trainer:{id}"))
    }

    async fn begin_recipe(
        &self,
        key: &str,
        name: &str,
        plan: InstallPlan,
        installer: Option<&crate::manifest::Installer>,
    ) -> Result<(Vec<install::Command>, Arc<StdMutex<InstallJob>>)> {
        if self.sandboxed() {
            return Err(Error::Unsupported(format!("{name}: {SANDBOX_DETAIL}")));
        }
        if !plan.automatic {
            return Err(Error::Unsupported(format!("{name}: installazione manuale. {}", plan.hint.unwrap_or_default())));
        }
        if let Some(p) = plan.prerequisites.iter().find(|p| !p.ok) {
            return Err(Error::Unsupported(format!("{name} richiede: {}. {}", p.name, p.hint.clone().unwrap_or_default())));
        }
        let installer = installer.ok_or_else(|| Error::Unsupported(format!("{name}: nessuna ricetta")))?;
        let pyenv = self.pyenv.read().unwrap().clone();
        let venv_exists = install::venv_python(&pyenv).is_file();
        let brew = install::find_brew_path();
        let python = match install::system_python() {
            Some(py) if python_recent_enough(&py).await => Some(py),
            _ => None,
        };
        let cmds = install::commands(installer, &pyenv, python.as_deref(), brew.as_deref(), venv_exists).map_err(Error::Invalid)?;
        let mut jobs = self.installs.lock().unwrap();
        if jobs.get(key).is_some_and(|j| j.lock().unwrap().state == InstallState::Running) {
            return Err(Error::Invalid(format!("{name} è già in installazione")));
        }
        let job = Arc::new(StdMutex::new(InstallJob::new(key, cmds.len())));
        jobs.insert(key.to_string(), job.clone());
        Ok((cmds, job))
    }

    /// The last installation of `id`, running or finished.
    pub fn install_job(&self, id: &str) -> Option<InstallJob> {
        self.installs.lock().unwrap().get(id).map(|j| j.lock().unwrap().clone())
    }

    pub async fn stop(&self, id: &str) -> Result<RuntimeInfo> {
        self.supervisor.stop(id).await?;
        self.refresh_one(id).await
    }

    /// Unloads a managed sidecar or in-process model on demand without interrupting other runs,
    /// workflows, or channels. Returns `Error::Conflict` (HTTP 409) if any request is in flight.
    /// Externally managed servers that AIW did not spawn are left untouched.
    pub async fn unload(&self, id: &str) -> Result<RuntimeInfo> {
        let m = self.manifest(id)?;
        let lock = self.start_lock(id);
        let _guard = if m.kind == "sidecar" { Some(lock.lock().await) } else { None };
        let busy = self.inflight_count(id);
        if busy > 0 {
            return Err(Error::Conflict(format!(
                "{} ha {} richiest{} in corso: attendi la fine prima di scaricare il modello",
                m.name,
                busy,
                if busy == 1 { "a" } else { "e" }
            )));
        }
        let bridge = self.bridges.read().unwrap().get(id).cloned();
        // An in-process engine reloads by itself; a stopped sidecar would break the run holding it.
        if bridge.is_none() && self.leased(id) && self.supervisor.is_running(id).await {
            return Err(Error::Conflict(format!("{} è in uso da un'esecuzione: attendi la fine o annullala", m.name)));
        }
        if let Some(b) = bridge {
            if b.unload() {
                tracing::info!(runtime = %id, "in-process model unloaded");
            }
            return self.refresh_one(id).await;
        }
        if self.supervisor.is_running(id).await {
            self.supervisor.stop(id).await?;
        }
        self.refresh_one(id).await
    }

    /// Unloads any managed sidecar or in-process bridge that has been idle for at least `ttl` and
    /// has zero in-flight requests. A zero `ttl` disables automatic unloading. Externally managed
    /// servers that AIW did not spawn are never touched.
    pub async fn reap_idle(&self, ttl: Duration) -> Vec<String> {
        if ttl.is_zero() {
            return Vec::new();
        }
        let mut unloaded = Vec::new();

        // 1. Managed sidecars spawned by AIW.
        for id in self.supervisor.running_ids().await {
            // Only chat and embedding requests are counted: an RPC worker or a speech server
            // would look idle while in use.
            let counted = self.manifest(&id).is_ok_and(|m| m.capabilities.iter().any(|c| c == "chat" || c == "embeddings"));
            if !counted || self.inflight_count(&id) > 0 || self.leased(&id) {
                continue;
            }
            let Some(idle) = self.supervisor.idle_duration(&id).await else {
                continue;
            };
            if idle < ttl {
                continue;
            }
            let lock = self.start_lock(&id);
            let _guard = lock.lock().await;
            if self.inflight_count(&id) > 0 || self.leased(&id) {
                continue;
            }
            if !self.supervisor.idle_duration(&id).await.is_some_and(|d| d >= ttl) {
                continue;
            }
            if self.supervisor.stop(&id).await.unwrap_or(false) {
                tracing::info!(runtime = %id, idle_secs = idle.as_secs(), "reaped idle sidecar");
                let _ = self.refresh_one(&id).await;
                unloaded.push(id);
            }
        }

        // 2. In-process bridges (EmbeddedLlama, OrtGenAi, etc.).
        let bridges: Vec<(String, Arc<dyn ChatBackend>)> =
            self.bridges.read().unwrap().iter().map(|(id, b)| (id.clone(), b.clone())).collect();
        for (id, bridge) in bridges {
            if self.inflight_count(&id) > 0 {
                continue;
            }
            let Some(idle) = bridge.idle_duration() else {
                continue;
            };
            if idle < ttl {
                continue;
            }
            if self.inflight_count(&id) > 0 {
                continue;
            }
            if bridge.unload() {
                tracing::info!(runtime = %id, idle_secs = idle.as_secs(), "reaped idle in-process model");
                let _ = self.refresh_one(&id).await;
                unloaded.push(id);
            }
        }

        unloaded
    }

    /// Spawns a background reaper task that wakes every 30 seconds, reads `idle_ttl_minutes`
    /// (0 disables auto-unload), and unloads idle managed sidecars and in-process models.
    pub fn spawn_idle_reaper(self: &Arc<Self>, ttl_minutes: Arc<dyn Fn() -> u64 + Send + Sync>) -> tokio::task::JoinHandle<()> {
        let reg = Arc::clone(self);
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(30));
            // Skip the immediate first tick so startup does not scan before any model is used.
            interval.tick().await;
            loop {
                interval.tick().await;
                let mins = ttl_minutes();
                if mins == 0 {
                    continue;
                }
                let _ = reg.reap_idle(Duration::from_secs(mins.saturating_mul(60))).await;
            }
        })
    }

    pub async fn stop_all(&self) -> usize {
        self.supervisor.stop_all().await
    }

    pub async fn logs(&self, id: &str) -> Vec<String> {
        self.supervisor.logs(id).await
    }

    /// Model currently served by an AIW-started sidecar (single-model servers like llama-server).
    pub async fn served_model(&self, id: &str) -> Option<String> {
        self.supervisor.endpoint(id).await.and_then(|(_, m)| m)
    }

    /// Where to send audio for `id` (a runtime that transcribes, or a paired device), starting its
    /// sidecar with `model` when it is not running or serves another model.
    pub async fn stt_target(&self, id: &str, model: Option<&str>) -> Result<crate::stt::SttTarget> {
        use crate::stt::{SttApi, SttTarget};
        let m = self.manifest(id)?;
        if !m.capabilities.iter().any(|c| c == "stt") {
            return Err(Error::Unsupported(format!("{} non trascrive l'audio", m.name)));
        }
        self.check_egress(&m)?;
        let settings = self.settings(id)?;
        let api_key = settings.get("api_key").and_then(|v| v.as_str()).filter(|k| !k.is_empty()).map(String::from);
        let api = if m.api == "openai" { SttApi::OpenAi } else { SttApi::Whisper };
        let target = |endpoint: String| SttTarget { api, endpoint, api_key: api_key.clone(), model: None };
        match m.kind.as_str() {
            "remote" => {
                let ep =
                    self.external_endpoint(&m, &settings).ok_or_else(|| Error::Invalid(format!("configura l'endpoint di {}", m.name)))?;
                Ok(target(ep))
            }
            "sidecar" => {
                if self.supervisor.is_running(id).await {
                    if let Some((ep, served)) = self.supervisor.endpoint(id).await {
                        if model.is_none() || served.as_deref() == model {
                            self.supervisor.touch(id).await;
                            return Ok(target(ep));
                        }
                    }
                }
                // A server the user already runs (settings `base_url`) is used as it is.
                if let Some(ep) = self.external_endpoint(&m, &settings) {
                    let up = match api {
                        SttApi::OpenAi => self.probe_models(&ep, api_key.as_deref()).await.is_some(),
                        SttApi::Whisper => self.probe_health(&ep, &m).await,
                    };
                    if up {
                        return Ok(target(ep));
                    }
                }
                self.start(id, model.map(String::from)).await?;
                let (ep, _) = self.supervisor.endpoint(id).await.ok_or_else(|| Error::Runtime(format!("{} non è partito", m.name)))?;
                Ok(target(ep))
            }
            _ => Err(Error::Unsupported(format!("{} richiede il plugin nativo dell'app", m.name))),
        }
    }

    /// Returns a backend for `id`, starting the sidecar with `model` if needed (auto-start).
    pub async fn backend(&self, id: &str, model: Option<&str>) -> Result<Arc<dyn ChatBackend>> {
        self.backend_with(id, model, None).await
    }

    /// Like [`backend`](Self::backend), for an inference profile whose context window is `ctx`:
    /// - a sidecar started now gets it instead of the runtime's own context setting, and a
    ///   sidecar that AIW started earlier with a smaller window is restarted (see
    ///   [`needs_restart`]);
    /// - an in-process engine runs its generations with it ([`ChatBackend::with_context`]).
    pub async fn backend_with(&self, id: &str, model: Option<&str>, ctx: Option<u32>) -> Result<Arc<dyn ChatBackend>> {
        self.backend_for(id, model, LoadOverrides::with_ctx(ctx), &[]).await
    }

    /// Caps a routed GPU layer count (`-1` = full offload) at the runtime's own `gpu_layers` setting.
    /// Runtimes without that setting, or without a readable one, keep the routed value.
    pub fn cap_gpu_layers(&self, id: &str, routed: i32) -> i32 {
        let Ok(settings) = self.settings(id) else { return routed };
        let Some(manual) = settings.get("gpu_layers").and_then(|v| v.as_u64()) else { return routed };
        let manual = manual.min(i32::MAX as u64) as i32;
        let resolved = match self.manifest(id).ok().and_then(|m| m.resolve_gpu_layers(routed)) {
            Some(r) => r.min(i32::MAX as u32) as i32,
            None if routed < 0 => i32::MAX,
            None => routed,
        };
        if manual < resolved {
            manual
        } else {
            routed
        }
    }

    /// [`backend_with`](Self::backend_with) for a profile / model with hardware [`LoadOverrides`]
    /// and optional LoRA adapters: a sidecar started now loads them, one that runs with other
    /// adapters or load settings is restarted (when idle for load-setting-only changes), and a
    /// runtime that cannot load adapters refuses (see [`crate::adapters::validate`]).
    pub async fn backend_for(
        &self,
        id: &str,
        model: Option<&str>,
        load: LoadOverrides,
        adapters: &[AdapterRef],
    ) -> Result<Arc<dyn ChatBackend>> {
        self.backend_for_with_privacy(
            id,
            model,
            BackendOptions { load, adapters, hooks: PrivacyHooks::default(), restart_policy: RestartPolicy::Normal },
        )
        .await
    }

    /// Like [`backend_for`](Self::backend_for), attaching per-run privacy telemetry and image
    /// consent callbacks to any non-loopback backend wrapped in [`PrivacyMaskingBackend`], and
    /// applying `opts.restart_policy` when deciding whether a running sidecar must restart or fail
    /// instead of being reused unchanged.
    pub async fn backend_for_with_privacy(&self, id: &str, model: Option<&str>, opts: BackendOptions<'_>) -> Result<Arc<dyn ChatBackend>> {
        let BackendOptions { mut load, adapters, hooks, restart_policy: policy } = opts;
        // A routed offload never exceeds the runtime's own `gpu_layers` setting: someone who limits
        // the GPU by hand (to save memory) keeps that limit when the router picks the runtime.
        // Explicit per-model or per-profile overrides (`cap_gpu_layers == false`) override global
        // runtime settings per the documented precedence order.
        if load.cap_gpu_layers {
            load.gpu_layers = load.gpu_layers.map(|g| self.cap_gpu_layers(id, g));
        }
        // Enforce cloud egress policy even when a bridge is registered for a remote runtime id.
        if let Ok(m) = self.manifest(id) {
            self.check_egress(&m)?;
        }
        let bridge = self.bridges.read().unwrap().get(id).cloned();
        if let Some(b) = bridge {
            let b = load.ctx_size.and_then(|c| b.with_context(c)).unwrap_or(b);
            let b = load.gpu_layers.and_then(|g| b.with_gpu_layers(g)).unwrap_or(b);
            let b = load.threads.and_then(|t| b.with_threads(t)).unwrap_or(b);
            let b: Arc<dyn ChatBackend> = Arc::new(Tracked {
                inner: b,
                inflight: self.inflight_counter(id),
                leases: self.lease_counter(id),
                last_used: None,
                ctx: None,
            });
            if let Ok(m) = self.manifest(id) {
                if self.is_external_runtime(id) {
                    let settings = self.settings(id).unwrap_or_default();
                    let probed = self.status.read().unwrap().get(id).and_then(|s| s.endpoint.clone());
                    let ep = probed
                        .filter(|ep| !is_loopback_endpoint(ep))
                        .or_else(|| self.external_endpoint(&m, &settings))
                        .unwrap_or_else(|| "https://remote.invalid".into());
                    return Ok(self.wrap_remote_backend(&m, &ep, &settings, b, hooks));
                }
            }
            return Ok(b);
        }
        let m = self.manifest(id)?;
        self.check_egress(&m)?;
        crate::adapters::validate(&m, adapters)?;
        let settings = self.settings(id)?;
        let timeout = Duration::from_secs(settings.get("timeout_s").and_then(|v| v.as_u64()).unwrap_or(900));
        let api_key = settings.get("api_key").and_then(|v| v.as_str()).map(String::from);
        let mut model_to_start = model.map(String::from);
        // One start/stop/restart at a time per runtime: concurrent callers wait here and then
        // find the sidecar the first one started.
        let lock = self.start_lock(id);
        let _guard = if m.kind == "sidecar" { Some(lock.lock().await) } else { None };
        if self.supervisor.is_running(id).await {
            let (ep, served) = self.supervisor.endpoint(id).await.unwrap_or_default();
            let served_load = SidecarLoad {
                model: served.clone(),
                ctx: self.supervisor.served_ctx(id).await,
                gpu_layers: self.supervisor.served_gpu_layers(id).await,
                flash_attn: self.supervisor.served_flash_attn(id).await,
                cache_type: self.supervisor.served_cache_type(id).await,
                threads: self.supervisor.served_threads(id).await,
            };
            let caps = RestartCaps::from_manifest(&m);
            let from_settings = SidecarLoad::from_settings(&m, &settings);
            let want_load = SidecarLoad {
                model: model.map(String::from),
                ctx: load.ctx_size,
                gpu_layers: load.gpu_layers.and_then(|g| m.resolve_gpu_layers(g)).or(from_settings.gpu_layers),
                flash_attn: load.flash_attn.or(from_settings.flash_attn),
                cache_type: load.cache_type.as_deref().and_then(|ct| m.resolve_cache_type(ct)).or(from_settings.cache_type),
                threads: load.threads.and_then(|t| m.resolve_threads(t)).or(from_settings.threads),
            };
            let mut restart =
                needs_restart(caps, &want_load, &served_load, policy) || keeps_dropped_override(caps, &want_load, &served_load);
            // A different set of adapters is a different model: restart whatever is in flight.
            let adapters_changed = m.adapters.is_some() && self.supervisor.served_adapters(id).await != adapters;
            restart |= adapters_changed;
            // OOM recovery asks for less memory: a sidecar that already runs with what was asked,
            // or less (a GPU limit set by hand, or a concurrent recovery), is the answer.
            let other_model = caps.single_model && matches!((model, served.as_deref()), (Some(w), Some(h)) if w != h);
            let already_lowered = policy == RestartPolicy::OomRecovery
                && !other_model
                && !adapters_changed
                && load.ctx_size.is_none_or(|w| served_load.ctx.is_some_and(|h| h <= w))
                && (load.gpu_layers.is_none() || matches!((want_load.gpu_layers, served_load.gpu_layers), (Some(w), Some(h)) if h <= w));
            restart &= !already_lowered;
            let model_only = SidecarLoad { model: model.map(String::from), ..Default::default() };
            if restart && !adapters_changed && !needs_restart(caps, &model_only, &served_load, RestartPolicy::Normal) {
                // Only load settings (context, gpu_layers, flash_attn, cache_type, threads) changed.
                // Restarting would cut the streams of requests running right now: refuse in OOM
                // recovery mode, or serve with the current settings for normal requests.
                let busy = self.inflight_counter(id).load(Ordering::SeqCst);
                if busy > 0 {
                    if policy == RestartPolicy::OomRecovery {
                        tracing::warn!(
                            runtime = %id, busy, ?served_load, ?want_load,
                            "refusing OOM recovery restart for busy sidecar ({busy} request(s) in flight)"
                        );
                        return Err(Error::Conflict(format!(
                            "{} ha {busy} richieste in corso: riavvio con nuovi parametri rimandato",
                            m.name
                        )));
                    }
                    tracing::warn!(
                        runtime = %id, busy, ?served_load, ?want_load,
                        "load settings changed for the running sidecar, but {busy} request(s) are in flight: not restarting"
                    );
                    restart = false;
                }
            }
            if !restart {
                if policy == RestartPolicy::OomRecovery && !already_lowered {
                    return Err(Error::Unsupported(format!("{} non può ridurre il contesto o i layer GPU in esecuzione", m.name)));
                }
                return Ok(self.sidecar_backend(id, &m, ep, api_key, timeout).await);
            }
            // Different model, adapters, or load settings: stop it and take the start path below.
            model_to_start = model_to_start.or(served);
            self.supervisor.stop(id).await?;
        }
        match m.kind.as_str() {
            "remote" => {
                if policy == RestartPolicy::OomRecovery {
                    return Err(Error::Unsupported(format!("{} è remoto: impossibile riavviarlo con parametri ridotti", m.name)));
                }
                let ep =
                    self.external_endpoint(&m, &settings).ok_or_else(|| Error::Invalid(format!("configura l'endpoint di {}", m.name)))?;
                let inner = make_backend(&m, ep.clone(), api_key, timeout, None);
                Ok(self.wrap_remote_backend(&m, &ep, &settings, inner, hooks))
            }
            "sidecar" => {
                if let Some(ep) = self.external_endpoint(&m, &settings) {
                    if self.probe_models(&ep, api_key.as_deref()).await.is_some() {
                        if !adapters.is_empty() {
                            return Err(Error::Unsupported(format!(
                                "{} è già attivo fuori da AIW ({ep}): gli adapter si caricano all'avvio, ferma quel server e lascia che lo avvii AIW",
                                m.name
                            )));
                        }
                        if policy == RestartPolicy::OomRecovery {
                            return Err(Error::Unsupported(format!(
                                "{} è gestito fuori da AIW ({ep}): impossibile riavviarlo con parametri ridotti",
                                m.name
                            )));
                        }
                        let inner = make_backend(&m, ep.clone(), api_key, timeout, None);
                        return Ok(self.wrap_remote_backend(&m, &ep, &settings, inner, hooks));
                    }
                }
                self.start_unlocked(id, model_to_start, load, adapters).await?;
                let (ep, _) = self.supervisor.endpoint(id).await.ok_or_else(|| Error::Runtime(format!("{} non è partito", m.name)))?;
                Ok(self.sidecar_backend(id, &m, ep, api_key, timeout).await)
            }
            _ => Err(Error::Unsupported(format!("{} richiede il plugin nativo dell'app", m.name))),
        }
    }

    /// A backend that can compute embeddings with `model` **without starting or restarting
    /// anything**: swapping the chat model of a single-model sidecar for an embedding model in
    /// the background would cut the person's conversation. So it exists only for a runtime that
    /// is already up and serves (or can serve, when it holds many models) `model`: an in-app
    /// bridge, a remote or external server, a running sidecar. `None` otherwise.
    pub async fn embedding_backend(&self, id: &str, model: &str) -> Option<Arc<dyn ChatBackend>> {
        if let Ok(m) = self.manifest(id) {
            if self.check_egress(&m).is_err() {
                return None;
            }
        }
        if let Some(b) = self.bridges.read().unwrap().get(id).cloned() {
            return Some(Arc::new(Tracked {
                inner: b,
                inflight: self.inflight_counter(id),
                leases: self.lease_counter(id),
                last_used: None,
                ctx: None,
            }));
        }
        let m = self.manifest(id).ok()?;
        self.check_egress(&m).ok()?;
        let settings = self.settings(id).ok()?;
        let timeout = Duration::from_secs(settings.get("timeout_s").and_then(|v| v.as_u64()).unwrap_or(900));
        let api_key = settings.get("api_key").and_then(|v| v.as_str()).map(String::from);
        if m.kind == "sidecar" && self.supervisor.is_running(id).await {
            let (ep, served) = self.supervisor.endpoint(id).await?;
            let single_model = m.launch.as_ref().map(launch_uses_model).unwrap_or(false);
            if single_model && served.as_deref() != Some(model) {
                return None;
            }
            return Some(self.sidecar_backend(id, &m, ep, api_key, timeout).await);
        }
        let ep = self.external_endpoint(&m, &settings)?;
        self.probe_models(&ep, api_key.as_deref()).await?;
        let inner = make_backend(&m, ep.clone(), api_key, timeout, None);
        Some(self.wrap_remote_backend(&m, &ep, &settings, inner, PrivacyHooks::default()))
    }

    /// The backend for a sidecar AIW started: it sends the model name the server really serves
    /// (see [`pick_served_name`]) and counts its in-flight requests.
    async fn sidecar_backend(
        &self,
        id: &str,
        m: &RuntimeManifest,
        endpoint: String,
        api_key: Option<String>,
        timeout: Duration,
    ) -> Arc<dyn ChatBackend> {
        let mut served_name = None;
        if m.api != "ollama" && m.launch.as_ref().is_some_and(launch_uses_model) {
            let (_, model_id) = self.supervisor.endpoint(id).await.unwrap_or_default();
            let path = self.supervisor.served_model_path(id).await.map(|p| p.display().to_string());
            let ids = self.probe_models(&endpoint, api_key.as_deref()).await.unwrap_or_default();
            served_name = pick_served_name(&ids, model_id.as_deref(), path.as_deref());
        }
        Arc::new(Tracked {
            inner: make_backend(m, endpoint, api_key, timeout, served_name),
            inflight: self.inflight_counter(id),
            leases: self.lease_counter(id),
            last_used: self.supervisor.last_used_handle(id).await,
            ctx: self.supervisor.served_ctx(id).await,
        })
    }
}

/// Counts the chat/embedding requests of a sidecar or in-process runtime that are in flight
/// (until their stream is dropped) and refreshes `last_used` on start and drop.
struct Tracked {
    inner: Arc<dyn ChatBackend>,
    inflight: Arc<AtomicUsize>,
    /// Kept apart from `inflight`: a lease does not forbid a restart for a larger context.
    leases: Arc<AtomicUsize>,
    last_used: Option<Arc<StdMutex<Instant>>>,
    /// Context window the sidecar was launched with.
    ctx: Option<u32>,
}

/// One unit of use of a runtime, from creation to drop.
pub struct InflightGuard {
    inflight: Arc<AtomicUsize>,
    last_used: Option<Arc<StdMutex<Instant>>>,
}

impl InflightGuard {
    fn new(inflight: &Arc<AtomicUsize>, last_used: &Option<Arc<StdMutex<Instant>>>) -> Self {
        inflight.fetch_add(1, Ordering::SeqCst);
        if let Some(clock) = last_used {
            *clock.lock().unwrap() = Instant::now();
        }
        Self { inflight: inflight.clone(), last_used: last_used.clone() }
    }
}

impl Drop for InflightGuard {
    fn drop(&mut self) {
        if let Some(clock) = &self.last_used {
            *clock.lock().unwrap() = Instant::now();
        }
        self.inflight.fetch_sub(1, Ordering::SeqCst);
    }
}

#[async_trait::async_trait]
impl ChatBackend for Tracked {
    /// Counts here and on whatever `inner` holds: a system model behind a bridge may have
    /// moved on to a local runtime, which must be held too.
    fn lease(&self) -> Option<crate::types::Lease> {
        Some(Box::new((InflightGuard::new(&self.leases, &self.last_used), self.inner.lease())))
    }

    async fn list_models(&self) -> Result<Vec<String>> {
        self.inner.list_models().await
    }

    async fn chat(&self, req: crate::types::ChatRequest, cancel: tokio_util::sync::CancellationToken) -> Result<crate::types::DeltaStream> {
        use futures::StreamExt;
        let guard = InflightGuard::new(&self.inflight, &self.last_used);
        let stream = self.inner.chat(req, cancel).await?;
        Ok(stream
            .map(move |d| {
                let _held = &guard;
                d
            })
            .boxed())
    }

    async fn embed(&self, model: &str, texts: &[String]) -> Result<Vec<Vec<f32>>> {
        let _guard = InflightGuard::new(&self.inflight, &self.last_used);
        self.inner.embed(model, texts).await
    }

    fn availability(&self) -> std::result::Result<(), String> {
        self.inner.availability()
    }

    fn served_context(&self) -> Option<u32> {
        self.ctx.or_else(|| self.inner.served_context())
    }
}

/// The model name to put in chat requests for a single-model sidecar, `None` = keep the
/// requested one. `ids` is what the server lists under `/v1/models`:
/// - the profile's model id is listed: nothing to change;
/// - the local path the server was launched with is listed: that is the served name (vLLM and
///   SGLang without `--served-model-name`);
/// - the server lists exactly one model: that one;
/// - otherwise the local path itself, which is what `mlx_lm.server` accepts for the model it
///   was started with (it would try to download any other name).
pub fn pick_served_name(ids: &[String], model_id: Option<&str>, model_path: Option<&str>) -> Option<String> {
    if model_id.is_some_and(|m| ids.iter().any(|i| i == m)) {
        return None;
    }
    if let Some(p) = model_path {
        if ids.iter().any(|i| i == p) {
            return Some(p.to_string());
        }
    }
    if let [only] = ids {
        return Some(only.clone());
    }
    model_path.map(String::from)
}

/// The chat backend for a runtime endpoint: the OpenAI adapter, with the native Ollama bits
/// (installed-model listing) for `api: "ollama"`.
fn make_backend(
    m: &RuntimeManifest,
    endpoint: String,
    api_key: Option<String>,
    timeout: Duration,
    served_name: Option<String>,
) -> Arc<dyn ChatBackend> {
    if m.api == "ollama" {
        Arc::new(OllamaBackend::new(endpoint, api_key, timeout).with_thinking(m.thinking.clone()))
    } else {
        Arc::new(OpenAiBackend::new(endpoint, api_key, timeout).with_model_override(served_name).with_thinking(m.thinking.clone()))
    }
}

/// The launch recipe names a model (`{model_path}`, `{model}`, `{model_id}`): the server serves a
/// single model and has to be restarted to change it.
fn launch_uses_model(l: &Launch) -> bool {
    l.args.iter().any(|a| a.contains("{model_path}") || a.contains("{model}") || a.contains("{model_id}"))
}

/// Per-call overrides for [`RuntimeRegistry::backend_for_with_privacy`].
#[derive(Clone, Default)]
pub struct BackendOptions<'a> {
    pub load: LoadOverrides,
    pub adapters: &'a [AdapterRef],
    pub hooks: PrivacyHooks,
    pub restart_policy: RestartPolicy,
}

/// Controls whether a running sidecar should restart when the requested context shrinks, and
/// whether a blocked recovery restart should return an explicit error instead of reusing the
/// unchanged sidecar.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum RestartPolicy {
    /// Normal request: reuse the running sidecar when `want_ctx <= served_ctx` and skip
    /// context/gpu_layers restarts when other requests are in flight.
    #[default]
    Normal,
    /// OOM recovery: also restart when `want_ctx < served_ctx` (for runtimes that define a
    /// `ctx_setting`), and return an explicit error instead of reusing an unchanged sidecar
    /// when the restart is blocked (`busy > 0`, no `ctx_setting`, or unmanaged external server).
    OomRecovery,
}

/// Capabilities of a sidecar manifest relevant to restart decisions.
#[derive(Debug, Clone, Copy, Default)]
pub struct RestartCaps {
    pub single_model: bool,
    pub ctx: bool,
    pub gpu_layers: bool,
    pub flash_attn: bool,
    pub cache_type: bool,
    pub threads: bool,
}

impl RestartCaps {
    pub fn from_manifest(m: &RuntimeManifest) -> Self {
        Self {
            single_model: m.launch.as_ref().map(launch_uses_model).unwrap_or(false),
            ctx: m.ctx_setting().is_some(),
            gpu_layers: m.gpu_layers_setting().is_some(),
            flash_attn: m.flash_attn_setting().is_some(),
            cache_type: m.cache_type_setting().is_some(),
            threads: m.threads_setting().is_some(),
        }
    }
}

/// Effective load settings of a running or requested sidecar.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SidecarLoad {
    pub model: Option<String>,
    pub ctx: Option<u32>,
    pub gpu_layers: Option<u32>,
    pub flash_attn: Option<bool>,
    pub cache_type: Option<String>,
    pub threads: Option<u32>,
}

impl SidecarLoad {
    /// What the runtime settings alone ask for. The context window is left out: a request without
    /// one accepts whatever the process serves.
    fn from_settings(m: &RuntimeManifest, settings: &Map<String, Value>) -> Self {
        let get = |key: Option<String>| key.and_then(|k| settings.get(&k));
        Self {
            model: None,
            ctx: None,
            gpu_layers: get(m.gpu_layers_setting()).and_then(|v| v.as_u64()).map(|g| g as u32),
            flash_attn: get(m.flash_attn_setting()).and_then(|v| v.as_bool()),
            cache_type: get(m.cache_type_setting()).and_then(|v| v.as_str()).map(String::from),
            threads: get(m.threads_setting()).and_then(|v| v.as_u64()).map(|t| t as u32),
        }
    }
}

/// Whether the running process carries a load setting that this request neither asks for nor gets
/// from the runtime settings (e.g. the CPU threads of an earlier request): a process started now
/// would not have it. The context window is left out, see [`needs_restart`].
fn keeps_dropped_override(caps: RestartCaps, want: &SidecarLoad, served: &SidecarLoad) -> bool {
    (caps.gpu_layers && want.gpu_layers.is_none() && served.gpu_layers.is_some())
        || (caps.flash_attn && want.flash_attn.is_none() && served.flash_attn.is_some())
        || (caps.cache_type && want.cache_type.is_none() && served.cache_type.is_some())
        || (caps.threads && want.threads.is_none() && served.threads.is_some())
}

/// Whether a sidecar that AIW started earlier must be restarted for a new request:
/// - a single-model server serving another model;
/// - a context window larger than the one the process was launched with (`served.ctx`, `None`
///   = the server's own default). Under [`RestartPolicy::Normal`], a smaller request does not
///   restart anything: a server with more context serves it correctly, since the profile context
///   only drives compaction, and alternating profiles would otherwise bounce the process (and cut
///   other runs' streams). Under [`RestartPolicy::OomRecovery`], a smaller context also triggers a
///   restart so an idle sidecar can recover from a request-time OOM with a halved KV cache;
/// - a `gpu_layers`, `flash_attn`, `cache_type`, or `threads` setting different from the one the
///   process was launched with, when the runtime declares that setting in `launch.settings_args`.
pub fn needs_restart(caps: RestartCaps, want: &SidecarLoad, served: &SidecarLoad, policy: RestartPolicy) -> bool {
    let model_changed = caps.single_model && matches!((want.model.as_deref(), served.model.as_deref()), (Some(w), Some(h)) if w != h);
    let ctx_changed = caps.ctx
        && want.ctx.is_some_and(|w| match policy {
            RestartPolicy::Normal => served.ctx.is_none_or(|h| w > h),
            RestartPolicy::OomRecovery => served.ctx.is_none_or(|h| w != h),
        });
    let gpu_changed = caps.gpu_layers && want.gpu_layers.is_some_and(|w| served.gpu_layers != Some(w));
    let flash_changed = caps.flash_attn && want.flash_attn.is_some_and(|w| served.flash_attn != Some(w));
    let cache_changed = caps.cache_type && want.cache_type.is_some() && served.cache_type != want.cache_type;
    let threads_changed = caps.threads && want.threads.is_some_and(|w| served.threads != Some(w));
    model_changed || ctx_changed || gpu_changed || flash_changed || cache_changed || threads_changed
}

fn redact(m: &RuntimeManifest, mut s: Map<String, Value>) -> Map<String, Value> {
    for (k, f) in &m.settings.properties {
        if f.secret {
            if let Some(v) = s.get_mut(k) {
                if v.as_str().map(|x| !x.is_empty()).unwrap_or(false) {
                    *v = Value::String(aiw_core::api::SECRET_MASK.into());
                }
            }
        }
    }
    s
}

fn load_user_manifests(dir: &Path) -> Vec<RuntimeManifest> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(dir) else { return out };
    for e in rd.flatten() {
        let p = e.path();
        if p.extension().and_then(|x| x.to_str()) != Some("json") {
            continue;
        }
        match std::fs::read_to_string(&p)
            .map_err(|e| e.to_string())
            .and_then(|s| serde_json::from_str::<RuntimeManifest>(&s).map_err(|e| e.to_string()))
        {
            Ok(m) => out.push(m),
            Err(e) => tracing::warn!(path = %p.display(), "invalid runtime manifest: {e}"),
        }
    }
    out
}

/// Python 3.10+ (MLX does not support older versions).
async fn python_recent_enough(py: &Path) -> bool {
    let fut = tokio::process::Command::new(py)
        .args(["-c", "import sys; sys.exit(0 if sys.version_info >= (3, 10) else 1)"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .status();
    matches!(tokio::time::timeout(Duration::from_secs(10), fut).await, Ok(Ok(s)) if s.success())
}

async fn python_has(py: &Path, modules: &[String]) -> bool {
    #[cfg(any(target_os = "ios", target_os = "android"))]
    {
        let _ = (py, modules);
        false
    }
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    {
        let code = modules.iter().map(|m| format!("import {m}")).collect::<Vec<_>>().join(";");
        let fut = tokio::process::Command::new(py)
            .arg("-c")
            .arg(code)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
        matches!(tokio::time::timeout(Duration::from_secs(10), fut).await, Ok(Ok(s)) if s.success())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{ChatRequest, DeltaStream};
    use axum::{routing::get, Json, Router};
    use serde_json::json;
    use tokio_util::sync::CancellationToken;

    fn registry(os: &str) -> (RuntimeRegistry, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        (RuntimeRegistry::new(os, None, vec![], dir.path().to_path_buf()), dir)
    }

    /// A server with the response shapes of Ollama: `/v1/models` lists one model, `/api/tags`
    /// the installed ones.
    async fn fake_ollama() -> String {
        let app = Router::new()
            .route("/v1/models", get(|| async { Json(json!({"object": "list", "data": [{"id": "qwen3:4b"}]})) }))
            .route(
                "/api/tags",
                get(|| async {
                    Json(json!({"models": [
                        {"name": "qwen3:4b", "model": "qwen3:4b", "size": 2497293931u64, "digest": "359d7dd4bcda", "details": {"format": "gguf", "parameter_size": "4.0B"}},
                        {"name": "gemma3:12b", "model": "gemma3:12b", "size": 8149190253u64, "digest": "f4031aab637d", "details": {"format": "gguf", "parameter_size": "12.2B"}}
                    ]}))
                }),
            );
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        format!("http://127.0.0.1:{port}/v1")
    }

    #[test]
    fn routed_gpu_layers_never_exceed_the_manual_setting() {
        let (reg, _dir) = registry("linux");
        // Default setting (999): full offload and explicit counts pass through unchanged.
        assert_eq!(reg.cap_gpu_layers("llama-server", -1), -1);
        assert_eq!(reg.cap_gpu_layers("llama-server", 16), 16);
        reg.update_settings("llama-server", json!({"gpu_layers": 10}).as_object().unwrap().clone()).unwrap();
        // Full offload is capped at the manual 10, a smaller routed count and CPU-only are kept.
        assert_eq!(reg.cap_gpu_layers("llama-server", -1), 10);
        assert_eq!(reg.cap_gpu_layers("llama-server", 32), 10);
        assert_eq!(reg.cap_gpu_layers("llama-server", 8), 8);
        assert_eq!(reg.cap_gpu_layers("llama-server", 0), 0);
        // A runtime with no gpu_layers setting is untouched.
        assert_eq!(reg.cap_gpu_layers("ollama", -1), -1);
    }

    #[tokio::test]
    async fn ollama_status_lists_installed_models_not_only_loaded_ones() {
        let (reg, _dir) = registry("linux");
        reg.update_settings("ollama", json!({"base_url": fake_ollama().await}).as_object().unwrap().clone()).unwrap();
        let info = reg.refresh_one("ollama").await.unwrap();
        assert_eq!(info.status, "running");
        assert_eq!(info.loaded_models, vec!["qwen3:4b", "gemma3:12b"]);
        assert_eq!(info.loaded_model_sizes.get("qwen3:4b"), Some(&2497293931));
        assert_eq!(info.loaded_model_sizes.get("gemma3:12b"), Some(&8149190253));
        assert_eq!(info.api, "ollama");
        // The backend handed out for the runtime lists the same installed models.
        let backend = reg.backend("ollama", None).await.unwrap();
        assert_eq!(backend.list_models().await.unwrap(), vec!["qwen3:4b", "gemma3:12b"]);
    }

    #[tokio::test]
    async fn other_runtimes_still_use_v1_models() {
        let (reg, _dir) = registry("linux");
        // LM Studio is `api: openai`: its list is /v1/models, whatever /api/tags says.
        reg.update_settings("lmstudio", json!({"base_url": fake_ollama().await}).as_object().unwrap().clone()).unwrap();
        let info = reg.refresh_one("lmstudio").await.unwrap();
        assert_eq!(info.loaded_models, vec!["qwen3:4b"]);
        assert!(info.loaded_model_sizes.is_empty());
        // Backward compatibility: empty `loaded_model_sizes` is omitted from serialized JSON.
        let v = serde_json::to_value(&info).unwrap();
        assert!(v.get("loaded_model_sizes").is_none());
    }

    #[tokio::test]
    async fn only_a_server_aiw_started_is_reported_as_managed() {
        let (reg, _dir) = registry("linux");
        reg.update_settings("ollama", json!({"base_url": fake_ollama().await}).as_object().unwrap().clone()).unwrap();
        let info = reg.refresh_one("ollama").await.unwrap();
        assert_eq!((info.status.as_str(), info.managed), ("running", false));

        reg.register_running_sidecar_for_test("llama-server", "http://127.0.0.1:19999", None).await;
        let info = reg.refresh_one("llama-server").await.unwrap();
        assert_eq!((info.status.as_str(), info.managed), ("running", true));
    }

    /// A virtual environment whose `python` only "imports" the modules in `has`.
    #[cfg(unix)]
    fn fake_pyenv(dir: &Path, has: &[&str]) {
        use std::os::unix::fs::PermissionsExt;
        let bin = dir.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let script = format!(
            "#!/bin/sh\nfor m in $(echo \"$2\" | tr ';' ' ' | sed 's/import //g'); do\n  case \" {} \" in *\" $m \"*) ;; *) exit 1;; esac\ndone\nexit 0\n",
            has.join(" ")
        );
        let py = bin.join("python");
        std::fs::write(&py, script).unwrap();
        std::fs::set_permissions(&py, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn trainers_are_detected_in_the_managed_environment_and_are_not_runtimes() {
        let (reg, dir) = registry("linux");
        let pyenv = dir.path().join("pyenv");
        reg.set_pyenv_dir(pyenv.clone());
        fake_pyenv(&pyenv, &["trl", "peft", "transformers", "datasets"]);
        let py = reg.trainer_python("trl").await.expect("trl is importable in the fake environment");
        assert_eq!(py, install::venv_python(&pyenv));
        assert!(reg.trainer_python("unsloth").await.is_none(), "unsloth is not there");
        assert!(reg.trainer("nope").is_err());
        // The trainers do not appear among the runtimes.
        assert!(reg.list().iter().all(|r| r.kind != "trainer" && reg.trainers().iter().all(|t| t.id != r.id)));
        assert!(reg.manifest("trl").is_err());
        // Their installation is planned like a runtime's, with a recipe of its own.
        let plan = reg.trainer_install_plan("trl").await.unwrap();
        assert!(plan.automatic && plan.steps.last().unwrap().command.contains("peft"), "{plan:?}");
    }

    #[tokio::test]
    async fn sandboxed_build_cannot_install_or_launch_programs_but_reuses_running_servers() {
        let (reg, _dir) = registry("macos");
        reg.set_sandboxed(true);
        // A sidecar that is not running is unsupported, with the reason shown to the user.
        let info = reg.refresh_one("llama-server").await.unwrap();
        assert_eq!(info.status, "unsupported");
        assert!(info.status_detail.unwrap().contains("sandbox"));
        let err = reg.start("llama-server", Some("m".into())).await.unwrap_err().to_string();
        assert!(err.contains("sandbox"), "{err}");
        assert!(reg.begin_install("llama-server").await.unwrap_err().to_string().contains("sandbox"));
        assert!(reg.begin_trainer_install("trl").await.unwrap_err().to_string().contains("sandbox"));
        // A server that the user already runs is still used.
        reg.update_settings("ollama", json!({"base_url": fake_ollama().await}).as_object().unwrap().clone()).unwrap();
        assert_eq!(reg.refresh_one("ollama").await.unwrap().status, "running");
        // The in-process engine is not a sidecar: untouched.
        assert_ne!(reg.refresh_one("llama-embedded").await.unwrap().status, "unsupported");
    }

    #[tokio::test]
    async fn mlx_needs_apple_silicon() {
        let (reg, _dir) = registry("macos");
        reg.set_arch("x86_64");
        for id in ["mlx-lm", "mlx-vlm"] {
            let info = reg.refresh_one(id).await.unwrap();
            assert_eq!(info.status, "unsupported", "{id}");
            assert!(info.status_detail.unwrap().contains("Apple Silicon"), "{id}");
            let err = reg.start(id, Some("m".into())).await.unwrap_err().to_string();
            assert!(err.contains("Apple Silicon"), "{err}");
        }
        // Not an MLX runtime: unaffected by the architecture.
        assert_ne!(reg.refresh_one("llama-server").await.unwrap().status, "unsupported");
        reg.set_arch("aarch64");
        assert_ne!(reg.refresh_one("mlx-lm").await.unwrap().status, "unsupported");
        // Same architecture gate, other OS: still the platform message.
        let (linux, _d) = registry("linux");
        assert_eq!(linux.refresh_one("mlx-lm").await.unwrap().status, "unsupported");
    }

    struct CtxProbe(u32, Option<i32>);

    #[async_trait::async_trait]
    impl ChatBackend for CtxProbe {
        async fn list_models(&self) -> Result<Vec<String>> {
            Ok(vec![format!("ctx={},gpu={:?}", self.0, self.1)])
        }
        async fn chat(&self, _req: ChatRequest, _cancel: CancellationToken) -> Result<DeltaStream> {
            Err(Error::Unsupported("test".into()))
        }
        fn with_context(&self, ctx: u32) -> Option<Arc<dyn ChatBackend>> {
            Some(Arc::new(CtxProbe(ctx, self.1)))
        }
        fn with_gpu_layers(&self, gpu_layers: i32) -> Option<Arc<dyn ChatBackend>> {
            Some(Arc::new(CtxProbe(self.0, Some(gpu_layers))))
        }
    }

    #[tokio::test]
    async fn in_process_engines_receive_the_profile_context_and_routed_gpu_layers() {
        let (reg, _dir) = registry("linux");
        reg.register_bridge("llama-embedded", Arc::new(CtxProbe(8192, None)));
        let plain = reg.backend("llama-embedded", Some("m")).await.unwrap();
        assert_eq!(plain.list_models().await.unwrap(), vec!["ctx=8192,gpu=None"]);
        let with = reg.backend_with("llama-embedded", Some("m"), Some(16384)).await.unwrap();
        assert_eq!(with.list_models().await.unwrap(), vec!["ctx=16384,gpu=None"]);
        let routed =
            reg.backend_for("llama-embedded", Some("m"), LoadOverrides::with_ctx_and_gpu(Some(4096), Some(16)), &[]).await.unwrap();
        assert_eq!(routed.list_models().await.unwrap(), vec!["ctx=4096,gpu=Some(16)"]);
    }

    #[test]
    fn restart_rules_for_running_sidecars() {
        let all = RestartCaps { single_model: true, ctx: true, gpu_layers: true, flash_attn: true, cache_type: true, threads: true };
        let load = |model: Option<&str>, ctx, gpu_layers, flash_attn, cache_type: Option<&str>, threads| SidecarLoad {
            model: model.map(String::from),
            ctx,
            gpu_layers,
            flash_attn,
            cache_type: cache_type.map(String::from),
            threads,
        };
        let base_served = load(Some("a"), Some(8192), Some(999), Some(true), Some("f16"), None);
        assert!(!needs_restart(
            all,
            &load(Some("a"), Some(8192), Some(999), Some(true), Some("f16"), None),
            &base_served,
            RestartPolicy::Normal
        ));
        // Another model on a single-model server.
        assert!(needs_restart(all, &load(Some("b"), Some(8192), None, None, None, None), &base_served, RestartPolicy::Normal));
        assert!(!needs_restart(
            RestartCaps { single_model: false, ..all },
            &load(Some("b"), Some(8192), None, None, None, None),
            &base_served,
            RestartPolicy::Normal
        ));
        // Normal mode: a larger context restarts; an equal or smaller one does not.
        assert!(needs_restart(all, &load(Some("a"), Some(16384), None, None, None, None), &base_served, RestartPolicy::Normal));
        assert!(!needs_restart(all, &load(Some("a"), Some(4096), None, None, None, None), &base_served, RestartPolicy::Normal));
        // OOM recovery mode: a smaller context also restarts when the runtime supports ctx_setting.
        let smaller = load(Some("a"), Some(4096), Some(999), None, None, None);
        assert!(needs_restart(all, &smaller, &base_served, RestartPolicy::OomRecovery));
        assert!(!needs_restart(all, &load(Some("a"), Some(8192), Some(999), None, None, None), &base_served, RestartPolicy::OomRecovery));
        assert!(!needs_restart(RestartCaps { ctx: false, ..all }, &smaller, &base_served, RestartPolicy::OomRecovery));
        assert!(needs_restart(
            RestartCaps { single_model: false, ctx: true, ..Default::default() },
            &load(None, Some(4096), None, None, None, None),
            &SidecarLoad::default(),
            RestartPolicy::OomRecovery
        ));
        // No overrides requested: nothing to restart for.
        assert!(!needs_restart(all, &load(Some("a"), None, None, None, None, None), &base_served, RestartPolicy::Normal));
        // A server launched with its own default context (Ollama) cannot be assumed large enough.
        assert!(needs_restart(
            RestartCaps { single_model: false, ctx: true, ..Default::default() },
            &load(None, Some(16384), None, None, None, None),
            &SidecarLoad::default(),
            RestartPolicy::Normal
        ));
        // Runtimes without a context setting are never restarted for it.
        assert!(!needs_restart(
            RestartCaps { single_model: true, ..Default::default() },
            &load(Some("a"), Some(65536), None, None, None, None),
            &load(Some("a"), None, None, None, None, None),
            RestartPolicy::Normal
        ));
        // A different gpu_layers count restarts when supported; matching or None does not.
        assert!(needs_restart(all, &load(Some("a"), Some(8192), Some(16), None, None, None), &base_served, RestartPolicy::Normal));
        assert!(needs_restart(
            all,
            &load(Some("a"), Some(8192), Some(0), None, None, None),
            &load(Some("a"), Some(8192), Some(16), Some(true), Some("f16"), None),
            RestartPolicy::Normal
        ));
        assert!(needs_restart(
            all,
            &load(Some("a"), Some(8192), Some(16), None, None, None),
            &load(Some("a"), Some(8192), None, Some(true), Some("f16"), None),
            RestartPolicy::Normal
        ));
        assert!(!needs_restart(
            all,
            &load(Some("a"), Some(8192), Some(16), None, None, None),
            &load(Some("a"), Some(8192), Some(16), Some(true), Some("f16"), None),
            RestartPolicy::Normal
        ));
        assert!(!needs_restart(
            RestartCaps { gpu_layers: false, ..all },
            &load(Some("a"), Some(8192), Some(16), None, None, None),
            &load(Some("a"), Some(8192), None, Some(true), Some("f16"), None),
            RestartPolicy::Normal
        ));
        // Flash Attention, KV cache quantization, and CPU threads changes trigger restart when supported.
        assert!(needs_restart(
            all,
            &load(Some("a"), Some(8192), Some(999), Some(false), Some("f16"), None),
            &base_served,
            RestartPolicy::Normal
        ));
        assert!(!needs_restart(
            RestartCaps { flash_attn: false, ..all },
            &load(Some("a"), Some(8192), Some(999), Some(false), Some("f16"), None),
            &base_served,
            RestartPolicy::Normal
        ));
        assert!(needs_restart(
            all,
            &load(Some("a"), Some(8192), Some(999), Some(true), Some("q8_0"), None),
            &base_served,
            RestartPolicy::Normal
        ));
        assert!(!needs_restart(
            RestartCaps { cache_type: false, ..all },
            &load(Some("a"), Some(8192), Some(999), Some(true), Some("q8_0"), None),
            &base_served,
            RestartPolicy::Normal
        ));
        assert!(needs_restart(
            all,
            &load(Some("a"), Some(8192), Some(999), Some(true), Some("f16"), Some(8)),
            &base_served,
            RestartPolicy::Normal
        ));
        assert!(!needs_restart(
            RestartCaps { threads: false, ..all },
            &load(Some("a"), Some(8192), Some(999), Some(true), Some("f16"), Some(8)),
            &base_served,
            RestartPolicy::Normal
        ));
    }

    #[test]
    fn served_name_follows_what_the_server_lists() {
        let ids = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        // Listed under the profile id: unchanged.
        assert_eq!(pick_served_name(&ids(&["qwen"]), Some("qwen"), Some("/m/qwen")), None);
        // Listed under the path (vLLM without --served-model-name).
        assert_eq!(pick_served_name(&ids(&["/m/qwen", "x"]), Some("qwen"), Some("/m/qwen")).as_deref(), Some("/m/qwen"));
        // A single other name.
        assert_eq!(pick_served_name(&ids(&["model.gguf"]), Some("qwen"), Some("/m/qwen.gguf")).as_deref(), Some("model.gguf"));
        // mlx_lm lists its whole cache: the CLI path is what it accepts.
        assert_eq!(pick_served_name(&ids(&["a", "b"]), Some("qwen"), Some("/m/qwen")).as_deref(), Some("/m/qwen"));
        // Remote id, nothing to go on: unchanged.
        assert_eq!(pick_served_name(&ids(&[]), Some("Qwen/Qwen3"), None), None);
    }

    #[test]
    fn manifests_are_consistent() {
        let all = crate::manifest::builtin();
        // `api` is one of the values the registry understands.
        for m in &all {
            assert!(["openai", "ollama", "native", "none"].contains(&m.api.as_str()), "{}: api `{}`", m.id, m.api);
        }
        // Two runtimes must not claim the same already-running endpoint, or one would be shown as
        // `running` just because the other one is (mistral.rs used to share LM Studio's port).
        let mut seen = std::collections::HashMap::new();
        for m in &all {
            if let Some(ep) = &m.external_endpoint {
                if let Some(other) = seen.insert(ep.clone(), m.id.clone()) {
                    panic!("{} and {} share the external endpoint {ep}", m.id, other);
                }
            }
        }
        // Every sidecar that names a model can be told how large its context is, where it has
        // such a setting, and llamafile can offload to the GPU.
        let llamafile = all.iter().find(|m| m.id == "llamafile").unwrap();
        assert!(llamafile.launch.as_ref().unwrap().settings_args.contains_key("gpu_layers"));
        assert_eq!(llamafile.ctx_setting().as_deref(), Some("ctx_size"));
        for (id, key) in [("llama-server", "ctx_size"), ("koboldcpp", "ctx_size"), ("vllm", "max_model_len"), ("ollama", "ctx_size")] {
            let m = all.iter().find(|m| m.id == id).unwrap();
            assert_eq!(m.ctx_setting().as_deref(), Some(key), "{id}");
            assert!(m.settings.properties.contains_key(key), "{id} has no `{key}` setting");
        }
        // A model-less runtime has none.
        assert_eq!(all.iter().find(|m| m.id == "lmstudio").unwrap().ctx_setting(), None);
        // Remote manifests expose privacy_mode, image_policy, and embed_policy with safe defaults.
        let remote = all.iter().find(|m| m.id == "remote-openai").unwrap();
        assert_eq!(remote.settings.defaults().get("privacy_mode").and_then(Value::as_str), Some("mask"));
        assert_eq!(remote.settings.defaults().get("image_policy").and_then(Value::as_str), Some("ask"));
        assert!(!remote.settings.properties["image_policy"].advanced);
        assert_eq!(remote.settings.defaults().get("embed_policy").and_then(Value::as_str), Some("mask"));
        let peer = all.iter().find(|m| m.id == "aiw-peer").unwrap();
        assert_eq!(peer.settings.defaults().get("privacy_mode").and_then(Value::as_str), Some("off"));
    }

    #[tokio::test]
    async fn remote_backend_wrapping_respects_loopback_peer_and_privacy_mode() {
        use crate::privacy::{ImagePolicy, PrivacyDefaults, PrivacyMode};
        use crate::types::{ContentPart, ImageUrl, Msg, MsgContent};
        let (reg, _dir) = registry("linux");
        let img_req = ChatRequest {
            model: "m".into(),
            messages: vec![Msg {
                role: "user".into(),
                content: Some(MsgContent::Parts(vec![ContentPart::ImageUrl {
                    image_url: ImageUrl { url: "data:image/png;base64,AAAA".into() },
                }])),
                ..Default::default()
            }],
            ..Default::default()
        };
        let cancelled = CancellationToken::new();
        cancelled.cancel();

        // 1. Non-loopback remote-openai with strict mode + workspace image_policy = strip blocks embeddings
        //    and images (strict wins over the looser workspace image policy).
        reg.set_privacy_defaults_provider(Arc::new(|| PrivacyDefaults { mode: PrivacyMode::Strict, image_policy: ImagePolicy::Strip }));
        reg.update_settings("remote-openai", json!({"base_url": "https://api.example.invalid/v1"}).as_object().unwrap().clone()).unwrap();
        let strict_strip = reg.backend_for("remote-openai", Some("m"), LoadOverrides::default(), &[]).await.unwrap();
        assert!(matches!(strict_strip.embed("emb", &["hi".into()]).await, Err(Error::Denied(_))));
        assert!(matches!(strict_strip.chat(img_req.clone(), cancelled.clone()).await, Err(Error::Denied(_))));

        // 2. Non-loopback remote-openai with strict mode + image_policy = block rejects both images and embeddings.
        reg.update_settings(
            "remote-openai",
            json!({"base_url": "https://api.example.invalid/v1", "privacy_mode": "strict", "image_policy": "block"})
                .as_object()
                .unwrap()
                .clone(),
        )
        .unwrap();
        let strict_block = reg.backend_for("remote-openai", Some("m"), LoadOverrides::default(), &[]).await.unwrap();
        assert!(matches!(strict_block.embed("emb", &["hi".into()]).await, Err(Error::Denied(_))));
        assert!(matches!(strict_block.chat(img_req.clone(), cancelled.clone()).await, Err(Error::Denied(_))));

        // 3. Non-loopback remote-openai with workspace mode = off + image_policy = block is wrapped and rejects images.
        reg.set_privacy_defaults_provider(Arc::new(|| PrivacyDefaults { mode: PrivacyMode::Off, image_policy: ImagePolicy::Block }));
        reg.update_settings(
            "remote-openai",
            json!({"base_url": "https://api.example.invalid/v1", "privacy_mode": null, "image_policy": null}).as_object().unwrap().clone(),
        )
        .unwrap();
        let off_block = reg.backend_for("remote-openai", Some("m"), LoadOverrides::default(), &[]).await.unwrap();
        assert!(matches!(off_block.chat(img_req.clone(), cancelled.clone()).await, Err(Error::Denied(_))));

        // 4. Non-loopback remote-openai with mode = off + image_policy = allow + embed_policy = block rejects embeddings.
        reg.set_privacy_defaults_provider(Arc::new(|| PrivacyDefaults { mode: PrivacyMode::Off, image_policy: ImagePolicy::Allow }));
        reg.update_settings(
            "remote-openai",
            json!({"base_url": "https://api.example.invalid/v1", "embed_policy": "block"}).as_object().unwrap().clone(),
        )
        .unwrap();
        let off_embed_block = reg.backend_for("remote-openai", Some("m"), LoadOverrides::default(), &[]).await.unwrap();
        assert!(matches!(off_embed_block.embed("emb", &["hi".into()]).await, Err(Error::Denied(_))));

        // 5. Non-loopback remote-openai with full passthrough (off + allow + no embed override) is NOT wrapped.
        reg.update_settings(
            "remote-openai",
            json!({"base_url": "https://api.example.invalid/v1", "embed_policy": null}).as_object().unwrap().clone(),
        )
        .unwrap();
        let passthrough = reg.backend_for("remote-openai", Some("m"), LoadOverrides::default(), &[]).await.unwrap();
        assert!(matches!(passthrough.chat(img_req.clone(), cancelled.clone()).await, Err(Error::Cancelled)));

        // 6. Loopback remote-openai is NOT wrapped even when privacy_mode = "strict" and image_policy = "block".
        reg.update_settings(
            "remote-openai",
            json!({"base_url": "http://127.0.0.1:1/v1", "privacy_mode": "strict", "image_policy": "block"}).as_object().unwrap().clone(),
        )
        .unwrap();
        let loopback = reg.backend_for("remote-openai", Some("m"), LoadOverrides::default(), &[]).await.unwrap();
        assert!(matches!(loopback.chat(img_req.clone(), cancelled.clone()).await, Err(Error::Cancelled)));

        // 7. Paired LAN peer (`aiw-peer`) defaults to passthrough even under strict/block workspace defaults,
        //    but honors explicit per-runtime image_policy or embed_policy overrides.
        reg.set_privacy_defaults_provider(Arc::new(|| PrivacyDefaults { mode: PrivacyMode::Strict, image_policy: ImagePolicy::Block }));
        reg.update_settings("aiw-peer", json!({"base_url": "http://192.0.2.10:7777/v1"}).as_object().unwrap().clone()).unwrap();
        let peer_default = reg.backend_for("aiw-peer", Some("m"), LoadOverrides::default(), &[]).await.unwrap();
        assert!(matches!(peer_default.chat(img_req.clone(), cancelled.clone()).await, Err(Error::Cancelled)));

        reg.update_settings(
            "aiw-peer",
            json!({"base_url": "http://192.0.2.10:7777/v1", "image_policy": "block"}).as_object().unwrap().clone(),
        )
        .unwrap();
        let peer_img_block = reg.backend_for("aiw-peer", Some("m"), LoadOverrides::default(), &[]).await.unwrap();
        assert!(matches!(peer_img_block.chat(img_req.clone(), cancelled.clone()).await, Err(Error::Denied(_))));

        // 8. Through a loopback tunnel the peer is still another device: same default, same explicit overrides.
        let tunnel = "http://127.0.0.1:1/v1";
        reg.update_settings("aiw-peer", json!({"base_url": tunnel, "image_policy": null}).as_object().unwrap().clone()).unwrap();
        let tunnel_default = reg.backend_for("aiw-peer", Some("m"), LoadOverrides::default(), &[]).await.unwrap();
        assert!(matches!(tunnel_default.chat(img_req.clone(), cancelled.clone()).await, Err(Error::Cancelled)));
        assert_eq!(reg.info("aiw-peer").unwrap().cloud_masking.as_deref(), Some("off"));

        reg.update_settings("aiw-peer", json!({"privacy_mode": "strict", "image_policy": "block"}).as_object().unwrap().clone()).unwrap();
        let tunnel_strict = reg.backend_for("aiw-peer", Some("m"), LoadOverrides::default(), &[]).await.unwrap();
        assert!(matches!(tunnel_strict.chat(img_req, cancelled).await, Err(Error::Denied(_))));
        assert_eq!(reg.info("aiw-peer").unwrap().cloud_masking.as_deref(), Some("strict"));
    }

    #[test]
    fn runtime_info_tells_the_masking_really_applied() {
        use crate::privacy::{ImagePolicy, PrivacyDefaults, PrivacyMode};
        let (reg, _dir) = registry("linux");
        let set = |v: Value| reg.update_settings("remote-openai", v.as_object().unwrap().clone()).unwrap();
        let masking = |id: &str| reg.info(id).unwrap().cloud_masking;
        reg.set_privacy_defaults_provider(Arc::new(|| PrivacyDefaults { mode: PrivacyMode::Off, image_policy: ImagePolicy::Ask }));

        // Only the address is set: the default of the manifest in `settings` is not a choice, the general setting applies.
        set(json!({"base_url": "https://api.example.invalid/v1"}));
        assert_eq!(reg.info("remote-openai").unwrap().settings["privacy_mode"], "mask");
        assert_eq!(masking("remote-openai").as_deref(), Some("off"));
        set(json!({"privacy_mode": "strict"}));
        assert_eq!(masking("remote-openai").as_deref(), Some("strict"));

        // Nothing to say about a runtime on this device.
        set(json!({"base_url": "http://127.0.0.1:8080/v1"}));
        assert_eq!(masking("remote-openai"), None);
        assert_eq!(masking("llama-embedded"), None);
    }

    #[tokio::test]
    async fn egress_guard_blocks_remote_runtimes_and_allows_local_bridges() {
        let (reg, _dir) = registry("linux");
        reg.register_bridge("llama-embedded", Arc::new(crate::ScriptedBackend::new(vec![])));
        reg.update_settings("remote-openai", json!({"base_url": "https://api.example.invalid/v1"}).as_object().unwrap().clone()).unwrap();
        reg.update_settings("aiw-peer", json!({"base_url": "http://192.0.2.10:7777/v1"}).as_object().unwrap().clone()).unwrap();

        let blocked = Arc::new(AtomicBool::new(true));
        let flag = blocked.clone();
        reg.set_egress_guard(Arc::new(move |id| {
            if flag.load(Ordering::Relaxed) {
                Err(Error::Denied(format!("egress blocked for {id}")))
            } else {
                Ok(())
            }
        }));

        // Local bridge stays allowed.
        assert!(reg.backend("llama-embedded", Some("m")).await.is_ok());
        // Remote runtimes are rejected with Error::Denied.
        assert!(matches!(reg.backend("remote-openai", Some("gpt-4o")).await, Err(Error::Denied(_))));
        assert!(matches!(reg.backend_for("aiw-peer", Some("qwen"), LoadOverrides::default(), &[]).await, Err(Error::Denied(_))));
        assert!(reg.embedding_backend("remote-openai", "text-embedding-3-small").await.is_none());
        assert!(matches!(reg.stt_target("remote-openai", None).await, Err(Error::Denied(_))));
        assert!(matches!(reg.stt_target("aiw-peer", None).await, Err(Error::Denied(_))));

        // Even a bridge registered under a remote runtime id is gated by the egress guard.
        reg.register_bridge("remote-openai", Arc::new(crate::ScriptedBackend::new(vec![])));
        assert!(matches!(reg.backend("remote-openai", Some("gpt-4o")).await, Err(Error::Denied(_))));

        // Turning the guard off allows remote runtimes again.
        blocked.store(false, Ordering::Relaxed);
        assert!(reg.backend("remote-openai", Some("gpt-4o")).await.is_ok());
        assert!(reg.backend("aiw-peer", Some("qwen")).await.is_ok());
        assert!(reg.stt_target("remote-openai", None).await.is_ok());
        assert!(reg.stt_target("aiw-peer", None).await.is_ok());
    }

    #[tokio::test]
    async fn non_loopback_sidecar_endpoints_are_wrapped_for_chat_and_embeddings() {
        use crate::privacy::{ImagePolicy, PrivacyDefaults, PrivacyMode};
        use crate::types::{ContentPart, ImageUrl, Msg, MsgContent};
        let (reg, _dir) = registry("linux");
        // Configure strict defaults via workspace privacy provider so wrapped backends reject images & embeddings before any HTTP call.
        reg.set_privacy_defaults_provider(Arc::new(|| PrivacyDefaults { mode: PrivacyMode::Strict, image_policy: ImagePolicy::Block }));

        let sidecar = reg.manifest("tabbyapi").expect("tabbyapi sidecar manifest");
        assert_eq!(sidecar.kind, "sidecar");
        let settings = reg.settings("tabbyapi").unwrap();
        let cancelled = CancellationToken::new();
        cancelled.cancel();
        let img_req = ChatRequest {
            model: "m".into(),
            messages: vec![Msg {
                role: "user".into(),
                content: Some(MsgContent::Parts(vec![ContentPart::ImageUrl {
                    image_url: ImageUrl { url: "data:image/png;base64,AAAA".into() },
                }])),
                ..Default::default()
            }],
            ..Default::default()
        };

        // 1. Non-loopback sidecar endpoint is wrapped in PrivacyMaskingBackend for both chat and embeddings.
        let remote_ep = "http://192.0.2.55:5000/v1";
        let inner = make_backend(&sidecar, remote_ep.into(), None, Duration::from_secs(5), None);
        let wrapped = reg.wrap_remote_backend(&sidecar, remote_ep, &settings, inner, PrivacyHooks::default());
        assert!(matches!(wrapped.chat(img_req.clone(), cancelled.clone()).await, Err(Error::Denied(_))));
        assert!(matches!(wrapped.embed("emb", &["hello".into()]).await, Err(Error::Denied(_))));

        // 2. Loopback sidecar endpoint remains unwrapped (zero overhead; fails with Cancelled rather than privacy Denied).
        let local_ep = "http://127.0.0.1:5000/v1";
        let inner_local = make_backend(&sidecar, local_ep.into(), None, Duration::from_secs(5), None);
        let unwrapped = reg.wrap_remote_backend(&sidecar, local_ep, &settings, inner_local, PrivacyHooks::default());
        assert!(matches!(unwrapped.chat(img_req, cancelled).await, Err(Error::Cancelled)));
    }

    #[tokio::test]
    async fn is_external_runtime_classifies_sidecar_and_remote_endpoints() {
        use crate::privacy::{ImagePolicy, PrivacyDefaults, PrivacyMode};
        use crate::types::{ContentPart, ImageUrl, Msg, MsgContent};
        let (reg, _dir) = registry("linux");

        // Embedded runtime is never external; unconfigured remote runtime fails closed as external.
        assert!(!reg.is_external_runtime("llama-embedded"));
        assert!(!reg.info("llama-embedded").unwrap().is_external);
        assert!(reg.is_external_runtime("remote-openai"));
        assert!(reg.info("remote-openai").unwrap().is_external);
        assert!(!reg.is_external_runtime("nonexistent-runtime"));

        // Default loopback sidecar (ollama -> http://127.0.0.1:11434) is local.
        assert!(!reg.is_external_runtime("ollama"));
        assert!(!reg.info("ollama").unwrap().is_external);

        // Sidecar with explicit loopback variants stays local.
        for ep in ["http://127.0.0.1:11434", "http://localhost:11434", "http://[::1]:11434"] {
            reg.update_settings("ollama", json!({"base_url": ep}).as_object().unwrap().clone()).unwrap();
            assert!(!reg.is_external_runtime("ollama"), "loopback endpoint {ep} must be local");
            assert!(!reg.info("ollama").unwrap().is_external, "RuntimeInfo.is_external must be false for {ep}");
        }

        // Sidecar with non-loopback settings.base_url is external even before probing.
        reg.update_settings("ollama", json!({"base_url": "http://192.0.2.50:11434"}).as_object().unwrap().clone()).unwrap();
        assert!(reg.is_external_runtime("ollama"));
        assert!(reg.info("ollama").unwrap().is_external);

        // Unparseable sidecar URL fails closed as external.
        reg.update_settings("ollama", json!({"base_url": "not-a-valid-url"}).as_object().unwrap().clone()).unwrap();
        assert!(reg.is_external_runtime("ollama"));
        assert!(reg.info("ollama").unwrap().is_external);

        // Remote runtime pointed at loopback is local; non-loopback stays external.
        reg.update_settings("remote-openai", json!({"base_url": "http://127.0.0.1:8080/v1"}).as_object().unwrap().clone()).unwrap();
        assert!(!reg.is_external_runtime("remote-openai"));
        assert!(!reg.info("remote-openai").unwrap().is_external);
        reg.update_settings("remote-openai", json!({"base_url": "https://api.example.invalid/v1"}).as_object().unwrap().clone()).unwrap();
        assert!(reg.is_external_runtime("remote-openai"));
        assert!(reg.info("remote-openai").unwrap().is_external);

        // A paired device (aiw-peer) is always external, even through a loopback tunnel.
        for ep in ["http://127.0.0.1:9999/v1", "http://localhost:9999/v1"] {
            reg.update_settings("aiw-peer", json!({"base_url": ep}).as_object().unwrap().clone()).unwrap();
            assert!(reg.is_external_runtime("aiw-peer"), "aiw-peer via loopback {ep} must stay external");
            assert!(reg.info("aiw-peer").unwrap().is_external);
        }

        // Native test bridge on an external sidecar gets wrapped by backend_for_with_privacy;
        // a loopback sidecar bridge stays unwrapped.
        reg.set_privacy_defaults_provider(Arc::new(|| PrivacyDefaults { mode: PrivacyMode::Strict, image_policy: ImagePolicy::Block }));
        reg.register_bridge("ollama", Arc::new(crate::ScriptedBackend::new(vec![crate::ScriptedBackend::text_turn("ok")])));
        let img_req = ChatRequest {
            model: "m".into(),
            messages: vec![Msg {
                role: "user".into(),
                content: Some(MsgContent::Parts(vec![ContentPart::ImageUrl {
                    image_url: ImageUrl { url: "data:image/png;base64,AAAA".into() },
                }])),
                ..Default::default()
            }],
            ..Default::default()
        };
        let cancelled = CancellationToken::new();

        reg.update_settings("ollama", json!({"base_url": "http://192.0.2.50:11434"}).as_object().unwrap().clone()).unwrap();
        let ext_bridge = reg.backend_for_with_privacy("ollama", Some("m"), BackendOptions::default()).await.unwrap();
        assert!(matches!(ext_bridge.chat(img_req.clone(), cancelled.clone()).await, Err(Error::Denied(_))));

        reg.update_settings("ollama", json!({"base_url": "http://127.0.0.1:11434"}).as_object().unwrap().clone()).unwrap();
        let local_bridge = reg.backend_for_with_privacy("ollama", Some("m"), BackendOptions::default()).await.unwrap();
        assert!(local_bridge.chat(img_req, cancelled).await.is_ok());
    }

    async fn spawn_dummy_openai_server() -> (String, tokio::task::JoinHandle<()>) {
        use axum::{routing::get, Json, Router};
        let app = Router::new().route("/models", get(|| async { Json(json!({"data": [{"id": "m"}]})) }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        (format!("http://{addr}"), handle)
    }

    #[tokio::test]
    async fn oom_recovery_restarts_idle_sidecar_on_ctx_shrink_while_normal_reuses_it() {
        let (reg, dir) = registry("linux");
        let fake_bin = dir.path().join("llama-server");
        std::fs::write(&fake_bin, b"").unwrap();
        let fake_model = dir.path().join("m.gguf");
        std::fs::write(&fake_model, b"").unwrap();
        reg.update_settings("llama-server", json!({"binary": fake_bin.display().to_string()}).as_object().unwrap().clone()).unwrap();
        let model_path = fake_model.clone();
        reg.set_model_resolver(Arc::new(move |_| Some(model_path.clone())));

        let (ep_initial, h1) = spawn_dummy_openai_server().await;
        let (ep_restarted, h2) = spawn_dummy_openai_server().await;
        let restarts = Arc::new(std::sync::Mutex::new(Vec::<(Option<u32>, Option<u32>)>::new()));
        let restarts_hook = restarts.clone();
        let ep_hook = ep_restarted.clone();
        reg.set_start_hook_for_test(Arc::new(move |_id, _model, ctx, gpu| {
            restarts_hook.lock().unwrap().push((ctx, gpu));
            Ok(ep_hook.clone())
        }));

        reg.register_running_sidecar_with_params_for_test("llama-server", &ep_initial, Some("m"), Some(8192), Some(0)).await;

        // Normal request asking for a smaller context reuses the running sidecar without restarting.
        let reused = reg
            .backend_for_with_privacy(
                "llama-server",
                Some("m"),
                BackendOptions { load: LoadOverrides::with_ctx_and_gpu(Some(4096), Some(0)), ..Default::default() },
            )
            .await
            .unwrap();
        assert_eq!(reused.served_context(), Some(8192));
        assert!(restarts.lock().unwrap().is_empty());

        // OOM recovery request asking for a smaller context stops and restarts the idle sidecar.
        let recovered = reg
            .backend_for_with_privacy(
                "llama-server",
                Some("m"),
                BackendOptions {
                    load: LoadOverrides::with_ctx_and_gpu(Some(4096), Some(0)),
                    restart_policy: RestartPolicy::OomRecovery,
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(recovered.served_context(), Some(4096));
        assert_eq!(restarts.lock().unwrap().as_slice(), &[(Some(4096), Some(0))]);

        h1.abort();
        h2.abort();
    }

    #[tokio::test]
    async fn oom_recovery_refuses_restart_when_busy_and_preserves_running_sidecar() {
        let (reg, _dir) = registry("linux");
        let (ep, handle) = spawn_dummy_openai_server().await;
        reg.register_running_sidecar_with_params_for_test("llama-server", &ep, Some("m"), Some(8192), Some(0)).await;
        let inflight = reg.inflight_counter_for_test("llama-server");
        inflight.fetch_add(1, Ordering::SeqCst);

        // Normal request with larger context skips restart when busy and returns Ok with the unchanged sidecar.
        let reused = reg
            .backend_for_with_privacy(
                "llama-server",
                Some("m"),
                BackendOptions { load: LoadOverrides::with_ctx_and_gpu(Some(16384), Some(0)), ..Default::default() },
            )
            .await
            .unwrap();
        assert_eq!(reused.served_context(), Some(8192));

        // OOM recovery request with halved context refuses restart when busy instead of returning Ok.
        let err = match reg
            .backend_for_with_privacy(
                "llama-server",
                Some("m"),
                BackendOptions {
                    load: LoadOverrides::with_ctx_and_gpu(Some(4096), Some(0)),
                    restart_policy: RestartPolicy::OomRecovery,
                    ..Default::default()
                },
            )
            .await
        {
            Ok(_) => panic!("expected busy OOM recovery to fail"),
            Err(e) => e,
        };
        assert!(matches!(err, Error::Conflict(_)), "{err:?}");
        // The running sidecar must remain alive for the in-flight sibling request.
        assert_eq!(reg.serving_model("llama-server").await.as_deref(), Some("m"));

        inflight.fetch_sub(1, Ordering::SeqCst);
        handle.abort();
    }

    #[tokio::test]
    async fn oom_recovery_refuses_sidecar_without_ctx_setting_and_unmanaged_external_server() {
        let (reg, _dir) = registry("linux");
        let (ep, handle) = spawn_dummy_openai_server().await;

        // 1. Running sidecar without `ctx_setting` (`lmstudio`) cannot shrink context in OOM recovery.
        reg.register_running_sidecar_with_params_for_test("lmstudio", &ep, Some("m"), None, None).await;
        let err = match reg
            .backend_for_with_privacy(
                "lmstudio",
                Some("m"),
                BackendOptions {
                    load: LoadOverrides::with_ctx(Some(4096)),
                    restart_policy: RestartPolicy::OomRecovery,
                    ..Default::default()
                },
            )
            .await
        {
            Ok(_) => panic!("expected OOM recovery on runtime without ctx_setting to fail"),
            Err(e) => e,
        };
        assert!(matches!(err, Error::Unsupported(_)), "{err:?}");

        // 2. Unmanaged external sidecar (probed via `base_url`, not supervised by AIW) is reused in
        //    normal mode but rejected in OOM recovery mode.
        reg.update_settings("llama-server", json!({"base_url": ep}).as_object().unwrap().clone()).unwrap();
        assert!(reg
            .backend_for_with_privacy(
                "llama-server",
                Some("m"),
                BackendOptions { load: LoadOverrides::with_ctx_and_gpu(Some(4096), Some(0)), ..Default::default() },
            )
            .await
            .is_ok());
        let err = match reg
            .backend_for_with_privacy(
                "llama-server",
                Some("m"),
                BackendOptions {
                    load: LoadOverrides::with_ctx_and_gpu(Some(4096), Some(0)),
                    restart_policy: RestartPolicy::OomRecovery,
                    ..Default::default()
                },
            )
            .await
        {
            Ok(_) => panic!("expected OOM recovery on unmanaged external sidecar to fail"),
            Err(e) => e,
        };
        assert!(matches!(err, Error::Unsupported(_)), "{err:?}");

        handle.abort();
    }

    /// The GPU limit set by hand is already below the next recovery step: the sidecar serves what
    /// was asked (or less), so it is the answer and the recovery goes on from there.
    #[tokio::test]
    async fn oom_recovery_reuses_sidecar_held_below_the_step_by_the_manual_gpu_limit() {
        let (reg, _dir) = registry("linux");
        let (ep, handle) = spawn_dummy_openai_server().await;
        reg.update_settings("llama-server", json!({"gpu_layers": 20}).as_object().unwrap().clone()).unwrap();
        reg.register_running_sidecar_with_params_for_test("llama-server", &ep, Some("m"), Some(8192), Some(20)).await;

        let served = reg
            .backend_for_with_privacy(
                "llama-server",
                Some("m"),
                BackendOptions {
                    load: LoadOverrides::with_ctx_and_gpu(Some(8192), Some(32)),
                    restart_policy: RestartPolicy::OomRecovery,
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(served.served_context(), Some(8192));
        assert_eq!(reg.serving_model("llama-server").await.as_deref(), Some("m"));

        handle.abort();
    }

    /// Two requests hit the same memory error: the second finds the sidecar that the first one
    /// restarted and reuses it, also while the first one is already using it.
    #[tokio::test]
    async fn oom_recovery_second_request_reuses_the_sidecar_the_first_restarted() {
        let (reg, dir) = registry("linux");
        let fake_bin = dir.path().join("llama-server");
        std::fs::write(&fake_bin, b"").unwrap();
        let fake_model = dir.path().join("m.gguf");
        std::fs::write(&fake_model, b"").unwrap();
        reg.update_settings("llama-server", json!({"binary": fake_bin.display().to_string()}).as_object().unwrap().clone()).unwrap();
        reg.set_model_resolver(Arc::new(move |_| Some(fake_model.clone())));
        let (ep, h1) = spawn_dummy_openai_server().await;
        let (ep_restarted, h2) = spawn_dummy_openai_server().await;
        let restarts = Arc::new(AtomicUsize::new(0));
        let count = restarts.clone();
        reg.set_start_hook_for_test(Arc::new(move |_id, _model, _ctx, _gpu| {
            count.fetch_add(1, Ordering::SeqCst);
            Ok(ep_restarted.clone())
        }));
        reg.register_running_sidecar_with_params_for_test("llama-server", &ep, Some("m"), Some(8192), Some(0)).await;
        let recovery = || BackendOptions {
            load: LoadOverrides::with_ctx_and_gpu(Some(4096), Some(0)),
            restart_policy: RestartPolicy::OomRecovery,
            ..Default::default()
        };

        reg.backend_for_with_privacy("llama-server", Some("m"), recovery()).await.unwrap();
        let second = reg.backend_for_with_privacy("llama-server", Some("m"), recovery()).await.unwrap();
        assert_eq!(second.served_context(), Some(4096));

        let inflight = reg.inflight_counter_for_test("llama-server");
        inflight.fetch_add(1, Ordering::SeqCst);
        let third = reg.backend_for_with_privacy("llama-server", Some("m"), recovery()).await.unwrap();
        assert_eq!(third.served_context(), Some(4096));
        // A sidecar already lowered further than this step is not restarted to raise it again.
        let larger = BackendOptions {
            load: LoadOverrides::with_ctx_and_gpu(Some(6144), Some(0)),
            restart_policy: RestartPolicy::OomRecovery,
            ..Default::default()
        };
        let lower = reg.backend_for_with_privacy("llama-server", Some("m"), larger).await.unwrap();
        assert_eq!(lower.served_context(), Some(4096));
        inflight.fetch_sub(1, Ordering::SeqCst);
        assert_eq!(restarts.load(Ordering::SeqCst), 1);

        h1.abort();
        h2.abort();
    }

    #[tokio::test]
    async fn idle_reaper_unloads_idle_sidecar_and_respects_inflight_and_zero_ttl() {
        let (reg, _dir) = registry("linux");
        reg.register_running_sidecar_for_test("llama-server", "http://127.0.0.1:19999/v1", Some("qwen3-4b")).await;
        assert!(reg.supervisor.is_running("llama-server").await);

        // Fresh sidecar is not reaped when idle duration < TTL.
        let ttl = Duration::from_secs(2);
        let backdate = Duration::from_secs(4);
        assert!(reg.reap_idle(ttl).await.is_empty());
        assert!(reg.supervisor.is_running("llama-server").await);

        // Backdate last_used beyond TTL.
        reg.set_sidecar_last_used_for_test("llama-server", Instant::now() - backdate).await;

        // Zero TTL disables automatic unloading.
        assert!(reg.reap_idle(Duration::ZERO).await.is_empty());
        assert!(reg.supervisor.is_running("llama-server").await);

        // An active in-flight request blocks both reap_idle and manual unload (HTTP 409 Conflict).
        let inflight = reg.inflight_counter("llama-server");
        let last_used = reg.supervisor.last_used_handle("llama-server").await;
        let guard = InflightGuard::new(&inflight, &last_used);
        assert_eq!(reg.inflight_count("llama-server"), 1);
        // Backdate again while busy to confirm inflight check prevents reaping.
        reg.set_sidecar_last_used_for_test("llama-server", Instant::now() - backdate).await;
        assert!(reg.reap_idle(ttl).await.is_empty());
        assert!(matches!(reg.unload("llama-server").await, Err(Error::Conflict(_))));
        assert!(reg.supervisor.is_running("llama-server").await);

        // Dropping the stream refreshes last_used and decrements inflight to 0.
        drop(guard);
        assert_eq!(reg.inflight_count("llama-server"), 0);
        assert!(reg.supervisor.idle_duration("llama-server").await.unwrap() < ttl);
        assert!(reg.reap_idle(ttl).await.is_empty());

        // Once idle duration meets TTL with inflight == 0, reap_idle stops the sidecar.
        reg.set_sidecar_last_used_for_test("llama-server", Instant::now() - backdate).await;
        assert_eq!(reg.reap_idle(ttl).await, vec!["llama-server".to_string()]);
        assert!(!reg.supervisor.is_running("llama-server").await);
    }

    /// A system model that is not ready continues on a local sidecar: that sidecar is the one in
    /// use, whether the lease was taken before the switch (an agent run does) or after it.
    #[tokio::test]
    async fn lease_follows_a_system_model_onto_its_local_fallback() {
        use futures::StreamExt;
        struct NotReady;
        #[async_trait::async_trait]
        impl ChatBackend for NotReady {
            async fn list_models(&self) -> Result<Vec<String>> {
                Ok(vec![])
            }
            async fn chat(&self, _: ChatRequest, _: CancellationToken) -> Result<crate::types::DeltaStream> {
                Err(Error::Runtime("system model not ready".into()))
            }
        }
        let app = Router::new().route(
            "/v1/chat/completions",
            axum::routing::post(|| async {
                ([("content-type", "text/event-stream")], "data: {\"choices\":[{\"delta\":{\"content\":\"ok\"}}]}\n\ndata: [DONE]\n\n")
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let ttl = Duration::from_secs(2);
        let long_ago = Instant::now() - Duration::from_secs(4);

        for before_the_switch in [true, false] {
            let (reg, _dir) = registry("macos");
            reg.register_running_sidecar_for_test("llama-server", &url, Some("m")).await;
            let local = reg.backend_for("llama-server", Some("m"), LoadOverrides::default(), &[]).await.unwrap();
            let resolver: crate::FallbackResolver = Arc::new(move |_| {
                let backend = local.clone();
                Box::pin(
                    async move { Some(crate::Fallback { backend, model: "m".into(), prefix: None, in_place: false, on_success: None }) },
                )
            });
            reg.register_bridge("apple-fm", Arc::new(crate::FallbackBackend::new(Arc::new(NotReady), resolver)));
            let system = reg.backend_for("apple-fm", Some("system"), LoadOverrides::default(), &[]).await.unwrap();

            let early = before_the_switch.then(|| system.lease());
            let request = ChatRequest { model: "system".into(), messages: vec![], ..Default::default() };
            let events = system.chat(request, CancellationToken::new()).await.unwrap().count().await;
            assert!(events > 0);
            let lease = early.unwrap_or_else(|| system.lease());

            reg.set_sidecar_last_used_for_test("llama-server", long_ago).await;
            assert!(reg.reap_idle(ttl).await.is_empty(), "stopped while held (before_the_switch={before_the_switch})");
            assert!(matches!(reg.unload("llama-server").await, Err(Error::Conflict(_))), "before_the_switch={before_the_switch}");

            drop(lease);
            reg.set_sidecar_last_used_for_test("llama-server", long_ago).await;
            assert_eq!(reg.reap_idle(ttl).await, vec!["llama-server".to_string()]);
        }
    }

    #[tokio::test]
    async fn idle_reaper_leaves_sidecars_that_serve_no_chat_or_embeddings() {
        let (reg, _dir) = registry("linux");
        let long_ago = Instant::now() - Duration::from_secs(4);
        // An RPC worker is used by another device, a speech server outside the chat path.
        for id in ["llama-rpc-worker", "whisper-server", "llama-server"] {
            reg.register_running_sidecar_for_test(id, "http://127.0.0.1:19999", None).await;
            reg.set_sidecar_last_used_for_test(id, long_ago).await;
        }
        assert_eq!(reg.reap_idle(Duration::from_secs(2)).await, vec!["llama-server".to_string()]);
        assert!(reg.supervisor.is_running("llama-rpc-worker").await);
        assert!(reg.supervisor.is_running("whisper-server").await);
    }

    #[tokio::test]
    async fn manual_unload_works_when_ttl_is_zero_and_unloads_in_process_bridge() {
        use std::sync::atomic::AtomicBool;
        use tokio::sync::Notify;

        struct UnloadableBridge {
            loaded: StdMutex<Option<(String, Instant)>>,
            unloaded: AtomicBool,
            gate: Arc<Notify>,
        }

        #[async_trait::async_trait]
        impl ChatBackend for UnloadableBridge {
            async fn list_models(&self) -> Result<Vec<String>> {
                Ok(self.loaded_models())
            }
            async fn chat(&self, req: ChatRequest, _cancel: CancellationToken) -> Result<crate::types::DeltaStream> {
                use futures::StreamExt;
                *self.loaded.lock().unwrap() = Some((req.model, Instant::now()));
                let gate = self.gate.clone();
                let stream = futures::stream::once(async move {
                    gate.notified().await;
                    Ok(crate::types::ChatDelta::Text("done".into()))
                });
                Ok(stream.boxed())
            }
            fn unload(&self) -> bool {
                let had = self.loaded.lock().unwrap().take().is_some();
                if had {
                    self.unloaded.store(true, Ordering::SeqCst);
                }
                had
            }
            fn idle_duration(&self) -> Option<Duration> {
                self.loaded.lock().unwrap().as_ref().map(|(_, t)| t.elapsed())
            }
            fn loaded_models(&self) -> Vec<String> {
                self.loaded.lock().unwrap().as_ref().map(|(m, _)| vec![m.clone()]).unwrap_or_default()
            }
        }

        let (reg, _dir) = registry("linux");
        let gate = Arc::new(Notify::new());
        let bridge = Arc::new(UnloadableBridge {
            loaded: StdMutex::new(Some(("qwen3-4b".into(), Instant::now() - Duration::from_secs(4)))),
            unloaded: AtomicBool::new(false),
            gate: gate.clone(),
        });
        reg.register_bridge("llama-embedded", bridge.clone());

        // Start a streaming request so inflight becomes 1.
        let backend = reg.backend("llama-embedded", Some("qwen3-4b")).await.unwrap();
        let stream = backend
            .chat(ChatRequest { model: "qwen3-4b".into(), messages: vec![], ..Default::default() }, CancellationToken::new())
            .await
            .unwrap();
        assert_eq!(reg.inflight_count("llama-embedded"), 1);

        // While streaming, manual unload fails with 409 Conflict and reaper skips it.
        assert!(matches!(reg.unload("llama-embedded").await, Err(Error::Conflict(_))));
        assert!(reg.reap_idle(Duration::from_millis(1)).await.is_empty());

        // Drop the stream so inflight returns to 0.
        drop(stream);
        assert_eq!(reg.inflight_count("llama-embedded"), 0);

        // Manual unload succeeds even if TTL is 0, and clears loaded_models.
        let info = reg.unload("llama-embedded").await.unwrap();
        assert!(bridge.unloaded.load(Ordering::SeqCst));
        assert!(info.loaded_models.is_empty());

        // Reload and verify reaper unloads the bridge after TTL.
        *bridge.loaded.lock().unwrap() = Some(("qwen3-4b".into(), Instant::now() - Duration::from_secs(4)));
        bridge.unloaded.store(false, Ordering::SeqCst);
        assert_eq!(reg.reap_idle(Duration::from_secs(2)).await, vec!["llama-embedded".to_string()]);
        assert!(bridge.unloaded.load(Ordering::SeqCst));
    }
}
