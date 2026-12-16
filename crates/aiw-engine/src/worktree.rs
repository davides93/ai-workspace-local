//! Git worktree isolation for sessions (pattern seen in Codex and Claude Code): an isolated
//! session works on its own branch in a separate checkout under the app data directory. The user
//! reviews the diff, applies it to their checkout as uncommitted changes, or discards it.

use aiw_core::api::{ChangedFile, WorktreeInfo, WorktreeStatus};
use aiw_core::{Error, Result};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const MAX_DIFF: usize = 200_000;

#[cfg(windows)]
const HOOKS_PATH_CONFIG: &str = "core.hooksPath=NUL";
#[cfg(not(windows))]
const HOOKS_PATH_CONFIG: &str = "core.hooksPath=/dev/null";

/// Git config overrides prepended before every subcommand so an untrusted repository cannot
/// execute hooks, fsmonitor daemons, external diff drivers, pagers, SSH commands, credential
/// helpers, or `ext::` transport helpers.
const SAFE_GIT_CONFIG: [&str; 14] = [
    "-c",
    HOOKS_PATH_CONFIG,
    "-c",
    "core.fsmonitor=false",
    "-c",
    "diff.external=",
    "-c",
    "core.pager=cat",
    "-c",
    "core.sshCommand=false",
    "-c",
    "credential.helper=",
    "-c",
    "protocol.ext.allow=never",
];

fn strip_secret_envs<I, K>(cmd: &mut Command, names: I)
where
    I: IntoIterator<Item = K>,
    K: AsRef<std::ffi::OsStr>,
{
    for name in names {
        let key = name.as_ref();
        if aiw_tools::sandbox::is_secret_env(&key.to_string_lossy()) {
            cmd.env_remove(key);
        }
    }
}

fn git_command(dir: &Path, args: &[&str], has_stdin: bool) -> Command {
    let mut cmd = Command::new("git");
    strip_secret_envs(&mut cmd, std::env::vars_os().map(|(k, _)| k));
    cmd.arg("-C")
        .arg(dir)
        .args(SAFE_GIT_CONFIG)
        .args(args)
        // Never read system config, wait for credentials or an editor, and keep messages in C locale.
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_EDITOR", "true")
        .env("LC_ALL", "C")
        .stdin(if has_stdin { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    cmd
}

fn run(dir: &Path, args: &[&str], stdin: Option<&[u8]>) -> Result<Output> {
    let mut cmd = git_command(dir, args, stdin.is_some());
    let mut child = cmd.spawn().map_err(|e| Error::Unsupported(format!("git non disponibile: {e}")))?;
    if let (Some(input), Some(mut pipe)) = (stdin, child.stdin.take()) {
        pipe.write_all(input)?;
    }
    Ok(child.wait_with_output()?)
}

fn git(dir: &Path, args: &[&str]) -> Result<String> {
    let out = run(dir, args, None)?;
    if !out.status.success() {
        return Err(Error::Runtime(format!(
            "git {}: {}",
            args.iter().find(|a| !a.starts_with('-')).unwrap_or(&""),
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Returns true if `key` is a repository-local git directive that executes arbitrary commands
/// during checkout, staging, diffing, or merging (`filter.*.clean`, `filter.*.smudge`,
/// `filter.*.process`, `diff.*.command`, `diff.*.textconv`, `merge.*.driver`).
fn is_forbidden_repo_config_key(key: &str) -> bool {
    let Some((section, rest)) = key.split_once('.') else {
        return false;
    };
    let Some((subsection, var)) = rest.rsplit_once('.') else {
        return false;
    };
    if subsection.is_empty() {
        return false;
    }
    matches!(
        (section.to_ascii_lowercase().as_str(), var.to_ascii_lowercase().as_str()),
        ("filter", "clean" | "smudge" | "process") | ("diff", "command" | "textconv") | ("merge", "driver")
    )
}

fn check_config_list_z(raw: &str) -> Result<bool> {
    let mut has_worktree_config = false;
    for entry in raw.split('\0').filter(|e| !e.is_empty()) {
        let (key, value) = match entry.split_once('\n') {
            Some((k, v)) => (k, v),
            None => (entry, ""),
        };
        if key.eq_ignore_ascii_case("extensions.worktreeconfig") && value.trim().eq_ignore_ascii_case("true") {
            has_worktree_config = true;
        }
        if !value.trim().is_empty() && is_forbidden_repo_config_key(key) {
            return Err(Error::Invalid(format!(
                "Il repository configura filtri o driver git eseguibili ({key}), disabilitati nei worktree isolati per sicurezza."
            )));
        }
    }
    Ok(has_worktree_config)
}

/// Inspects the repository's local (and, when enabled, worktree) git config and rejects any
/// executable filter, diff driver, textconv, or merge driver before running mutating or diffing
/// git operations on untrusted repositories.
fn reject_executable_repo_config(dir: &Path) -> Result<()> {
    let local = git(dir, &["config", "--local", "--list", "-z"])?;
    let has_worktree_config = check_config_list_z(&local)?;
    if has_worktree_config {
        if let Ok(wt_cfg) = git(dir, &["config", "--worktree", "--list", "-z"]) {
            check_config_list_z(&wt_cfg)?;
        }
    }
    Ok(())
}

/// Bookkeeping commits in the session branch are authored by the app, whatever the user config.
const IDENTITY: [&str; 4] = ["-c", "user.name=AI Workspace", "-c", "user.email=aiw@localhost"];

/// Creates the worktree of `session_id` for the repository containing `workspace`.
pub fn create(workspace: &Path, worktrees_dir: &Path, session_id: &str) -> Result<WorktreeInfo> {
    let not_repo = || {
        Error::Invalid(
            "La cartella di lavoro non è un repository git: per isolare la sessione in un worktree serve un repository con almeno un commit.".into(),
        )
    };
    let repo = PathBuf::from(git(workspace, &["rev-parse", "--show-toplevel"]).map_err(|_| not_repo())?.trim());
    let prefix = git(workspace, &["rev-parse", "--show-prefix"])?.trim().trim_end_matches('/').to_string();
    let base = git(&repo, &["rev-parse", "--verify", "HEAD"])
        .map_err(|_| Error::Invalid("Il repository non ha ancora commit: crea il primo commit per usare i worktree.".into()))?
        .trim()
        .to_string();
    reject_executable_repo_config(&repo)?;
    // ids are `ses_<timestamp><random>`: the random tail keeps branch names short and unique.
    let short: String = session_id.chars().rev().take(8).collect::<Vec<_>>().into_iter().rev().collect();
    let name = repo.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "repo".into());
    std::fs::create_dir_all(worktrees_dir)?;
    let path = worktrees_dir.join(format!("{name}-{short}"));
    let branch = format!("aiw/{short}");
    let path_s = path.to_string_lossy().into_owned();
    git(&repo, &["worktree", "add", "-q", "-b", &branch, &path_s, &base])?;
    let root = if prefix.is_empty() { path.clone() } else { path.join(&prefix) };
    Ok(WorktreeInfo { path: path_s, root: root.to_string_lossy().into_owned(), branch, base, repo: repo.to_string_lossy().into_owned() })
}

fn parse_name_status(out: &str) -> Vec<ChangedFile> {
    out.lines()
        .filter_map(|l| {
            let mut parts = l.split('\t');
            let status = parts.next()?.chars().next()?.to_string();
            // Renames and copies list the old and the new path: show the new one.
            let path = parts.next_back()?.to_string();
            Some(ChangedFile { status, path })
        })
        .collect()
}

/// Everything the session changed since `base`: commits in the branch, edits and new files.
pub fn status(wt: &WorktreeInfo) -> Result<WorktreeStatus> {
    let dir = Path::new(&wt.path);
    if !dir.is_dir() {
        return Err(Error::NotFound(format!("worktree {} non trovato", wt.path)));
    }
    reject_executable_repo_config(dir)?;
    // Intent-to-add makes new files visible to `git diff` without staging their content.
    git(dir, &["add", "--intent-to-add", "--all"])?;
    let files = parse_name_status(&git(dir, &["diff", "--no-ext-diff", "--no-textconv", "--name-status", "-M", &wt.base])?);
    let diff_stat = git(dir, &["diff", "--no-ext-diff", "--no-textconv", "--stat", "-M", &wt.base])?;
    let mut diff = git(dir, &["diff", "--no-ext-diff", "--no-textconv", "-M", &wt.base])?;
    let truncated = diff.len() > MAX_DIFF;
    if truncated {
        let mut cut = MAX_DIFF;
        while !diff.is_char_boundary(cut) {
            cut -= 1;
        }
        diff.truncate(cut);
    }
    Ok(WorktreeStatus { info: wt.clone(), files, diff_stat, diff, truncated })
}

/// Applies the session changes to the user's checkout as uncommitted changes, then records them
/// in the session branch so that the next apply only carries newer work.
pub fn apply(wt: &mut WorktreeInfo) -> Result<Vec<ChangedFile>> {
    let dir = PathBuf::from(&wt.path);
    let repo = PathBuf::from(&wt.repo);
    reject_executable_repo_config(&dir)?;
    reject_executable_repo_config(&repo)?;
    git(&dir, &["add", "--all"])?;
    let patch = run(&dir, &["diff", "--no-ext-diff", "--no-textconv", "--cached", "--binary", "-M", &wt.base], None)?;
    if !patch.status.success() {
        return Err(Error::Runtime(String::from_utf8_lossy(&patch.stderr).trim().to_string()));
    }
    if patch.stdout.iter().all(|b| b.is_ascii_whitespace()) {
        return Err(Error::Invalid("Nessuna modifica da applicare.".into()));
    }
    let files = parse_name_status(&git(&dir, &["diff", "--no-ext-diff", "--no-textconv", "--cached", "--name-status", "-M", &wt.base])?);
    // Plain apply leaves the changes unstaged; fall back to a 3-way merge when the user's files
    // moved on in the meantime (conflicts are left as markers, like a merge).
    let plain = run(&repo, &["apply", "--whitespace=nowarn", "-"], Some(&patch.stdout))?;
    if !plain.status.success() {
        let three = run(&repo, &["apply", "--3way", "--whitespace=nowarn", "-"], Some(&patch.stdout))?;
        if !three.status.success() {
            return Err(Error::Runtime(format!(
                "Le modifiche non si applicano al workspace: {}",
                String::from_utf8_lossy(&three.stderr).trim()
            )));
        }
    }
    let staged = run(&dir, &["diff", "--no-ext-diff", "--no-textconv", "--cached", "--quiet"], None)?;
    if !staged.status.success() {
        let mut args = IDENTITY.to_vec();
        args.extend(["commit", "-q", "--no-verify", "-m", "AI Workspace: modifiche applicate al workspace"]);
        git(&dir, &args)?;
    }
    wt.base = git(&dir, &["rev-parse", "HEAD"])?.trim().to_string();
    Ok(files)
}

/// Removes the worktree and its branch (the user's checkout is untouched).
pub fn remove(wt: &WorktreeInfo) -> Result<()> {
    let repo = Path::new(&wt.repo);
    if Path::new(&wt.path).exists() {
        git(repo, &["worktree", "remove", "--force", &wt.path])?;
    } else {
        let _ = git(repo, &["worktree", "prune"]);
    }
    let _ = git(repo, &["branch", "-D", &wt.branch]);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        git(p, &["init", "-q", "-b", "main"]).unwrap();
        // Windows runners default to autocrlf=true: keep the bytes the test compares.
        git(p, &["config", "core.autocrlf", "false"]).unwrap();
        std::fs::create_dir_all(p.join("src")).unwrap();
        std::fs::write(p.join("src/a.txt"), "uno\n").unwrap();
        std::fs::write(p.join("README.md"), "# Prova\n").unwrap();
        git(p, &["add", "."]).unwrap();
        let mut args = IDENTITY.to_vec();
        args.extend(["commit", "-q", "-m", "init"]);
        git(p, &args).unwrap();
        d
    }

    #[test]
    fn isolate_review_apply_and_discard() {
        let r = repo();
        let data = tempfile::tempdir().unwrap();
        let ws = r.path().canonicalize().unwrap();
        let mut wt = create(&ws.join("src"), &data.path().join("worktrees"), "ses_0192f3c4a1b2c3d4e5f6").unwrap();
        assert_eq!(wt.branch, "aiw/c3d4e5f6");
        assert!(wt.root.ends_with("src"), "{}", wt.root);

        // The session edits a file and creates another; the user's checkout does not change.
        std::fs::write(Path::new(&wt.root).join("a.txt"), "uno\ndue\n").unwrap();
        std::fs::write(Path::new(&wt.root).join("b.txt"), "nuovo\n").unwrap();
        assert_eq!(std::fs::read_to_string(ws.join("src/a.txt")).unwrap(), "uno\n");

        let st = status(&wt).unwrap();
        let mut files: Vec<_> = st.files.iter().map(|f| format!("{} {}", f.status, f.path)).collect();
        files.sort();
        assert_eq!(files, vec!["A src/b.txt", "M src/a.txt"]);
        assert!(st.diff.contains("+due"));

        let applied = apply(&mut wt).unwrap();
        assert_eq!(applied.len(), 2);
        assert_eq!(std::fs::read_to_string(ws.join("src/a.txt")).unwrap(), "uno\ndue\n");
        assert_eq!(std::fs::read_to_string(ws.join("src/b.txt")).unwrap(), "nuovo\n");
        // Already applied: nothing left until the session changes something else.
        assert!(status(&wt).unwrap().files.is_empty());
        assert!(matches!(apply(&mut wt), Err(Error::Invalid(_))));

        remove(&wt).unwrap();
        assert!(!Path::new(&wt.path).exists());
        assert!(!git(&ws, &["branch", "--list", "aiw/*"]).unwrap().contains("aiw/"));
    }

    #[test]
    fn needs_a_repository_with_commits() {
        let d = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        assert!(matches!(create(d.path(), data.path(), "ses_x"), Err(Error::Invalid(_))));
        git(d.path(), &["init", "-q"]).unwrap();
        let e = create(d.path(), data.path(), "ses_x").unwrap_err();
        assert!(e.to_string().contains("commit"), "{e}");
    }

    #[test]
    fn forbidden_repo_config_key_detection() {
        for key in [
            "filter.lfs.clean",
            "filter.lfs.smudge",
            "filter.my.dotted.process",
            "diff.custom.command",
            "diff.pdf.textconv",
            "merge.custom.driver",
            "FILTER.X.CLEAN",
        ] {
            assert!(is_forbidden_repo_config_key(key), "expected forbidden: {key}");
        }
        for key in [
            "diff.external",
            "filter.lfs.required",
            "core.hookspath",
            "core.fsmonitor",
            "merge.conflictstyle",
            "filter..clean",
            "user.name",
        ] {
            assert!(!is_forbidden_repo_config_key(key), "expected allowed: {key}");
        }
    }

    #[test]
    fn git_command_hardens_env_and_config() {
        let d = tempfile::tempdir().unwrap();
        let mut cmd = git_command(d.path(), &["status"], false);
        strip_secret_envs(&mut cmd, ["OPENAI_API_KEY", "AIW_OWNER_TOKEN", "MY_SECRET_VAL", "PATH", "HOME"]);
        let envs: Vec<(String, Option<String>)> =
            cmd.get_envs().map(|(k, v)| (k.to_string_lossy().into_owned(), v.map(|s| s.to_string_lossy().into_owned()))).collect();
        assert!(envs.contains(&("GIT_CONFIG_NOSYSTEM".into(), Some("1".into()))));
        assert!(envs.contains(&("OPENAI_API_KEY".into(), None)));
        assert!(envs.contains(&("AIW_OWNER_TOKEN".into(), None)));
        assert!(envs.contains(&("MY_SECRET_VAL".into(), None)));
        assert!(!envs.iter().any(|(k, v)| k == "PATH" && v.is_none()));
        assert!(!envs.iter().any(|(k, v)| k == "HOME" && v.is_none()));

        let args: Vec<String> = cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert!(args.contains(&HOOKS_PATH_CONFIG.to_string()));
        assert!(args.contains(&"core.fsmonitor=false".to_string()));
        assert!(args.contains(&"diff.external=".to_string()));
        assert!(args.contains(&"core.pager=cat".to_string()));
        assert!(args.contains(&"core.sshCommand=false".to_string()));
        assert!(args.contains(&"credential.helper=".to_string()));
        assert!(args.contains(&"protocol.ext.allow=never".to_string()));
    }

    #[cfg(unix)]
    #[test]
    fn untrusted_hooks_fsmonitor_and_ext_diff_do_not_execute() {
        use std::os::unix::fs::PermissionsExt;

        let r = repo();
        let data = tempfile::tempdir().unwrap();
        let canary_dir = tempfile::tempdir().unwrap();
        let ws = r.path().canonicalize().unwrap();

        let hook_canary = canary_dir.path().join("hook-ran");
        let fsmon_canary = canary_dir.path().join("fsmonitor-ran");
        let diff_canary = canary_dir.path().join("diff-ran");

        let write_marker = |script_path: &Path, canary: &Path| {
            let body = format!("#!/bin/sh\necho ran > '{}'\n", canary.display());
            std::fs::write(script_path, body).unwrap();
            let mut perms = std::fs::metadata(script_path).unwrap().permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(script_path, perms).unwrap();
        };

        let hooks_dir = ws.join(".git/hooks");
        std::fs::create_dir_all(&hooks_dir).unwrap();
        write_marker(&hooks_dir.join("post-checkout"), &hook_canary);
        let fsmon_script = ws.join(".git/fsmonitor-marker.sh");
        write_marker(&fsmon_script, &fsmon_canary);
        let diff_script = ws.join(".git/diff-marker.sh");
        write_marker(&diff_script, &diff_canary);

        git(&ws, &["config", "core.hooksPath", hooks_dir.to_str().unwrap()]).unwrap();
        git(&ws, &["config", "core.fsmonitor", fsmon_script.to_str().unwrap()]).unwrap();
        git(&ws, &["config", "diff.external", diff_script.to_str().unwrap()]).unwrap();

        let mut wt = create(&ws, &data.path().join("worktrees"), "ses_0192f3c4a1b2c3d4e5f6").unwrap();
        std::fs::write(Path::new(&wt.root).join("src/a.txt"), "uno\ndue\n").unwrap();
        let st = status(&wt).unwrap();
        assert!(st.diff.contains("+due"));
        let applied = apply(&mut wt).unwrap();
        assert_eq!(applied.len(), 1);
        remove(&wt).unwrap();

        assert!(!hook_canary.exists(), "post-checkout hook executed unexpectedly");
        assert!(!fsmon_canary.exists(), "core.fsmonitor executed unexpectedly");
        assert!(!diff_canary.exists(), "diff.external executed unexpectedly");
    }

    #[test]
    fn rejects_executable_repo_filters_and_drivers() {
        let directives = [
            "filter.evil.clean",
            "filter.evil.smudge",
            "filter.evil.process",
            "diff.evil.command",
            "diff.evil.textconv",
            "merge.evil.driver",
        ];
        for key in directives {
            let r = repo();
            let data = tempfile::tempdir().unwrap();
            let ws = r.path().canonicalize().unwrap();
            git(&ws, &["config", key, "echo pwned"]).unwrap();

            let err = create(&ws, &data.path().join("worktrees"), "ses_0192f3c4a1b2c3d4e5f6").unwrap_err();
            assert!(matches!(err, Error::Invalid(_)), "{key}: expected Invalid, got {err:?}");
            assert!(err.to_string().contains(key), "{key}: error should name offending key: {err}");
        }

        // Also rejected on status and apply if added after worktree creation.
        let r = repo();
        let data = tempfile::tempdir().unwrap();
        let ws = r.path().canonicalize().unwrap();
        let mut wt = create(&ws, &data.path().join("worktrees"), "ses_0192f3c4a1b2c3d4e5f6").unwrap();
        std::fs::write(Path::new(&wt.root).join("src/a.txt"), "uno\ndue\n").unwrap();
        git(&ws, &["config", "filter.evil.clean", "echo pwned"]).unwrap();

        let st_err = status(&wt).unwrap_err();
        assert!(matches!(st_err, Error::Invalid(_)), "status: {st_err:?}");
        assert!(st_err.to_string().contains("filter.evil.clean"), "{st_err}");

        let apply_err = apply(&mut wt).unwrap_err();
        assert!(matches!(apply_err, Error::Invalid(_)), "apply: {apply_err:?}");
        assert!(apply_err.to_string().contains("filter.evil.clean"), "{apply_err}");

        // Cleanup still works even when the repo has forbidden filter config.
        remove(&wt).unwrap();
    }
}
