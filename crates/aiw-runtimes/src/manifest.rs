//! Declarative runtime manifests (ADR 0003).

use crate::thinking::ThinkingControl;
use aiw_core::locale::Locale;
use aiw_core::schema::SettingsSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

/// Localized overrides for a single runtime manifest field.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FieldLocale {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
}

/// Localized overrides for a runtime manifest (keyed by BCP 47 subtag, e.g. `"en"`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ManifestLocale {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub settings: BTreeMap<String, FieldLocale>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeManifest {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub vendor: Option<String>,
    /// embedded | sidecar | system | remote
    pub kind: String,
    #[serde(default)]
    pub description: String,
    pub platforms: Vec<String>,
    /// Optional CPU architecture gate (`aarch64`, `x86_64`); empty = any. MLX is `macos` and
    /// `aarch64` only: an Intel Mac must not offer it.
    #[serde(default)]
    pub arch: Vec<String>,
    #[serde(default)]
    pub accelerators: Vec<String>,
    #[serde(default)]
    pub formats: Vec<String>,
    /// openai | ollama | native | none (`none`: a helper process that is not a chat backend,
    /// e.g. the llama.cpp RPC worker). `ollama` = OpenAI adapter plus the native bits of
    /// [`crate::ollama`] (model listing from `/api/tags`).
    #[serde(default = "openai")]
    pub api: String,
    #[serde(default)]
    pub capabilities: Vec<String>,
    #[serde(default)]
    pub detect: Detect,
    #[serde(default)]
    pub launch: Option<Launch>,
    /// Endpoint of a server that may already be running outside AIW (Ollama, LM Studio…).
    #[serde(default)]
    pub external_endpoint: Option<String>,
    #[serde(default)]
    pub settings: SettingsSchema,
    #[serde(default)]
    pub install: BTreeMap<String, String>,
    /// Guided installation per OS (`macos`, `linux`, `windows`, `any`): a recipe AIW can run
    /// itself. Runtimes without one only show the `install` hint.
    #[serde(default)]
    pub installer: BTreeMap<String, Installer>,
    #[serde(default)]
    pub homepage: Option<String>,
    /// How LoRA adapters are given to the server. Without it the runtime refuses profiles that
    /// name adapters.
    #[serde(default)]
    pub adapters: Option<AdapterSupport>,
    /// What to do instead, for a runtime that cannot load an adapter at launch (shown with the
    /// refusal).
    #[serde(default)]
    pub adapter_hint: Option<String>,
    /// How the runtime lets a request switch reasoning on and off. Without it nothing is sent.
    #[serde(default)]
    pub thinking: ThinkingControl,
    /// Tie-break of the runtime router between runtimes that run a model equally well here
    /// (lower = preferred; see `aiw_engine::router`).
    #[serde(default = "default_route_priority")]
    pub route_priority: u32,
    /// Maximum context window declared by a remote/cloud provider manifest (tokens).
    #[serde(default)]
    pub max_context: Option<u32>,
    /// Privacy classification of a remote provider (`private_lan` | `cloud_zero_retention` | `cloud_standard`).
    #[serde(default)]
    pub privacy: Option<String>,
    /// Relative cost tier of a remote provider (`free` | `low` | `medium` | `high`).
    #[serde(default)]
    pub cost_tier: Option<String>,
    /// Optional per-locale overrides (`"en"`, etc.) for built-in manifests; user manifests omit it.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub i18n: BTreeMap<String, ManifestLocale>,
}

/// Priority of a runtime whose manifest does not say.
pub const DEFAULT_ROUTE_PRIORITY: u32 = 50;

fn default_route_priority() -> u32 {
    DEFAULT_ROUTE_PRIORITY
}

/// Launch arguments that load LoRA adapters (see [`crate::adapters`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AdapterSupport {
    /// `gguf` (a file), `mlx` or `peft` (a folder).
    pub format: String,
    /// Added once when at least one adapter is used.
    #[serde(default)]
    pub base_args: Vec<String>,
    /// Added for each adapter; `{path}` and `{name}` (the file or folder name) are replaced.
    pub args: Vec<String>,
    /// Like `args` for an adapter with a scale (`{scale}`). Empty: a scale is refused.
    #[serde(default)]
    pub scaled_args: Vec<String>,
    /// Most adapters at the same time.
    #[serde(default = "one")]
    pub max: usize,
}

fn one() -> usize {
    1
}

/// A recipe for installing a runtime from inside the app. Only package managers are supported
/// (no `curl | sh`), and the package names are validated before anything is run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Installer {
    /// `pip install` into the virtual environment AIW manages (`<root>/pyenv`).
    Pip { packages: Vec<String> },
    /// `brew install <formula>`.
    Brew { formula: String },
}

fn openai() -> String {
    "openai".into()
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Detect {
    /// Executables looked up in PATH (first match wins); setting `binary` overrides.
    #[serde(default)]
    pub binaries: Vec<String>,
    /// Python modules (`python3 -c "import x"`), for Python-only runtimes.
    #[serde(default)]
    pub python_modules: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Launch {
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    /// setting key → argument template; `{value}` is replaced. Booleans add the template only
    /// when true; arrays are appended verbatim; null/empty values are skipped.
    #[serde(default)]
    pub settings_args: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// Path appended to `http://127.0.0.1:{port}` for readiness checks, or `tcp` to only check
    /// that the port accepts connections.
    #[serde(default = "health")]
    pub health: String,
    /// Path of the OpenAI base (default `/v1`).
    #[serde(default = "v1")]
    pub api_base: String,
    #[serde(default = "ready_timeout")]
    pub ready_timeout_s: u64,
    /// The process daemonizes and returns immediately (e.g. `lms server start`).
    #[serde(default)]
    pub detached: bool,
    #[serde(default)]
    pub fixed_port: Option<u16>,
    /// Needs a model file (`{model_path}`) or a model name (`{model}`) to start.
    #[serde(default)]
    pub requires_model: bool,
    /// Name of the setting that carries the context window (default: `ctx_size`, then
    /// `max_model_len`, whichever is wired in `settings_args`). The context of the inference
    /// profile overrides it when the sidecar is started for that profile.
    #[serde(default)]
    pub ctx_setting: Option<String>,
}

fn health() -> String {
    "/health".into()
}
fn v1() -> String {
    "/v1".into()
}
fn ready_timeout() -> u64 {
    180
}

/// Settings that carry the context window when a launch recipe does not name one explicitly.
const CTX_SETTING_KEYS: [&str; 2] = ["ctx_size", "max_model_len"];

impl RuntimeManifest {
    pub fn supports_platform(&self, os: &str) -> bool {
        self.platforms.iter().any(|p| p == os || p == "any")
    }

    /// CPU architecture gate (`aarch64`, `x86_64`…); empty = any. Used for MLX, which needs
    /// Apple Silicon even though the OS is `macos`.
    pub fn supports_arch(&self, arch: &str) -> bool {
        self.arch.is_empty() || self.arch.iter().any(|a| a == arch)
    }

    /// The setting the profile context overrides, if this runtime has one.
    pub fn ctx_setting(&self) -> Option<String> {
        let launch = self.launch.as_ref()?;
        if let Some(k) = &launch.ctx_setting {
            return Some(k.clone());
        }
        CTX_SETTING_KEYS.iter().find(|k| launch.settings_args.contains_key(**k)).map(|k| k.to_string())
    }

    /// Applies the context window of an inference profile over `settings` (clamped to the range
    /// declared by the schema). Returns the value actually stored, or `None` when the runtime
    /// has no context setting.
    pub fn apply_ctx(&self, settings: &mut Map<String, Value>, ctx: u32) -> Option<u32> {
        let key = self.ctx_setting()?;
        let mut v = ctx as f64;
        if let Some(f) = self.settings.properties.get(&key) {
            if let Some(min) = f.minimum {
                v = v.max(min);
            }
            if let Some(max) = f.maximum {
                v = v.min(max);
            }
        }
        let v = v as u32;
        settings.insert(key, Value::from(v));
        Some(v)
    }

    /// The setting that carries the GPU layer offload count for a sidecar launch, if this runtime
    /// has one.
    pub fn gpu_layers_setting(&self) -> Option<String> {
        let launch = self.launch.as_ref()?;
        launch.settings_args.contains_key("gpu_layers").then(|| "gpu_layers".to_string())
    }

    /// Maps a routed GPU layer count (`-1` = full offload) into the schema range of this runtime's
    /// `gpu_layers` setting. Returns `None` when the runtime has no `gpu_layers` launch setting.
    pub fn resolve_gpu_layers(&self, gpu_layers: i32) -> Option<u32> {
        let key = self.gpu_layers_setting()?;
        let prop = self.settings.properties.get(&key);
        let min = prop.and_then(|f| f.minimum).unwrap_or(0.0).max(0.0);
        let max = prop.and_then(|f| f.maximum).unwrap_or(999.0).max(min);
        let v = if gpu_layers < 0 { max } else { (gpu_layers as f64).clamp(min, max) };
        Some(v as u32)
    }

    /// Applies a routed GPU layer count over `settings`, mapping `-1` (full offload) to the schema
    /// maximum (`999`) and clamping explicit counts to the schema range. Returns the value
    /// actually stored, or `None` when the runtime has no `gpu_layers` launch setting.
    pub fn apply_gpu_layers(&self, settings: &mut Map<String, Value>, gpu_layers: i32) -> Option<u32> {
        let key = self.gpu_layers_setting()?;
        let v = self.resolve_gpu_layers(gpu_layers)?;
        settings.insert(key, Value::from(v));
        Some(v)
    }

    /// The setting that toggles Flash Attention for a sidecar launch, if declared in `settings_args`.
    pub fn flash_attn_setting(&self) -> Option<String> {
        let launch = self.launch.as_ref()?;
        launch.settings_args.contains_key("flash_attn").then(|| "flash_attn".to_string())
    }

    /// Applies a Flash Attention override over `settings`. Returns the value stored, or `None` when
    /// the runtime has no `flash_attn` launch setting.
    pub fn apply_flash_attn(&self, settings: &mut Map<String, Value>, flash_attn: bool) -> Option<bool> {
        let key = self.flash_attn_setting()?;
        settings.insert(key, Value::Bool(flash_attn));
        Some(flash_attn)
    }

    /// The setting that configures KV cache quantization for a sidecar launch, if declared in `settings_args`.
    pub fn cache_type_setting(&self) -> Option<String> {
        let launch = self.launch.as_ref()?;
        launch.settings_args.contains_key("cache_type").then(|| "cache_type".to_string())
    }

    /// Validates a KV cache type against the manifest's `enum` choices (when declared). Returns
    /// `None` when the runtime has no `cache_type` launch setting or the value is not allowed.
    pub fn resolve_cache_type(&self, cache_type: &str) -> Option<String> {
        let key = self.cache_type_setting()?;
        let trimmed = cache_type.trim();
        if trimmed.is_empty() {
            return None;
        }
        if let Some(prop) = self.settings.properties.get(&key) {
            if let Some(vals) = &prop.enum_values {
                if !vals.is_empty() && !vals.iter().any(|c| c.as_str() == Some(trimmed)) {
                    return None;
                }
            }
        }
        Some(trimmed.to_string())
    }

    /// Applies a KV cache quantization override over `settings`. Returns the value stored, or `None`
    /// when the runtime has no `cache_type` launch setting or the value is invalid.
    pub fn apply_cache_type(&self, settings: &mut Map<String, Value>, cache_type: &str) -> Option<String> {
        let key = self.cache_type_setting()?;
        let v = self.resolve_cache_type(cache_type)?;
        settings.insert(key, Value::String(v.clone()));
        Some(v)
    }

    /// The setting that configures CPU thread count for a sidecar launch, if declared in `settings_args`.
    pub fn threads_setting(&self) -> Option<String> {
        let launch = self.launch.as_ref()?;
        launch.settings_args.contains_key("threads").then(|| "threads".to_string())
    }

    /// Clamps a CPU thread count to the manifest's schema range (`minimum`..=`maximum`). Returns
    /// `None` when the runtime has no `threads` launch setting.
    pub fn resolve_threads(&self, threads: u32) -> Option<u32> {
        let key = self.threads_setting()?;
        let mut v = threads as f64;
        if let Some(prop) = self.settings.properties.get(&key) {
            if let Some(min) = prop.minimum {
                v = v.max(min);
            }
            if let Some(max) = prop.maximum {
                v = v.min(max);
            }
        }
        Some(v.max(1.0) as u32)
    }

    /// Applies a CPU thread count override over `settings`, clamped to schema bounds. Returns the
    /// value stored, or `None` when the runtime has no `threads` launch setting.
    pub fn apply_threads(&self, settings: &mut Map<String, Value>, threads: u32) -> Option<u32> {
        let key = self.threads_setting()?;
        let v = self.resolve_threads(threads)?;
        settings.insert(key, Value::from(v));
        Some(v)
    }
    pub fn installer_for(&self, os: &str) -> Option<&Installer> {
        self.installer.get(os).or_else(|| self.installer.get("any"))
    }
    pub fn install_hint(&self, os: &str) -> Option<String> {
        self.install.get(os).or_else(|| self.install.get("any")).cloned()
    }

    /// Returns a copy of this manifest with `name`, `description`, and `settings.properties`
    /// localized for `locale` when an `i18n` entry exists. User manifests without `i18n` are
    /// returned unchanged.
    pub fn localized(&self, locale: Locale) -> Self {
        let mut out = self.clone();
        let Some(ov) = self.i18n.get(locale.as_str()) else {
            return out;
        };
        if let Some(name) = &ov.name {
            out.name = name.clone();
        }
        if let Some(desc) = &ov.description {
            out.description = desc.clone();
        }
        for (key, field_ov) in &ov.settings {
            if let Some(prop) = out.settings.properties.get_mut(key) {
                if let Some(t) = &field_ov.title {
                    prop.title = Some(t.clone());
                }
                if let Some(d) = &field_ov.description {
                    prop.description = Some(d.clone());
                }
                if let Some(p) = &field_ov.placeholder {
                    prop.placeholder = Some(p.clone());
                }
            }
        }
        out
    }
}

/// Expands placeholders in launch arguments.
pub fn expand_args(launch: &Launch, settings: &Map<String, Value>, vars: &BTreeMap<String, String>) -> Vec<String> {
    let subst = |t: &str| -> String {
        let mut s = t.to_string();
        for (k, v) in vars {
            s = s.replace(&format!("{{{k}}}"), v);
        }
        s
    };
    let mut out: Vec<String> = launch.args.iter().map(|a| subst(a)).collect();
    for (key, template) in &launch.settings_args {
        let Some(v) = settings.get(key) else { continue };
        match v {
            Value::Null => {}
            Value::Bool(true) => out.extend(template.iter().map(|t| subst(t))),
            Value::Bool(false) => {}
            Value::Array(items) => out.extend(items.iter().map(|i| i.as_str().map(String::from).unwrap_or_else(|| i.to_string()))),
            Value::String(s) if s.is_empty() || s == "auto" => {}
            other => {
                let value = other.as_str().map(String::from).unwrap_or_else(|| other.to_string());
                out.extend(template.iter().map(|t| subst(&t.replace("{value}", &value))));
            }
        }
    }
    out
}

/// Expands the `env` templates of a launch recipe. An entry whose template references a
/// placeholder that has no (or an empty) value is skipped instead of exporting a literal
/// `{ctx_size}` or an empty variable: Ollama's `OLLAMA_CONTEXT_LENGTH` must stay unset when no
/// context was requested, so the server keeps its own default.
pub fn expand_env(launch: &Launch, vars: &BTreeMap<String, String>) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for (name, template) in &launch.env {
        let mut value = template.clone();
        let mut skip = false;
        for key in placeholders(template) {
            match vars.get(&key) {
                Some(v) if !v.is_empty() => value = value.replace(&format!("{{{key}}}"), v),
                _ => skip = true,
            }
        }
        if !skip {
            out.push((name.clone(), value));
        }
    }
    out
}

/// `{identifier}` placeholders of a template, in order.
fn placeholders(template: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        let Some(len) = rest[open..].find('}') else { break };
        let key = &rest[open + 1..open + len];
        if !key.is_empty() && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            out.push(key.to_string());
        }
        rest = &rest[open + len + 1..];
    }
    out
}

/// Built-in catalog shipped in the binary.
pub fn builtin() -> Vec<RuntimeManifest> {
    serde_json::from_str(include_str!("../manifests/builtin.json")).expect("builtin runtime manifests are valid")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn manifests_say_how_each_runtime_takes_the_reasoning_switch() {
        use crate::thinking::ThinkingStyle::*;
        let style = |id: &str| builtin().into_iter().find(|m| m.id == id).unwrap().thinking;
        assert_eq!(style("llama-server").style, TemplateKwargs);
        assert_eq!(style("llama-server").budget_field.as_deref(), Some("reasoning_budget_tokens"));
        assert_eq!(style("ollama").style, ReasoningEffort);
        assert_eq!(style("llama-embedded").style, PromptSuffix);
        // System models, remote endpoints and runtimes whose switch is not documented get nothing.
        for id in ["apple-fm", "gemini-nano", "phi-silica", "remote-openai", "sglang"] {
            assert_eq!(style(id).style, crate::thinking::ThinkingStyle::None, "{id}");
        }
    }

    #[test]
    fn builtin_catalog_is_valid_and_covers_every_platform() {
        let all = builtin();
        assert!(all.len() >= 25, "catalog has {} runtimes", all.len());
        for os in ["windows", "macos", "linux", "android", "ios"] {
            assert!(all.iter().filter(|m| m.supports_platform(os)).count() >= 4, "few runtimes for {os}");
        }
        let mut ids: Vec<_> = all.iter().map(|m| &m.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), all.len(), "duplicate ids");
        for m in &all {
            // `api: "none"`: an executable run per use (Piper), not a server to connect to.
            if m.kind == "sidecar" && m.api != "none" {
                assert!(m.launch.is_some() || m.external_endpoint.is_some(), "{} has no way to connect", m.id);
            }
        }
    }

    #[test]
    fn expands_llama_server_arguments() {
        let m = builtin().into_iter().find(|m| m.id == "llama-server").unwrap();
        let settings =
            m.settings.resolve(json!({"ctx_size": 4096, "flash_attn": true, "extra_args": ["--mlock"]}).as_object().unwrap()).unwrap();
        let vars = BTreeMap::from([
            ("port".to_string(), "9000".to_string()),
            ("model_path".to_string(), "/m/q.gguf".to_string()),
            ("model".to_string(), "q".to_string()),
        ]);
        let args = expand_args(m.launch.as_ref().unwrap(), &settings, &vars);
        let joined = args.join(" ");
        assert!(joined.contains("--port 9000"), "{joined}");
        assert!(joined.contains("-m /m/q.gguf"), "{joined}");
        assert!(joined.contains("-c 4096"), "{joined}");
        assert!(joined.contains("--flash-attn on"), "{joined}");
        assert!(joined.ends_with("--mlock") || joined.contains("--mlock"), "{joined}");
    }

    #[test]
    fn rpc_worker_binds_where_asked_and_checks_tcp() {
        let m = builtin().into_iter().find(|m| m.id == "llama-rpc-worker").unwrap();
        let launch = m.launch.as_ref().unwrap();
        assert_eq!(launch.health, "tcp");
        let settings = json!({"bind": "0.0.0.0", "cache": true, "device": ""}).as_object().unwrap().clone();
        let vars: BTreeMap<String, String> =
            [("bind".to_string(), "0.0.0.0".to_string()), ("port".to_string(), "50052".to_string())].into();
        assert_eq!(expand_args(launch, &settings, &vars), vec!["-H", "0.0.0.0", "-p", "50052", "-c"]);
    }

    #[test]
    fn remote_openai_manifest_declares_hybrid_cloud_metadata() {
        let all = builtin();
        let remote = all.iter().find(|m| m.id == "remote-openai").unwrap();
        assert!(remote.capabilities.iter().any(|c| c == "reasoning"));
        assert!(remote.capabilities.iter().any(|c| c == "vision"));
        assert!(remote.capabilities.iter().any(|c| c == "tools"));
        assert_eq!(remote.max_context, Some(128_000));
        assert_eq!(remote.privacy.as_deref(), Some("cloud_standard"));
        assert_eq!(remote.cost_tier.as_deref(), Some("medium"));
        for key in ["default_model", "plan_model", "vision_model", "long_context_model", "max_context", "privacy", "cost_tier"] {
            assert!(remote.settings.properties.contains_key(key), "missing remote-openai setting {key}");
        }
        let peer = all.iter().find(|m| m.id == "aiw-peer").unwrap();
        assert_eq!(peer.privacy.as_deref(), Some("private_lan"));
        assert_eq!(peer.cost_tier.as_deref(), Some("free"));
    }

    #[test]
    fn builtin_manifests_localize_to_english_and_preserve_custom_manifests() {
        let all = builtin();
        assert_eq!(all.len(), 34);
        for m in &all {
            let en = m.localized(Locale::En);
            assert!(!en.description.is_empty(), "empty English description for {}", m.id);
            assert_ne!(en.description, m.description, "English description unchanged from Italian for {}", m.id);
            for (key, it_prop) in &m.settings.properties {
                let en_prop = &en.settings.properties[key];
                if it_prop.description.is_some() {
                    assert_ne!(en_prop.description, it_prop.description, "English description unchanged for {}.{}", m.id, key);
                }
            }
        }
        let remote_en = all.iter().find(|m| m.id == "remote-openai").unwrap().localized(Locale::En);
        assert_eq!(remote_en.name, "OpenAI-compatible endpoint");
        assert_eq!(remote_en.settings.properties["api_key"].title.as_deref(), Some("API key (optional)"));
        assert_eq!(remote_en.settings.properties["privacy_mode"].title.as_deref(), Some("Privacy mode"));

        // A user manifest without an i18n block is returned verbatim.
        let mut custom = all[0].clone();
        custom.id = "custom-rt".into();
        custom.name = "My Custom Runtime".into();
        custom.description = "Custom raw description".into();
        custom.i18n.clear();
        let custom_en = custom.localized(Locale::En);
        assert_eq!(custom_en.name, "My Custom Runtime");
        assert_eq!(custom_en.description, "Custom raw description");
    }
}
