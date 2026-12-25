//! Model hub on the engine (docs/architecture/model-hub.md): providers and their credentials,
//! live search, variants with fit and runtime compatibility for this device, downloads, local
//! models (this device's store and the other apps' stores) and deletion.

use super::*;
use aiw_models::hub::variants::shard_info;
use aiw_models::hub::{AuthCheck, SearchQuery};
use aiw_models::relpath::{native_rel, to_logical};
use aiw_models::sidecar;
use std::sync::atomic::Ordering;

/// Runtimes that exist only as manifests: no code behind them yet.
pub(crate) const MANIFEST_ONLY: [&str; 6] = ["windows-ml", "mlx-swift", "core-ai", "executorch", "mlc-llm", "phi-silica"];

/// Provider credentials as persisted in the store. The token never leaves the engine.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct ProviderDoc {
    pub id: String,
    #[serde(default)]
    pub token: Option<String>,
    #[serde(default)]
    pub endpoint: Option<String>,
}

/// Runtimes able to load `format` on `os`, derived from the manifests (`formats`, `platforms`)
/// and their live status: available ones first, then the others with the reason.
pub(crate) fn runtime_compat(runtimes: &[RuntimeInfo], os: &str, format: &str) -> Vec<RuntimeCompat> {
    let mut out: Vec<RuntimeCompat> = runtimes
        .iter()
        .filter(|r| r.formats.iter().any(|f| f == format) && r.platforms.iter().any(|p| p == os || p == "any"))
        // The registry marks a manifest `unsupported` when this device cannot run it at all
        // (OS or CPU architecture, e.g. MLX on an Intel Mac): such runtimes are not compatible.
        .filter(|r| r.status != "unsupported")
        .map(|r| {
            let (available, reason) = if MANIFEST_ONLY.contains(&r.id.as_str()) {
                (false, "non ancora implementato".to_string())
            } else {
                match r.status.as_str() {
                    "running" | "starting" | "available" => (true, String::new()),
                    "installable" if matches!(r.kind.as_str(), "embedded" | "system") => {
                        (false, "serve il plugin nativo dell'app".to_string())
                    }
                    "installable" => (false, "da installare".to_string()),
                    "stopped" => (false, r.status_detail.clone().filter(|d| !d.is_empty()).unwrap_or_else(|| "non raggiungibile".into())),
                    "error" => (false, r.status_detail.clone().filter(|d| !d.is_empty()).unwrap_or_else(|| "in errore".into())),
                    other => (false, other.to_string()),
                }
            };
            RuntimeCompat { id: r.id.clone(), name: r.name.clone(), available, reason }
        })
        .collect();
    // Stable: manifest order is the order of preference inside each group.
    out.sort_by_key(|c| !c.available);
    out
}

/// Marks the variant to suggest on this device (at most one).
///
/// Among the variants with the best fit (`great`, else `ok`) the GGUF `Q4_K_M` is preferred,
/// otherwise the largest; with no `great`/`ok` variant nothing is recommended.
pub(crate) fn mark_recommended(variants: &mut [ModelVariant]) {
    for v in variants.iter_mut() {
        v.recommended = false;
    }
    let tier = ["great", "ok"].into_iter().find(|t| variants.iter().any(|v| v.fit == *t));
    let Some(tier) = tier else { return };
    let candidates: Vec<usize> = (0..variants.len()).filter(|i| variants[*i].fit == tier).collect();
    let pick = candidates
        .iter()
        .copied()
        .find(|i| variants[*i].format == "gguf" && variants[*i].quant.as_deref().map(|q| q.eq_ignore_ascii_case("Q4_K_M")).unwrap_or(false))
        .or_else(|| candidates.iter().copied().max_by_key(|i| variants[*i].size_bytes));
    if let Some(i) = pick {
        variants[i].recommended = true;
    }
}

fn origin_label(origin: &str) -> &'static str {
    match origin {
        "ollama" => "Ollama",
        "lmstudio" => "LM Studio",
        "hf-cache" => "la cache di Hugging Face",
        _ => "un'altra app",
    }
}

impl Engine {
    // ------------------------------------------------------------------ providers
    pub fn model_providers(&self) -> Vec<ModelProviderInfo> {
        self.0.hub.infos()
    }

    /// Stores (or clears) a provider's token and endpoint override. `token`: `None` leaves it
    /// alone, `Some(None)` clears it; `endpoint`: `None` leaves it alone, `Some("")` restores the
    /// default. The token is checked with the provider when it can be; a definitive refusal is an
    /// error and nothing is stored. It is never returned.
    pub async fn set_provider_auth(&self, id: &str, token: Option<Option<String>>, endpoint: Option<String>) -> Result<ModelProviderInfo> {
        let provider = self.0.hub.get(id)?;
        let before = self.0.hub.credentials(id)?;
        self.0.hub.set_auth(id, token.clone(), endpoint)?;
        if matches!(token, Some(Some(_))) {
            if let AuthCheck::Invalid = provider.check_auth().await {
                let _ = self.0.hub.set_auth(id, Some(before.0), Some(before.1.unwrap_or_default()));
                return Err(Error::Unauthorized(format!("{}: il token non è valido (rifiutato dal servizio)", provider.info().name)));
            }
        }
        let (token_now, endpoint_now) = self.0.hub.credentials(id)?;
        if token_now.is_none() && endpoint_now.is_none() {
            self.0.store.delete_doc("model_provider", id)?;
        } else {
            self.0.store.put_doc(
                "model_provider",
                id,
                &ProviderDoc { id: id.into(), token: token_now.clone(), endpoint: endpoint_now.clone() },
            )?;
        }
        let what = match (&token, &endpoint_now) {
            (Some(Some(_)), _) => "token impostato",
            (Some(None), _) => "token rimosso",
            (None, Some(_)) => "endpoint personalizzato",
            (None, None) => "impostazioni ripristinate",
        };
        self.audit_user("model.provider", &format!("{id}: {what}"));
        Ok(provider.info())
    }

    /// Applies the persisted credentials (and `HF_TOKEN`, when nothing was stored) at startup.
    pub(crate) fn load_provider_settings(hub: &aiw_models::Hub, store: &Store) {
        let docs: Vec<ProviderDoc> = store.list_docs("model_provider").unwrap_or_default();
        for d in &docs {
            if let Err(e) = hub.set_auth(&d.id, Some(d.token.clone()), d.endpoint.clone()) {
                tracing::warn!(provider = %d.id, "ignoring stored provider settings: {e}");
            }
        }
        if !docs.iter().any(|d| d.id == "hf" && d.token.is_some()) {
            if let Ok(t) = std::env::var("HF_TOKEN") {
                let _ = hub.set_auth("hf", Some(Some(t)), None);
            }
        }
    }

    // ------------------------------------------------------------------ search and remote models
    pub async fn search_models(&self, provider: &str, q: SearchQuery) -> Result<SearchPage> {
        if provider == "catalog" {
            let e = self.clone();
            tokio::task::spawn_blocking(move || e.catalog_entries()).await.map_err(Error::other)?;
        }
        self.0.hub.search(provider, &q).await
    }

    /// Variants of a remote model with fit, runtimes and installed state for this device.
    pub async fn remote_model(&self, provider: &str, model: &str, revision: Option<&str>) -> Result<RemoteModelDetail> {
        let mut d = self.0.hub.detail(provider, model, revision).await?;
        let e = self.clone();
        let provider = provider.to_string();
        tokio::task::spawn_blocking(move || {
            e.annotate(&mut d, &provider);
            d
        })
        .await
        .map_err(Error::other)
    }

    fn annotate(&self, d: &mut RemoteModelDetail, provider: &str) {
        let device = self.device();
        let infos = self.0.runtimes.list();
        let index = aiw_models::installed_index(&self.0.models_dir);
        let local = self.0.models.read().unwrap().clone();
        // A catalog entry installs as its Hugging Face repository.
        let (inst_provider, inst_model, legacy_file) = match provider {
            "catalog" => match self.0.hub.catalog().target(&d.model.id) {
                Ok((repo, file)) => ("hf".to_string(), repo, (!file.is_empty()).then_some(file)),
                Err(_) => (provider.to_string(), d.model.id.clone(), None),
            },
            p => (p.to_string(), d.model.id.clone(), None),
        };
        for v in d.variants.iter_mut() {
            let files_size: u64 = v.files.iter().map(|f| f.size_bytes).sum();
            if files_size > 0 {
                v.size_bytes = files_size;
            }
            let (fit, detail) = aiw_models::fit_need(aiw_models::min_memory_mb(v.size_bytes, 0), &v.format, &device);
            v.fit = fit;
            v.fit_detail = detail;
            v.runtimes = runtime_compat(&infos, &device.os, &v.format);
            v.installed = index.iter().any(|e| e.provider == inst_provider && e.model == inst_model && e.variant == v.id)
                || legacy_file
                    .as_ref()
                    .map(|f| local.iter().any(|m| m.origin == "manual" && file_name_of(m.path.as_deref()) == Some(f.as_str())))
                    .unwrap_or(false);
        }
        mark_recommended(&mut d.variants);
    }

    // ------------------------------------------------------------------ local models
    /// The context window saved for this model's loads, if any.
    pub(crate) fn saved_context(&self, model_id: &str) -> Option<u32> {
        self.model_load_config(model_id).ok().flatten().and_then(|c| c.ctx_size)
    }

    /// An automatic profile computes its own context: the one saved for the model replaces it.
    /// A context written in a stored profile is never touched.
    pub(crate) fn apply_saved_context(&self, profile: &mut InferenceProfile) {
        if let Some(ctx) = self.saved_context(&profile.model) {
            profile.params.context = Some(ctx);
            // The answer must leave room for the conversation in a small window.
            profile.params.max_tokens = Some(4096.min(ctx / 2));
        }
    }

    /// Returns the saved per-model hardware load defaults for `model_id`, if any.
    /// Also checks matching `LocalModel.id` when `model_id` is passed as a model display name.
    pub fn model_load_config(&self, model_id: &str) -> Result<Option<ModelLoadConfig>> {
        let lookup = |key: &str| -> Result<Option<ModelLoadConfig>> {
            let Some(v) = self.0.store.get_doc::<Value>("model_load_config", key)? else {
                return Ok(None);
            };
            let cfg: ModelLoadConfig = match v.get("config") {
                Some(inner) => serde_json::from_value(inner.clone()).unwrap_or_default(),
                None => serde_json::from_value(v).unwrap_or_default(),
            };
            Ok((!cfg.is_empty()).then_some(cfg))
        };
        if let Some(cfg) = lookup(model_id)? {
            return Ok(Some(cfg));
        }
        let resolved_id = {
            let list = self.0.models.read().unwrap();
            list.iter().find(|m| m.name == model_id && m.id != model_id).map(|m| m.id.clone())
        };
        if let Some(id) = resolved_id {
            return lookup(&id);
        }
        Ok(None)
    }

    /// Saves per-model hardware load defaults in the engine document store without mutating
    /// global `runtime_settings`, external model directories, or restarting running sidecars.
    pub fn set_model_load_config(&self, model_id: &str, mut config: ModelLoadConfig) -> Result<ModelLoadConfig> {
        let model_id = model_id.trim();
        if model_id.is_empty() {
            return Err(Error::Invalid("id modello mancante".into()));
        }
        let is_system = self.0.models.read().unwrap().iter().any(|m| m.id == model_id && (m.origin == "system" || m.format == "system"));
        if is_system {
            return Err(Error::Invalid("i modelli di sistema non supportano impostazioni di caricamento locali".into()));
        }
        config.normalize_and_validate().map_err(Error::Invalid)?;
        if config.is_empty() {
            self.0.store.delete_doc("model_load_config", model_id)?;
        } else {
            self.0.store.put_doc("model_load_config", model_id, &json!({"id": model_id, "config": config}))?;
        }
        Ok(config)
    }

    /// Deletes saved per-model hardware load defaults so the model falls back to runtime defaults.
    pub fn delete_model_load_config(&self, model_id: &str) -> Result<()> {
        let model_id = model_id.trim();
        if model_id.is_empty() {
            return Err(Error::Invalid("id modello mancante".into()));
        }
        self.0.store.delete_doc("model_load_config", model_id)?;
        Ok(())
    }

    pub(crate) fn local_enrichment(&self, models: Vec<LocalModel>) -> Vec<LocalModel> {
        let device = self.device();
        let infos = self.0.runtimes.list();
        self.local_enrichment_with(models, &device, &infos)
    }

    pub(crate) fn local_enrichment_with(
        &self,
        mut models: Vec<LocalModel>,
        device: &DeviceProfile,
        infos: &[RuntimeInfo],
    ) -> Vec<LocalModel> {
        const DEFAULT_FIT_CONTEXT: u32 = 8192;
        const MIN_FIT_CONTEXT: u32 = 2048;

        let profiles: Vec<InferenceProfile> = self.0.store.list_docs("profile").unwrap_or_default();
        let load_configs: HashMap<String, ModelLoadConfig> = self
            .0
            .store
            .list_docs::<Value>("model_load_config")
            .unwrap_or_default()
            .into_iter()
            .filter_map(|v| {
                let id = v.get("id").and_then(|x| x.as_str())?.to_string();
                let cfg: ModelLoadConfig = serde_json::from_value(v.get("config")?.clone()).ok()?;
                (!cfg.is_empty()).then_some((id, cfg))
            })
            .collect();
        let mlx_lm = runtime_compat(infos, &device.os, "mlx").into_iter().find(|runtime| runtime.id == "mlx-lm");
        let mut by_format: HashMap<String, Vec<RuntimeCompat>> = HashMap::new();
        for m in models.iter_mut() {
            if m.format == "system" || m.origin == "system" {
                m.load_config = None;
                continue;
            }
            m.load_config = load_configs.get(&m.id).cloned();
            let mut compat = by_format.entry(m.format.clone()).or_insert_with(|| runtime_compat(infos, &device.os, &m.format)).clone();
            // Verified with the original Google safetensors: mlx-lm uses the text branch of Gemma 3.
            let is_medgemma = m
                .source
                .as_deref()
                .and_then(|source| source.strip_prefix("hf:"))
                .is_some_and(|source| source.split(['@', '#']).next() == Some("google/medgemma-1.5-4b-it"));
            if m.format == "safetensors" && is_medgemma {
                if let Some(runtime) = &mlx_lm {
                    compat.push(runtime.clone());
                    compat.sort_by_key(|r| !r.available);
                }
            }
            m.runtimes = compat.iter().map(|c| c.id.clone()).collect();
            m.runtime_compat = compat;
            let kv_per_tok =
                if m.format == "gguf" { m.path.as_deref().and_then(|p| aiw_models::gguf_kv_bytes_per_token(Path::new(p))) } else { None };
            let mut ctx = profiles
                .iter()
                .filter(|p| p.model == m.id || p.model == m.name)
                .map(|p| p.params.context.filter(|&c| c > 0).unwrap_or(DEFAULT_FIT_CONTEXT))
                .max()
                .unwrap_or(DEFAULT_FIT_CONTEXT);
            if let Some(limit) = m.context_length.filter(|&c| c > 0) {
                ctx = ctx.min(u32::try_from(limit).unwrap_or(u32::MAX));
            }
            let ctx = ctx.max(MIN_FIT_CONTEXT);
            let (need, _, _) = aiw_models::memory_need_mb(m.size_bytes, kv_per_tok, ctx);
            let (fit, detail) = aiw_models::fit_need_live(need, &m.format, device);
            m.fit = fit;
            m.fit_detail = detail;
        }
        models
    }

    pub fn rescan_models(&self) -> Vec<LocalModel> {
        let device = self.device();
        let infos = self.0.runtimes.list();
        let entries = self.catalog_entries();
        let roots = self.0.external_roots.read().unwrap().clone();
        let mut found = self.local_enrichment_with(aiw_models::scan_all(&self.0.models_dir, &roots), &device, &infos);
        let system = self.available_system_models_with(&device.os, &infos, &entries);
        found.retain(|m| !system.iter().any(|s| s.id == m.id));
        found.extend(system);
        *self.0.models.write().unwrap() = found.clone();
        found
    }

    pub(crate) fn rescan_models_with_index(
        &self,
        device: &DeviceProfile,
        infos: &[RuntimeInfo],
        entries: &[CatalogModel],
    ) -> (Vec<LocalModel>, Vec<aiw_models::InstalledEntry>) {
        let roots = self.0.external_roots.read().unwrap().clone();
        let (scanned, index) = aiw_models::scan_all_with_index(&self.0.models_dir, &roots);
        let mut found = self.local_enrichment_with(scanned, device, infos);
        let system = self.available_system_models_with(&device.os, infos, entries);
        found.retain(|m| !system.iter().any(|s| s.id == m.id));
        found.extend(system);
        *self.0.models.write().unwrap() = found.clone();
        (found, index)
    }

    pub(crate) fn available_system_models(&self) -> Vec<LocalModel> {
        let os = self.device().os;
        let runtimes = self.0.runtimes.list();
        let entries = self.catalog_entries();
        self.available_system_models_with(&os, &runtimes, &entries)
    }

    pub(crate) fn available_system_models_with(&self, os: &str, runtimes: &[RuntimeInfo], entries: &[CatalogModel]) -> Vec<LocalModel> {
        let mut found = Vec::new();
        let compatible = runtime_compat(runtimes, os, "system");
        for model in entries {
            let ModelSource::System { runtime } = &model.source else { continue };
            let Some(compat) = compatible.iter().find(|c| c.id == *runtime && c.available) else { continue };
            found.push(LocalModel {
                id: model.id.clone(),
                name: model.name.clone(),
                format: "system".into(),
                origin: "system".into(),
                params_b: (model.params_b > 0.0).then_some(model.params_b),
                context_length: (model.context_length > 0).then_some(model.context_length),
                capabilities: model.capabilities.clone(),
                runtimes: vec![runtime.clone()],
                runtime_compat: vec![compat.clone()],
                fit_detail: "Fornito dal sistema operativo. Nessun download richiesto.".into(),
                ..Default::default()
            });
        }
        found
    }

    /// Where to look for the other apps' models (tests point it at temporary folders).
    pub fn set_external_roots(&self, roots: aiw_models::ExternalRoots) {
        *self.0.external_roots.write().unwrap() = roots;
    }

    pub fn models(&self) -> Vec<LocalModel> {
        self.rescan_models()
    }

    /// The built-in catalog plus the person's `catalog-overlay.json`, so the adviser and the router see models that came out
    /// after this build. A broken file or entry is left out (the rest applies). The download side learns the same entries.
    pub(crate) fn catalog_entries(&self) -> Vec<CatalogModel> {
        let (entries, report) = aiw_models::catalog_with_overlay(Some(&self.0.dirs.root.join(aiw_models::CATALOG_OVERLAY_FILE)));
        for why in &report.skipped {
            tracing::warn!("catalog-overlay.json: {why}");
        }
        self.0.hub.catalog().set_entries(entries.clone());
        entries
    }

    pub fn catalog(&self) -> Vec<CatalogModel> {
        let device = self.device();
        let infos = self.0.runtimes.list();
        let index = aiw_models::installed_index(&self.0.models_dir);
        let local = self.0.models.read().unwrap().clone();
        self.catalog_from(&device, &infos, &index, &local, self.catalog_entries())
    }

    pub(crate) fn catalog_from(
        &self,
        device: &DeviceProfile,
        infos: &[RuntimeInfo],
        index: &[aiw_models::InstalledEntry],
        local: &[LocalModel],
        entries: Vec<CatalogModel>,
    ) -> Vec<CatalogModel> {
        entries
            .into_iter()
            .map(|mut c| {
                let (fit, detail) = aiw_models::fit(&c, device);
                c.fit = fit;
                c.fit_detail = detail;
                c.downloadable = c.format != "system";
                c.runtime_compat = runtime_compat(infos, &device.os, &c.format);
                c.installed = match &c.source {
                    ModelSource::Hf { repo, file } if !file.is_empty() => {
                        index.iter().any(|e| {
                            e.provider == "hf"
                                && e.model == *repo
                                && e.files
                                    .iter()
                                    .any(|f| f == file || f.ends_with(&format!("/{file}")) || Some(f.as_str()) == file.rsplit('/').next())
                        })
                            // v0.3: the bare file in the models directory (exact file name, not a suffix).
                            || local.iter().any(|m| m.origin == "manual" && file_name_of(m.path.as_deref()) == Some(file.as_str()))
                    }
                    ModelSource::Hf { repo, .. } => index.iter().any(|e| e.provider == "hf" && e.model == *repo && e.variant == "repo"),
                    ModelSource::System { .. } => false,
                };
                c
            })
            .collect()
    }

    // ------------------------------------------------------------------ downloads
    /// Starts (or queues) a download. Accepts the Hub form, a catalog id, and the v0.3 shapes
    /// (`{repo, file}`, a URL).
    pub async fn pull_model(&self, req: PullRequest) -> Result<DownloadProgress> {
        let (label, dreq) = match req {
            PullRequest::Hub { provider, model, variant, revision } => {
                let detail = self.remote_model(&provider, &model, revision.as_deref()).await?;
                let vid = pick_variant(&detail, &variant)?;
                (format!("{provider}:{} ({vid})", detail.model.id), self.0.hub.prepare(&provider, &detail, &vid)?)
            }
            PullRequest::Catalog { id } => {
                let e = self.clone();
                tokio::task::spawn_blocking(move || e.catalog_entries()).await.map_err(Error::other)?;
                self.0.hub.catalog().target(&id)?;
                let detail = self.remote_model("catalog", &id, None).await?;
                let vid = pick_variant(&detail, "")?;
                (format!("catalogo:{id}"), self.0.hub.prepare("catalog", &detail, &vid)?)
            }
            PullRequest::HfFile { repo, file } => {
                let detail = self.hf_file_detail(&repo, &file).await?;
                let vid = detail
                    .variants
                    .iter()
                    .find(|v| v.files.iter().any(|f| f.role == "weights" && (f.path == file || f.path.ends_with(&format!("/{file}")))))
                    .map(|v| v.id.clone())
                    .ok_or_else(|| Error::NotFound(format!("il file {file} non fa parte di nessuna variante scaricabile di {repo}")))?;
                (format!("hf:{repo}/{file}"), self.0.hub.prepare("hf", &detail, &vid)?)
            }
            PullRequest::Url { url, file_name, sha256 } => {
                let detail = self.0.hub.url().detail_with(&url, file_name.as_deref(), sha256.as_deref()).await?;
                (format!("url:{url}"), self.0.hub.prepare("url", &detail, "file")?)
            }
        };
        // Refuse at once (HTTP 507) when the disk cannot hold it, instead of failing in the queue.
        self.0.downloads.preflight(&dreq).await?;
        let p = self.0.downloads.enqueue(dreq)?;
        self.audit_user("model.pull", &label);
        Ok(p)
    }

    /// Variants of `repo` for a v0.3 `{repo, file}` request; when the Hub cannot be reached the
    /// file alone is pulled straight from `resolve/main`.
    async fn hf_file_detail(&self, repo: &str, file: &str) -> Result<RemoteModelDetail> {
        // The file is a repository path: `/`-separated, relative, without `..` (a `\` is not one).
        if !aiw_models::hub::hf::valid_repo(repo) || file.contains("..") || native_rel(file).is_err() {
            return Err(Error::Invalid("serve un repository e un file Hugging Face validi".into()));
        }
        match self.0.hub.detail("hf", repo, None).await {
            Ok(d) => Ok(d),
            Err(e @ (Error::NotFound(_) | Error::Unauthorized(_) | Error::Denied(_) | Error::Invalid(_))) => Err(e),
            Err(e) => {
                tracing::warn!("cannot list {repo} ({e}): pulling {file} directly");
                let name = file.rsplit('/').next().unwrap_or(file);
                let format = aiw_models::hub::url::format_of_file(name).unwrap_or("gguf");
                let id = aiw_models::hub::variants::parse_quant(name).unwrap_or_else(|| name.to_string());
                let model = RemoteModel {
                    provider: "hf".into(),
                    id: repo.into(),
                    name: repo.rsplit('/').next().unwrap_or(repo).into(),
                    publisher: repo.split('/').next().unwrap_or_default().into(),
                    description: None,
                    formats: vec![format.into()],
                    tags: vec![],
                    capabilities: vec![],
                    downloads: None,
                    likes: None,
                    updated_at: None,
                    license: None,
                    gated: false,
                    params_b: None,
                    url: String::new(),
                };
                let variant = ModelVariant {
                    id,
                    label: name.into(),
                    format: format.into(),
                    quant: None,
                    files: vec![RemoteFile { path: file.into(), size_bytes: 0, sha256: None, role: "weights".into() }],
                    size_bytes: 0,
                    fit: String::new(),
                    fit_detail: String::new(),
                    recommended: false,
                    runtimes: vec![],
                    installed: false,
                };
                Ok(RemoteModelDetail { model, revision: "main".into(), variants: vec![variant] })
            }
        }
    }

    /// Download queue; rescans the models only when a download has finished since the last call.
    pub fn downloads(&self) -> Vec<DownloadProgress> {
        let done = self.0.downloads.completed();
        if self.0.downloads_seen.swap(done, Ordering::SeqCst) != done {
            self.rescan_models();
        }
        self.0.downloads.list()
    }

    pub fn cancel_download(&self, id: &str) -> Result<DownloadProgress> {
        let p = self.0.downloads.cancel(id)?;
        self.audit_user("model.pull_cancel", &format!("{}:{} ({})", p.provider, p.model_ref, p.variant));
        Ok(p)
    }

    /// Removes a finished download from the list.
    pub fn clear_download(&self, id: &str) -> Result<()> {
        self.0.downloads.clear(id)
    }

    // ------------------------------------------------------------------ delete
    /// Deletes a model installed in `models.dir`: the files of its install (and the folder once
    /// no other variant lives there) or the single v0.3 file. Models of other apps are never
    /// touched.
    pub fn delete_model(&self, id: &str) -> Result<()> {
        let cached = self.0.models.read().unwrap().iter().find(|m| m.id == id).cloned();
        let m = match cached {
            Some(m) => m,
            None => self
                .rescan_models()
                .into_iter()
                .find(|m| m.id == id)
                .ok_or_else(|| Error::NotFound(format!("modello `{id}` non trovato")))?,
        };
        if !m.removable {
            return Err(Error::Invalid(format!(
                "«{}» appartiene a {} e AIW lo usa in sola lettura: eliminalo da lì",
                m.name,
                origin_label(&m.origin)
            )));
        }
        let path = PathBuf::from(m.path.as_deref().ok_or_else(|| Error::Invalid("il modello non ha un percorso".into()))?);
        let root = self.0.models_dir.canonicalize().map_err(Error::Io)?;
        // The folder that holds the model must really be inside the models directory (a symlinked
        // sub-folder pointing elsewhere is refused); a link itself is just unlinked.
        let parent =
            path.parent().and_then(|p| p.canonicalize().ok()).ok_or_else(|| Error::Invalid("percorso del modello non valido".into()))?;
        if !parent.starts_with(&root) {
            return Err(Error::Denied("il modello è fuori dalla cartella dei modelli: non lo elimino".into()));
        }
        remove_model(&root, &path, &|dir| self.0.downloads.is_busy_in(dir))?;
        self.audit_user("model.delete", &format!("{} ({})", m.name, path.display()));
        let left = self.rescan_models();
        self.forget_load_config(&m, &left);
        Ok(())
    }

    /// Drops the load settings saved for a deleted model (by id, or by name), unless another
    /// installed copy still answers to the same key.
    fn forget_load_config(&self, deleted: &LocalModel, left: &[LocalModel]) {
        for key in [&deleted.id, &deleted.name] {
            if left.iter().any(|m| m.id == *key || m.name == *key) {
                continue;
            }
            // The files are already gone: a failure here must not report the deletion as failed.
            if let Err(e) = self.0.store.delete_doc("model_load_config", key) {
                tracing::warn!(model = %key, error = %e, "could not delete the load settings of a deleted model");
            }
        }
    }
}

fn file_name_of(p: Option<&str>) -> Option<&str> {
    p.and_then(|p| Path::new(p).file_name()).and_then(|n| n.to_str())
}

/// The variant to download: the requested one (by id, label or quant), the only one, or the
/// recommended one.
fn pick_variant(d: &RemoteModelDetail, wanted: &str) -> Result<String> {
    let ids = || d.variants.iter().map(|v| v.id.as_str()).collect::<Vec<_>>().join(", ");
    if d.variants.is_empty() {
        return Err(Error::NotFound(format!("nessuna variante scaricabile per {}", d.model.id)));
    }
    let wanted = wanted.trim();
    if !wanted.is_empty() {
        let w = wanted.to_lowercase();
        return d
            .variants
            .iter()
            .find(|v| v.id == wanted)
            .or_else(|| {
                d.variants.iter().find(|v| {
                    v.id.to_lowercase() == w
                        || v.label.to_lowercase() == w
                        || v.quant.as_deref().map(|q| q.to_lowercase()) == Some(w.clone())
                })
            })
            .map(|v| v.id.clone())
            .ok_or_else(|| Error::NotFound(format!("variante `{wanted}` non trovata per {}: disponibili {}", d.model.id, ids())));
    }
    if d.variants.len() == 1 {
        return Ok(d.variants[0].id.clone());
    }
    d.variants
        .iter()
        .find(|v| v.recommended)
        .map(|v| v.id.clone())
        .ok_or_else(|| Error::Invalid(format!("indica la variante da scaricare per {}: {}", d.model.id, ids())))
}

/// Refuses with 409 when a download is writing below `folder`: deleting there would pull the
/// files from under it.
fn ensure_idle(folder: &Path, busy: &dyn Fn(&Path) -> bool) -> Result<()> {
    if busy(folder) {
        return Err(Error::Conflict("un download di questo modello è ancora in corso: annullalo prima di eliminare i file".into()));
    }
    Ok(())
}

/// Removes one model below `root`: through its install record when there is one. `busy` tells
/// whether a download is writing below a folder.
fn remove_model(root: &Path, path: &Path, busy: &dyn Fn(&Path) -> bool) -> Result<()> {
    let is_link = std::fs::symlink_metadata(path).map(|m| m.file_type().is_symlink()).unwrap_or(false);
    let is_dir = !is_link && path.is_dir();
    // The nearest folder with an install record (below the root).
    let mut cur = if is_dir { Some(path) } else { path.parent() };
    let mut record = None;
    while let Some(dir) = cur {
        let canon = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
        if !canon.starts_with(root) || canon == root {
            break;
        }
        if dir.join(sidecar::SIDECAR).is_file() {
            record = Some(dir.to_path_buf());
            break;
        }
        cur = dir.parent();
    }
    match record {
        Some(dir) => {
            ensure_idle(&dir, busy)?;
            // The install record speaks in logical paths (`/` on every OS): compare in that spelling.
            let target = to_logical(path.strip_prefix(&dir).unwrap_or(path));
            let installs = sidecar::read(&dir);
            let inst = installs.iter().find(|i| {
                i.files.iter().any(|f| f.path == target || (is_dir && (target.is_empty() || f.path.starts_with(&format!("{target}/")))))
            });
            match inst {
                Some(inst) => {
                    // Variants share files (the multimodal projector): keep what another install uses.
                    let shared: HashSet<&str> =
                        installs.iter().filter(|i| !i.same_as(inst)).flat_map(|i| i.files.iter().map(|f| f.path.as_str())).collect();
                    for f in inst.files.iter().filter(|f| !shared.contains(f.path.as_str())) {
                        // A record entry that is not a plain relative path never reaches outside `dir`.
                        let Some(p) = f.native(&dir) else { continue };
                        let _ = std::fs::remove_file(&p);
                        remove_part_files(&p);
                        prune_empty(&dir, p.parent());
                    }
                    // Only the install's own files go; the folder follows when nothing is left
                    // in it (never a recursive removal: another variant may be downloading there).
                    sidecar::remove_install(&dir, inst)?;
                    prune_empty(root, Some(&dir));
                }
                // A record that does not mention it: fall back to the path itself.
                None => remove_path(path, is_link, is_dir)?,
            }
            prune_empty(root, dir.parent());
        }
        None => {
            if is_dir {
                ensure_idle(path, busy)?;
            }
            remove_path(path, is_link, is_dir)?;
            prune_empty(root, path.parent());
        }
    }
    Ok(())
}

fn remove_path(path: &Path, is_link: bool, is_dir: bool) -> Result<()> {
    if is_link {
        std::fs::remove_file(path).or_else(|_| std::fs::remove_dir(path))?;
    } else if is_dir {
        std::fs::remove_dir_all(path)?;
    } else {
        remove_file_or_shard_set(path)?;
    }
    Ok(())
}

/// A `.part` of `file` and the validators stored next to it.
fn remove_part_files(file: &Path) {
    let _ = std::fs::remove_file(format!("{}.part", file.display()));
    let _ = std::fs::remove_file(format!("{}.part.meta", file.display()));
}

/// Removes a model file; a `name-00001-of-0000N.gguf` shard takes the whole set with it (and the
/// `.part` of each), since only the first shard is listed and the others would stay orphans.
fn remove_file_or_shard_set(path: &Path) -> Result<()> {
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let shards = name
        .rsplit_once('.')
        .filter(|(_, ext)| ext.eq_ignore_ascii_case("gguf"))
        .and_then(|(stem, ext)| shard_info(stem).map(|(base, _, total)| (base, total, ext.to_string())));
    if let (Some((base, total, ext)), Some(dir)) = (shards, path.parent()) {
        for i in 1..=total {
            let shard = dir.join(format!("{base}-{i:05}-of-{total:05}.{ext}"));
            if shard != path {
                let _ = std::fs::remove_file(&shard);
            }
            remove_part_files(&shard);
        }
    }
    remove_part_files(path);
    std::fs::remove_file(path)?;
    Ok(())
}

/// Removes empty folders from `from` upwards, stopping at `stop` (never removed).
///
/// Both ends are compared in canonical form: callers hand over a canonical `stop` (the models
/// directory) next to non-canonical folders, and on Windows the two spell the same place
/// differently (`\\?\C:\Users\runneradmin\…` against `C:\Users\RUNNER~1\…`), which would
/// stop the walk before it removed anything.
fn prune_empty(stop: &Path, from: Option<&Path>) {
    let canon = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    let stop = canon(stop);
    let mut cur = from.map(Path::to_path_buf);
    while let Some(dir) = cur {
        let here = canon(&dir);
        if here == stop || !here.starts_with(&stop) || std::fs::remove_dir(&dir).is_err() {
            break;
        }
        cur = dir.parent().map(Path::to_path_buf);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rt(id: &str, kind: &str, status: &str, formats: &[&str], platforms: &[&str]) -> RuntimeInfo {
        let mut v = serde_json::json!({
            "id": id, "name": id, "kind": kind, "description": "", "platforms": platforms, "accelerators": [], "formats": formats,
            "api": "openai", "capabilities": [], "status": status, "loaded_models": [],
            "settings_schema": {"properties": {}}, "settings": {}
        });
        v["status_detail"] = serde_json::json!("dettaglio");
        serde_json::from_value(v).unwrap()
    }

    fn variant(id: &str, quant: Option<&str>, size: u64, fit: &str) -> ModelVariant {
        ModelVariant {
            id: id.into(),
            label: id.into(),
            format: "gguf".into(),
            quant: quant.map(String::from),
            files: vec![],
            size_bytes: size,
            fit: fit.into(),
            fit_detail: String::new(),
            recommended: false,
            runtimes: vec![],
            installed: false,
        }
    }

    #[test]
    fn runtime_compat_comes_from_manifests_platforms_and_status() {
        let all = vec![
            rt("llama-server", "sidecar", "installable", &["gguf"], &["linux", "macos", "windows"]),
            rt("llama-embedded", "embedded", "running", &["gguf"], &["linux", "macos", "windows", "android", "ios"]),
            rt("ollama", "sidecar", "available", &["gguf"], &["linux", "macos", "windows"]),
            rt("mlx-lm", "sidecar", "installable", &["mlx"], &["macos"]),
            rt("mlx-swift", "embedded", "installable", &["mlx"], &["macos", "ios"]),
            rt("executorch", "embedded", "installable", &["pte"], &["linux"]),
            rt("litert-lm", "embedded", "installable", &["litertlm"], &["linux", "android"]),
            rt("lmstudio", "sidecar", "installable", &["gguf", "mlx"], &["linux", "macos", "windows"]),
        ];
        let gguf = runtime_compat(&all, "linux", "gguf");
        assert_eq!(
            gguf.iter().map(|c| (c.id.as_str(), c.available)).collect::<Vec<_>>(),
            [("llama-embedded", true), ("ollama", true), ("llama-server", false), ("lmstudio", false)]
        );
        assert_eq!(gguf[2].reason, "da installare");
        assert_eq!(gguf[0].reason, "");
        // Manifest-only runtimes are never available.
        let mlx = runtime_compat(&all, "macos", "mlx");
        assert_eq!(mlx.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["mlx-lm", "mlx-swift", "lmstudio"]);
        let swift = mlx.iter().find(|c| c.id == "mlx-swift").unwrap();
        assert_eq!((swift.available, swift.reason.as_str()), (false, "non ancora implementato"));
        assert_eq!(runtime_compat(&all, "linux", "pte")[0].reason, "non ancora implementato");
        // Not on this OS: not listed at all.
        assert!(runtime_compat(&all, "linux", "mlx").iter().all(|c| c.id != "mlx-lm" && c.id != "mlx-swift"));
        // Unsupported on this device (e.g. MLX on an Intel Mac): not listed either.
        let intel_mac = vec![rt("mlx-lm", "sidecar", "unsupported", &["mlx"], &["macos"])];
        assert!(runtime_compat(&intel_mac, "macos", "mlx").is_empty());
        assert_eq!(runtime_compat(&all, "linux", "litertlm")[0].reason, "serve il plugin nativo dell'app");
        assert!(runtime_compat(&all, "linux", "unknown-format").is_empty());
    }

    #[test]
    fn recommends_one_variant_per_the_contract() {
        // Q4_K_M wins among the variants with the best fit...
        let mut v = vec![
            variant("Q2_K", Some("Q2_K"), 1_000, "great"),
            variant("Q4_K_M", Some("Q4_K_M"), 2_500, "great"),
            variant("Q8_0", Some("Q8_0"), 4_000, "great"),
            variant("F16", Some("F16"), 8_000, "ok"),
        ];
        mark_recommended(&mut v);
        assert_eq!(v.iter().filter(|x| x.recommended).map(|x| x.id.as_str()).collect::<Vec<_>>(), ["Q4_K_M"]);
        // ...but a Q4_K_M that fits worse than another variant does not.
        let mut v = vec![
            variant("Q3_K_S", Some("Q3_K_S"), 1_800, "great"),
            variant("Q4_K_M", Some("Q4_K_M"), 2_500, "ok"),
            variant("Q5_K_M", Some("Q5_K_M"), 3_000, "ok"),
        ];
        mark_recommended(&mut v);
        assert_eq!(v.iter().filter(|x| x.recommended).map(|x| x.id.as_str()).collect::<Vec<_>>(), ["Q3_K_S"]);
        // No Q4_K_M: the largest of the best tier. Only `ok`: the largest `ok`.
        let mut v = vec![
            variant("Q5_K_M", Some("Q5_K_M"), 3_000, "ok"),
            variant("Q6_K", Some("Q6_K"), 3_600, "ok"),
            variant("Q8_0", Some("Q8_0"), 5_000, "tight"),
        ];
        mark_recommended(&mut v);
        assert_eq!(v.iter().filter(|x| x.recommended).map(|x| x.id.as_str()).collect::<Vec<_>>(), ["Q6_K"]);
        // Nothing fits: nothing is recommended; stale flags are cleared.
        let mut v = vec![variant("Q8_0", Some("Q8_0"), 50_000, "no"), variant("Q4_K_M", Some("Q4_K_M"), 25_000, "tight")];
        v[0].recommended = true;
        mark_recommended(&mut v);
        assert!(v.iter().all(|x| !x.recommended));
        // Repositories (not GGUF): the single variant.
        let mut v = vec![ModelVariant { format: "mlx".into(), ..variant("repo", None, 2_300, "great") }];
        mark_recommended(&mut v);
        assert!(v[0].recommended);
    }

    #[test]
    fn removing_a_shard_removes_the_whole_set_with_its_part_files() {
        let d = tempfile::tempdir().unwrap();
        let f = |n: &str| d.path().join(n);
        for n in [
            "big-Q8_0-00001-of-00003.gguf",
            "big-Q8_0-00002-of-00003.gguf",
            "big-Q8_0-00003-of-00003.gguf.part",
            "big-Q8_0-00003-of-00003.gguf.part.meta",
            "big-Q8_0-00001-of-00002.gguf", // another set with the same base
            "other-Q4_K_M.gguf",
            "solo.gguf",
        ] {
            std::fs::write(f(n), b"x").unwrap();
        }
        remove_file_or_shard_set(&f("big-Q8_0-00001-of-00003.gguf")).unwrap();
        let mut left: Vec<String> =
            std::fs::read_dir(d.path()).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
        left.sort();
        assert_eq!(left, ["big-Q8_0-00001-of-00002.gguf", "other-Q4_K_M.gguf", "solo.gguf"]);
        // A plain file takes only itself (and its own .part).
        std::fs::write(f("solo.gguf.part"), b"x").unwrap();
        remove_file_or_shard_set(&f("solo.gguf")).unwrap();
        assert!(!f("solo.gguf").exists() && !f("solo.gguf.part").exists() && f("other-Q4_K_M.gguf").exists());
    }

    #[test]
    fn picks_variants_by_id_label_quant_or_recommendation() {
        let mut v = vec![variant("Q4_K_M", Some("Q4_K_M"), 2_500, "great"), variant("Q8_0", Some("Q8_0"), 4_000, "great")];
        v[1].label = "Q8 grande".into();
        let d = RemoteModelDetail {
            model: RemoteModel {
                provider: "hf".into(),
                id: "a/b".into(),
                name: "b".into(),
                publisher: "a".into(),
                description: None,
                formats: vec![],
                tags: vec![],
                capabilities: vec![],
                downloads: None,
                likes: None,
                updated_at: None,
                license: None,
                gated: false,
                params_b: None,
                url: String::new(),
            },
            revision: "main".into(),
            variants: v,
        };
        assert_eq!(pick_variant(&d, "Q8_0").unwrap(), "Q8_0");
        assert_eq!(pick_variant(&d, "q8_0").unwrap(), "Q8_0");
        assert_eq!(pick_variant(&d, "Q8 grande").unwrap(), "Q8_0");
        assert!(matches!(pick_variant(&d, "IQ1_S"), Err(Error::NotFound(m)) if m.contains("Q4_K_M, Q8_0")));
        // Empty: needs a recommendation when there are several.
        assert!(matches!(pick_variant(&d, ""), Err(Error::Invalid(_))));
        let mut d2 = d.clone();
        d2.variants[0].recommended = true;
        assert_eq!(pick_variant(&d2, "").unwrap(), "Q4_K_M");
        d2.variants.truncate(1);
        assert_eq!(pick_variant(&d2, "").unwrap(), "Q4_K_M");
        d2.variants.clear();
        assert!(matches!(pick_variant(&d2, ""), Err(Error::NotFound(_))));
    }

    async fn engine_in(data: &Path) -> Engine {
        let ws = data.join("ws");
        Engine::new(EngineOptions {
            data_dir: Some(data.into()),
            workspace_root: Some(ws),
            mode: "embedded".into(),
            offline: true,
            ..Default::default()
        })
        .await
        .unwrap()
    }

    /// A minimal GGUF header (architecture qwen3, name "Qwen3 Test", Q4_K_M).
    fn tiny_gguf() -> Vec<u8> {
        fn kv(b: &mut Vec<u8>, key: &str, ty: u32, val: &[u8]) {
            b.extend((key.len() as u64).to_le_bytes());
            b.extend(key.as_bytes());
            b.extend(ty.to_le_bytes());
            b.extend(val);
        }
        fn string(s: &str) -> Vec<u8> {
            let mut v = (s.len() as u64).to_le_bytes().to_vec();
            v.extend(s.as_bytes());
            v
        }
        let mut b = b"GGUF".to_vec();
        b.extend(3u32.to_le_bytes());
        b.extend(0u64.to_le_bytes());
        b.extend(4u64.to_le_bytes());
        kv(&mut b, "general.architecture", 8, &string("qwen3"));
        kv(&mut b, "general.name", 8, &string("Qwen3 Test"));
        kv(&mut b, "qwen3.context_length", 4, &40960u32.to_le_bytes());
        kv(&mut b, "general.file_type", 4, &15u32.to_le_bytes());
        b
    }

    fn put(p: &Path, bytes: &[u8]) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, bytes).unwrap();
    }

    fn record(dir: &Path, model: &str, variant: &str, format: &str, files: &[&str]) {
        sidecar::upsert(
            dir,
            sidecar::Install {
                provider: "hf".into(),
                model: model.into(),
                variant: variant.into(),
                revision: "rev".into(),
                format: format.into(),
                quant: Some(variant.into()),
                files: files.iter().map(|f| sidecar::SidecarFile { path: f.to_string(), size_bytes: 1, sha256: None }).collect(),
                installed_at: "2026-01-01T00:00:00.000Z".into(),
            },
        )
        .unwrap();
    }

    #[tokio::test]
    async fn provider_credentials_persist_and_never_come_back() {
        let d = tempfile::tempdir().unwrap();
        let e = engine_in(d.path()).await;
        let ids: Vec<String> = e.model_providers().into_iter().map(|p| p.id).collect();
        assert_eq!(ids, ["catalog", "hf", "modelscope", "ollama", "url"]);
        let info = e.set_provider_auth("modelscope", Some(Some("ms_secret".into())), Some("http://127.0.0.1:9/".into())).await.unwrap();
        assert!(info.auth_configured);
        assert_eq!(info.endpoint, "http://127.0.0.1:9");
        assert!(!serde_json::to_string(&e.model_providers()).unwrap().contains("ms_secret"));
        assert!(e.audit().iter().any(|a| a.action == "model.provider" && !a.detail.contains("ms_secret")));
        assert!(e.set_provider_auth("ollama", Some(Some("x".into())), None).await.is_err(), "no token for a provider without auth");
        assert!(matches!(e.set_provider_auth("nope", None, None).await, Err(Error::NotFound(_))));
        assert!(e.set_provider_auth("modelscope", None, Some("ftp://x".into())).await.is_err());
        drop(e);
        // A new engine on the same data directory has them again.
        let e = engine_in(d.path()).await;
        let ms = e.model_providers().into_iter().find(|p| p.id == "modelscope").unwrap();
        assert!(ms.auth_configured);
        assert_eq!(ms.endpoint, "http://127.0.0.1:9");
        // Clearing both removes the stored document.
        e.set_provider_auth("modelscope", Some(None), Some(String::new())).await.unwrap();
        let ms = e.model_providers().into_iter().find(|p| p.id == "modelscope").unwrap();
        assert!(!ms.auth_configured);
        assert_eq!(ms.endpoint, "https://www.modelscope.cn");
        assert!(e.0.store.get_doc::<ProviderDoc>("model_provider", "modelscope").unwrap().is_none());
    }

    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    #[tokio::test]
    async fn native_model_becomes_selectable_and_answers_using_its_own_runtime() {
        let d = tempfile::tempdir().unwrap();
        let e = engine_in(d.path()).await;
        let id = "apple-fm-system";
        assert!(e.models().iter().all(|model| model.id != id));
        let backend =
            aiw_runtimes::scripted::ScriptedBackend::new(vec![aiw_runtimes::scripted::ScriptedBackend::text_turn("Ciao da Apple")]);
        e.register_native_runtime("apple-fm", std::sync::Arc::new(backend));
        let model = e.models().into_iter().find(|model| model.id == id).unwrap();
        assert_eq!(model.origin, "system");
        assert!(!model.removable && model.path.is_none());
        assert_eq!(model.runtimes, ["apple-fm"]);
        assert!(e.gateway_models().contains(&id.to_string()));
        assert_eq!(e.preview_system_model(id, "Ciao").await.unwrap(), "Ciao da Apple");
    }

    #[tokio::test]
    async fn lists_local_models_with_origin_fit_and_compat_and_other_apps_stores() {
        let d = tempfile::tempdir().unwrap();
        let e = engine_in(d.path()).await;
        let models = e.0.models_dir.clone();
        let g = tiny_gguf();
        put(&models.join("hf/acme/tiny/tiny-Q4_K_M.gguf"), &g);
        record(&models.join("hf/acme/tiny"), "acme/tiny", "Q4_K_M", "gguf", &["tiny-Q4_K_M.gguf"]);
        put(&models.join("old-Q8_0.gguf"), &g);
        let ollama = d.path().join("ollama");
        put(&ollama.join("blobs/sha256-aa"), &g);
        put(
            &ollama.join("manifests/registry.ollama.ai/library/qwen3/4b"),
            serde_json::json!({"layers": [{"mediaType": "application/vnd.ollama.image.model", "digest": "sha256:aa"}]})
                .to_string()
                .as_bytes(),
        );
        e.set_external_roots(aiw_models::ExternalRoots { ollama: Some(ollama), ..Default::default() });
        let all = e.models();
        let by = |id: &str| {
            all.iter().find(|m| m.id == id).unwrap_or_else(|| panic!("{id}: {:?}", all.iter().map(|m| &m.id).collect::<Vec<_>>())).clone()
        };
        let aiw = by("tiny-q4_k_m");
        assert_eq!((aiw.origin.as_str(), aiw.removable), ("aiw", true));
        assert_eq!(aiw.source.as_deref(), Some("hf:acme/tiny@rev#Q4_K_M"));
        assert!(!aiw.fit.is_empty() && !aiw.fit_detail.is_empty());
        assert!(aiw.runtime_compat.iter().any(|c| c.id == "llama-server"));
        assert_eq!(aiw.runtimes, aiw.runtime_compat.iter().map(|c| c.id.clone()).collect::<Vec<_>>());
        assert_eq!((by("old-q8_0").origin.as_str(), by("old-q8_0").removable), ("manual", true));
        let ol = by("ollama:qwen3:4b");
        assert_eq!((ol.origin.as_str(), ol.removable), ("ollama", false));
        // The resolver (profiles) sees external ids too.
        assert!((e.0.resolver)("ollama:qwen3:4b").is_some());
        // Other apps' models are never deleted.
        assert!(matches!(e.delete_model("ollama:qwen3:4b"), Err(Error::Invalid(m)) if m.contains("Ollama")));
        assert!(matches!(e.delete_model("nope"), Err(Error::NotFound(_))));
        // The catalog knows what is installed (exact match) and what can be downloaded.
        let cat = e.catalog();
        assert!(cat.iter().any(|c| c.id == "qwen3-0.6b" && !c.installed && c.downloadable && !c.runtime_compat.is_empty()));
        assert!(cat.iter().any(|c| c.id == "apple-fm-system" && !c.downloadable));
        assert!(cat.iter().find(|c| c.id == "qwen3-4b-mlx").unwrap().downloadable);
        put(&models.join("Qwen3-0.6B-Q8_0.gguf"), &g);
        put(&models.join("xQwen3-1.7B-Q8_0.gguf"), &g); // a suffix match must not mark qwen3-1.7b
        assert!(e.models().len() > all.len());
        let cat = e.catalog();
        assert!(cat.iter().find(|c| c.id == "qwen3-0.6b").unwrap().installed);
        assert!(!cat.iter().find(|c| c.id == "qwen3-1.7b").unwrap().installed);
        put(&models.join("hf/Qwen/Qwen3-4B-GGUF/Qwen3-4B-Q4_K_M.gguf"), &g);
        record(&models.join("hf/Qwen/Qwen3-4B-GGUF"), "Qwen/Qwen3-4B-GGUF", "Q4_K_M", "gguf", &["Qwen3-4B-Q4_K_M.gguf"]);
        e.models();
        assert!(e.catalog().iter().find(|c| c.id == "qwen3-4b").unwrap().installed);
    }

    #[tokio::test]
    async fn catalog_overlay_in_the_data_folder_adds_models_the_hub_can_pull() {
        let d = tempfile::tempdir().unwrap();
        let e = engine_in(d.path()).await;
        let mut v = serde_json::to_value(aiw_models::builtin_catalog().into_iter().find(|c| c.id == "qwen3-0.6b").unwrap()).unwrap();
        v["id"] = "nuovo-leggero".into();
        v["name"] = "Nuovo leggero".into();
        v["source"] = serde_json::json!({ "kind": "hf", "repo": "acme/nuovo-GGUF", "file": "nuovo-Q4_K_M.gguf" });
        std::fs::write(
            d.path().join(aiw_models::CATALOG_OVERLAY_FILE),
            serde_json::to_string(&vec![v, serde_json::json!({ "id": "rotto" })]).unwrap(),
        )
        .unwrap();
        let cat = e.catalog();
        let added = cat.iter().find(|c| c.id == "nuovo-leggero").expect("overlay entry is listed");
        assert!(added.downloadable && !added.runtime_compat.is_empty());
        assert!(!cat.iter().any(|c| c.id == "rotto"));
        assert_eq!(e.0.hub.catalog().target("nuovo-leggero").unwrap(), ("acme/nuovo-GGUF".to_string(), "nuovo-Q4_K_M.gguf".to_string()));
    }

    #[tokio::test]
    async fn deletes_one_variant_at_a_time_and_the_legacy_file() {
        let d = tempfile::tempdir().unwrap();
        let e = engine_in(d.path()).await;
        let models = e.0.models_dir.clone();
        let g = tiny_gguf();
        let repo = models.join("hf/acme/tiny");
        put(&repo.join("tiny-Q4_K_M.gguf"), &g);
        put(&repo.join("sub/tiny-Q8_0-00001-of-00002.gguf"), &g);
        put(&repo.join("sub/tiny-Q8_0-00002-of-00002.gguf"), b"x");
        put(&repo.join("mmproj-F16.gguf"), b"p");
        record(&repo, "acme/tiny", "Q4_K_M", "gguf", &["tiny-Q4_K_M.gguf", "mmproj-F16.gguf"]);
        record(
            &repo,
            "acme/tiny",
            "Q8_0",
            "gguf",
            &["sub/tiny-Q8_0-00001-of-00002.gguf", "sub/tiny-Q8_0-00002-of-00002.gguf", "mmproj-F16.gguf"],
        );
        put(&models.join("legacy-Q4_0.gguf"), &g);
        let repo_dir = models.join("hf/mlx-community/Qwen3-4B-4bit");
        put(&repo_dir.join("config.json"), b"{}");
        put(&repo_dir.join("model.safetensors"), b"w");
        record(&repo_dir, "mlx-community/Qwen3-4B-4bit", "repo", "mlx", &["config.json", "model.safetensors"]);
        let ids: Vec<String> = e.models().into_iter().map(|m| m.id).collect();
        assert_eq!(ids.len(), 4, "{ids:?}");

        let q4 = e.models().into_iter().find(|m| m.source.as_deref().is_some_and(|s| s.ends_with("#Q4_K_M"))).unwrap();
        e.delete_model(&q4.id).unwrap();
        assert!(!repo.join("tiny-Q4_K_M.gguf").exists());
        assert!(repo.join("sub/tiny-Q8_0-00001-of-00002.gguf").exists(), "the other variant stays");
        assert!(repo.join("mmproj-F16.gguf").exists(), "the projector is still used by the other variant");
        assert_eq!(sidecar::read(&repo).len(), 1);
        let q8 = e.models().into_iter().find(|m| m.source.as_deref().is_some_and(|s| s.ends_with("#Q8_0"))).expect("still listed");
        e.delete_model(&q8.id).unwrap();
        assert!(!repo.exists(), "the repo folder goes with its last variant");
        assert!(!models.join("hf/acme").exists(), "empty parents are pruned");
        assert!(models.join("hf/mlx-community").exists());

        e.delete_model("legacy-q4_0").unwrap();
        assert!(!models.join("legacy-Q4_0.gguf").exists());
        let mlx = e.models().into_iter().find(|m| m.format == "mlx").unwrap();
        e.delete_model(&mlx.id).unwrap();
        assert!(!repo_dir.exists() && !models.join("hf").exists());
        assert!(models.exists(), "the models directory itself stays");
        assert!(e.models().is_empty());
        assert_eq!(e.audit().iter().filter(|a| a.action == "model.delete").count(), 4);
    }

    fn record_url(dir: &Path, url: &str, file: &str) {
        sidecar::upsert(
            dir,
            sidecar::Install {
                provider: "url".into(),
                model: url.into(),
                variant: "file".into(),
                revision: "url".into(),
                format: "gguf".into(),
                quant: None,
                files: vec![sidecar::SidecarFile { path: file.into(), size_bytes: 1, sha256: None }],
                installed_at: "2026-01-01T00:00:00.000Z".into(),
            },
        )
        .unwrap();
    }

    #[tokio::test]
    async fn two_direct_urls_of_one_host_are_two_models_deleted_independently() {
        let d = tempfile::tempdir().unwrap();
        let e = engine_in(d.path()).await;
        let models = e.0.models_dir.clone();
        let g = tiny_gguf();
        // The layout the URL provider writes now: a folder per URL.
        let (a, b) = (models.join("url/example.com/alpha-1111aaaa"), models.join("url/example.com/beta-2222bbbb"));
        put(&a.join("alpha.gguf"), &g);
        put(&b.join("beta.gguf"), &g);
        record_url(&a, "http://example.com/alpha.gguf", "alpha.gguf");
        record_url(&b, "http://example.com/beta.gguf", "beta.gguf");
        let found = e.models();
        let sources: Vec<&str> = found.iter().filter_map(|m| m.source.as_deref()).collect();
        assert_eq!(found.len(), 2, "{sources:?}");
        assert!(sources.iter().any(|s| s.starts_with("url:http://example.com/alpha.gguf")), "{sources:?}");
        assert!(sources.iter().any(|s| s.starts_with("url:http://example.com/beta.gguf")), "{sources:?}");
        let alpha = found.iter().find(|m| m.source.as_deref().is_some_and(|s| s.contains("alpha"))).unwrap();
        e.delete_model(&alpha.id).unwrap();
        assert!(!a.exists(), "the folder of the deleted URL goes away");
        assert!(b.join("beta.gguf").is_file() && sidecar::read(&b).len() == 1, "the other URL is untouched");
        assert_eq!(e.models().len(), 1);
        let beta = e.models().remove(0);
        e.delete_model(&beta.id).unwrap();
        assert!(!models.join("url").exists(), "empty parents are pruned");
    }

    /// Records written before the folder-per-URL layout can share one folder (and the variant
    /// `file`): deleting one must still leave the other, files and record.
    #[tokio::test]
    async fn installs_that_share_a_folder_and_a_variant_name_do_not_delete_each_other() {
        let d = tempfile::tempdir().unwrap();
        let e = engine_in(d.path()).await;
        let models = e.0.models_dir.clone();
        let g = tiny_gguf();
        let dir = models.join("url/example.com");
        put(&dir.join("alpha.gguf"), &g);
        put(&dir.join("beta.gguf"), &g);
        record_url(&dir, "http://example.com/alpha.gguf", "alpha.gguf");
        record_url(&dir, "http://example.com/beta.gguf", "beta.gguf");
        assert_eq!(sidecar::read(&dir).len(), 2, "same variant, different model: two installs");
        let found = e.models();
        assert_eq!(found.len(), 2, "{found:#?}");
        let alpha = found.iter().find(|m| m.source.as_deref().is_some_and(|s| s.contains("alpha"))).unwrap();
        e.delete_model(&alpha.id).unwrap();
        assert!(!dir.join("alpha.gguf").exists());
        assert!(dir.join("beta.gguf").is_file(), "the other install's file is still there");
        let left = sidecar::read(&dir);
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].model, "http://example.com/beta.gguf");
        assert_eq!(e.models().len(), 1);
    }

    /// The Windows failure in miniature: the models directory is spelled one way (a link, or an 8.3
    /// short name) and its canonical form another. The walk up must still reach and prune the
    /// empty parents.
    #[cfg(unix)]
    #[tokio::test]
    async fn deleting_prunes_empty_parents_when_the_models_dir_is_not_spelled_canonically() {
        let d = tempfile::tempdir().unwrap();
        let real = d.path().join("real");
        std::fs::create_dir_all(&real).unwrap();
        let link = d.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let e = engine_in(&link).await;
        let models = e.0.models_dir.clone();
        assert_ne!(models.canonicalize().unwrap(), models, "the test needs a non-canonical spelling");
        let repo = models.join("hf/acme/tiny");
        put(&repo.join("tiny-Q4_K_M.gguf"), &tiny_gguf());
        record(&repo, "acme/tiny", "Q4_K_M", "gguf", &["tiny-Q4_K_M.gguf"]);
        let id = e.models().into_iter().next().unwrap().id;
        e.delete_model(&id).unwrap();
        assert!(!repo.exists());
        assert!(!models.join("hf").exists(), "empty parents are pruned");
        assert!(models.exists(), "the models directory itself stays");
        // The helper alone: a canonical stop and folders reached through the link.
        let deep = models.join("a/b/c");
        std::fs::create_dir_all(&deep).unwrap();
        prune_empty(&models.canonicalize().unwrap(), Some(&deep));
        assert!(!models.join("a").exists() && models.exists());
        // It never goes above `stop`, and never removes a folder that still has something in it.
        std::fs::create_dir_all(models.join("keep/x")).unwrap();
        put(&models.join("keep/file"), b"x");
        prune_empty(&models.canonicalize().unwrap(), Some(&models.join("keep/x")));
        assert!(models.join("keep").exists() && !models.join("keep/x").exists());
    }

    #[tokio::test]
    async fn never_deletes_through_a_link_to_the_outside() {
        let d = tempfile::tempdir().unwrap();
        let e = engine_in(d.path()).await;
        let models = e.0.models_dir.clone();
        let outside = d.path().join("outside");
        let g = tiny_gguf();
        put(&outside.join("big-Q4_K_M.gguf"), &g);
        #[cfg(unix)]
        {
            // A linked file: only the link goes away.
            std::os::unix::fs::symlink(outside.join("big-Q4_K_M.gguf"), models.join("big-Q4_K_M.gguf")).unwrap();
            let id = e.models().into_iter().find(|m| m.name == "Qwen3 Test").unwrap().id;
            e.delete_model(&id).unwrap();
            assert!(outside.join("big-Q4_K_M.gguf").exists(), "the target of a link survives");
            assert!(std::fs::symlink_metadata(models.join("big-Q4_K_M.gguf")).is_err());
            // A linked folder: its contents are outside the models directory.
            std::os::unix::fs::symlink(&outside, models.join("linked")).unwrap();
            let m = e.models().into_iter().find(|m| m.path.as_deref().is_some_and(|p| p.contains("linked"))).unwrap();
            assert!(matches!(e.delete_model(&m.id), Err(Error::Denied(_))));
            assert!(outside.join("big-Q4_K_M.gguf").exists());
        }
    }

    #[tokio::test]
    async fn v03_hf_file_pull_goes_straight_to_the_file_when_the_hub_is_unreachable() {
        let d = tempfile::tempdir().unwrap();
        let e = engine_in(d.path()).await;
        e.set_provider_auth("hf", None, Some("http://127.0.0.1:1".into())).await.unwrap();
        let p = e.pull_model(PullRequest::HfFile { repo: "acme/x-GGUF".into(), file: "x-Q4_K_M.gguf".into() }).await.unwrap();
        assert_eq!((p.provider.as_str(), p.model_ref.as_str(), p.variant.as_str(), p.files_total), ("hf", "acme/x-GGUF", "Q4_K_M", 1));
        assert!(Path::new(&p.dest).ends_with("hf/acme/x-GGUF"), "{}", p.dest);
        assert_eq!(p.file, "x-Q4_K_M.gguf");
        assert_eq!(e.cancel_download(&p.id).unwrap().status, "cancelled");
        assert!(e.audit().iter().any(|a| a.action == "model.pull"));
        // Bad input never reaches the network.
        let bad = |repo: &str, file: &str| PullRequest::HfFile { repo: repo.into(), file: file.into() };
        assert!(matches!(e.pull_model(bad("../x", "a.gguf")).await, Err(Error::Invalid(_))));
        assert!(matches!(e.pull_model(bad("a/b", "../a.gguf")).await, Err(Error::Invalid(_))));
        assert!(matches!(e.pull_model(bad("a/b", "")).await, Err(Error::Invalid(_))));
        assert!(matches!(e.pull_model(PullRequest::Catalog { id: "apple-fm-system".into() }).await, Err(Error::Invalid(_))));
        assert!(matches!(e.pull_model(PullRequest::Catalog { id: "nope".into() }).await, Err(Error::NotFound(_))));
        assert!(matches!(
            e.pull_model(PullRequest::Url { url: "ftp://x/y.gguf".into(), file_name: None, sha256: None }).await,
            Err(Error::Invalid(_))
        ));
        assert!(matches!(
            e.pull_model(PullRequest::Hub { provider: "nope".into(), model: "a/b".into(), variant: String::new(), revision: None }).await,
            Err(Error::NotFound(_))
        ));
    }

    #[tokio::test]
    async fn downloads_rescan_only_when_one_finishes() {
        let d = tempfile::tempdir().unwrap();
        let e = engine_in(d.path()).await;
        put(&e.0.models_dir.join("a-Q4_K_M.gguf"), &tiny_gguf());
        assert!(e.0.models.read().unwrap().is_empty(), "nothing scanned yet");
        e.downloads();
        assert!(e.0.models.read().unwrap().is_empty(), "polling alone does not rescan");
        // A finished download bumps the counter: the next poll rescans, and only that one.
        e.0.downloads_seen.store(u64::MAX, Ordering::SeqCst);
        e.downloads();
        assert_eq!(e.0.models.read().unwrap().len(), 1);
        put(&e.0.models_dir.join("b-Q4_K_M.gguf"), &tiny_gguf());
        e.downloads();
        assert_eq!(e.0.models.read().unwrap().len(), 1, "no new rescan without a new completion");
        assert!(matches!(e.cancel_download("dl_nope"), Err(Error::NotFound(_))));
        assert!(matches!(e.clear_download("dl_nope"), Err(Error::NotFound(_))));
    }

    #[tokio::test]
    async fn delete_model_uses_cached_entry_and_falls_back_to_rescan_when_missing() {
        let d = tempfile::tempdir().unwrap();
        let e = engine_in(d.path()).await;
        let g = tiny_gguf();
        // Dropped directly on disk without a prior `e.models()` call: delete_model falls back to rescan.
        let uncached = e.0.models_dir.join("uncached-Q4_K_M.gguf");
        put(&uncached, &g);
        assert!(e.0.models.read().unwrap().is_empty());
        e.delete_model("uncached-q4_k_m").unwrap();
        assert!(!uncached.exists());
        assert!(e.0.models.read().unwrap().is_empty());
        // Deleting a second time returns NotFound after the post-delete rescan cleared it.
        assert!(matches!(e.delete_model("uncached-q4_k_m"), Err(Error::NotFound(_))));
    }

    #[tokio::test]
    async fn delete_model_forgets_the_load_settings_saved_for_it() {
        let d = tempfile::tempdir().unwrap();
        let e = engine_in(d.path()).await;
        let file = e.0.models_dir.join("gone-Q4_K_M.gguf");
        let install = || {
            put(&file, &tiny_gguf());
            e.rescan_models().into_iter().find(|m| m.id == "gone-q4_k_m").unwrap()
        };
        let name = install().name;
        let config = ModelLoadConfig { ctx_size: Some(16384), ..Default::default() };
        e.set_model_load_config("gone-q4_k_m", config.clone()).unwrap();
        e.delete_model("gone-q4_k_m").unwrap();
        assert_eq!(e.model_load_config("gone-q4_k_m").unwrap(), None);
        // The same file installed again starts from the runtime defaults.
        assert_eq!(install().load_config, None);

        // Settings saved under the model's name (accepted by the API) go away too.
        assert_ne!(name, "gone-q4_k_m");
        e.set_model_load_config(&name, config).unwrap();
        e.delete_model("gone-q4_k_m").unwrap();
        install();
        assert_eq!(e.model_load_config(&name).unwrap(), None);
    }

    fn put_sparse_gguf(p: &Path, size_bytes: u64) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        let mut f = std::fs::File::create(p).unwrap();
        std::io::Write::write_all(&mut f, &tiny_gguf()).unwrap();
        f.set_len(size_bytes).unwrap();
    }

    #[tokio::test]
    async fn local_fit_uses_live_free_ram_while_catalog_fit_stays_static() {
        let d = tempfile::tempdir().unwrap();
        let e = engine_in(d.path()).await;
        let mut dev = e.device();
        dev.os = "linux".into();
        dev.arch = "x86_64".into();
        dev.memory_mb = 16 * 1024;
        dev.available_memory_mb = 12 * 1024;
        dev.accelerators.clear();
        e.set_device(dev);
        put_sparse_gguf(&e.0.models_dir.join("qwen-4g-Q4_K_M.gguf"), 4 * 1024 * 1024 * 1024);

        let free_mb = Arc::new(std::sync::atomic::AtomicU64::new(12 * 1024));
        let probe_mb = free_mb.clone();
        e.set_live_memory_probe(Arc::new(move || probe_mb.load(Ordering::SeqCst)), Duration::ZERO);

        let catalog_before = e.catalog().into_iter().find(|c| c.id == "qwen3-4b").unwrap().fit;
        let local_plenty = e.models().into_iter().find(|m| m.id == "qwen-4g-q4_k_m").unwrap();
        assert_eq!(local_plenty.fit, "great");

        free_mb.store(4 * 1024, Ordering::SeqCst);
        let local_low = e.models().into_iter().find(|m| m.id == "qwen-4g-q4_k_m").unwrap();
        assert_eq!(local_low.fit, "no");

        let catalog_after = e.catalog().into_iter().find(|c| c.id == "qwen3-4b").unwrap().fit;
        assert_eq!(catalog_after, catalog_before, "static catalog fit must ignore live free RAM");
    }

    #[tokio::test]
    async fn local_fit_accounts_for_larger_profile_context_matched_by_name_or_id() {
        let d = tempfile::tempdir().unwrap();
        let e = engine_in(d.path()).await;
        let mut dev = e.device();
        dev.os = "linux".into();
        dev.arch = "x86_64".into();
        dev.memory_mb = 16 * 1024;
        dev.available_memory_mb = 12 * 1024;
        dev.accelerators.clear();
        e.set_device(dev);
        put_sparse_gguf(&e.0.models_dir.join("qwen-4g-Q4_K_M.gguf"), 4 * 1024 * 1024 * 1024);

        let free_mb = Arc::new(std::sync::atomic::AtomicU64::new(12 * 1024));
        let probe_mb = free_mb.clone();
        e.set_live_memory_probe(Arc::new(move || probe_mb.load(Ordering::SeqCst)), Duration::ZERO);

        // Default 8192 context fits comfortably at 12 GB free RAM.
        assert_eq!(e.models().into_iter().find(|m| m.id == "qwen-4g-q4_k_m").unwrap().fit, "great");

        // A stored profile referencing the model by name with a 32K context pushes it to tight.
        let mut p = InferenceProfile {
            id: "prof-name".into(),
            name: "Long Context".into(),
            description: None,
            runtime_id: "llama-server".into(),
            model: "Qwen3 Test".into(),
            params: InferenceParams { context: Some(32_768), ..Default::default() },
        };
        e.0.store.put_doc("profile", &p.id, &p).unwrap();
        assert_eq!(e.models().into_iter().find(|m| m.id == "qwen-4g-q4_k_m").unwrap().fit, "tight");

        // Under 8 GB live free RAM, the same 32K context profile (now matched by id) no longer fits.
        p.model = "qwen-4g-q4_k_m".into();
        e.0.store.put_doc("profile", &p.id, &p).unwrap();
        free_mb.store(8 * 1024, Ordering::SeqCst);
        assert_eq!(e.models().into_iter().find(|m| m.id == "qwen-4g-q4_k_m").unwrap().fit, "no");
    }

    #[tokio::test]
    async fn model_load_config_persists_enriches_and_resets_without_mutating_runtime_settings() {
        let d = tempfile::tempdir().unwrap();
        let e = engine_in(d.path()).await;
        put_sparse_gguf(&e.0.models_dir.join("qwen-4g-Q4_K_M.gguf"), 4 * 1024 * 1024 * 1024);

        let rt_before = e.0.runtimes.settings("llama-server").unwrap();
        let cfg = ModelLoadConfig {
            ctx_size: Some(16_384),
            gpu_layers: Some(42),
            flash_attn: Some(true),
            cache_type: Some("q8_0".into()),
            threads: Some(8),
        };
        let saved = e.set_model_load_config("qwen-4g-q4_k_m", cfg.clone()).unwrap();
        assert_eq!(saved, cfg);
        assert_eq!(e.model_load_config("qwen-4g-q4_k_m").unwrap(), Some(cfg.clone()));

        // LocalModel enrichment attaches load_config.
        let model = e.models().into_iter().find(|m| m.id == "qwen-4g-q4_k_m").unwrap();
        assert_eq!(model.load_config, Some(cfg.clone()));

        // Global runtime settings remain untouched.
        assert_eq!(e.0.runtimes.settings("llama-server").unwrap(), rt_before);

        // Precedence: profile overrides win over model defaults, omitted profile fields inherit model defaults.
        let profile_params = InferenceParams { context: Some(32_768), ..Default::default() };
        let merged = aiw_runtimes::LoadOverrides::from_model_config(&cfg)
            .overlay(&aiw_runtimes::LoadOverrides::from_inference_params(&profile_params));
        assert_eq!(merged.ctx_size, Some(32_768));
        assert_eq!(merged.gpu_layers, Some(42));
        assert_eq!(merged.flash_attn, Some(true));
        assert_eq!(merged.cache_type.as_deref(), Some("q8_0"));
        assert_eq!(merged.threads, Some(8));

        // Reset deletes the stored doc and clears load_config on LocalModel.
        e.delete_model_load_config("qwen-4g-q4_k_m").unwrap();
        assert_eq!(e.model_load_config("qwen-4g-q4_k_m").unwrap(), None);
        let model_after = e.models().into_iter().find(|m| m.id == "qwen-4g-q4_k_m").unwrap();
        assert_eq!(model_after.load_config, None);
    }
}
