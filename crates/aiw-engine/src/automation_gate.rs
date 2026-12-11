//! Shared background safety policy (`AutomationGate`) enforced across proactive ticks,
//! background tasks, and scheduled workflows.
//!
//! Evaluates, in order:
//! 1. Emergency kill switch (`proactive.killed`) — hard block, never bypassed by soft overrides.
//! 2. Quiet hours (`proactive.quiet_hours`) — soft block, auto-resumes when the window ends.
//! 3. Power state (`proactive.only_on_power` + platform power probe) — soft block on battery.
//! 4. Shared daily time budget (`proactive.daily_budget_minutes` vs proactive + tasks + scheduled workflows).

use crate::proactive::{in_quiet_hours, parse_quiet_hours};
use crate::Engine;
use aiw_core::datetime::{DateTime, Local};
use std::sync::atomic::Ordering;

/// A safety rule blocking background automation right now.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct GateBlock {
    pub reason: &'static str,
    pub text: String,
    /// It goes on by itself when the rule stops applying.
    pub auto: bool,
    /// A soft override (`force`) does not lift it.
    pub hard: bool,
}

/// Shared safety gate over kill switch, quiet hours, battery power, and daily time budget.
pub(crate) struct AutomationGate<'a> {
    engine: &'a Engine,
}

impl Engine {
    pub(crate) fn automation_gate(&self) -> AutomationGate<'_> {
        AutomationGate { engine: self }
    }
}

impl<'a> AutomationGate<'a> {
    pub(crate) fn is_killed(&self) -> bool {
        self.engine.0.proactive.killed.load(Ordering::SeqCst)
    }

    pub(crate) fn quiet_hours(&self) -> String {
        self.engine.cfg_str("proactive.quiet_hours", "")
    }

    pub(crate) fn in_quiet_hours(&self, now: DateTime<Local>) -> bool {
        in_quiet_hours(&self.quiet_hours(), now.time())
    }

    pub(crate) fn only_on_power(&self) -> bool {
        self.engine.0.config.get("proactive.only_on_power").and_then(|v| v.as_bool()).unwrap_or(true)
    }

    pub(crate) fn on_power(&self) -> Option<bool> {
        *self.engine.0.proactive.on_power.lock().unwrap()
    }

    pub(crate) fn daily_budget_minutes(&self) -> u64 {
        self.engine.cfg_u64("proactive.daily_budget_minutes", 15)
    }

    /// Total background seconds spent today across proactive ticks, background tasks, and scheduled workflows.
    pub(crate) fn spent_seconds_today(&self, now: DateTime<Local>) -> f64 {
        self.engine.proactive_spent_s(now) + self.engine.tasks_seconds_today(now)
    }

    /// Evaluates the shared safety policy at `now`.
    /// When `allow_soft_override` is `true`, quiet hours, battery, and daily budget are bypassed,
    /// while the emergency kill switch (`hard: true`) is still enforced.
    pub(crate) fn evaluate(&self, now: DateTime<Local>, allow_soft_override: bool) -> Option<GateBlock> {
        if self.is_killed() {
            return Some(GateBlock {
                reason: "kill_switch",
                text: "Fermato dal pulsante di emergenza: riparte solo quando scegli di nuovo il livello nelle impostazioni.".into(),
                auto: false,
                hard: true,
            });
        }
        if allow_soft_override {
            return None;
        }
        let quiet = self.quiet_hours();
        if in_quiet_hours(&quiet, now.time()) {
            let end = parse_quiet_hours(&quiet).map(|(_, b)| b.format("%H:%M").to_string()).unwrap_or_default();
            return Some(GateBlock {
                reason: "quiet_hours",
                text: format!("Orario di silenzio ({}): riprende da solo alle {end}.", quiet.trim()),
                auto: true,
                hard: false,
            });
        }
        if self.only_on_power() && self.on_power() == Some(false) {
            return Some(GateBlock {
                reason: "battery",
                text: "Il computer è a batteria: riprende da solo quando è collegato.".into(),
                auto: true,
                hard: false,
            });
        }
        let budget_min = self.daily_budget_minutes();
        if budget_min == 0 {
            return Some(GateBlock {
                reason: "daily_budget",
                text: "Il tempo di oggi è finito (0 minuti al giorno): aumentalo nelle impostazioni, o scegli «Riprendi comunque».".into(),
                auto: false,
                hard: false,
            });
        }
        if self.spent_seconds_today(now) >= (budget_min * 60) as f64 {
            return Some(GateBlock {
                reason: "daily_budget",
                text: format!("Il tempo di oggi è finito ({budget_min} minuti): riprende da solo domani."),
                auto: true,
                hard: false,
            });
        }
        None
    }
}
