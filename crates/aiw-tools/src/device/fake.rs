//! Deterministic in-memory adapter for tests of the layers above. Always compiled.
//! Choice: every action id is recorded when `act` first sees it, even if the action is then
//! rejected by `check_action`, so a retry must use a fresh id.

use super::*;
use std::collections::HashSet;
use std::sync::Mutex;

struct State {
    frame_id: u64,
    now_ms: u64,
    app: Option<String>,
    script: Vec<Outcome>,
    seen: HashSet<String>,
    executed: Vec<Action>,
}

pub struct FakeAdapter {
    id: DeviceId,
    platform: Platform,
    caps: Vec<Capability>,
    w: u32,
    h: u32,
    state: Mutex<State>,
}

impl FakeAdapter {
    pub fn new(id: DeviceId, platform: Platform, caps: Vec<Capability>, w: u32, h: u32) -> FakeAdapter {
        let state = State { frame_id: 0, now_ms: 0, app: None, script: Vec::new(), seen: HashSet::new(), executed: Vec::new() };
        FakeAdapter { id, platform, caps, w, h, state: Mutex::new(state) }
    }

    fn st(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn set_now(&self, now_ms: u64) {
        self.st().now_ms = now_ms;
    }

    /// App reported by the next observations.
    pub fn set_app(&self, app: Option<String>) {
        self.st().app = app;
    }

    /// Outcomes returned, in order, by actions that pass the checks. Empty script: `Done`.
    pub fn script(&self, outcomes: Vec<Outcome>) {
        self.st().script = outcomes;
    }

    pub fn executed(&self) -> Vec<Action> {
        self.st().executed.clone()
    }
}

#[async_trait]
impl DeviceAdapter for FakeAdapter {
    fn id(&self) -> &DeviceId {
        &self.id
    }

    fn platform(&self) -> Platform {
        self.platform
    }

    async fn caps(&self) -> Result<Vec<Capability>> {
        Ok(self.caps.clone())
    }

    async fn observe(&self) -> Result<Observation> {
        let mut s = self.st();
        s.frame_id += 1;
        Ok(Observation {
            frame_id: s.frame_id,
            w: self.w,
            h: self.h,
            image: Vec::new(),
            tree: None,
            app: s.app.clone(),
            taken_at_ms: s.now_ms,
        })
    }

    async fn act(&self, action: &Action, lease: &Lease) -> Result<Outcome> {
        let mut s = self.st();
        if !s.seen.insert(action.id.clone()) {
            return Ok(Outcome::Rejected { reason: format!("action id already seen: {}", action.id) });
        }
        let last = Observation {
            frame_id: s.frame_id,
            w: self.w,
            h: self.h,
            image: Vec::new(),
            tree: None,
            app: s.app.clone(),
            taken_at_ms: s.now_ms,
        };
        if let Err(reason) = check_action(action, &last, lease, &self.id, &self.caps, s.now_ms) {
            return Ok(Outcome::Rejected { reason });
        }
        let out = if s.script.is_empty() { Outcome::Done } else { s.script.remove(0) };
        if !matches!(out, Outcome::Rejected { .. }) {
            s.executed.push(action.clone());
        }
        Ok(out)
    }
}
