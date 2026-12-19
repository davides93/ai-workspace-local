//! Device layer D1: types, the `DeviceAdapter` trait and pure safety checks. No I/O here.
//! Choices made where the spec was ambiguous: a `DeviceId` accepts only the exact kinds listed
//! (`local`, `adb:`, `peer:`, `computer:`); deny-list matching is exact string equality; a lease is
//! valid on `[granted_at_ms, granted_at_ms + ttl_ms)`; `Drag` checks both endpoints.
//! Deserialization goes through `DeviceId::parse` and `Lease::new`, so invalid JSON is refused.
//! NOTE: `deny_apps` naming an app that is unknown to the adapter is fail-open (the app is simply not matched): D2 (`AdbAdapter`) is fail-closed: with a non-empty `deny_apps` and an unknown foreground app it rejects.

use aiw_core::{Error, Result};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};

pub mod adb;
pub mod fake;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_adb;

pub use fake::FakeAdapter;

/// Longest lease a caller may request (10 minutes).
pub const MAX_LEASE_MS: u64 = 600_000;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String")]
pub struct DeviceId(String);

impl TryFrom<String> for DeviceId {
    type Error = Error;
    fn try_from(s: String) -> Result<DeviceId> {
        DeviceId::parse(&s)
    }
}

impl DeviceId {
    /// Accepts `local`, or `adb:<s>`, `peer:<s>`, `computer:<s>` with `<s>` non-empty in `[A-Za-z0-9._-]`.
    pub fn parse(s: &str) -> Result<DeviceId> {
        if s == "local" {
            return Ok(DeviceId(s.to_string()));
        }
        let rest = ["adb:", "peer:", "computer:"].iter().find_map(|p| s.strip_prefix(p));
        match rest {
            Some(r) if !r.is_empty() && r.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')) => {
                Ok(DeviceId(s.to_string()))
            }
            _ => Err(Error::Invalid(format!("invalid device id: {s:?}"))),
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Platform {
    Android,
    Ios,
    Macos,
    Windows,
    Linux,
    Container,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    Screenshot,
    A11yTree,
    Touch,
    Pointer,
    Keys,
    Text,
    Global,
    Launch,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Observation {
    pub frame_id: u64,
    pub w: u32,
    pub h: u32,
    pub image: Vec<u8>,
    pub tree: Option<String>,
    pub app: Option<String>,
    pub taken_at_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Action {
    pub id: String,
    pub frame_id: u64,
    pub kind: ActionKind,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ActionKind {
    Tap { x: u32, y: u32 },
    Drag { x1: u32, y1: u32, x2: u32, y2: u32 },
    Scroll { x: u32, y: u32, dx: i32, dy: i32 },
    Type { text: String },
    Key { key: String },
    Back,
    Home,
    Launch { app: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Outcome {
    Done,
    Rejected {
        reason: String,
    },
    /// The action may or may not have happened; it must never be retried with the same id.
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Approve {
    PerAction,
    Session,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "LeaseRaw")]
pub struct Lease {
    pub device: DeviceId,
    pub granted_at_ms: u64,
    pub ttl_ms: u64,
    pub deny_apps: Vec<String>,
    pub approve: Approve,
}

#[derive(Deserialize)]
struct LeaseRaw {
    device: DeviceId,
    granted_at_ms: u64,
    ttl_ms: u64,
    deny_apps: Vec<String>,
    approve: Approve,
}

impl TryFrom<LeaseRaw> for Lease {
    type Error = Error;
    fn try_from(r: LeaseRaw) -> Result<Lease> {
        Lease::new(r.device, r.granted_at_ms, r.ttl_ms, r.deny_apps, r.approve)
    }
}

impl Lease {
    pub fn new(device: DeviceId, granted_at_ms: u64, ttl_ms: u64, deny_apps: Vec<String>, approve: Approve) -> Result<Lease> {
        if ttl_ms == 0 || ttl_ms > MAX_LEASE_MS {
            return Err(Error::Invalid(format!("lease ttl_ms must be in 1..={MAX_LEASE_MS}, got {ttl_ms}")));
        }
        Ok(Lease { device, granted_at_ms, ttl_ms, deny_apps, approve })
    }

    pub fn valid_at(&self, now_ms: u64) -> bool {
        now_ms >= self.granted_at_ms && now_ms < self.granted_at_ms.saturating_add(self.ttl_ms)
    }
}

/// Capabilities that can perform the action: having any one of them is enough.
pub fn required_caps(kind: &ActionKind) -> &'static [Capability] {
    use Capability::*;
    match kind {
        ActionKind::Tap { .. } | ActionKind::Drag { .. } | ActionKind::Scroll { .. } => &[Touch, Pointer],
        ActionKind::Type { .. } => &[Text],
        ActionKind::Key { .. } => &[Keys],
        ActionKind::Back | ActionKind::Home => &[Global, Keys],
        ActionKind::Launch { .. } => &[Launch],
    }
}

/// Pure pre-flight check; `Err` carries the human-readable rejection reason.
pub fn check_action(
    a: &Action,
    last: &Observation,
    lease: &Lease,
    dev: &DeviceId,
    caps: &[Capability],
    now_ms: u64,
) -> std::result::Result<(), String> {
    if a.frame_id != last.frame_id {
        return Err(format!("stale frame: action targets {}, latest is {}", a.frame_id, last.frame_id));
    }
    let inside = |x: u32, y: u32| x < last.w && y < last.h;
    let ok = match &a.kind {
        ActionKind::Tap { x, y } | ActionKind::Scroll { x, y, .. } => inside(*x, *y),
        ActionKind::Drag { x1, y1, x2, y2 } => inside(*x1, *y1) && inside(*x2, *y2),
        _ => true,
    };
    if !ok {
        return Err(format!("point outside the {}x{} frame", last.w, last.h));
    }
    if &lease.device != dev {
        return Err(format!("lease is for {}, not {}", lease.device.as_str(), dev.as_str()));
    }
    if !lease.valid_at(now_ms) {
        return Err("lease expired".to_string());
    }
    let denied = |app: &str| lease.deny_apps.iter().any(|d| d == app);
    if let Some(app) = &last.app {
        if denied(app) {
            return Err(format!("app denied: {app}"));
        }
    }
    if let ActionKind::Launch { app } = &a.kind {
        if denied(app) {
            return Err(format!("app denied: {app}"));
        }
    }
    let need = required_caps(&a.kind);
    if !need.iter().any(|c| caps.contains(c)) {
        return Err(format!("missing capability, need one of {need:?}"));
    }
    Ok(())
}

#[async_trait]
pub trait DeviceAdapter: Send + Sync {
    fn id(&self) -> &DeviceId;
    fn platform(&self) -> Platform;
    async fn caps(&self) -> Result<Vec<Capability>>;
    async fn observe(&self) -> Result<Observation>;
    async fn act(&self, action: &Action, lease: &Lease) -> Result<Outcome>;
}
