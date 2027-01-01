//! The proactive assistant: a heartbeat that looks at what is new and leaves **proposals** for the
//! person; it never acts by itself.
//!
//! ## Flow of one tick
//! 1. Gates, in this order: the level (`proactive.level`, off by default), the kill switch, the quiet
//!    hours, the power state (where the platform reports it), the daily budget, a run already going
//!    on. A skipped tick records why ([`ProactiveStatus::skipped_reason`]).
//! 2. Due reminders from the memory (`kind = reminder`, `due_at` passed) become proposals directly:
//!    no model is asked.
//! 3. A compact context: failed workflow runs since the last tick, approvals waiting, new files in
//!    `proactive.watch_folders`. **If there is nothing in it no model is called.** (Pinned memories and the
//!    proposals already open are background for the question, not reasons to ask it.)
//! 4. The smallest suitable model is asked ONE question with a strict, tiny JSON answer: is there
//!    something useful to do now, and which single item.
//! 5. If yes, the chosen agent runs in plan / read-only mode with a small budget and writes the proposal
//!    (title, what was noticed, a ready-to-run instruction). Approving it later starts a normal run
//!    under the agent's usual policy.
//! 6. At `proactive.briefing_time` (or at the first tick after it, once a day) the morning briefing is
//!    written, from data only, with no model and no connector.
//!
//! The wake sources reuse the workflow trigger machinery ([`aiw_workflow::Scheduler`] with virtual
//! workflows: an interval and a cron), plus due reminders and `POST /api/proactive/tick`.

use crate::adviser::{self, MainModel};
use crate::{defaults, Engine};
use aiw_core::api::{AdviserTask, AgentProfile, BudgetLimits, InferenceProfile, ProactiveStatus, Proposal, TickResult, WorkflowDef};
use aiw_core::datetime::{format_rfc3339_zoned, parse_rfc3339, resolve_local_earliest, unix_seconds, SecondsFormat};
use aiw_core::{ids::new_id, now_rfc3339, Error, Result};
use aiw_runtimes::{ChatDelta, ChatRequest, Msg};
use aiw_tools::Risk;
use futures::StreamExt;
use jiff::{civil, tz::TimeZone, SignedDuration, Timestamp, Zoned};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Mutex;
use tokio_util::sync::CancellationToken;

/// Prefix of the id of the agent a proposal run uses: the configured agent, read-only.
pub const PROACTIVE_PREFIX: &str = "proactive:";
/// Days an open proposal waits before it expires.
pub const PROPOSAL_DAYS: i64 = 7;
const STATE_KIND: &str = "proactive";
const STATE_ID: &str = "state";
const MAX_ITEMS: usize = 8;

/// What woke the heartbeat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wake {
    Interval,
    Briefing,
    Reminder,
    Manual,
}

impl Wake {
    pub fn as_str(self) -> &'static str {
        match self {
            Wake::Interval => "interval",
            Wake::Briefing => "briefing",
            Wake::Reminder => "reminder",
            Wake::Manual => "manual",
        }
    }
    pub fn parse(s: &str) -> Option<Wake> {
        Some(match s {
            "interval" => Wake::Interval,
            "briefing" => Wake::Briefing,
            "reminder" => Wake::Reminder,
            "manual" => Wake::Manual,
            _ => return None,
        })
    }
}

/// Runtime state of the heartbeat that is not a document.
#[derive(Default)]
pub(crate) struct ProactiveRuntime {
    /// One tick at a time.
    pub lock: tokio::sync::Mutex<()>,
    /// The kill switch was used: nothing runs until the level is set again.
    pub killed: std::sync::atomic::AtomicBool,
    /// The scheduler of the wake sources (the workflow trigger machinery, with virtual workflows).
    pub sched: Mutex<aiw_workflow::Scheduler>,
    /// Power state, when the platform reports it (`None` = unknown: the setting is ignored).
    pub on_power: Mutex<Option<bool>>,
    /// Cancels the model call or run of the tick in progress (kill switch).
    pub current: Mutex<Option<CancellationToken>>,
    /// Why the last scheduled workflow trigger was skipped by the shared safety gate, if any.
    pub last_workflow_skip: Mutex<Option<String>>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct State {
    /// Last tick that was not skipped (RFC 3339): "since the last tick" starts here.
    last_tick_at: Option<String>,
    last_result: Option<TickResult>,
    last_skip: Option<String>,
    /// `YYYY-MM-DD` the budget below belongs to.
    spent_day: String,
    spent_s: f64,
}

/// Finalize even when the background deadline drops the tick future.
struct TickAccounting<'a> {
    engine: &'a Engine,
    state: State,
    started: std::time::Instant,
    at: Zoned,
    result: TickResult,
    cancel: CancellationToken,
    advance_watermark: bool,
}

impl Drop for TickAccounting<'_> {
    fn drop(&mut self) {
        self.cancel.cancel();
        *self.engine.0.proactive.current.lock().unwrap() = None;
        self.state.spent_s += self.started.elapsed().as_secs_f64();
        if self.advance_watermark {
            self.state.last_tick_at = Some(format_rfc3339_zoned(&self.at, SecondsFormat::Auto, false));
        }
        self.state.last_skip = None;
        self.state.last_result = Some(self.result.clone());
        self.engine.save_state(&self.state);
    }
}

// ------------------------------------------------------------------------------------ pure helpers

fn parse_hhmm(s: &str) -> Option<civil::Time> {
    let (h, m) = s.trim().split_once(':')?;
    civil::Time::new(h.trim().parse().ok()?, m.trim().parse().ok()?, 0, 0).ok()
}

/// `22:00-07:00` → `(22:00, 07:00)`; anything else (including an empty value) → `None` (no quiet hours).
pub fn parse_quiet_hours(spec: &str) -> Option<(civil::Time, civil::Time)> {
    let (a, b) = spec.split_once('-')?;
    let (a, b) = (parse_hhmm(a)?, parse_hhmm(b)?);
    (a != b).then_some((a, b))
}

/// Is `t` inside the quiet hours? The window may cross midnight; the start is included, the end is not.
pub fn in_quiet_hours(spec: &str, t: civil::Time) -> bool {
    match parse_quiet_hours(spec) {
        Some((a, b)) if a < b => t >= a && t < b,
        Some((a, b)) => t >= a || t < b,
        None => false,
    }
}

/// Reply of the filter: `Some(index)` (1-based) when it found one item worth acting on. A reply that is
/// not the strict form (a boolean `act`, an in-range integer `item` when `act` is true) counts as "no".
pub fn parse_filter(answer: &str, items: usize) -> Option<usize> {
    let v = aiw_agent::schema::extract_json(answer)?;
    if !v.get("act")?.as_bool()? {
        return None;
    }
    let n = v.get("item")?.as_u64()? as usize;
    (1..=items).contains(&n).then_some(n)
}

pub(crate) fn short(s: &str, n: usize) -> String {
    let one: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() <= n {
        one
    } else {
        format!("{}…", one.chars().take(n.saturating_sub(1)).collect::<String>().trim_end())
    }
}

/// Files in `folders` (two levels deep, no hidden ones, at most 400 entries looked at) modified after `since`, newest first.
fn new_files(folders: &[String], since: Timestamp) -> Vec<(String, PathBuf, Timestamp)> {
    let mut out = Vec::new();
    let mut seen = 0usize;
    for f in folders {
        let root = aiw_core::paths::expand_home(f);
        let mut stack = vec![(root.clone(), 0u8)];
        while let Some((dir, depth)) = stack.pop() {
            let Ok(rd) = std::fs::read_dir(&dir) else { continue };
            for e in rd.flatten() {
                seen += 1;
                if seen > 400 {
                    break;
                }
                if e.file_name().to_string_lossy().starts_with('.') {
                    continue;
                }
                let Ok(meta) = e.metadata() else { continue };
                if meta.is_dir() {
                    if depth < 1 {
                        stack.push((e.path(), depth + 1));
                    }
                } else if let Some(m) = meta.modified().ok().and_then(|t| Timestamp::try_from(t).ok()) {
                    if m > since {
                        out.push((f.clone(), e.path(), m));
                    }
                }
            }
        }
    }
    out.sort_by_key(|f| std::cmp::Reverse(f.2));
    out
}

/// One thing the filter may pick.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Item {
    /// Key that keeps the same thing from being proposed twice.
    source: String,
    /// One line for the filter and the proposal run.
    text: String,
}

fn filter_messages(items: &[Item], pinned: &[String], open_titles: &[String]) -> Vec<Msg> {
    let mut u = String::from("Cose da guardare:\n");
    for (i, it) in items.iter().enumerate() {
        u.push_str(&format!("{}. {}\n", i + 1, short(&it.text, 160)));
    }
    if !pinned.is_empty() {
        u.push_str("\nCose che l'utente vuole sempre presenti:\n");
        for p in pinned {
            u.push_str(&format!("- {}\n", short(p, 120)));
        }
    }
    if !open_titles.is_empty() {
        u.push_str("\nProposte già in attesa (non ripeterle):\n");
        for t in open_titles {
            u.push_str(&format!("- {}\n", short(t, 100)));
        }
    }
    vec![
        Msg::system(
            "Sei un filtro. Decidi se UNA delle cose elencate merita che l'assistente prepari ora una proposta per l'utente. \
Nel dubbio, no. Rispondi SOLO con un JSON: {\"act\": true, \"item\": <numero>, \"why\": \"<una frase>\"} oppure {\"act\": false}.",
        ),
        Msg::user(u),
    ]
}

fn proposal_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "title": {"type": "string"},
            "noticed": {"type": "string"},
            "instruction": {"type": "string"}
        },
        "required": ["title", "noticed", "instruction"]
    })
}

/// What the calendar and mail connectors have for this tick (empty when they are off or have nothing).
#[derive(Debug, Default)]
pub(crate) struct ConnectorCtx {
    /// Events of today that are not over yet, in time order.
    events: Vec<aiw_tools::connectors::Event>,
    /// Messages that arrived since the last tick, newest first.
    pub(crate) mail: Vec<aiw_tools::connectors::Mail>,
    /// Calendar sources and mail sources that could not be read (a count, never their names or paths: the briefing may
    /// be sent to a channel).
    pub(crate) calendar_unread: usize,
    pub(crate) mail_unread: usize,
}

impl ConnectorCtx {
    /// Lines for the morning briefing: data only.
    pub(crate) fn lines(&self) -> Vec<String> {
        let mut out = vec![];
        if !self.events.is_empty() {
            let shown: Vec<String> = self.events.iter().take(3).map(aiw_tools::connectors::event_line).collect();
            let more = self.events.len().saturating_sub(3);
            out.push(format!(
                "In agenda oggi: {} {}: {}{}.",
                self.events.len(),
                if self.events.len() == 1 { "evento" } else { "eventi" },
                shown.join("; "),
                if more > 0 { format!(" e altri {more}") } else { String::new() }
            ));
        }
        if !self.mail.is_empty() {
            out.push(self.mail_line());
        }
        // A source that cannot be read is said, so that an empty calendar is not taken for a free day.
        for (n, what) in [(self.calendar_unread, "del calendario"), (self.mail_unread, "della posta")] {
            if n > 0 {
                out.push(format!(
                    "Non ho potuto leggere {n} {} {what}: controlla i connettori nelle impostazioni.",
                    if n == 1 { "fonte" } else { "fonti" }
                ));
            }
        }
        out
    }

    fn mail_line(&self) -> String {
        let top: Vec<String> = self.mail.iter().take(3).map(|m| format!("«{}» di {}", short(&m.subject, 50), short(&m.from, 30))).collect();
        format!(
            "Posta nuova: {} {}: {}{}.",
            self.mail.len(),
            if self.mail.len() == 1 { "messaggio" } else { "messaggi" },
            top.join("; "),
            if self.mail.len() > 3 { format!(" e altri {}", self.mail.len() - 3) } else { String::new() }
        )
    }

    /// Things the filter may pick. The key changes only when the thing does (same events, same newest message).
    pub(crate) fn items(&self, now: &Zoned) -> Vec<Item> {
        let mut out = vec![];
        if !self.events.is_empty() {
            use sha2::{Digest, Sha256};
            let mut h = Sha256::new();
            for e in &self.events {
                h.update(format!("{}|{}\n", unix_seconds(e.start.timestamp()), e.summary));
            }
            let digest = aiw_core::hex_encode(&h.finalize()[..6]);
            let list: Vec<String> = self.events.iter().take(5).map(aiw_tools::connectors::event_line).collect();
            out.push(Item {
                source: format!("calendar:{}:{digest}", now.strftime("%Y-%m-%d")),
                text: format!("In agenda oggi, ancora da fare: {}.", list.join("; ")),
            });
        }
        if let Some(newest) = self.mail.first() {
            out.push(Item { source: format!("mail:{}", unix_seconds(newest.date.timestamp())), text: self.mail_line() });
        }
        out
    }
}

// ------------------------------------------------------------------------------------ the engine

impl Engine {
    pub(crate) fn cfg_str(&self, key: &str, default: &str) -> String {
        self.0.config.get(key).and_then(|v| v.as_str().map(str::to_string)).unwrap_or_else(|| default.to_string())
    }
    pub(crate) fn cfg_u64(&self, key: &str, default: u64) -> u64 {
        self.0.config.get(key).and_then(|v| v.as_u64()).unwrap_or(default)
    }
    pub fn proactive_level(&self) -> String {
        match self.cfg_str("proactive.level", "off").as_str() {
            l @ ("propose" | "act_readonly") => l.to_string(),
            _ => "off".into(),
        }
    }
    fn briefing_time(&self) -> civil::Time {
        parse_hhmm(&self.cfg_str("proactive.briefing_time", "08:00")).unwrap_or_else(|| civil::time(8, 0, 0, 0))
    }
    fn state(&self) -> State {
        self.0.store.get_doc(STATE_KIND, STATE_ID).ok().flatten().unwrap_or_default()
    }
    #[cfg(test)]
    pub(crate) fn proactive_last_tick_at(&self) -> Option<String> {
        self.state().last_tick_at
    }
    /// Seconds the heartbeat itself used today (the time of the background tasks is counted apart).
    pub(crate) fn proactive_spent_s(&self, now: &Zoned) -> f64 {
        let st = self.state();
        if st.spent_day == now.strftime("%Y-%m-%d").to_string() {
            st.spent_s
        } else {
            0.0
        }
    }
    fn save_state(&self, s: &State) {
        let _ = self.0.store.put_doc(STATE_KIND, STATE_ID, s);
    }

    /// Copies the connector settings (`connectors.*`) to the tools. Called at start and when one changes.
    pub(crate) fn sync_connectors(&self) {
        let list = |k: &str| -> Vec<String> { self.0.config.get(k).and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default() };
        self.0.connectors.set(aiw_tools::connectors::Config {
            calendar_enabled: self.0.config.get_bool("connectors.calendar.enabled"),
            calendar_sources: list("connectors.calendar.sources"),
            mail_enabled: self.0.config.get_bool("connectors.mail.enabled"),
            mail_sources: list("connectors.mail.sources"),
            imap: self.imap_runtime(),
            imap_days: self.0.config.get("connectors.mail.imap_days").and_then(|v| v.as_u64()).unwrap_or(0) as u32,
            imap_max_messages: self.0.config.get("connectors.mail.imap_max_messages").and_then(|v| v.as_u64()).unwrap_or(0) as usize,
            extra_roots: self.tls_roots(),
        });
    }

    /// Copies the search settings (`search.*`) to the tool. Called at start and when one changes.
    pub(crate) fn sync_search(&self) {
        let text = |k: &str| self.0.config.get_str(k).unwrap_or_default();
        self.0.search.set(aiw_tools::search::Config {
            provider: text("search.provider"),
            searxng_url: text("search.searxng_url"),
            brave_api_key: text("search.brave_api_key"),
        });
    }

    /// Quiet hours right now (for the desktop shell, which holds notifications back).
    pub fn proactive_quiet_now(&self) -> bool {
        self.in_quiet_hours_now(&Zoned::now())
    }

    /// Whether `now` is inside `proactive.quiet_hours` (used by the heartbeat and by the notifications).
    pub fn in_quiet_hours_now(&self, now: &Zoned) -> bool {
        in_quiet_hours(&self.cfg_str("proactive.quiet_hours", ""), now.time())
    }

    /// The platform tells whether the computer is on mains power (`None`: it does not know).
    pub fn set_on_power(&self, on_power: Option<bool>) {
        *self.0.proactive.on_power.lock().unwrap() = on_power;
    }

    /// Called by the kill switch: stops what a tick is doing and keeps the heartbeat off until the level is set again.
    pub(crate) fn proactive_killed(&self) {
        self.0.proactive.killed.store(true, std::sync::atomic::Ordering::SeqCst);
        if let Some(t) = self.0.proactive.current.lock().unwrap().take() {
            t.cancel();
        }
        self.notify(crate::WorkspaceTopic::Proposals);
    }

    /// The person set the level: the heartbeat and scheduled workflows may run again.
    pub(crate) fn proactive_level_set(&self) {
        self.0.proactive.killed.store(false, std::sync::atomic::Ordering::SeqCst);
        *self.0.proactive.last_workflow_skip.lock().unwrap() = None;
        self.notify(crate::WorkspaceTopic::Proposals);
    }

    pub(crate) fn record_workflow_skip(&self, reason: Option<String>) {
        *self.0.proactive.last_workflow_skip.lock().unwrap() = reason;
    }

    // -------------------------------------------------------------------------------- status & API
    pub fn proactive_status(&self) -> ProactiveStatus {
        self.proactive_status_at(&Zoned::now())
    }

    pub fn proactive_status_at(&self, now: &Zoned) -> ProactiveStatus {
        let st = self.state();
        let level = self.proactive_level();
        let gate = self.automation_gate();
        let today = now.strftime("%Y-%m-%d").to_string();
        let spent = if st.spent_day == today { st.spent_s } else { 0.0 } + self.tasks_seconds_today(now);
        let next_wake = (level != "off").then(|| format_rfc3339_zoned(&self.next_wake(&st, now), SecondsFormat::Auto, false));
        let quiet = gate.quiet_hours();
        let quiet_hours = (!quiet.trim().is_empty()).then(|| quiet.trim().to_string());
        ProactiveStatus {
            level,
            last_tick: st.last_result.clone(),
            skipped_reason: st.last_skip.clone(),
            next_wake,
            budget_used_minutes: (spent / 60.0 * 10.0).round() / 10.0,
            budget_minutes: gate.daily_budget_minutes() as u32,
            open_proposals: self
                .0
                .store
                .proposal_list(Some("open"), 500)
                .map(|l| l.iter().filter(|p| p.kind == "proposal").count() as u32)
                .unwrap_or(0),
            stopped_by_kill_switch: gate.is_killed(),
            on_power: gate.on_power(),
            quiet_hours,
            in_quiet_hours: gate.in_quiet_hours(now),
            only_on_power: Some(gate.only_on_power()),
            workflow_skipped_reason: self.0.proactive.last_workflow_skip.lock().unwrap().clone(),
        }
    }

    fn next_wake(&self, st: &State, now: &Zoned) -> Zoned {
        let every = SignedDuration::from_mins(self.cfg_u64("proactive.interval_minutes", 30).max(5) as i64);
        let last = st.last_tick_at.as_deref().and_then(|t| parse_rfc3339(t).ok()).map(|(t, _)| t.to_zoned(TimeZone::system()));
        let interval = last.map(|l| &l + every).filter(|t| t.timestamp() > now.timestamp()).unwrap_or_else(|| now + every);
        let today = resolve_local_earliest(now.date().to_datetime(self.briefing_time())).unwrap_or_else(|| now.clone());
        let briefing = if today.timestamp() > now.timestamp() { today } else { &today + SignedDuration::from_hours(24) };
        if interval.timestamp() <= briefing.timestamp() {
            interval
        } else {
            briefing
        }
    }

    /// Proposals, newest first. `status` / `kind` narrow the list. Approved proposals whose run ended become `done`,
    /// and open ones past their date `expired`, before the list is read.
    pub fn proposals(&self, status: Option<&str>, kind: Option<&str>) -> Result<Vec<Proposal>> {
        let status = status.filter(|s| !s.is_empty());
        if let Some(s) = status {
            if !aiw_core::api::PROPOSAL_STATUSES.contains(&s) {
                return Err(Error::Invalid(format!("stato non valido «{s}»: usa {}", aiw_core::api::PROPOSAL_STATUSES.join(", "))));
            }
        }
        let kind = kind.filter(|k| !k.is_empty());
        if let Some(k) = kind {
            if !aiw_core::api::PROPOSAL_KINDS.contains(&k) {
                return Err(Error::Invalid(format!("tipo non valido «{k}»: usa {}", aiw_core::api::PROPOSAL_KINDS.join(", "))));
            }
        }
        if matches!(status, None | Some("open" | "expired")) {
            let _ = self.0.store.proposal_expire(&format_rfc3339_zoned(&Zoned::now(), SecondsFormat::Auto, false));
        }
        if matches!(status, None | Some("approved" | "done")) {
            self.refresh_approved_proposals();
        }
        let mut list = self.0.store.proposal_list(status, 500)?;
        if let Some(k) = kind {
            list.retain(|p| p.kind == k);
        }
        Ok(list)
    }

    fn proposal_get_or_not_found(&self, id: &str) -> Result<Proposal> {
        self.0.store.proposal_get(id)?.ok_or_else(|| Error::NotFound(format!("proposta {id} non trovata")))
    }

    pub fn proposal(&self, id: &str) -> Result<Proposal> {
        let p = self.proposal_get_or_not_found(id)?;
        match p.status.as_str() {
            "open" => {
                let now = format_rfc3339_zoned(&Zoned::now(), SecondsFormat::Auto, false);
                if p.expires_at <= now {
                    let _ = self.0.store.proposal_transition(&p.id, &["open"], "expired", Some(&now), None, None)?;
                    return self.proposal_get_or_not_found(id);
                }
            }
            "approved" => {
                // A proposal that became a task is done when the task is; one approved before tasks existed, when its run is.
                let finished = match self.proposal_task_finished(&p.id) {
                    Some(done) => done,
                    None => p.run_id.as_deref().is_some_and(|r| self.run_done(r)),
                };
                if finished {
                    let _ = self.0.store.proposal_transition(&p.id, &["approved"], "done", None, None, None)?;
                    return self.proposal_get_or_not_found(id);
                }
            }
            _ => {}
        }
        Ok(p)
    }

    fn refresh_proposals(&self, now: &Zoned) {
        let _ = self.0.store.proposal_expire(&format_rfc3339_zoned(now, SecondsFormat::Auto, false));
        self.refresh_approved_proposals();
    }

    fn refresh_approved_proposals(&self) {
        let approved = self.0.store.proposal_list(Some("approved"), 100).unwrap_or_default();
        if approved.is_empty() {
            return;
        }
        let finished_by_proposal = self.proposal_tasks_finished_map();
        for p in approved {
            // A proposal that became a task is done when the task is; one approved before tasks existed, when its run is.
            let finished = match finished_by_proposal.get(&p.id).copied() {
                Some(done) => done,
                None => p.run_id.as_deref().is_some_and(|r| self.run_done(r)),
            };
            if finished {
                let _ = self.0.store.proposal_transition(&p.id, &["approved"], "done", None, None, None);
            }
        }
    }

    pub fn proposal_dismiss(&self, id: &str) -> Result<Proposal> {
        let p = self.proposal(id)?;
        if !self.0.store.proposal_transition(id, &["open"], "dismissed", Some(&now_rfc3339()), None, None)? {
            return Err(Error::Conflict(format!("la proposta «{}» non è più in attesa ({})", p.title, p.status)));
        }
        self.audit_user("proposal.dismiss", &p.title);
        self.notify(crate::WorkspaceTopic::Proposals);
        self.proposal_get_or_not_found(id)
    }

    /// Approves a proposal: a normal run of its agent starts in a new session with the instruction (edited or not),
    /// with the agent's usual policy and approvals. Run and proposal are linked.
    pub async fn proposal_approve(&self, id: &str, instruction: Option<&str>) -> Result<Proposal> {
        let p = self.proposal(id)?;
        if p.kind != "proposal" {
            return Err(Error::Conflict("un riepilogo non si esegue: puoi solo leggerlo o scartarlo".into()));
        }
        if p.status != "open" {
            return Err(Error::Conflict(format!("la proposta «{}» non è più in attesa ({})", p.title, p.status)));
        }
        let text = instruction.map(str::trim).filter(|t| !t.is_empty()).unwrap_or(p.instruction.trim()).to_string();
        if text.is_empty() {
            return Err(Error::Invalid("la proposta non ha istruzioni da eseguire".into()));
        }
        self.agent(&p.agent_id)
            .map_err(|_| Error::Conflict(format!("l'assistente «{}» non esiste più: scegline un altro nelle impostazioni", p.agent_id)))?;
        // Claim it first: a double click must not start two runs.
        let edited = instruction.map(str::trim).filter(|t| !t.is_empty() && *t != p.instruction.trim());
        if !self.0.store.proposal_transition(id, &["open"], "approved", Some(&now_rfc3339()), None, edited)? {
            return Err(Error::Conflict("la proposta è già stata decisa".into()));
        }
        // The approval makes a background task of it: it starts like a run of the agent's usual policy (never freer than
        // «ask»), and the person can watch it, pause it, talk to it and resume it (see `bgtasks`).
        match self.task_from_proposal(&p, &text).await {
            Ok(task) => {
                // The first run, when it has started (a rule such as quiet hours may hold the task back).
                self.0.store.proposal_link(id, task.run_ids.first().map(String::as_str), &task.session_id)?;
                self.audit_user("proposal.approve", &format!("{} → lavoro {}", p.title, task.id));
                self.notify(crate::WorkspaceTopic::Proposals);
                self.proposal_get_or_not_found(id)
            }
            Err(e) => {
                // It did not start: it is waiting again.
                let _ = self.0.store.proposal_transition(id, &["approved"], "open", None, None, None);
                Err(e)
            }
        }
    }

    // -------------------------------------------------------------------------------- wake sources
    /// The virtual workflows of the wake sources: the same trigger machinery as the user's workflows.
    pub(crate) fn proactive_wake_defs(&self) -> Vec<WorkflowDef> {
        let t = self.briefing_time();
        let mins = self.cfg_u64("proactive.interval_minutes", 30).max(5);
        let def = |id: &str, trigger: Value| -> WorkflowDef {
            serde_json::from_value(json!({"id": id, "name": id, "enabled": true, "trigger": trigger, "steps": []}))
                .expect("static workflow")
        };
        vec![
            def("proactive:interval", json!({"kind": "interval", "seconds": mins * 60})),
            def("proactive:briefing", json!({"kind": "cron", "expr": format!("{} {} * * *", t.minute(), t.hour())})),
        ]
    }

    /// Which wake sources are due at `now`: the scheduler's interval and daily time, and due reminders that
    /// have no proposal yet. Called by the background loop every few seconds.
    pub(crate) fn proactive_due_wakes(&self, now: &Zoned) -> Vec<Wake> {
        if self.proactive_level() == "off" {
            return vec![];
        }
        let defs = self.proactive_wake_defs();
        let mut wakes: Vec<Wake> = self
            .0
            .proactive
            .sched
            .lock()
            .unwrap()
            .due(&defs, now)
            .into_iter()
            .filter_map(|id| match id.as_str() {
                "proactive:interval" => Some(Wake::Interval),
                "proactive:briefing" => Some(Wake::Briefing),
                _ => None,
            })
            .collect();
        if wakes.is_empty() && !self.unproposed_due_reminders(now).is_empty() {
            wakes.push(Wake::Reminder);
        }
        wakes
    }

    /// Runs the wakes that are due, each in its own task (the tick lock keeps them from overlapping).
    pub(crate) fn proactive_pass(&self) {
        for wake in self.proactive_due_wakes(&Zoned::now()) {
            let e = self.clone();
            tokio::spawn(async move {
                if let Err(err) = e.proactive_tick(wake).await {
                    tracing::warn!("controllo proattivo: {err}");
                }
            });
        }
    }

    fn unproposed_due_reminders(&self, now: &Zoned) -> Vec<aiw_core::api::Memory> {
        let Ok(list) = self.memories(Some("active"), Some("reminder")) else { return vec![] };
        let now_ts = now.timestamp();
        list.into_iter()
            .filter(|m| m.due_at.as_deref().and_then(|d| parse_rfc3339(d).ok()).is_some_and(|(d, _)| d <= now_ts))
            .filter(|m| !self.0.store.proposal_source_exists(&format!("reminder:{}", m.id)).unwrap_or(true))
            .collect()
    }

    // -------------------------------------------------------------------------------- the tick
    pub async fn proactive_tick(&self, wake: Wake) -> Result<TickResult> {
        self.proactive_tick_at(wake, Zoned::now()).await
    }

    fn result(wake: Wake, outcome: &str, reason: Option<String>, now: &Zoned) -> TickResult {
        TickResult {
            wake: wake.as_str().into(),
            outcome: outcome.into(),
            reason,
            proposals: vec![],
            model_called: false,
            model_skipped: None,
            delegated_to: None,
            at: format_rfc3339_zoned(now, SecondsFormat::Auto, false),
        }
    }

    /// One heartbeat at `now` (the clock is a parameter so that tests can move it). Never runs two at once:
    /// a tick that finds another one going answers `skipped` and records nothing.
    pub async fn proactive_tick_at(&self, wake: Wake, now: Zoned) -> Result<TickResult> {
        let Ok(_guard) = self.0.proactive.lock.try_lock() else {
            return Ok(Self::result(wake, "skipped", Some("Un controllo è già in corso.".into()), &now));
        };
        let mut state = self.state();
        let today = now.strftime("%Y-%m-%d").to_string();
        if state.spent_day != today {
            state.spent_day = today;
            state.spent_s = 0.0;
        }
        if let Some(why) = self.tick_gate(&state, &now) {
            let r = Self::result(wake, "skipped", Some(why.clone()), &now);
            state.last_skip = Some(why);
            state.last_result = Some(r.clone());
            self.save_state(&state);
            return Ok(r);
        }
        let started = std::time::Instant::now();
        let cancel = CancellationToken::new();
        *self.0.proactive.current.lock().unwrap() = Some(cancel.clone());
        let mut accounting = TickAccounting {
            engine: self,
            state,
            started,
            at: now.clone(),
            result: Self::result(wake, "nothing", Some("Il controllo è stato interrotto.".into()), &now),
            cancel: cancel.clone(),
            advance_watermark: false,
        };
        let (mut result, advance_watermark) = match self.tick_work(wake, &now, &accounting.state, &cancel).await {
            Ok(pair) => pair,
            Err(e) => {
                let mut r = Self::result(wake, "nothing", Some(format!("Non sono riuscito a completare il controllo: {e}")), &now);
                r.model_called = false;
                (r, false)
            }
        };
        result.at = format_rfc3339_zoned(&now, SecondsFormat::Auto, false);
        accounting.result = result.clone();
        accounting.advance_watermark = advance_watermark;
        Ok(result)
    }

    /// Why the tick must not run now, in Italian; `None` when it may.
    fn tick_gate(&self, state: &State, now: &Zoned) -> Option<String> {
        if self.proactive_level() == "off" {
            return Some("L'assistente proattivo è spento: lo accendi dalle impostazioni.".into());
        }
        let gate = self.automation_gate();
        if let Some(block) = gate.evaluate(now, false) {
            return Some(block.text);
        }
        // Also check the in-memory `state.spent_s` in case `state` was just reset/updated before saving.
        let budget_min = gate.daily_budget_minutes();
        if state.spent_s + self.tasks_seconds_today(now) >= (budget_min * 60) as f64 {
            return Some(format!("Il tempo di oggi è finito ({budget_min} minuti): riprovo domani."));
        }
        if self.0.runs.lock().unwrap().values().any(|h| !h.done) {
            return Some("Stai usando l'assistente: riprovo più tardi.".into());
        }
        None
    }

    /// Benchmarks only: evaluate [`Self::tick_gate`] against the current state and clock.
    #[doc(hidden)]
    pub fn bench_tick_gate(&self) -> Option<String> {
        self.tick_gate(&self.state(), &Zoned::now())
    }

    async fn tick_work(&self, wake: Wake, now: &Zoned, state: &State, cancel: &CancellationToken) -> Result<(TickResult, bool)> {
        self.refresh_proposals(now);
        let mut created: Vec<String> = vec![];
        let agent_id = self.cfg_str("proactive.agent", "operator");
        let expires = format_rfc3339_zoned(&(now + SignedDuration::from_hours(PROPOSAL_DAYS * 24)), SecondsFormat::Auto, false);
        let now_rfc3339_str = format_rfc3339_zoned(now, SecondsFormat::Auto, false);
        let new_proposal = |kind: &str, title: String, noticed: String, instruction: String, source: String, status: &str| Proposal {
            id: new_id("prp"),
            kind: kind.into(),
            title,
            noticed,
            instruction,
            source,
            agent_id: agent_id.clone(),
            status: status.into(),
            created_at: now_rfc3339_str.clone(),
            expires_at: expires.clone(),
            decided_at: None,
            run_id: None,
            session_id: None,
        };

        let since = state
            .last_tick_at
            .as_deref()
            .and_then(|t| parse_rfc3339(t).ok())
            .map(|(t, _)| t.to_zoned(TimeZone::system()))
            .unwrap_or_else(|| now - SignedDuration::from_hours(24));
        let folders: Vec<String> =
            self.0.config.get("proactive.watch_folders").and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default();

        // Today's events and the mail that arrived since the last tick, when the person turned the connectors on.
        let conn = self.connector_context(now, &since).await;

        // The morning briefing: once a day, from the briefing time on, from data only.
        let day_key = format!("briefing:{}", now.strftime("%Y-%m-%d"));
        if (now.time() >= self.briefing_time() || wake == Wake::Briefing) && !self.0.store.proposal_source_exists(&day_key)? {
            let (text, empty) = self.briefing_text(now, &folders, conn.lines());
            let status = if empty { "done" } else { "open" };
            let p = new_proposal("briefing", "Il riepilogo di oggi".into(), text, String::new(), day_key, status);
            self.0.store.proposal_insert(&p)?;
            self.notify(crate::WorkspaceTopic::Proposals);
            // The channels the person asked to receive the briefing on (nothing is sent to the others).
            if !empty {
                self.channels_send_briefing(p.noticed.clone());
            }
            created.push(p.id);
        }

        // Due reminders need no model.
        for m in self.unproposed_due_reminders(now) {
            let p = new_proposal(
                "proposal",
                format!("Promemoria: {}", short(&m.text, 60)),
                format!("Avevi chiesto di ricordartelo: «{}».", short(&m.text, 200)),
                format!("Aiutami con questo promemoria: {}", m.text),
                format!("reminder:{}", m.id),
                "open",
            );
            self.0.store.proposal_insert(&p)?;
            self.notify(crate::WorkspaceTopic::Proposals);
            created.push(p.id);
        }

        // The context for the filter.
        let mut items: Vec<Item> = vec![];
        let workflows = self.workflows().unwrap_or_default();
        for r in self.0.store.workflow_runs(50)?.into_iter().filter(|r| r.status == "failed") {
            let started = parse_rfc3339(&r.started_at).map(|(t, _)| t).unwrap_or_else(|_| now.timestamp());
            if started > since.timestamp() {
                let name =
                    workflows.iter().find(|w| w.id == r.workflow_id).map(|w| w.name.clone()).unwrap_or_else(|| r.workflow_id.clone());
                items.push(Item { source: format!("workflow_failed:{}", r.id), text: format!("Il workflow «{name}» è fallito.") });
            }
        }
        for a in self.approvals() {
            items.push(Item {
                source: format!("approval:{}", a.id),
                text: format!("Una conferma aspetta una risposta: {}", short(&a.reason, 100)),
            });
        }
        let files = new_files(&folders, since.timestamp());
        for folder in &folders {
            let mine: Vec<_> = files.iter().filter(|f| &f.0 == folder).collect();
            if let Some(newest) = mine.first() {
                let names = mine
                    .iter()
                    .take(3)
                    .map(|f| f.1.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default())
                    .collect::<Vec<_>>()
                    .join(", ");
                items.push(Item {
                    source: format!("files:{folder}:{}", unix_seconds(newest.2)),
                    text: format!("{} file nuovi in {folder}: {names}", mine.len()),
                });
            }
        }
        items.extend(conn.items(now));
        let mut fresh = vec![];
        for it in items {
            if !self.0.store.proposal_source_exists(&it.source)? {
                fresh.push(it);
            }
        }
        fresh.truncate(MAX_ITEMS);

        let mut result = Self::result(wake, if created.is_empty() { "nothing" } else { "proposed" }, None, now);
        if fresh.is_empty() {
            result.reason =
                Some(if created.is_empty() { "Niente di nuovo da guardare.".into() } else { "Promemoria e riepilogo pronti.".into() });
            result.proposals = created;
            return Ok((result, true));
        }

        // One question to the smallest model: on this device, else on a paired one, else the step is skipped
        // (everything above needed no model and is already done).
        let (profile, delegated) = match self.proactive_filter_model().await {
            Ok(p) => p,
            Err(why) => {
                result.reason = Some(if created.is_empty() { why.clone() } else { format!("Riepilogo e promemoria pronti. {why}") });
                result.model_skipped = Some(why);
                result.proposals = created;
                return Ok((result, false));
            }
        };
        result.delegated_to = delegated.clone();
        result.model_called = true;
        let pinned: Vec<String> = self
            .0
            .store
            .memory_list(&crate::store::MemoryFilter {
                statuses: vec!["active".into()],
                pinned: Some(true),
                limit: Some(5),
                ..Default::default()
            })?
            .into_iter()
            .map(|m| m.text)
            .collect();
        let open_titles: Vec<String> = self.0.store.proposal_list(Some("open"), 10)?.into_iter().map(|p| p.title).collect();
        let answer = match self.ask_once(&profile, filter_messages(&fresh, &pinned, &open_titles), cancel).await {
            Ok(a) => a,
            // A paired device that does not answer is not an error of the check: say so and go on without it.
            Err(e) if delegated.is_some() && !matches!(e, Error::Cancelled) => {
                let why = format!("Il dispositivo accoppiato «{}» non ha risposto ({e}).", delegated.unwrap_or_default());
                result.model_called = false;
                result.model_skipped = Some(why.clone());
                result.reason = Some(why);
                result.proposals = created;
                return Ok((result, false));
            }
            Err(e) => return Err(e),
        };
        let Some(n) = parse_filter(&answer, fresh.len()) else {
            result.reason = Some("Il filtro non ha trovato nulla che meriti una proposta adesso.".into());
            result.proposals = created;
            return Ok((result, true));
        };
        let item = fresh[n - 1].clone();

        // The proposal run: the configured agent, read-only, with a small budget.
        let prompt = format!(
            "Hai notato questo: {}\n\nPrepara una proposta per l'utente. Se serve, leggi qualcosa con gli strumenti di sola lettura. \
Non puoi modificare nulla. Rispondi con un JSON: \"title\" (titolo breve), \"noticed\" (cosa hai notato, in una o due frasi) \
e \"instruction\" (cosa faresti, scritto come istruzione pronta da eseguire). \
Se la cosa da fare è scrivere o rispondere a un'email, l'istruzione deve chiedere di preparare una bozza con lo strumento email_draft: \
le email non partono da sole, la persona rivede la bozza nell'app e decide se inviarla.",
            item.text
        );
        let (run_agent, run_title) = (format!("{PROACTIVE_PREFIX}{agent_id}"), format!("Proposta: {}", short(&item.text, 40)));
        // When the filter was answered by a paired device this one has no model to write the proposal with: the
        // item itself becomes the proposal (the person can still edit the instruction before approving).
        let parsed = if delegated.is_some() {
            None
        } else {
            let run = self.run_agent_task(&run_agent, &prompt, None, &run_title);
            let (text, _session) = tokio::select! {
                r = run => r?,
                _ = cancel.cancelled() => return Err(Error::Cancelled),
            };
            aiw_agent::schema::extract_json(&text)
                .filter(|v| v.get("instruction").and_then(|i| i.as_str()).is_some_and(|i| !i.trim().is_empty()))
        };
        let (title, noticed, instruction) = match parsed {
            Some(v) => (
                v["title"].as_str().unwrap_or("Una proposta").trim().to_string(),
                v["noticed"].as_str().unwrap_or(&item.text).trim().to_string(),
                v["instruction"].as_str().unwrap_or_default().trim().to_string(),
            ),
            // The model did not answer in the form: keep what it said as the note, and the item as the task.
            None => (short(&item.text, 60), item.text.clone(), format!("Occupati di questo: {}", item.text)),
        };
        let p = new_proposal("proposal", short(&title, 80), short(&noticed, 400), instruction, item.source, "open");
        self.0.store.proposal_insert(&p)?;
        self.notify(crate::WorkspaceTopic::Proposals);
        created.push(p.id);
        result.outcome = "proposed".into();
        result.proposals = created;
        Ok((result, fresh.len() == 1))
    }

    /// Today's remaining events and the mail since `since`, from the local connectors (none when they are off).
    pub(crate) async fn connector_context(&self, now: &Zoned, since: &Zoned) -> ConnectorCtx {
        let c = &self.0.connectors;
        let mut ctx = ConnectorCtx::default();
        if c.calendar_enabled() {
            let midnight_next =
                now.date().tomorrow().ok().and_then(|d| resolve_local_earliest(d.at(0, 0, 0, 0))).unwrap_or_else(|| now.clone());
            let (events, notes) = c.calendar_events(now, &midnight_next).await;
            ctx.events = events;
            ctx.calendar_unread = notes.len();
        }
        if c.mail_enabled() {
            // File reading happens off the async threads, inside; IMAP is read with its own timeouts.
            let (mail, notes) = c.mail_since(since, now).await;
            ctx.mail = mail;
            ctx.mail_unread = notes.len();
        }
        ctx
    }

    /// The text of the briefing and whether there was nothing to report.
    fn briefing_text(&self, now: &Zoned, folders: &[String], extra: Vec<String>) -> (String, bool) {
        let mut lines: Vec<String> = extra;
        let day_start = resolve_local_earliest(now.date().at(0, 0, 0, 0)).unwrap_or_else(|| now.clone());
        let now_ts = now.timestamp();
        let due = self.unproposed_due_reminders(now).len()
            + self
                .memories(Some("active"), Some("reminder"))
                .unwrap_or_default()
                .iter()
                .filter(|m| {
                    m.due_at.as_deref().and_then(|d| parse_rfc3339(d).ok()).is_some_and(|(d, _)| d <= now_ts)
                        && self.0.store.proposal_source_exists(&format!("reminder:{}", m.id)).unwrap_or(false)
                })
                .count();
        let upcoming: Vec<String> = self
            .memories(Some("active"), Some("reminder"))
            .unwrap_or_default()
            .into_iter()
            .filter(|m| {
                m.due_at
                    .as_deref()
                    .and_then(|d| parse_rfc3339(d).ok())
                    .is_some_and(|(d, _)| d > now_ts && d <= now_ts + SignedDuration::from_hours(24))
            })
            .map(|m| short(&m.text, 60))
            .collect();
        if due > 0 {
            lines.push(format!("Promemoria da guardare: {due}."));
        }
        if !upcoming.is_empty() {
            lines.push(format!("Promemoria nelle prossime 24 ore: {}.", upcoming.join("; ")));
        }
        let open = self.0.store.proposal_list(Some("open"), 100).unwrap_or_default().into_iter().filter(|p| p.kind == "proposal").count();
        if open > 0 {
            lines.push(format!("Proposte in attesa: {open}."));
        }
        let (ran, failed) = self
            .0
            .store
            .run_counts_between(
                &format_rfc3339_zoned(&(&day_start - SignedDuration::from_hours(24)), SecondsFormat::Auto, false),
                &format_rfc3339_zoned(&day_start, SecondsFormat::Auto, false),
            )
            .unwrap_or((0, 0));
        if ran > 0 {
            lines.push(if failed > 0 {
                format!("Ieri: {ran} lavori, {failed} non riusciti.")
            } else {
                format!("Ieri: {ran} lavori, tutti riusciti.")
            });
        }
        let files = new_files(folders, now_ts - SignedDuration::from_hours(24));
        if !files.is_empty() {
            let names = files
                .iter()
                .take(3)
                .map(|f| f.1.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default())
                .collect::<Vec<_>>()
                .join(", ");
            lines.push(format!("File nuovi nelle cartelle osservate: {} ({names}).", files.len()));
        }
        if lines.is_empty() {
            return ("Niente da segnalare per oggi.".into(), true);
        }
        (lines.join("\n"), false)
    }

    // -------------------------------------------------------------------------------- model plumbing
    /// The smallest suitable model for the filter: the `summarize` role of the automatic roles when the device
    /// has one, else the adviser's chat choice. On a runtime that holds one model at a time it never asks for
    /// a different model than the one that is running (that would restart it under the person's chat).
    pub(crate) async fn proactive_filter_profile(&self) -> Result<InferenceProfile> {
        let main_profile = self.profile("auto:agent").or_else(|_| self.profile("default")).ok();
        let picked = main_profile.as_ref().and_then(|main| {
            let picks = adviser::plan_auto_roles(
                &self.device(),
                &self.live_local_models(),
                &self.catalog_entries(),
                &defaults::Availability::from_runtimes(&self.0.runtimes.list()),
                &MainModel { runtime_id: main.runtime_id.clone(), model: main.model.clone() },
                None,
                None,
            );
            picks.summarize.map(|p| {
                let mut prof = defaults::profile(p.name.clone(), &p.runtime_id, &p.model, p.context.min(8192), false);
                prof.id = format!("role:{}", p.model);
                prof
            })
        });
        let raw = match picked {
            Some(p) => p,
            None => self.resolve_auto_profile(AdviserTask::Chat)?,
        };
        let (mut profile, _) = self.resolve_runtime(raw)?;
        if self.0.runtimes.holds_one_model(&profile.runtime_id) {
            if let Some(current) = self.0.runtimes.serving_model(&profile.runtime_id).await {
                profile.model = current;
            }
        }
        profile.params.max_tokens = Some(120);
        profile.params.temperature = Some(0.0);
        Ok(profile)
    }

    /// The model that answers the filter question: the smallest suitable one on this device, else the model of a paired
    /// device that is online (named in the second value). `Err(reason)`, in Italian, when there is neither.
    pub(crate) async fn proactive_filter_model(&self) -> std::result::Result<(InferenceProfile, Option<String>), String> {
        let local = match self.proactive_filter_profile().await {
            Ok(p) => return Ok((p, None)),
            Err(e) => e,
        };
        if self.routing_mode().allows_remote() && self.allow_cloud_models() {
            if let Some(peer) = self.peer_planner() {
                let mut profile = defaults::profile(format!("peer:{}", peer.name), "aiw-peer", &peer.model, 8192, false);
                profile.id = format!("role:{}", peer.model);
                profile.params.max_tokens = Some(120);
                profile.params.temperature = Some(0.0);
                return Ok((profile, Some(peer.name)));
            }
        }
        tracing::info!("controllo proattivo senza modello: {local}");
        Err("Su questo dispositivo non c'è un modello pronto e nessun dispositivo accoppiato risponde: salto il filtro.".into())
    }

    /// One short question, the whole answer as text.
    pub(crate) async fn ask_once(&self, p: &InferenceProfile, messages: Vec<Msg>, cancel: &CancellationToken) -> Result<String> {
        let resolved;
        let p = if p.runtime_id == "auto" {
            resolved = self.resolve_runtime(p.clone())?.0;
            &resolved
        } else {
            p
        };
        let backend = self
            .open_backend(
                &p.runtime_id,
                (!p.model.is_empty()).then_some(p.model.as_str()),
                aiw_runtimes::LoadOverrides::from_inference_params(&p.params),
                &p.params.adapters,
            )
            .await?;
        let req = ChatRequest {
            model: p.model.clone(),
            messages,
            temperature: p.params.temperature,
            max_tokens: p.params.max_tokens,
            thinking: self.thinking_for(p, Some(aiw_core::api::ThinkingMode::Off)).map(|_| aiw_runtimes::ThinkingRequest {
                enabled: false,
                deep: false,
                budget: None,
            }),
            ..Default::default()
        };
        let mut stream = backend.chat(req, cancel.clone()).await?;
        let mut out = String::new();
        while let Some(d) = stream.next().await {
            if let ChatDelta::Text(t) = d? {
                out.push_str(&t);
            }
        }
        // Inline reasoning blocks are not part of the answer.
        let mut text = out.as_str();
        let mut clean = String::new();
        while let Some(i) = text.find("<think>") {
            clean.push_str(&text[..i]);
            match text[i..].find("</think>") {
                Some(j) => text = &text[i + j + "</think>".len()..],
                None => {
                    text = "";
                    break;
                }
            }
        }
        clean.push_str(text);
        Ok(clean.trim().to_string())
    }

    /// The tools a read-only run may use: those that read (and, when `network`, those that reach the network),
    /// except the ones an agent must be given explicitly, plus `todo` and the memory and document searches. The
    /// connectors only read and the person switched them on in the settings: they are allowed even when the
    /// agent's own list was written before they existed.
    pub(crate) fn readonly_tools(&self, a: &AgentProfile, network: bool) -> Vec<String> {
        let reg = self.tool_registry();
        let allowed = |name: &str| a.tools.iter().any(|t| t == "*" || t == name) || aiw_tools::connectors::TOOL_NAMES.contains(&name);
        let mut tools: Vec<String> = reg
            .all()
            .into_iter()
            .filter(|t| {
                reg.is_enabled(t.name())
                    && t.available().is_ok()
                    && !t.explicit_grant()
                    && (t.risk() == Risk::Read || (network && t.risk() == Risk::Network))
                    && allowed(t.name())
            })
            .map(|t| t.name().to_string())
            .collect();
        for internal in ["todo", "memory_search", aiw_agent::internal::KB_SEARCH] {
            if allowed(internal) {
                tools.push(internal.into());
            }
        }
        tools
    }

    /// The agent a proposal run uses: the configured one, read-only. Never more permissive than its own
    /// policy: plan mode (so only reading is allowed), a read-only sandbox, only the tools that read (plus
    /// `todo` and the memory and document searches), no sub-agents and a small budget.
    pub(crate) fn proactive_agent(&self, base_id: &str) -> Result<AgentProfile> {
        let mut a = self.agent(base_id)?;
        let network = self.proactive_level() == "act_readonly";
        let tools = self.readonly_tools(&a, network);
        a.id = format!("{PROACTIVE_PREFIX}{}", a.id);
        a.name = format!("{} (proposte)", a.name);
        a.tools = tools;
        a.mode = "plan".into();
        a.sandbox = "read-only".into();
        a.max_turns = a.max_turns.min(6);
        let own = a.budget.clone().unwrap_or_default();
        a.budget = Some(BudgetLimits {
            max_tokens: Some(own.max_tokens.unwrap_or(20_000).min(20_000)),
            max_turns: Some(own.max_turns.unwrap_or(8).min(8)),
            max_seconds: Some(own.max_seconds.unwrap_or(120).min(120)),
        });
        a.output_schema = Some(proposal_schema());
        a.roles = None;
        a.candidate_profiles = vec![];
        a.system_prompt =
            format!("{}\n\nStai lavorando in background per preparare una proposta: non puoi modificare nulla.", a.system_prompt.trim());
        Ok(a)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(h: i8, m: i8) -> civil::Time {
        civil::time(h, m, 0, 0)
    }

    #[test]
    fn quiet_hours_cross_midnight_and_ignore_nonsense() {
        assert!(in_quiet_hours("22:00-07:00", t(23, 30)));
        assert!(in_quiet_hours("22:00-07:00", t(3, 0)));
        assert!(in_quiet_hours("22:00-07:00", t(22, 0)), "the start is inside");
        assert!(!in_quiet_hours("22:00-07:00", t(7, 0)), "the end is outside");
        assert!(!in_quiet_hours("22:00-07:00", t(12, 0)));
        assert!(in_quiet_hours("13:00-14:30", t(13, 45)) && !in_quiet_hours("13:00-14:30", t(14, 30)));
        for bad in ["", "22:00", "22-07", "aa:bb-cc:dd", "08:00-08:00", "25:00-07:00"] {
            assert!(!in_quiet_hours(bad, t(23, 0)), "{bad}");
        }
    }

    #[test]
    fn the_filter_answer_is_strict() {
        assert_eq!(parse_filter(r#"{"act": true, "item": 2, "why": "fallito"}"#, 3), Some(2));
        assert_eq!(parse_filter("Ecco: ```json\n{\"act\": true, \"item\": 1}\n```", 3), Some(1));
        assert_eq!(parse_filter(r#"{"act": false}"#, 3), None);
        assert_eq!(parse_filter(r#"{"act": true, "item": 4}"#, 3), None, "out of range");
        assert_eq!(parse_filter(r#"{"act": true, "item": 0}"#, 3), None);
        assert_eq!(parse_filter(r#"{"act": true}"#, 3), None, "no item");
        assert_eq!(parse_filter(r#"{"act": "sì", "item": 1}"#, 3), None, "act must be a boolean");
        assert_eq!(parse_filter("forse sì", 3), None);
    }

    #[test]
    fn the_filter_question_lists_the_items_and_the_background() {
        let items = vec![Item { source: "a".into(), text: "Il workflow «X» è fallito.".into() }];
        let m = filter_messages(&items, &["Odio le riunioni".into()], &["Già proposta".into()]);
        let u = m[1].text();
        assert!(u.contains("1. Il workflow") && u.contains("Odio le riunioni") && u.contains("Già proposta"));
        assert!(m[0].text().contains("act"));
    }

    #[test]
    fn wakes_round_trip() {
        for w in [Wake::Interval, Wake::Briefing, Wake::Reminder, Wake::Manual] {
            assert_eq!(Wake::parse(w.as_str()), Some(w));
        }
        assert_eq!(Wake::parse("x"), None);
    }
}
