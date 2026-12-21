//! In-memory store for temporary (ephemeral) chat sessions.
//!
//! Temporary sessions live strictly in RAM and never write rows to SQLite, `messages_fts`,
//! or attachment files on disk until the user explicitly promotes them via Save to history.

use crate::store::{CompactionCheckpoint, RunRow, TurnVersionRow};
use aiw_core::api::{Attachment, ChatMessage, Feedback, Session};
use aiw_core::events::SeqEvent;
use aiw_core::{now_rfc3339, Error, Result};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

/// Default idle time-to-live before an inactive temporary session is evicted from memory.
pub const DEFAULT_TEMPORARY_TTL: Duration = Duration::from_secs(30 * 60);

/// Attachment bytes and optional extracted PDF text held strictly in memory for a temporary session.
#[derive(Debug, Clone)]
pub(crate) struct InMemoryAttachment {
    pub meta: Attachment,
    pub bytes: Vec<u8>,
    pub extracted_text: Option<String>,
}

/// Complete in-memory state of one temporary session.
#[derive(Debug, Clone)]
pub(crate) struct TemporarySession {
    pub session: Session,
    pub messages: Vec<(i64, ChatMessage)>,
    pub next_seq: i64,
    pub attachments: HashMap<String, InMemoryAttachment>,
    pub compaction: Option<CompactionCheckpoint>,
    pub runs: Vec<RunRow>,
    pub run_events: HashMap<String, Vec<SeqEvent>>,
    pub feedback: Vec<Feedback>,
    pub turn_versions: Vec<TurnVersionRow>,
    pub last_activity: Instant,
}

impl TemporarySession {
    pub(crate) fn new(session: Session) -> Self {
        Self {
            session,
            messages: Vec::new(),
            next_seq: 1,
            attachments: HashMap::new(),
            compaction: None,
            runs: Vec::new(),
            run_events: HashMap::new(),
            feedback: Vec::new(),
            turn_versions: Vec::new(),
            last_activity: Instant::now(),
        }
    }

    pub(crate) fn touch(&mut self) {
        self.last_activity = Instant::now();
    }

    pub(crate) fn append_messages(&mut self, msgs: &[ChatMessage]) {
        for m in msgs {
            let seq = self.next_seq;
            self.next_seq += 1;
            self.messages.push((seq, m.clone()));
        }
        self.touch();
    }

    pub(crate) fn max_message_seq(&self) -> i64 {
        self.messages.last().map_or(0, |(seq, _)| *seq)
    }

    pub(crate) fn messages_after_seq(&self, after_seq: i64) -> Vec<(i64, ChatMessage)> {
        self.messages.iter().filter(|(seq, _)| *seq > after_seq).cloned().collect()
    }

    pub(crate) fn replace_message(&mut self, msg: &ChatMessage) {
        if let Some((_, existing)) = self.messages.iter_mut().find(|(_, m)| m.id == msg.id) {
            *existing = msg.clone();
        }
        self.touch();
    }

    /// Removes `message_id` and every later message in the session, invalidating any compaction
    /// checkpoint that covered the removed tail.
    pub(crate) fn remove_messages_from(&mut self, message_id: &str) -> Vec<ChatMessage> {
        let Some(pos) = self.messages.iter().position(|(_, m)| m.id == message_id) else {
            return Vec::new();
        };
        let cut_seq = self.messages[pos].0;
        let removed: Vec<ChatMessage> = self.messages.drain(pos..).map(|(_, m)| m).collect();
        if self.compaction.as_ref().is_some_and(|cp| cp.up_to_seq >= cut_seq) {
            self.compaction = None;
        }
        self.touch();
        removed
    }

    pub(crate) fn upsert_compaction(&mut self, up_to_seq: i64, summary: &str) {
        self.compaction = Some(CompactionCheckpoint {
            session_id: self.session.id.clone(),
            up_to_seq,
            summary: summary.to_string(),
            created_at: now_rfc3339(),
        });
        self.touch();
    }

    /// Clears the in-memory compaction checkpoint if its `up_to_seq >= from_seq`.
    pub(crate) fn invalidate_compaction_checkpoint_from(&mut self, from_seq: i64) {
        if self.compaction.as_ref().is_some_and(|cp| cp.up_to_seq >= from_seq) {
            self.compaction = None;
        }
        self.touch();
    }

    /// Saves a turn tail snapshot for `anchor_message_id` if an identical snapshot does not already exist.
    pub(crate) fn save_turn_version(&mut self, anchor_message_id: &str, messages: &[ChatMessage]) -> Result<TurnVersionRow> {
        let messages_json = serde_json::to_string(messages)?;
        if let Some(existing) =
            self.turn_versions.iter().find(|r| r.anchor_message_id == anchor_message_id && r.messages_json == messages_json).cloned()
        {
            self.touch();
            return Ok(existing);
        }
        let next_idx =
            self.turn_versions.iter().filter(|r| r.anchor_message_id == anchor_message_id).map(|r| r.version_index).max().unwrap_or(0) + 1;
        let row = TurnVersionRow {
            id: aiw_core::ids::new_id("ver"),
            session_id: self.session.id.clone(),
            anchor_message_id: anchor_message_id.into(),
            version_index: next_idx,
            created_at: now_rfc3339(),
            messages_json,
        };
        self.turn_versions.push(row.clone());
        self.touch();
        Ok(row)
    }

    /// Lists in-memory turn versions for `anchor_message_id` ordered by `version_index ASC`.
    pub(crate) fn turn_versions(&self, anchor_message_id: &str) -> Vec<TurnVersionRow> {
        let mut out: Vec<TurnVersionRow> =
            self.turn_versions.iter().filter(|r| r.anchor_message_id == anchor_message_id).cloned().collect();
        out.sort_by_key(|r| r.version_index);
        out
    }

    /// Looks up a specific in-memory turn version by ID.
    pub(crate) fn turn_version(&self, anchor_message_id: &str, version_id: &str) -> Option<TurnVersionRow> {
        self.turn_versions.iter().find(|r| r.anchor_message_id == anchor_message_id && r.id == version_id).cloned()
    }

    /// Distinct anchor message IDs in this temporary session that have at least one saved turn version.
    pub(crate) fn session_turn_version_anchors(&self) -> Vec<String> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for r in &self.turn_versions {
            if seen.insert(r.anchor_message_id.as_str()) {
                out.push(r.anchor_message_id.clone());
            }
        }
        out
    }

    pub(crate) fn start_run(&mut self, run_id: &str) {
        self.runs.retain(|r| r.id != run_id);
        self.runs.push(RunRow { id: run_id.to_string(), status: "running".into(), started_at: now_rfc3339(), finished_at: None });
        self.touch();
    }

    pub(crate) fn finish_run(&mut self, run_id: &str, status: &str) {
        if let Some(r) = self.runs.iter_mut().find(|r| r.id == run_id) {
            r.status = status.to_string();
            r.finished_at = Some(now_rfc3339());
        }
        self.touch();
    }

    pub(crate) fn upsert_feedback(&mut self, f: Feedback) -> Feedback {
        if let Some(existing) = self.feedback.iter_mut().find(|x| x.message_id == f.message_id) {
            existing.rating = f.rating;
            existing.note = f.note.clone();
            existing.run_id = f.run_id.clone();
            existing.created_at = f.created_at.clone();
            let out = existing.clone();
            self.touch();
            return out;
        }
        self.feedback.push(f.clone());
        self.touch();
        f
    }

    pub(crate) fn delete_feedback(&mut self, message_id: &str) {
        self.feedback.retain(|x| x.message_id != message_id);
        self.touch();
    }
}

/// Container for all in-memory temporary sessions and their idle TTL.
pub(crate) struct TemporaryStore {
    sessions: HashMap<String, TemporarySession>,
    ttl: Duration,
}

impl Default for TemporaryStore {
    fn default() -> Self {
        Self { sessions: HashMap::new(), ttl: DEFAULT_TEMPORARY_TTL }
    }
}

impl TemporaryStore {
    pub(crate) fn set_ttl(&mut self, ttl: Duration) {
        self.ttl = ttl;
    }

    pub(crate) fn insert(&mut self, entry: TemporarySession) {
        self.sessions.insert(entry.session.id.clone(), entry);
    }

    pub(crate) fn contains(&self, id: &str) -> bool {
        self.sessions.contains_key(id)
    }

    pub(crate) fn get(&self, id: &str) -> Option<&TemporarySession> {
        self.sessions.get(id)
    }

    pub(crate) fn get_mut(&mut self, id: &str) -> Option<&mut TemporarySession> {
        self.sessions.get_mut(id)
    }

    pub(crate) fn remove(&mut self, id: &str) -> Option<TemporarySession> {
        self.sessions.remove(id)
    }

    pub(crate) fn run_events(&self, run_id: &str) -> Option<Vec<SeqEvent>> {
        self.sessions.values().find_map(|s| s.run_events.get(run_id).cloned())
    }

    /// Evicts temporary sessions whose `last_activity` is older than `self.ttl` and that do not
    /// have an active run in `active_sessions`. Returns the evicted session IDs.
    pub(crate) fn evict_expired(&mut self, active_sessions: &HashSet<String>) -> Vec<String> {
        let now = Instant::now();
        let ttl = self.ttl;
        let expired: Vec<String> = self
            .sessions
            .iter()
            .filter(|(id, entry)| !active_sessions.contains(*id) && now.duration_since(entry.last_activity) >= ttl)
            .map(|(id, _)| id.clone())
            .collect();
        for id in &expired {
            self.sessions.remove(id);
        }
        expired
    }

    /// Ensures the temporary session exists and returns a mutable reference, or `NotFound`.
    #[allow(dead_code)]
    pub(crate) fn require_mut(&mut self, id: &str) -> Result<&mut TemporarySession> {
        self.sessions.get_mut(id).ok_or_else(|| Error::NotFound(format!("sessione {id} non trovata")))
    }
}
