//! Device layer D2: `AdbAdapter`, an Android adapter that drives the `adb` binary through an injected `CommandRunner`.
//! Choices made where the spec was ambiguous:
//! - `act` order: seen id, lease device/validity (no command at all if it fails), last observation, `foreground()`,
//!   full `check_action`, argument validation, then the id is marked seen right before the command runs. A rejection
//!   before that point does not burn the id; once the command is issued the id never runs again.
//! - `act` uses the full capability list as `caps` (no `get-state` call per action).
//! - The remembered last observation keeps no image or tree, only the metadata `check_action` needs.
//! - `dumpsys` is queried on every action, also when `deny_apps` is empty (a failure then just means app `None`).
//! - A failed `uiautomator dump` gives `tree: None`; a failed `screencap` is an error.
//! - Scroll is a 300 ms swipe from `(x, y)` to `(x+dx, y+dy)` clamped to the frame; Drag also takes 300 ms.
//! - Every argument after `shell` goes through `sh_quote`, numbers and fixed words included (exception: the fixed `dumpsys window` query).
//! - Known limits: a focused popup without `/` falls back to the app below; foreground can change between `dumpsys` and `input`.

use super::*;
use std::collections::HashSet;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const ACT_TIMEOUT: Duration = Duration::from_secs(5);
pub const OBSERVE_TIMEOUT: Duration = Duration::from_secs(15);
pub const STATE_TIMEOUT: Duration = Duration::from_secs(5);

const MAX_TEXT_CHARS: usize = 1000;
const SWIPE_MS: &str = "300";
/// `-c` of `monkey` (a category option, not a shell wrapper; the argument still goes through `sh_quote`).
const MONKEY_CATEGORY_FLAG: &str = "-c";
const ALL_CAPS: [Capability; 7] = [
    Capability::Screenshot,
    Capability::A11yTree,
    Capability::Touch,
    Capability::Keys,
    Capability::Text,
    Capability::Global,
    Capability::Launch,
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CmdOut {
    pub status: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunError {
    Spawn(String),
    Timeout,
}

#[async_trait]
pub trait CommandRunner: Send + Sync {
    async fn run(&self, program: &str, args: &[String], timeout: Duration) -> std::result::Result<CmdOut, RunError>;
}

/// Runs the real process; the child is killed when the call times out or is dropped.
pub struct TokioRunner;

#[async_trait]
impl CommandRunner for TokioRunner {
    async fn run(&self, program: &str, args: &[String], timeout: Duration) -> std::result::Result<CmdOut, RunError> {
        let mut cmd = tokio::process::Command::new(program);
        cmd.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
        match tokio::time::timeout(timeout, cmd.output()).await {
            Err(_) => Err(RunError::Timeout),
            Ok(Err(e)) => Err(RunError::Spawn(e.to_string())),
            Ok(Ok(o)) => Ok(CmdOut { status: o.status.code().unwrap_or(-1), stdout: o.stdout, stderr: o.stderr }),
        }
    }
}

/// Single-quotes `s` for the phone's shell, which re-reads the joined argv.
fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// Width and height from a PNG header, or `None` if it is not a PNG.
fn png_size(b: &[u8]) -> Option<(u32, u32)> {
    if b.len() < 24 || b[..8] != [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a] || &b[12..16] != b"IHDR" {
        return None;
    }
    let w = u32::from_be_bytes([b[16], b[17], b[18], b[19]]);
    let h = u32::from_be_bytes([b[20], b[21], b[22], b[23]]);
    (w > 0 && h > 0).then_some((w, h))
}

/// The XML document in a `uiautomator dump` output, without the trailing chatter.
fn extract_tree(out: &[u8]) -> Option<String> {
    let s = String::from_utf8_lossy(out);
    let start = s.find("<?xml")?;
    let end_tag = "</hierarchy>";
    let end = s.rfind(end_tag)? + end_tag.len();
    (end > start).then(|| s[start..end].to_string())
}

fn valid_pkg(p: &str) -> bool {
    !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
}

/// Package of the focused window from `dumpsys window` output.
fn parse_foreground(out: &str) -> Option<String> {
    for marker in ["mCurrentFocus=", "mFocusedApp="] {
        let Some(line) = out.lines().find(|l| l.contains(marker)) else { continue };
        let rest = &line[line.find(marker).unwrap_or(0) + marker.len()..];
        let Some(tok) = rest.split_whitespace().find(|t| t.contains('/')) else { continue };
        let pkg = tok.split('/').next().unwrap_or("");
        return valid_pkg(pkg).then(|| pkg.to_string());
    }
    None
}

fn valid_key(k: &str) -> bool {
    k.strip_prefix("KEYCODE_").is_some_and(|r| !r.is_empty() && r.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_'))
}

fn encode_text(t: &str) -> std::result::Result<String, String> {
    if t.chars().count() > MAX_TEXT_CHARS {
        return Err(format!("text longer than {MAX_TEXT_CHARS} characters"));
    }
    if !t.chars().all(|c| (' '..='~').contains(&c) && c != '%') {
        return Err("text must be printable ASCII without '%'".to_string());
    }
    Ok(t.replace(' ', "%s"))
}

struct State {
    frame_id: u64,
    last: Option<Observation>,
    seen: HashSet<String>,
}

pub struct AdbAdapter {
    id: DeviceId,
    serial: String,
    runner: Arc<dyn CommandRunner>,
    clock: Arc<dyn Fn() -> u64 + Send + Sync>,
    state: Mutex<State>,
}

impl AdbAdapter {
    pub fn new(serial: &str, runner: Arc<dyn CommandRunner>, clock: Arc<dyn Fn() -> u64 + Send + Sync>) -> Result<AdbAdapter> {
        let id = DeviceId::parse(&format!("adb:{serial}"))?;
        Ok(AdbAdapter {
            id,
            serial: serial.to_string(),
            runner,
            clock,
            state: Mutex::new(State { frame_id: 0, last: None, seen: HashSet::new() }),
        })
    }

    fn st(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    async fn adb(&self, args: &[&str], timeout: Duration) -> std::result::Result<CmdOut, RunError> {
        let mut full = vec!["-s".to_string(), self.serial.clone()];
        full.extend(args.iter().map(|s| s.to_string()));
        self.runner.run("adb", &full, timeout).await
    }

    /// `adb shell <argv>`, each word quoted for the device shell.
    async fn shell(&self, words: &[String], timeout: Duration) -> std::result::Result<CmdOut, RunError> {
        let mut args = vec!["shell"];
        let quoted: Vec<String> = words.iter().map(|w| sh_quote(w)).collect();
        args.extend(quoted.iter().map(|s| s.as_str()));
        self.adb(&args, timeout).await
    }

    async fn foreground(&self) -> Option<String> {
        let out = self.adb(&["shell", "dumpsys", "window"], STATE_TIMEOUT).await.ok()?;
        if out.status != 0 {
            return None;
        }
        parse_foreground(&String::from_utf8_lossy(&out.stdout))
    }

    /// The `shell` words for the action, or the reason it cannot be sent.
    fn command(kind: &ActionKind, w: u32, h: u32) -> std::result::Result<Vec<String>, String> {
        let s = |v: &str| v.to_string();
        let n = |v: u32| v.to_string();
        let mut c = vec![s("input")];
        match kind {
            ActionKind::Tap { x, y } => c.extend([s("tap"), n(*x), n(*y)]),
            ActionKind::Drag { x1, y1, x2, y2 } => c.extend([s("swipe"), n(*x1), n(*y1), n(*x2), n(*y2), s(SWIPE_MS)]),
            ActionKind::Scroll { x, y, dx, dy } => {
                let ex = (*x as i64 + *dx as i64).clamp(0, w as i64 - 1);
                let ey = (*y as i64 + *dy as i64).clamp(0, h as i64 - 1);
                c.extend([s("swipe"), n(*x), n(*y), ex.to_string(), ey.to_string(), s(SWIPE_MS)]);
            }
            ActionKind::Type { text } => c.extend([s("text"), encode_text(text)?]),
            ActionKind::Key { key } => {
                if !valid_key(key) {
                    return Err(format!("invalid key: {key:?}"));
                }
                c.extend([s("keyevent"), key.clone()]);
            }
            ActionKind::Back => c.extend([s("keyevent"), s("KEYCODE_BACK")]),
            ActionKind::Home => c.extend([s("keyevent"), s("KEYCODE_HOME")]),
            ActionKind::Launch { app } => {
                if !valid_pkg(app) {
                    return Err(format!("invalid package: {app:?}"));
                }
                return Ok(vec![s("monkey"), s("-p"), app.clone(), s(MONKEY_CATEGORY_FLAG), s("android.intent.category.LAUNCHER"), s("1")]);
            }
        }
        Ok(c)
    }
}

fn rejected(reason: impl Into<String>) -> Result<Outcome> {
    Ok(Outcome::Rejected { reason: reason.into() })
}

#[async_trait]
impl DeviceAdapter for AdbAdapter {
    fn id(&self) -> &DeviceId {
        &self.id
    }

    fn platform(&self) -> Platform {
        Platform::Android
    }

    async fn caps(&self) -> Result<Vec<Capability>> {
        let out = self.adb(&["get-state"], STATE_TIMEOUT).await.map_err(|e| Error::Other(format!("adb get-state: {e:?}")))?;
        let state = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if out.status != 0 || state != "device" {
            let why = if out.status != 0 { String::from_utf8_lossy(&out.stderr).trim().to_string() } else { state };
            return Err(Error::Unsupported(format!("android device not ready: {why}")));
        }
        Ok(ALL_CAPS.to_vec())
    }

    async fn observe(&self) -> Result<Observation> {
        let shot =
            self.adb(&["exec-out", "screencap", "-p"], OBSERVE_TIMEOUT).await.map_err(|e| Error::Other(format!("adb screencap: {e:?}")))?;
        if shot.status != 0 {
            return Err(Error::Other(format!("adb screencap failed: {}", String::from_utf8_lossy(&shot.stderr).trim())));
        }
        let (w, h) = png_size(&shot.stdout).ok_or_else(|| Error::Invalid("screencap did not return a PNG".into()))?;
        let tree = match self.adb(&["exec-out", "uiautomator", "dump", "/dev/tty"], OBSERVE_TIMEOUT).await {
            Ok(o) if o.status == 0 => extract_tree(&o.stdout),
            _ => None,
        };
        let app = self.foreground().await;
        let taken_at_ms = (self.clock)();
        let mut s = self.st();
        s.frame_id += 1;
        let obs = Observation { frame_id: s.frame_id, w, h, image: shot.stdout, tree, app, taken_at_ms };
        s.last = Some(Observation { image: Vec::new(), tree: None, ..obs.clone() });
        Ok(obs)
    }

    async fn act(&self, action: &Action, lease: &Lease) -> Result<Outcome> {
        let (seen, last) = {
            let s = self.st();
            (s.seen.contains(&action.id), s.last.clone())
        };
        if seen {
            return rejected(format!("action id already seen: {}", action.id));
        }
        let Some(mut last) = last else { return rejected("no observation yet") };
        let now = (self.clock)();
        if lease.device != self.id {
            return rejected(format!("lease is for {}, not {}", lease.device.as_str(), self.id.as_str()));
        }
        if !lease.valid_at(now) {
            return rejected("lease expired");
        }
        last.app = self.foreground().await;
        if last.app.is_none() && !lease.deny_apps.is_empty() {
            return rejected("foreground app unknown while deny_apps is set");
        }
        if let Err(reason) = check_action(action, &last, lease, &self.id, &ALL_CAPS, (self.clock)()) {
            return rejected(reason);
        }
        let words = match Self::command(&action.kind, last.w, last.h) {
            Ok(w) => w,
            Err(reason) => return rejected(reason),
        };
        if !self.st().seen.insert(action.id.clone()) {
            return rejected(format!("action id already seen: {}", action.id));
        }
        match self.shell(&words, ACT_TIMEOUT).await {
            Ok(o) if o.status == 0 => Ok(Outcome::Done),
            Err(RunError::Spawn(e)) => rejected(format!("could not run adb: {e}")),
            Ok(_) | Err(RunError::Timeout) => Ok(Outcome::Unknown),
        }
    }
}
