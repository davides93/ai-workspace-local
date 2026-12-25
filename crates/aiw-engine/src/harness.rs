//! Harness store, PR 2a (design `harness-definitivo-design.md` §7): immutable versions of a harness on disk, the active one,
//! and the `Engine` API on top. No endpoint, CLI or UI yet; the serde types come with the endpoints.
//!
//! Layout: `<data>/harness/<id>/v<N>/` holds the tree and `HARNESS.toml` (written by the store); `<id>/active` holds `"N\n"`,
//! written to a temporary file and renamed. A version is written in `<id>/.tmp-<uuid>/` and renamed to `v<N>`; it is never
//! rewritten. A `static Mutex` serializes every write.
//!
//! Choices where the specification was open (the simplest was taken):
//! - `harness_version` returns the tree **without** `HARNESS.toml` (so it can be edited and saved again: a save with that file is
//!   `Invalid`). The manifest of a new version copies scope and agent from `v0` (the oldest version); origin and parent are
//!   the arguments.
//! - Validation checks the tree without the manifest, before the first byte is written. An origin that the manifest does not
//!   accept is `Invalid`.
//! - The import is refused with `Conflict` when a harness of that agent exists (its `v0` names the agent); the agent must exist.
//! - `harness_activate` with a corrupt `active` file reads it as "no active version".
//! - A directory entry in a version that is not a regular file or a directory (a link, a socket) is `Invalid` on read;
//!   so is a link in place of `<id>` or `v<N>`.
//! - PR 3a adapters (`harness_list`, `harness_summary`, `harness_version_files`, `harness_save_files`) use `aiw-core` types;
//!   the summary reads the manifest of `v0` and takes the scope from it; a list skips ids and manifests that do not read.
//! - PR 3b (runner link): `effective_prompt` is pure (the loader is a closure, never called for an agent without a binding);
//!   `with_harness` is applied only in `session_agent` (simple agent branch) and in the sub-agent start of `host.rs`, never in
//!   `build_input_at`. A binding in mode `none` is read as no binding. `save_agent` keeps the stored binding when the
//!   saved profile has none. `Own` / `Inherit` refer to the active version; an empty `prompt.md` (after trim) is "absent".
//!   `set_agent_harness` with `inherit` needs a `Domain` harness; domain scope is checked on the manifest of `v0`.
//! - Version folders are `v0` or `v` + digits without a leading zero; `import` is an origin of `v0` only; a `parent` must be
//!   an existing version of the same harness.

use crate::traces::Redactor;
use crate::Engine;
use aiw_agent::harness_tree::{
    normalize_path, validate, HarnessManifest, HarnessRef, HarnessTree, Issue, Scope, ValidateCtx, ALWAYS_ON_MAX_CHARS, MANIFEST_FILE,
};
use aiw_core::api::{AgentHarnessBinding, AgentProfile, HarnessMode, HarnessRefInfo, HarnessSummary, HarnessVersionFiles};
use aiw_core::{ids::new_id, Error, Result};
use aiw_runtimes::privacy::PrivacyMasker;
use std::borrow::Cow;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Serializes every write of the store (and the check-then-write of `activate`).
static WRITE: Mutex<()> = Mutex::new(());

/// True when `text` holds a secret (a known value or a credential pattern) or personal data.
pub(crate) fn secret_scan(known: Vec<String>) -> impl Fn(&str) -> bool {
    let redactor = Redactor::new(known.clone());
    move |t: &str| {
        if redactor.apply(t) != t {
            return true;
        }
        let mut m = PrivacyMasker::with_home_dir(known.clone(), None, true);
        m.mask_text(t);
        m.masked_pii() + m.redacted_secrets() > 0
    }
}

/// `dir` must be a real directory: missing is `NotFound`, a link (or anything else) is `Invalid`.
fn check_real_dir(dir: &Path, missing: impl FnOnce() -> String) -> Result<()> {
    match std::fs::symlink_metadata(dir) {
        Ok(m) if m.is_dir() => Ok(()),
        Ok(_) => Err(Error::Invalid(format!("non è una cartella regolare: {}", dir.display()))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(Error::NotFound(missing())),
        Err(e) => Err(e.into()),
    }
}

fn valid_id(id: &str) -> bool {
    id.strip_prefix("hrn_").is_some_and(|h| h.len() == 20 && h.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
}

fn issues_error(issues: &[Issue]) -> Error {
    let list: Vec<String> = issues.iter().map(|i| format!("{}: {}", i.code.as_str(), i.path)).collect();
    // The same problems as data, so a client can say them in its own language without reading the sentence.
    let issues: Vec<_> = issues.iter().map(|i| serde_json::json!({"code": i.code.as_str(), "path": i.path})).collect();
    let mut params = serde_json::Map::new();
    params.insert("issues".into(), issues.into());
    params.insert("limit".into(), ALWAYS_ON_MAX_CHARS.into());
    Error::Invalid(format!("harness non valido: {}", list.join(", "))).with_code("harness_invalid", params)
}

fn read_tree(dir: &Path) -> Result<HarnessTree> {
    fn walk(root: &Path, dir: &Path, tree: &mut HarnessTree) -> Result<()> {
        for entry in std::fs::read_dir(dir)? {
            let path = entry?.path();
            let meta = std::fs::symlink_metadata(&path)?;
            if meta.is_dir() {
                walk(root, &path, tree)?;
            } else if meta.is_file() {
                let rel = path.strip_prefix(root).map_err(|e| Error::Invalid(e.to_string()))?;
                let rel = rel.to_string_lossy().replace('\\', "/");
                if rel == MANIFEST_FILE {
                    continue;
                }
                let text = std::fs::read_to_string(&path)?;
                tree.insert(&rel, text).map_err(Error::Invalid)?;
            } else {
                return Err(Error::Invalid(format!("non è un file regolare: {}", path.display())));
            }
        }
        Ok(())
    }
    let mut tree = HarnessTree::default();
    walk(dir, dir, &mut tree)?;
    Ok(tree)
}

fn write_tree(dir: &Path, tree: &HarnessTree, manifest: &str) -> Result<()> {
    for (rel, text) in &tree.files {
        let rel = normalize_path(rel).map_err(Error::Invalid)?;
        let path = dir.join(&rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, text.as_bytes())?;
    }
    std::fs::write(dir.join(MANIFEST_FILE), manifest)?;
    Ok(())
}

/// The system prompt an agent runs with. Pure: `load` (id → manifest of `v0` and the active tree) is called only for a binding in
/// mode `own` or `inherit`. Any failure or mismatch falls back to the agent's own `system_prompt`, with a warning.
pub(crate) fn effective_prompt<'a>(a: &'a AgentProfile, load: impl FnOnce(&str) -> Result<(HarnessManifest, HarnessTree)>) -> Cow<'a, str> {
    let fallback = Cow::Borrowed(a.system_prompt.as_str());
    let Some(b) = a.harness.as_ref().filter(|b| b.mode != HarnessMode::Off) else { return fallback };
    let Some(id) = b.harness_id.as_deref() else {
        tracing::warn!(agent = %a.id, "harness: collegamento senza id, uso il prompt dell'agente");
        return fallback;
    };
    let (manifest, tree) = match load(id) {
        Ok(x) => x,
        Err(e) => {
            tracing::warn!(agent = %a.id, harness = id, "harness: non letto ({e}), uso il prompt dell'agente");
            return fallback;
        }
    };
    let prompt = tree.files.get("prompt.md").filter(|p| !p.trim().is_empty());
    match (b.mode, manifest.scope, prompt) {
        (HarnessMode::Own, Scope::Agent, Some(p)) if manifest.agent_id.as_deref() == Some(a.id.as_str()) => Cow::Owned(p.clone()),
        (HarnessMode::Inherit, Scope::Domain, Some(p)) => {
            let head = match manifest.domain.as_deref().filter(|d| !d.trim().is_empty()) {
                Some(d) => format!("# Metodo di lavoro ({d})"),
                None => "# Metodo di lavoro".to_string(),
            };
            Cow::Owned(format!("{}\n\n{head}\n{}", a.system_prompt.trim_end(), p.trim()))
        }
        _ => {
            tracing::warn!(agent = %a.id, harness = id, "harness: scope o prompt.md non validi, uso il prompt dell'agente");
            fallback
        }
    }
}

impl Engine {
    /// The manifest of `v0` and the tree of the active version of harness `id`.
    pub(crate) fn harness_active_tree(&self, id: &str) -> Result<(HarnessManifest, HarnessTree)> {
        let dir = self.harness_dir(id)?;
        check_real_dir(&dir.join("v0"), || format!("harness {id} non trovato"))?;
        let text = std::fs::read_to_string(dir.join("v0").join(MANIFEST_FILE))
            .map_err(|_| Error::NotFound(format!("harness {id} non trovato")))?;
        let manifest = HarnessManifest::parse(&text).map_err(Error::Invalid)?;
        let n = read_active(&dir).ok_or_else(|| Error::NotFound(format!("harness {id}: nessuna versione attiva")))?;
        // Only `prompt.md` matters here: do not read the whole tree on every session start.
        let vdir = dir.join(format!("v{n}"));
        check_real_dir(&vdir, || format!("harness {id} v{n} non trovato"))?;
        let mut tree = HarnessTree::default();
        let file = vdir.join("prompt.md");
        if std::fs::symlink_metadata(&file).map(|m| m.is_file()).unwrap_or(false) {
            if let Ok(text) = std::fs::read_to_string(&file) {
                tree.insert("prompt.md", text).map_err(Error::Invalid)?;
            }
        }
        Ok((manifest, tree))
    }

    /// `a` with the prompt of its harness; an agent without a binding is returned untouched (no I/O).
    pub(crate) fn with_harness(&self, mut a: AgentProfile) -> AgentProfile {
        if a.harness.is_none() {
            return a;
        }
        if let Cow::Owned(p) = effective_prompt(&a, |id| self.harness_active_tree(id)) {
            a.system_prompt = p;
        }
        a
    }

    /// The binding of agent `id` (`none` when it has none).
    pub fn agent_harness(&self, id: &str) -> Result<AgentHarnessBinding> {
        Ok(self.agent(id)?.harness.unwrap_or_default())
    }

    /// Checks a binding for agent `id`: harness exists, fits the mode and has an active version. `none` is always valid.
    pub(crate) fn check_harness_binding(&self, id: &str, b: &AgentHarnessBinding) -> Result<()> {
        if b.mode == HarnessMode::Off {
            return Ok(());
        }
        let hid = b.harness_id.as_deref().ok_or_else(|| Error::Invalid("harness_id mancante".into()))?;
        let s = self.harness_summary(hid)?;
        let fits = match b.mode {
            HarnessMode::Own => s.scope == "agent" && s.agent_id.as_deref() == Some(id),
            _ => s.scope == "domain",
        };
        if !fits {
            return Err(Error::Unsupported(format!("l'harness {hid} non è adatto alla modalità scelta per l'agente {id}")));
        }
        if s.active.is_none() {
            return Err(Error::Unsupported(format!("l'harness {hid} non ha una versione attiva")));
        }
        Ok(())
    }

    /// Sets the binding of agent `id`; `none` removes it. Checks the harness exists, fits the mode and has an active version.
    pub fn set_agent_harness(&self, id: &str, b: AgentHarnessBinding) -> Result<AgentHarnessBinding> {
        let mut agent = self.agent(id)?;
        self.check_harness_binding(id, &b)?;
        agent.harness = (b.mode != HarnessMode::Off).then_some(b);
        let stored = agent.harness.clone().unwrap_or_default();
        self.0.store.put_doc("agent", id, &agent)?;
        self.audit_user("agent.harness", &format!("{id} {:?}", stored.mode));
        Ok(stored)
    }

    fn harness_root(&self) -> PathBuf {
        self.0.dirs.root.join("harness")
    }

    /// The folder of harness `id`: `NotFound` for a bad id or a missing folder, `Invalid` when it is a link.
    fn harness_dir(&self, id: &str) -> Result<PathBuf> {
        if !valid_id(id) {
            return Err(Error::NotFound(format!("harness {id:?} non trovato")));
        }
        let dir = self.harness_root().join(id);
        check_real_dir(&dir, || format!("harness {id} non trovato"))?;
        Ok(dir)
    }

    fn harness_issues(&self, tree: &HarnessTree, agent_tools: Option<BTreeSet<String>>) -> Vec<Issue> {
        let scan = secret_scan(self.known_secrets());
        let ctx = ValidateCtx { always_on_limit: ALWAYS_ON_MAX_CHARS, agent_tools, hook_catalog: BTreeSet::new(), secret_scan: &scan };
        validate(tree, &ctx)
    }

    /// Writes `tree` as the next version of `dir` (a harness folder) and returns N. Called with the write lock held.
    fn harness_write_next(&self, dir: &Path, tree: &HarnessTree, manifest: &HarnessManifest) -> Result<u32> {
        let text = manifest.render().map_err(Error::Invalid)?;
        HarnessManifest::parse(&text).map_err(Error::Invalid)?;
        std::fs::create_dir_all(dir)?;
        let n = versions_in(dir).last().map_or(0, |m| m + 1);
        let tmp = dir.join(format!(".tmp-{}", uuid::Uuid::new_v4().simple()));
        let res = std::fs::create_dir(&tmp)
            .map_err(Error::from)
            .and_then(|_| write_tree(&tmp, tree, &text))
            .and_then(|_| std::fs::rename(&tmp, dir.join(format!("v{n}"))).map_err(Error::from));
        if res.is_err() {
            let _ = std::fs::remove_dir_all(&tmp);
        }
        res.map(|_| n)
    }

    /// Creates `v0` of the agent's harness (scope agent, origin `import`): only `prompt.md`, the system prompt verbatim.
    /// It becomes the active version. A second import of the same agent is a `Conflict`.
    pub fn harness_import_agent(&self, agent_id: &str) -> Result<String> {
        let agent = self.agent(agent_id)?;
        let mut tree = HarnessTree::default();
        tree.insert("prompt.md", agent.system_prompt.clone()).map_err(Error::Invalid)?;
        let tools = (!agent.tools.iter().any(|t| t == "*")).then(|| agent.tools.iter().cloned().collect());
        let issues: Vec<Issue> = self
            .harness_issues(&tree, tools)
            .into_iter()
            .filter(|i| i.code != aiw_agent::harness_tree::IssueCode::AlwaysOnTooLong)
            .collect();
        if !issues.is_empty() {
            return Err(issues_error(&issues));
        }
        let _g = WRITE.lock().unwrap_or_else(|e| e.into_inner());
        if self.harness_of_agent(agent_id).is_some() {
            return Err(Error::Conflict(format!("l'agente {agent_id} ha già un harness")));
        }
        let id = new_id("hrn");
        let manifest = HarnessManifest {
            id: id.clone(),
            scope: Scope::Agent,
            agent_id: Some(agent_id.to_string()),
            domain: None,
            parent: None,
            origin: "import".into(),
        };
        let dir = self.harness_root().join(&id);
        let n = self.harness_write_next(&dir, &tree, &manifest)?;
        write_active(&dir, n)?;
        self.audit_user("harness_import", &format!("{id} agente {agent_id}"));
        Ok(id)
    }

    fn harness_of_agent(&self, agent_id: &str) -> Option<String> {
        for entry in std::fs::read_dir(self.harness_root()).ok()?.flatten() {
            let id = entry.file_name().to_string_lossy().to_string();
            let Ok(text) = std::fs::read_to_string(entry.path().join("v0").join(MANIFEST_FILE)) else { continue };
            if HarnessManifest::parse(&text).ok().is_some_and(|m| m.agent_id.as_deref() == Some(agent_id)) {
                return Some(id);
            }
        }
        None
    }

    /// Saves `tree` as the next version (max + 1), without activating it.
    pub fn harness_save_version(&self, id: &str, tree: HarnessTree, origin: &str, parent: Option<HarnessRef>) -> Result<u32> {
        let dir = self.harness_dir(id)?;
        if tree.files.contains_key(MANIFEST_FILE) {
            return Err(Error::Invalid(format!("{MANIFEST_FILE} non va nell'albero: lo scrive lo store")));
        }
        if origin == "import" {
            return Err(Error::Invalid("l'origine `import` è ammessa solo per v0".into()));
        }
        let _g = WRITE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(p) = &parent {
            if p.harness_id != id || !versions_in(&dir).contains(&p.version) {
                return Err(Error::Invalid(format!("parent {}@v{} non esiste in questo harness", p.harness_id, p.version)));
            }
        }
        check_real_dir(&dir.join("v0"), || format!("harness {id} non trovato"))?;
        let text = std::fs::read_to_string(dir.join("v0").join(MANIFEST_FILE))
            .map_err(|_| Error::NotFound(format!("harness {id} non trovato")))?;
        let base = HarnessManifest::parse(&text).map_err(Error::Invalid)?;
        let tools = match &base.agent_id {
            Some(a) => match self.agent(a) {
                Ok(p) if !p.tools.iter().any(|t| t == "*") => Some(p.tools.iter().cloned().collect()),
                _ => None,
            },
            None => None,
        };
        let issues = self.harness_issues(&tree, tools);
        if !issues.is_empty() {
            return Err(issues_error(&issues));
        }
        let manifest = HarnessManifest { origin: origin.to_string(), parent, ..base };
        let n = self.harness_write_next(&dir, &tree, &manifest)?;
        self.audit_user("harness_save", &format!("{id} v{n} origine {origin}"));
        Ok(n)
    }

    /// The tree of version `n` (without `HARNESS.toml`).
    pub fn harness_version(&self, id: &str, n: u32) -> Result<HarnessTree> {
        let dir = self.harness_dir(id)?.join(format!("v{n}"));
        check_real_dir(&dir, || format!("harness {id} v{n} non trovato"))?;
        read_tree(&dir)
    }

    /// The versions that exist, ascending.
    pub fn harness_versions(&self, id: &str) -> Result<Vec<u32>> {
        let dir = self.harness_dir(id)?;
        Ok(versions_in(&dir))
    }

    /// The active version, if any.
    pub fn harness_active(&self, id: &str) -> Result<Option<u32>> {
        let dir = self.harness_dir(id)?;
        Ok(read_active(&dir))
    }

    /// Every harness, ordered by id. Ids and manifests that do not read are skipped; no `harness/` folder gives `[]`.
    pub fn harness_list(&self) -> Result<Vec<HarnessSummary>> {
        let Ok(rd) = std::fs::read_dir(self.harness_root()) else { return Ok(Vec::new()) };
        let mut ids: Vec<String> = rd.flatten().map(|e| e.file_name().to_string_lossy().to_string()).filter(|i| valid_id(i)).collect();
        ids.sort();
        Ok(ids.iter().filter_map(|id| self.harness_summary(id).ok()).collect())
    }

    /// The summary of one harness (scope, agent or domain from the manifest of `v0`).
    pub fn harness_summary(&self, id: &str) -> Result<HarnessSummary> {
        let dir = self.harness_dir(id)?;
        check_real_dir(&dir.join("v0"), || format!("harness {id} non trovato"))?;
        let text = std::fs::read_to_string(dir.join("v0").join(MANIFEST_FILE))
            .map_err(|_| Error::NotFound(format!("harness {id} non trovato")))?;
        let m = HarnessManifest::parse(&text).map_err(Error::Invalid)?;
        let scope = match m.scope {
            Scope::Agent => "agent",
            Scope::Domain => "domain",
        };
        Ok(HarnessSummary {
            id: id.to_string(),
            scope: scope.into(),
            agent_id: m.agent_id,
            domain: m.domain,
            active: read_active(&dir),
            versions: versions_in(&dir),
        })
    }

    /// The files of version `n`.
    pub fn harness_version_files(&self, id: &str, n: u32) -> Result<HarnessVersionFiles> {
        let tree = self.harness_version(id, n)?;
        Ok(HarnessVersionFiles { n, files: tree.files })
    }

    /// Saves `files` as the next version (like [`Engine::harness_save_version`]); a bad path is `Invalid`.
    pub fn harness_save_files(
        &self,
        id: &str,
        files: std::collections::BTreeMap<String, String>,
        origin: &str,
        parent: Option<HarnessRefInfo>,
    ) -> Result<u32> {
        let mut tree = HarnessTree::default();
        for (path, text) in files {
            tree.insert(&path, text).map_err(Error::Invalid)?;
        }
        let parent = parent.map(|p| HarnessRef { harness_id: p.harness_id, version: p.version });
        self.harness_save_version(id, tree, origin, parent)
    }

    /// Makes `version` the active one, if the active one is `expected_active` (else `Conflict`). A rollback is an activation.
    pub fn harness_activate(&self, id: &str, version: u32, expected_active: Option<u32>) -> Result<()> {
        let dir = self.harness_dir(id)?;
        let _g = WRITE.lock().unwrap_or_else(|e| e.into_inner());
        check_real_dir(&dir.join(format!("v{version}")), || format!("harness {id} v{version} non trovato"))?;
        let current = read_active(&dir);
        if current != expected_active {
            return Err(Error::Conflict(format!("la versione attiva è {current:?}, non {expected_active:?}")));
        }
        write_active(&dir, version)?;
        self.audit_user("harness_activate", &format!("{id} v{version}"));
        Ok(())
    }
}

fn versions_in(dir: &Path) -> Vec<u32> {
    let mut v: Vec<u32> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            let digits = name.strip_prefix('v')?;
            let plain = digits.bytes().all(|b| b.is_ascii_digit()) && (digits == "0" || !digits.starts_with('0'));
            if plain {
                digits.parse().ok()
            } else {
                None
            }
        })
        .collect();
    v.sort_unstable();
    v
}

fn read_active(dir: &Path) -> Option<u32> {
    std::fs::read_to_string(dir.join("active")).ok()?.trim().parse().ok()
}

fn write_active(dir: &Path, n: u32) -> Result<()> {
    let tmp = dir.join(format!(".tmp-active-{}", uuid::Uuid::new_v4().simple()));
    std::fs::write(&tmp, format!("{n}\n"))?;
    std::fs::rename(&tmp, dir.join("active")).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })?;
    Ok(())
}
