//! Harness tree (design `harness-definitivo-design.md` §1, §7 PR 1a and 1b): the pure part of a harness. A tree is a small
//! map of relative paths to text; a version is a whole tree and immutable, so a diff is computed, not stored. Nothing here
//! touches the disk or the network, and nothing calls it yet: the store, the API types and the secret scanner come later.
//!
//! Choices where the design was open (the simplest was taken):
//! - `HARNESS.toml` is a flat `key = "value"` file (blank lines and `#` lines skipped, no tables, no crate); a value escapes only
//!   `\\` and `\"`. `id` and `origin` are required; `domain` is required for scope `domain` and optional for scope `agent`;
//!   `parent` is `"<harness id>@v<N>"` and optional. A repeated key is an error.
//! - The frontmatter of `SKILL.md` and `AGENT.md` is flat `key: value` lines between two `---` lines (lines without `:` are
//!   skipped, as in `skills::parse_frontmatter`); `tools` is a comma separated list, with or without `[ ]`. Multi-line YAML
//!   lists for `tools` are not supported. A missing or unclosed frontmatter is `BadFrontmatter`.
//! - The always-on limit counts the characters of the four always-on files together.
//! - `hooks.json` is a flat JSON object `{"<hook id>": true|false}`; any other shape is `HookNotInCatalog` on `hooks.json`.
//! - A skill counts as named in the always-on text when its name appears there as a plain substring.
//!   The repair appends one short line per missing skill (its name in backticks) to `prompt.md` (created if absent).
//!   To review in PR 3: the name search is by substring (`review` is found inside `previews`), and `AlwaysOnTooLong` reports
//!   `prompt.md` even when that file does not exist.
//! - A path that does not normalize is `ForbiddenFile`. The checks of the manifest itself are those of [`HarnessManifest::parse`];
//!   `validate` only treats `HARNESS.toml` as an allowed file (and scans it for secrets).

use std::collections::{BTreeMap, BTreeSet};

/// The domains of the library, fixed (design §4).
pub const DOMAINS: [&str; 5] = ["codice", "posta", "ricerca", "documenti", "generale"];
/// Where a version comes from.
pub const ORIGINS: [&str; 5] = ["import", "manuale", "sonda", "lezione", "fork"];
/// The files that are always part of the prompt of the agent.
pub const ALWAYS_ON: [&str; 4] = ["prompt.md", "guardrail.md", "memoria.md", "strumenti.md"];
/// The file of the manifest, inside the tree.
pub const MANIFEST_FILE: &str = "HARNESS.toml";
/// The file that switches hooks of the catalog on or off.
pub const HOOKS_FILE: &str = "hooks.json";
/// Hard ceiling of the always-on text (characters); the context of the model can lower it.
pub const ALWAYS_ON_MAX_CHARS: usize = 6000;
pub const MAX_SKILLS: usize = 8;
pub const MAX_SKILL_CHARS: usize = 8000;
pub const MAX_AGENTS: usize = 4;

/// A whole version: relative path (see [`normalize_path`]) to text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HarnessTree {
    pub files: BTreeMap<String, String>,
}

impl HarnessTree {
    /// Adds a file under its normalized path (a second file with the same path replaces the first).
    pub fn insert(&mut self, path: &str, content: impl Into<String>) -> Result<(), String> {
        self.files.insert(normalize_path(path)?, content.into());
        Ok(())
    }
}

/// Normalizes a relative path of the tree: `./a/b.md` is `a/b.md`. Refused: empty, absolute, `\`, `..`, empty segments,
/// control characters and `:` (Windows drive paths such as `C:/x`, `C:x`, `a/C:/b`).
pub fn normalize_path(path: &str) -> Result<String, String> {
    if path.is_empty() {
        return Err("empty path".into());
    }
    if path.starts_with('/') {
        return Err(format!("absolute path: {path:?}"));
    }
    if path.contains('\\') {
        return Err(format!("backslash in path: {path:?}"));
    }
    if path.chars().any(char::is_control) {
        return Err(format!("control character in path: {path:?}"));
    }
    if path.contains(':') {
        return Err(format!("`:` in path: {path:?}"));
    }
    let mut parts: Vec<&str> = Vec::new();
    for (i, seg) in path.split('/').enumerate() {
        match seg {
            "." if i == 0 => {}
            "" => return Err(format!("empty segment in path: {path:?}")),
            ".." => return Err(format!("`..` in path: {path:?}")),
            "." => return Err(format!("`.` inside path: {path:?}")),
            s => parts.push(s),
        }
    }
    if parts.is_empty() {
        return Err(format!("no file in path: {path:?}"));
    }
    Ok(parts.join("/"))
}

// --- Manifest (PR 1a) ---

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Scope {
    Agent,
    Domain,
}

impl Scope {
    fn as_str(&self) -> &'static str {
        match self {
            Scope::Agent => "agent",
            Scope::Domain => "domain",
        }
    }
}

/// A version of a harness; the parent can live in another harness (a fork).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HarnessRef {
    pub harness_id: String,
    pub version: u32,
}

impl HarnessRef {
    fn render(&self) -> String {
        format!("{}@v{}", self.harness_id, self.version)
    }
    fn parse(s: &str) -> Result<Self, String> {
        let (id, v) = s.rsplit_once("@v").ok_or_else(|| format!("parent must be `<id>@v<N>`: {s:?}"))?;
        let version = v.parse::<u32>().map_err(|_| format!("bad parent version: {s:?}"))?;
        if id.is_empty() {
            return Err(format!("empty parent id: {s:?}"));
        }
        Ok(Self { harness_id: id.to_string(), version })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HarnessManifest {
    pub id: String,
    pub scope: Scope,
    /// Only for scope `agent`.
    pub agent_id: Option<String>,
    /// One of [`DOMAINS`]; required for scope `domain`.
    pub domain: Option<String>,
    pub parent: Option<HarnessRef>,
    /// One of [`ORIGINS`].
    pub origin: String,
}

impl HarnessManifest {
    /// Parses and checks a `HARNESS.toml`.
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut kv: BTreeMap<String, String> = BTreeMap::new();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if line.chars().any(char::is_control) {
                return Err(format!("control character in line: {line:?}"));
            }
            let (k, v) = line.split_once('=').ok_or_else(|| format!("not `key = \"value\"`: {line:?}"))?;
            let key = k.trim();
            if !matches!(key, "id" | "scope" | "agent_id" | "domain" | "parent" | "origin") {
                return Err(format!("unknown key: {key:?}"));
            }
            if kv.insert(key.to_string(), unquote(v.trim())?).is_some() {
                return Err(format!("repeated key: {key:?}"));
            }
        }
        let id = kv.remove("id").filter(|s| !s.is_empty()).ok_or("missing `id`")?;
        let scope = match kv.remove("scope").as_deref() {
            Some("agent") => Scope::Agent,
            Some("domain") => Scope::Domain,
            Some(other) => return Err(format!("unknown scope: {other:?}")),
            None => return Err("missing `scope`".into()),
        };
        let agent_id = kv.remove("agent_id");
        let domain = kv.remove("domain");
        match scope {
            Scope::Agent if agent_id.as_deref().is_none_or(str::is_empty) => return Err("scope `agent` needs `agent_id`".into()),
            Scope::Domain if agent_id.is_some() => return Err("scope `domain` must not have `agent_id`".into()),
            Scope::Domain if domain.is_none() => return Err("scope `domain` needs `domain`".into()),
            _ => {}
        }
        if let Some(d) = &domain {
            if !DOMAINS.contains(&d.as_str()) {
                return Err(format!("unknown domain: {d:?}"));
            }
        }
        let origin = kv.remove("origin").ok_or("missing `origin`")?;
        if !ORIGINS.contains(&origin.as_str()) {
            return Err(format!("unknown origin: {origin:?}"));
        }
        let parent = kv.remove("parent").map(|p| HarnessRef::parse(&p)).transpose()?;
        Ok(Self { id, scope, agent_id, domain, parent, origin })
    }

    /// The text of `HARNESS.toml`; `parse(render(m)) == m` for a manifest that `parse` accepts. A value with a control
    /// character (`\n`, `\r`, ...) is refused, so a value can never inject a line.
    pub fn render(&self) -> Result<String, String> {
        let values = [Some(&self.id), self.agent_id.as_ref(), self.domain.as_ref(), Some(&self.origin)];
        let parent = self.parent.as_ref().map(HarnessRef::render);
        if values.into_iter().flatten().chain(parent.iter()).any(|v| v.chars().any(char::is_control)) {
            return Err("control character in manifest value".into());
        }
        let mut out = format!("id = {}\nscope = {}\n", quote(&self.id), quote(self.scope.as_str()));
        if let Some(a) = &self.agent_id {
            out.push_str(&format!("agent_id = {}\n", quote(a)));
        }
        if let Some(d) = &self.domain {
            out.push_str(&format!("domain = {}\n", quote(d)));
        }
        if let Some(p) = &self.parent {
            out.push_str(&format!("parent = {}\n", quote(&p.render())));
        }
        out.push_str(&format!("origin = {}\n", quote(&self.origin)));
        Ok(out)
    }
}

fn quote(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

fn unquote(v: &str) -> Result<String, String> {
    if v.chars().any(char::is_control) {
        return Err(format!("control character in value: {v:?}"));
    }
    let inner = v.strip_prefix('"').and_then(|r| r.strip_suffix('"')).ok_or_else(|| format!("value not quoted: {v:?}"))?;
    let mut out = String::new();
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some(e @ ('\\' | '"')) => out.push(e),
                _ => return Err(format!("bad escape in value: {v:?}")),
            },
            '"' => return Err(format!("unescaped quote in value: {v:?}")),
            c => out.push(c),
        }
    }
    Ok(out)
}

// --- Diff (PR 1a) ---

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileChange {
    Added(String),
    Removed(String),
    Changed(String),
}

/// What changed from `a` to `b`, one entry per path, in path order.
pub fn diff(a: &HarnessTree, b: &HarnessTree) -> Vec<FileChange> {
    let paths: BTreeSet<&String> = a.files.keys().chain(b.files.keys()).collect();
    paths
        .into_iter()
        .filter_map(|p| match (a.files.get(p), b.files.get(p)) {
            (None, Some(_)) => Some(FileChange::Added(p.clone())),
            (Some(_), None) => Some(FileChange::Removed(p.clone())),
            (Some(x), Some(y)) if x != y => Some(FileChange::Changed(p.clone())),
            _ => None,
        })
        .collect()
}

// --- Validation (PR 1b) ---

/// Stable codes of what validation finds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum IssueCode {
    ForbiddenFile,
    AlwaysOnTooLong,
    TooManySkills,
    SkillTooLong,
    SkillNameMismatch,
    MissingDescription,
    BadFrontmatter,
    TooManyAgents,
    MissingTools,
    ToolsOutOfScope,
    HookNotInCatalog,
    SecretFound,
    ActivationMissing,
}

impl IssueCode {
    pub fn as_str(self) -> &'static str {
        match self {
            IssueCode::ForbiddenFile => "forbidden_file",
            IssueCode::AlwaysOnTooLong => "always_on_too_long",
            IssueCode::TooManySkills => "too_many_skills",
            IssueCode::SkillTooLong => "skill_too_long",
            IssueCode::SkillNameMismatch => "skill_name_mismatch",
            IssueCode::MissingDescription => "missing_description",
            IssueCode::BadFrontmatter => "bad_frontmatter",
            IssueCode::TooManyAgents => "too_many_agents",
            IssueCode::MissingTools => "missing_tools",
            IssueCode::ToolsOutOfScope => "tools_out_of_scope",
            IssueCode::HookNotInCatalog => "hook_not_in_catalog",
            IssueCode::SecretFound => "secret_found",
            IssueCode::ActivationMissing => "activation_missing",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    pub code: IssueCode,
    pub path: String,
}

/// What validation needs from outside; the tree is checked against it and nothing else is read.
pub struct ValidateCtx<'a> {
    /// See [`always_on_limit`].
    pub always_on_limit: usize,
    /// The tools of the agent; `None` skips the check (no agent known yet).
    pub agent_tools: Option<BTreeSet<String>>,
    /// The hooks the user has; `hooks.json` can only switch these.
    pub hook_catalog: BTreeSet<String>,
    /// True when the text holds a secret or personal data (injected: the Redactor lives elsewhere).
    pub secret_scan: &'a dyn Fn(&str) -> bool,
}

/// `min(6000, 15% of the context of the model)`, in characters.
pub fn always_on_limit(ctx_chars: usize) -> usize {
    ALWAYS_ON_MAX_CHARS.min(ctx_chars.saturating_mul(15) / 100)
}

/// Splits `---` frontmatter into flat `key: value` pairs; `None` when it is not there or not closed.
fn frontmatter(text: &str) -> Option<BTreeMap<String, String>> {
    let mut lines = text.lines();
    if lines.next()?.trim_end() != "---" {
        return None;
    }
    let mut out = BTreeMap::new();
    for line in lines {
        if line.trim_end() == "---" {
            return Some(out);
        }
        let Some((k, v)) = line.split_once(':') else { continue };
        out.insert(k.trim().to_string(), v.trim().trim_matches(['"', '\'']).to_string());
    }
    None
}

fn folder_of<'a>(path: &'a str, root: &str, file: &str) -> Option<&'a str> {
    let rest = path.strip_prefix(root)?.strip_prefix('/')?;
    let name = rest.strip_suffix(file)?.strip_suffix('/')?;
    (!name.is_empty() && !name.contains('/')).then_some(name)
}

fn is_allowed(path: &str) -> bool {
    path == MANIFEST_FILE
        || path == HOOKS_FILE
        || ALWAYS_ON.contains(&path)
        || folder_of(path, "skills", "SKILL.md").is_some()
        || folder_of(path, "agenti", "AGENT.md").is_some()
}

fn always_on_text(tree: &HarnessTree) -> String {
    ALWAYS_ON.iter().filter_map(|p| tree.files.get(*p)).map(String::as_str).collect::<Vec<_>>().join("\n")
}

/// Checks a tree. A pure function: the answer depends on the tree and on `ctx` only. Empty when the tree is fine.
pub fn validate(tree: &HarnessTree, ctx: &ValidateCtx) -> Vec<Issue> {
    let mut issues = Vec::new();
    let mut push = |code, path: &str| issues.push(Issue { code, path: path.to_string() });

    for path in tree.files.keys() {
        if normalize_path(path).as_deref() != Ok(path.as_str()) || !is_allowed(path) {
            push(IssueCode::ForbiddenFile, path);
        }
    }

    if always_on_text(tree).chars().count() > ctx.always_on_limit {
        push(IssueCode::AlwaysOnTooLong, "prompt.md");
    }

    let mut skills = 0;
    for (path, text) in &tree.files {
        if let Some(name) = folder_of(path, "skills", "SKILL.md") {
            skills += 1;
            if skills == MAX_SKILLS + 1 {
                push(IssueCode::TooManySkills, "skills");
            }
            if text.chars().count() > MAX_SKILL_CHARS {
                push(IssueCode::SkillTooLong, path);
            }
            match frontmatter(text) {
                None => push(IssueCode::BadFrontmatter, path),
                Some(fm) => {
                    if fm.get("name").map(String::as_str) != Some(name) {
                        push(IssueCode::SkillNameMismatch, path);
                    }
                    if fm.get("description").is_none_or(|d| d.is_empty()) {
                        push(IssueCode::MissingDescription, path);
                    }
                }
            }
        }
    }

    let mut agents = 0;
    for (path, text) in &tree.files {
        if folder_of(path, "agenti", "AGENT.md").is_none() {
            continue;
        }
        agents += 1;
        if agents == MAX_AGENTS + 1 {
            push(IssueCode::TooManyAgents, "agenti");
        }
        let Some(fm) = frontmatter(text) else {
            push(IssueCode::BadFrontmatter, path);
            continue;
        };
        if fm.get("description").is_none_or(|d| d.is_empty()) {
            push(IssueCode::MissingDescription, path);
        }
        let tools: Vec<&str> = fm
            .get("tools")
            .map(|t| t.trim_matches(['[', ']']).split(',').map(str::trim).filter(|s| !s.is_empty()).collect())
            .unwrap_or_default();
        if tools.is_empty() {
            push(IssueCode::MissingTools, path);
        } else if let Some(allowed) = &ctx.agent_tools {
            if tools.iter().any(|t| !allowed.contains(*t)) {
                push(IssueCode::ToolsOutOfScope, path);
            }
        }
    }

    if let Some(text) = tree.files.get(HOOKS_FILE) {
        let ok = match serde_json::from_str::<serde_json::Value>(text) {
            Ok(serde_json::Value::Object(m)) => m.iter().all(|(id, v)| v.is_boolean() && ctx.hook_catalog.contains(id)),
            _ => false,
        };
        if !ok {
            push(IssueCode::HookNotInCatalog, HOOKS_FILE);
        }
    }

    for (path, text) in &tree.files {
        if (ctx.secret_scan)(text) {
            push(IssueCode::SecretFound, path);
        }
    }

    let on = always_on_text(tree);
    for path in tree.files.keys() {
        if let Some(name) = folder_of(path, "skills", "SKILL.md") {
            if !on.contains(name) {
                push(IssueCode::ActivationMissing, path);
            }
        }
    }
    issues
}

/// Adds to `prompt.md` one short line (the name in backticks) for every skill the always-on text does not name; a tree that is fine is returned as it was,
/// and repairing twice is the same as repairing once.
pub fn repair_activations(tree: &HarnessTree) -> HarnessTree {
    let mut out = tree.clone();
    for path in tree.files.keys() {
        let Some(name) = folder_of(path, "skills", "SKILL.md") else { continue };
        if always_on_text(&out).contains(name) {
            continue;
        }
        let line = format!("`{name}`");
        let prompt = out.files.entry("prompt.md".to_string()).or_default();
        if !prompt.is_empty() && !prompt.ends_with('\n') {
            prompt.push('\n');
        }
        prompt.push_str(&line);
        prompt.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest_text(extra: &str) -> String {
        format!("id = \"hrn_1\"\nscope = \"agent\"\nagent_id = \"a1\"\norigin = \"import\"\n{extra}")
    }

    #[test]
    fn normalize_path_refuses_bad_paths_and_cleans_dot_prefix() {
        for bad in ["", "/a", "a/../b", "../a", "a\\b", "a//b", "a/", "a/b\n", "a/\u{7f}", "./", "a/./b", "C:/x", "C:x", "a/C:/b"] {
            assert!(normalize_path(bad).is_err(), "{bad:?} must be refused");
        }
        assert_eq!(normalize_path("./a/b.md").unwrap(), "a/b.md");
        assert_eq!(normalize_path("a/b.md").unwrap(), "a/b.md");
    }

    #[test]
    fn tree_insert_normalizes() {
        let mut t = HarnessTree::default();
        t.insert("./prompt.md", "x").unwrap();
        assert!(t.files.contains_key("prompt.md"));
        assert!(t.insert("../x", "y").is_err());
    }

    #[test]
    fn manifest_agent_scope_needs_agent_id() {
        assert!(HarnessManifest::parse("id = \"h\"\nscope = \"agent\"\norigin = \"import\"\n").is_err());
        assert!(HarnessManifest::parse(&manifest_text("")).is_ok());
    }

    #[test]
    fn manifest_domain_scope_refuses_agent_id() {
        let t = "id = \"h\"\nscope = \"domain\"\ndomain = \"codice\"\norigin = \"manuale\"\n";
        assert!(HarnessManifest::parse(t).is_ok());
        assert!(HarnessManifest::parse(&format!("{t}agent_id = \"a\"\n")).is_err());
        assert!(HarnessManifest::parse("id = \"h\"\nscope = \"domain\"\norigin = \"manuale\"\n").is_err());
    }

    #[test]
    fn manifest_refuses_unknown_domain_origin_key_and_scope() {
        assert!(HarnessManifest::parse(&manifest_text("domain = \"musica\"\n")).is_err());
        assert!(HarnessManifest::parse("id = \"h\"\nscope = \"agent\"\nagent_id = \"a\"\norigin = \"magia\"\n").is_err());
        assert!(HarnessManifest::parse(&manifest_text("colore = \"blu\"\n")).is_err());
        assert!(HarnessManifest::parse("id = \"h\"\nscope = \"team\"\norigin = \"import\"\n").is_err());
    }

    #[test]
    fn manifest_refuses_repeated_key_unquoted_value_and_bad_parent() {
        assert!(HarnessManifest::parse(&manifest_text("id = \"x\"\n")).is_err());
        assert!(HarnessManifest::parse(&manifest_text("domain = codice\n")).is_err());
        assert!(HarnessManifest::parse(&manifest_text("parent = \"hrn_2\"\n")).is_err());
        assert!(HarnessManifest::parse(&manifest_text("parent = \"hrn_2@vx\"\n")).is_err());
    }

    #[test]
    fn manifest_roundtrips() {
        let m = HarnessManifest {
            id: "hrn_abc".into(),
            scope: Scope::Agent,
            agent_id: Some("ag\"ent\\1".into()),
            domain: Some("posta".into()),
            parent: Some(HarnessRef { harness_id: "hrn_dom".into(), version: 3 }),
            origin: "fork".into(),
        };
        assert_eq!(HarnessManifest::parse(&m.render().unwrap()).unwrap(), m);
        let d = HarnessManifest {
            id: "hrn_d".into(),
            scope: Scope::Domain,
            agent_id: None,
            domain: Some("codice".into()),
            parent: None,
            origin: "sonda".into(),
        };
        assert_eq!(HarnessManifest::parse(&d.render().unwrap()).unwrap(), d);
        // blank lines and comments are skipped
        assert!(HarnessManifest::parse(&format!("# c\n\n{}", manifest_text(""))).is_ok());
    }

    #[test]
    fn manifest_refuses_control_characters() {
        let mut m = HarnessManifest::parse(&manifest_text("")).unwrap();
        for bad in ["a\nb", "a\rb", "a\tb"] {
            m.agent_id = Some(bad.into());
            assert!(m.render().is_err(), "{bad:?} must not render");
            assert!(HarnessManifest::parse(&manifest_text(&format!("domain = \"{bad}\"\n"))).is_err());
        }
        assert!(HarnessManifest::parse("id = \"a\rb\"\nscope = \"agent\"\nagent_id = \"a\"\norigin = \"import\"\n").is_err());
    }

    #[test]
    fn frontmatter_skips_lines_without_colon() {
        let mut t = good_tree();
        t.files.insert("skills/review/SKILL.md".into(), "---\nname: review\n\nnota senza due punti\ndescription: d\n---\nx".into());
        assert_eq!(validate(&t, &ctx(&no_secret)), vec![]);
    }

    #[test]
    fn always_on_limit_does_not_overflow() {
        assert_eq!(always_on_limit(usize::MAX), 6_000);
    }

    fn tree(files: &[(&str, &str)]) -> HarnessTree {
        HarnessTree { files: files.iter().map(|(p, c)| (p.to_string(), c.to_string())).collect() }
    }

    #[test]
    fn diff_is_empty_for_equal_trees() {
        let t = tree(&[("prompt.md", "a"), ("memoria.md", "b")]);
        assert!(diff(&t, &t).is_empty());
    }

    #[test]
    fn diff_reports_added_removed_changed_once_in_path_order() {
        let a = tree(&[("b.md", "1"), ("c.md", "2"), ("d.md", "same")]);
        let b = tree(&[("a.md", "new"), ("c.md", "3"), ("d.md", "same")]);
        assert_eq!(
            diff(&a, &b),
            vec![FileChange::Added("a.md".into()), FileChange::Removed("b.md".into()), FileChange::Changed("c.md".into())]
        );
    }

    // --- validation ---

    fn skill(name: &str, desc: &str) -> String {
        format!("---\nname: {name}\ndescription: {desc}\n---\nbody\n")
    }
    fn agent(desc: &str, tools: &str) -> String {
        format!("---\ndescription: {desc}\ntools: {tools}\n---\nbody\n")
    }
    fn no_secret(_: &str) -> bool {
        false
    }
    fn ctx(secret_scan: &dyn Fn(&str) -> bool) -> ValidateCtx<'_> {
        ValidateCtx {
            always_on_limit: 100,
            agent_tools: Some(["read", "write"].iter().map(|s| s.to_string()).collect()),
            hook_catalog: ["fmt".to_string()].into_iter().collect(),
            secret_scan,
        }
    }
    fn codes(issues: &[Issue]) -> Vec<(&'static str, &str)> {
        issues.iter().map(|i| (i.code.as_str(), i.path.as_str())).collect()
    }
    fn good_tree() -> HarnessTree {
        tree(&[
            ("HARNESS.toml", "id = \"h\"\n"),
            ("prompt.md", "Usa la skill review e il resto.\n"),
            ("guardrail.md", "No."),
            ("skills/review/SKILL.md", &skill("review", "Rivedi il codice")),
            ("agenti/critico/AGENT.md", &agent("Critica", "read, write")),
            ("hooks.json", "{\"fmt\": true}"),
        ])
    }

    #[test]
    fn reference_tree_is_valid() {
        assert_eq!(validate(&good_tree(), &ctx(&no_secret)), vec![]);
    }

    #[test]
    fn forbidden_files_are_found() {
        let mut t = good_tree();
        for p in ["run.sh", "tool.py", "scripts/x.md", "skills/review/extra.md", "skills/SKILL.md", "agenti/a/b/AGENT.md"] {
            t.files.insert(p.into(), "x".into());
        }
        let issues = validate(&t, &ctx(&no_secret));
        let forbidden: Vec<&str> = issues.iter().filter(|i| i.code == IssueCode::ForbiddenFile).map(|i| i.path.as_str()).collect();
        assert_eq!(
            forbidden,
            vec!["agenti/a/b/AGENT.md", "run.sh", "scripts/x.md", "skills/SKILL.md", "skills/review/extra.md", "tool.py"]
        );
        // a path that is not normalized is forbidden too
        let mut t = good_tree();
        t.files.insert("../x".into(), "x".into());
        assert!(codes(&validate(&t, &ctx(&no_secret))).contains(&("forbidden_file", "../x")));
    }

    #[test]
    fn always_on_too_long() {
        let mut t = good_tree();
        t.files.insert("memoria.md".into(), "m".repeat(100));
        assert_eq!(codes(&validate(&t, &ctx(&no_secret))), vec![("always_on_too_long", "prompt.md")]);
    }

    #[test]
    fn always_on_limit_values() {
        assert_eq!(always_on_limit(8_000), 1_200); // small context: 15%
        assert_eq!(always_on_limit(40_000), 6_000); // 15% is exactly the ceiling
        assert_eq!(always_on_limit(1_000_000), 6_000); // large: the ceiling
    }

    #[test]
    fn too_many_skills() {
        let mut t = good_tree();
        for i in 0..8 {
            let n = format!("s{i}");
            t.files.insert(format!("skills/{n}/SKILL.md"), skill(&n, "d"));
        }
        let mut c = ctx(&no_secret);
        c.always_on_limit = 10_000;
        t.files.insert("prompt.md".into(), "review s0 s1 s2 s3 s4 s5 s6 s7".into());
        assert_eq!(codes(&validate(&t, &c)), vec![("too_many_skills", "skills")]);
        // 9 skills
    }

    #[test]
    fn eight_skills_are_ok() {
        let mut t = good_tree();
        for i in 1..8 {
            let n = format!("s{i}");
            t.files.insert(format!("skills/{n}/SKILL.md"), skill(&n, "d"));
        }
        t.files.insert("prompt.md".into(), "review s1 s2 s3 s4 s5 s6 s7".into());
        let mut c = ctx(&no_secret);
        c.always_on_limit = 10_000;
        assert_eq!(validate(&t, &c), vec![]);
    }

    #[test]
    fn skill_too_long() {
        let mut t = good_tree();
        let body = |n: usize| format!("---\nname: review\ndescription: d\n---\n{}", "x".repeat(n));
        let head = body(0).chars().count();
        t.files.insert("skills/review/SKILL.md".into(), body(MAX_SKILL_CHARS - head));
        assert_eq!(validate(&t, &ctx(&no_secret)), vec![]); // exactly 8000
        t.files.insert("skills/review/SKILL.md".into(), body(MAX_SKILL_CHARS - head + 1)); // 8001
        assert_eq!(codes(&validate(&t, &ctx(&no_secret))), vec![("skill_too_long", "skills/review/SKILL.md")]);
    }

    #[test]
    fn skill_name_mismatch_and_missing_description_and_bad_frontmatter() {
        let mut t = good_tree();
        t.files.insert("skills/review/SKILL.md".into(), skill("altro", "d"));
        assert_eq!(codes(&validate(&t, &ctx(&no_secret))), vec![("skill_name_mismatch", "skills/review/SKILL.md")]);
        t.files.insert("skills/review/SKILL.md".into(), "---\nname: review\n---\nx".into());
        assert_eq!(codes(&validate(&t, &ctx(&no_secret))), vec![("missing_description", "skills/review/SKILL.md")]);
        t.files.insert("skills/review/SKILL.md".into(), "senza frontmatter".into());
        assert_eq!(codes(&validate(&t, &ctx(&no_secret))), vec![("bad_frontmatter", "skills/review/SKILL.md")]);
    }

    #[test]
    fn too_many_agents() {
        let mut t = good_tree();
        for i in 0..4 {
            t.files.insert(format!("agenti/a{i}/AGENT.md"), agent("d", "read"));
        }
        assert_eq!(codes(&validate(&t, &ctx(&no_secret))), vec![("too_many_agents", "agenti")]);
        // 5 agents
    }

    #[test]
    fn four_agents_are_ok() {
        let mut t = good_tree();
        for i in 1..4 {
            t.files.insert(format!("agenti/a{i}/AGENT.md"), agent("d", "read"));
        }
        assert_eq!(validate(&t, &ctx(&no_secret)), vec![]);
    }

    #[test]
    fn agent_missing_tools_and_description() {
        let mut t = good_tree();
        t.files.insert("agenti/critico/AGENT.md".into(), "---\ndescription: d\n---\nx".into());
        assert_eq!(codes(&validate(&t, &ctx(&no_secret))), vec![("missing_tools", "agenti/critico/AGENT.md")]);
        t.files.insert("agenti/critico/AGENT.md".into(), agent("d", "[ ]"));
        assert_eq!(codes(&validate(&t, &ctx(&no_secret))), vec![("missing_tools", "agenti/critico/AGENT.md")]);
        t.files.insert("agenti/critico/AGENT.md".into(), "---\ntools: read\n---\nx".into());
        assert_eq!(codes(&validate(&t, &ctx(&no_secret))), vec![("missing_description", "agenti/critico/AGENT.md")]);
    }

    #[test]
    fn agent_tools_out_of_scope() {
        let mut t = good_tree();
        t.files.insert("agenti/critico/AGENT.md".into(), agent("d", "[read, shell]"));
        assert_eq!(codes(&validate(&t, &ctx(&no_secret))), vec![("tools_out_of_scope", "agenti/critico/AGENT.md")]);
        let mut c = ctx(&no_secret);
        c.agent_tools = None; // no agent known: not checked
        assert_eq!(validate(&t, &c), vec![]);
    }

    #[test]
    fn hooks_must_be_booleans_of_the_catalog() {
        let mut t = good_tree();
        for bad in ["{\"fmt\": \"yes\"}", "{\"nuovo\": true}", "[\"fmt\"]", "non json"] {
            t.files.insert("hooks.json".into(), bad.into());
            assert_eq!(codes(&validate(&t, &ctx(&no_secret))), vec![("hook_not_in_catalog", "hooks.json")], "{bad}");
        }
        t.files.insert("hooks.json".into(), "{\"fmt\": false}".into());
        assert_eq!(validate(&t, &ctx(&no_secret)), vec![]);
    }

    #[test]
    fn secret_found_names_the_file() {
        let scan = |s: &str| s.contains("SEGRETO");
        let mut t = good_tree();
        t.files.insert("skills/review/SKILL.md".into(), skill("review", "SEGRETO"));
        assert_eq!(codes(&validate(&t, &ctx(&scan))), vec![("secret_found", "skills/review/SKILL.md")]);
    }

    #[test]
    fn activation_missing_and_repair() {
        let mut t = good_tree();
        t.files.insert("prompt.md".into(), "Nessun nome qui.".into());
        assert_eq!(codes(&validate(&t, &ctx(&no_secret))), vec![("activation_missing", "skills/review/SKILL.md")]);
        let fixed = repair_activations(&t);
        assert_eq!(validate(&fixed, &ctx(&no_secret)), vec![]);
        assert!(fixed.files["prompt.md"].starts_with("Nessun nome qui.\n`review`\n"));
        assert_eq!(repair_activations(&fixed), fixed); // idempotent
        assert_eq!(repair_activations(&good_tree()), good_tree()); // nothing to repair
                                                                   // no prompt.md at all: it is created
        t.files.remove("prompt.md");
        assert_eq!(repair_activations(&t).files["prompt.md"], "`review`\n");
    }
}
