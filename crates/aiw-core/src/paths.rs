use std::path::{Path, PathBuf};

/// Resolves the data directory: `$AIW_HOME`, else `~/.aiw` on desktop.
/// Mobile shells pass their sandbox directory explicitly via [`DataDirs::at`].
#[derive(Debug, Clone)]
pub struct DataDirs {
    pub root: PathBuf,
}

impl DataDirs {
    pub fn resolve() -> Self {
        if let Ok(p) = std::env::var("AIW_HOME") {
            return Self::at(PathBuf::from(p));
        }
        let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
        Self::at(home.join(".aiw"))
    }
    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }
    pub fn ensure(&self) -> std::io::Result<()> {
        for d in
            [self.models(), self.runtimes(), self.skills(), self.checkpoints(), self.logs(), self.devices(), self.workflows(), self.evals()]
        {
            std::fs::create_dir_all(d)?;
        }
        Ok(())
    }
    pub fn config_file(&self) -> PathBuf {
        self.root.join("config.json")
    }
    pub fn db_file(&self) -> PathBuf {
        self.root.join("aiw.db")
    }
    pub fn models(&self) -> PathBuf {
        self.root.join("models")
    }
    pub fn runtimes(&self) -> PathBuf {
        self.root.join("runtimes")
    }
    pub fn skills(&self) -> PathBuf {
        self.root.join("skills")
    }
    pub fn checkpoints(&self) -> PathBuf {
        self.root.join("checkpoints")
    }
    /// The folders of the agents that work apart from the others (`<agent>/workspace`), and the workspaces of the agents
    /// that were removed (`.removed/<agent>-<timestamp>`). Inside the data folder, hidden from every agent: an agent
    /// reaches only its own, through the exception that lets a workspace live in a hidden folder.
    pub fn agents(&self) -> PathBuf {
        self.root.join("agents")
    }
    /// Git worktrees of isolated sessions (outside the user's checkout).
    pub fn worktrees(&self) -> PathBuf {
        self.root.join("worktrees")
    }
    pub fn logs(&self) -> PathBuf {
        self.root.join("logs")
    }
    pub fn devices(&self) -> PathBuf {
        self.root.join("devices")
    }
    pub fn workflows(&self) -> PathBuf {
        self.root.join("workflows")
    }
    /// Evaluation suites written by the user, read at start (`<workspace>/.aiw` is not: a repository must not bring its own commands).
    pub fn evals(&self) -> PathBuf {
        self.root.join("evals")
    }
    /// Working folders of the evaluation tasks.
    pub fn eval_work(&self) -> PathBuf {
        self.root.join("eval-work")
    }
    /// Training datasets (`<id>/train.jsonl`, `valid.jsonl`, `meta.json`).
    pub fn datasets(&self) -> PathBuf {
        self.root.join("datasets")
    }
    /// LoRA adapters AIW trained (`<id>/…`).
    pub fn adapters(&self) -> PathBuf {
        self.root.join("adapters")
    }
    /// Working folders and logs of the fine-tuning jobs (`<job id>/train.log`).
    pub fn train_jobs(&self) -> PathBuf {
        self.root.join("train")
    }
    /// Scripts AIW hands to the external trainers (`train/trl_train.py`).
    pub fn scripts(&self) -> PathBuf {
        self.root.join("scripts")
    }
    /// Files attached to chat messages (`<session id>/<attachment id>-<name>`).
    pub fn attachments(&self) -> PathBuf {
        self.root.join("attachments")
    }
    pub fn device_config(&self, device_name: &str) -> PathBuf {
        let safe: String = device_name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
        self.devices().join(format!("{safe}.json"))
    }
}

/// Expands a leading `~` to the home directory.
pub fn expand_home(p: &str) -> PathBuf {
    if let Some(rest) = p.strip_prefix("~/").or_else(|| p.strip_prefix("~\\")) {
        if let Some(h) = dirs::home_dir() {
            return h.join(rest);
        }
    } else if p == "~" {
        if let Some(h) = dirs::home_dir() {
            return h;
        }
    }
    PathBuf::from(p)
}

/// Lexically normalises a path (resolves `.` and `..` without touching the filesystem).
pub fn normalize(p: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Canonicalises `p` even when its tail does not exist yet: the deepest existing ancestor is
/// canonicalised (on Windows this yields the `\\?\` form and expands 8.3 short names) and the
/// missing components are appended, so paths compare equal whether or not the folder exists.
///
/// Returns `None` when a component exists on disk but cannot be resolved (a dangling or looping
/// symlink) or when no prefix of `p` exists on disk.
pub fn canonical_lenient(p: &Path) -> Option<PathBuf> {
    // Walk by components, not by `file_name()`: it is `None` for a trailing `..`, which would
    // make the walk give up and leave a symlinked ancestor (such as macOS's `/var` -> `/private/var`)
    // unresolved.
    let comps: Vec<std::path::Component> = p.components().collect();
    for k in (1..=comps.len()).rev() {
        let prefix: PathBuf = comps[..k].iter().collect();
        if std::fs::symlink_metadata(&prefix).is_ok() {
            let mut base = std::fs::canonicalize(&prefix).ok()?;
            base.extend(&comps[k..]);
            return Some(base);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_lenient_resolves_missing_tail_against_existing_ancestor() {
        let d = tempfile::tempdir().unwrap();
        let real = std::fs::canonicalize(d.path()).unwrap();
        assert_eq!(canonical_lenient(&d.path().join("a/b/c")), Some(real.join("a/b/c")));
        assert_eq!(canonical_lenient(d.path()), Some(real.clone()));
        assert_eq!(canonical_lenient(&d.path().join("x/../y")), Some(real.join("x/../y")));
        assert_eq!(canonical_lenient(&d.path().join("x/..")), Some(real.join("x/..")));
    }

    /// A symlinked ancestor (macOS: `/var` -> `/private/var`) must be resolved even when the
    /// missing tail contains `..`.
    #[cfg(unix)]
    #[test]
    fn canonical_lenient_resolves_a_symlinked_ancestor() {
        let d = tempfile::tempdir().unwrap();
        let real = std::fs::canonicalize(d.path()).unwrap();
        std::fs::create_dir(real.join("target")).unwrap();
        std::os::unix::fs::symlink(real.join("target"), real.join("link")).unwrap();
        let t = real.join("target");
        assert_eq!(canonical_lenient(&real.join("link/a/b")), Some(t.join("a/b")));
        assert_eq!(canonical_lenient(&real.join("link/x/../y")), Some(t.join("x/../y")));
        assert_eq!(canonical_lenient(&real.join("link/x/..")), Some(t.join("x/..")));
        assert_eq!(canonical_lenient(&real.join("link")), Some(t));
    }

    #[cfg(unix)]
    #[test]
    fn canonical_lenient_returns_none_for_dangling_and_looping_symlinks() {
        let d = tempfile::tempdir().unwrap();
        let real = std::fs::canonicalize(d.path()).unwrap();
        std::os::unix::fs::symlink(real.join("does-not-exist"), real.join("dangling")).unwrap();
        std::os::unix::fs::symlink(real.join("loop_b"), real.join("loop_a")).unwrap();
        std::os::unix::fs::symlink(real.join("loop_a"), real.join("loop_b")).unwrap();

        assert_eq!(canonical_lenient(&real.join("dangling")), None);
        assert_eq!(canonical_lenient(&real.join("dangling/child")), None);
        assert_eq!(canonical_lenient(&real.join("loop_a")), None);
        assert_eq!(canonical_lenient(&real.join("loop_a/child")), None);
    }

    #[test]
    fn canonical_lenient_returns_none_for_missing_roots() {
        assert_eq!(canonical_lenient(Path::new("")), None);
        assert_eq!(canonical_lenient(Path::new("aiw-nonexistent-root-dir-9f3c2a/sub/file")), None);
    }
}
