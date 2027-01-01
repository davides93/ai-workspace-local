//! In-memory store for temporary (ephemeral) chat sessions.
//!
//! Temporary sessions live strictly in RAM and never write rows to SQLite, `messages_fts`,
//! or attachment files on disk until the user explicitly promotes them via Save to history.

use crate::store::{CompactionCheckpoint, RunRow, StoredQueuedMessage, TurnVersionMeta, TurnVersionRow};
use aiw_core::api::{Attachment, ChatMessage, Feedback, Session};
use aiw_core::events::SeqEvent;
use aiw_core::{now_rfc3339, Error, Result};
use std::collections::{HashMap, HashSet, VecDeque};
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
    /// Runs of the sub-agents, which have no session of their own.
    pub sub_runs: Vec<String>,
    pub run_events: HashMap<String, Vec<SeqEvent>>,
    pub feedback: Vec<Feedback>,
    pub turn_versions: Vec<TurnVersionRow>,
    pub queued_messages: Vec<StoredQueuedMessage>,
    pub next_queue_seq: i64,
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
            sub_runs: Vec::new(),
            run_events: HashMap::new(),
            feedback: Vec::new(),
            turn_versions: Vec::new(),
            queued_messages: Vec::new(),
            next_queue_seq: 1,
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
            content_hash: crate::store::turn_messages_content_hash(messages)?,
        };
        self.turn_versions.push(row.clone());
        self.touch();
        Ok(row)
    }

    /// Saved versions of one turn, or of every turn without an anchor, ordered by turn and `version_index`.
    pub(crate) fn turn_version_metas(&self, anchor_message_id: Option<&str>) -> Vec<TurnVersionMeta> {
        let mut out: Vec<TurnVersionMeta> = self
            .turn_versions
            .iter()
            .filter(|r| anchor_message_id.is_none_or(|a| r.anchor_message_id == a))
            .map(|r| TurnVersionMeta {
                id: r.id.clone(),
                anchor_message_id: r.anchor_message_id.clone(),
                version_index: r.version_index,
                created_at: r.created_at.clone(),
                content_hash: r.content_hash.clone(),
            })
            .collect();
        out.sort_by(|a, b| (&a.anchor_message_id, a.version_index).cmp(&(&b.anchor_message_id, b.version_index)));
        out
    }

    /// Looks up a specific in-memory turn version by ID.
    pub(crate) fn turn_version(&self, anchor_message_id: &str, version_id: &str) -> Option<TurnVersionRow> {
        self.turn_versions.iter().find(|r| r.anchor_message_id == anchor_message_id && r.id == version_id).cloned()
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

    pub(crate) fn list_queued_messages(&self) -> Vec<StoredQueuedMessage> {
        self.queued_messages.clone()
    }

    pub(crate) fn get_queued_message(&self, id: &str) -> Option<StoredQueuedMessage> {
        self.queued_messages.iter().find(|m| m.id == id).cloned()
    }

    fn check_queue_room(&self, item: &StoredQueuedMessage) -> Result<()> {
        let (mut count, mut bytes) = (0, 0);
        for other in self.queued_messages.iter().filter(|m| m.id != item.id) {
            count += 1;
            bytes += other.stored_bytes()?;
        }
        StoredQueuedMessage::check_room(item.stored_bytes()?, count, bytes)
    }

    pub(crate) fn enqueue_message(&mut self, mut item: StoredQueuedMessage) -> Result<StoredQueuedMessage> {
        self.check_queue_room(&item)?;
        let seq = self.next_queue_seq;
        self.next_queue_seq += 1;
        item.seq = seq;
        self.queued_messages.push(item.clone());
        self.touch();
        Ok(item)
    }

    /// Puts back a message taken from the queue whose run could not start, in the place it had.
    pub(crate) fn requeue_message(&mut self, item: StoredQueuedMessage) {
        let at = self.queued_messages.partition_point(|m| m.seq < item.seq);
        self.queued_messages.insert(at, item);
        self.touch();
    }

    pub(crate) fn update_queued_message(&mut self, item: &StoredQueuedMessage) -> Result<bool> {
        self.check_queue_room(item)?;
        if let Some(existing) = self.queued_messages.iter_mut().find(|m| m.id == item.id) {
            *existing = item.clone();
            self.touch();
            return Ok(true);
        }
        Ok(false)
    }

    pub(crate) fn delete_queued_message(&mut self, id: &str) -> bool {
        let before = self.queued_messages.len();
        self.queued_messages.retain(|m| m.id != id);
        let removed = self.queued_messages.len() < before;
        if removed {
            self.touch();
        }
        removed
    }

    pub(crate) fn take_head_queued_message(&mut self) -> Option<StoredQueuedMessage> {
        if self.queued_messages.is_empty() {
            return None;
        }
        let item = self.queued_messages.remove(0);
        self.touch();
        Some(item)
    }

    pub(crate) fn take_queued_message_by_id(&mut self, id: &str) -> Option<StoredQueuedMessage> {
        let pos = self.queued_messages.iter().position(|m| m.id == id)?;
        let item = self.queued_messages.remove(pos);
        self.touch();
        Some(item)
    }
}

/// Container for all in-memory temporary sessions and their idle TTL.
pub(crate) struct TemporaryStore {
    sessions: HashMap<String, TemporarySession>,
    /// Ids (chats and their runs) of temporary chats that were closed or evicted, oldest first: what ends after them, such
    /// as a pending confirmation, is still audited without its content. Ids only, in memory only.
    discarded: VecDeque<String>,
    ttl: Duration,
}

/// How many ids of closed temporary chats and runs are remembered.
const MAX_DISCARDED_IDS: usize = 4096;

impl Default for TemporaryStore {
    fn default() -> Self {
        Self { sessions: HashMap::new(), discarded: VecDeque::new(), ttl: DEFAULT_TEMPORARY_TTL }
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

    /// Takes out a chat that was saved to the history: from now on it is an ordinary one.
    pub(crate) fn remove(&mut self, id: &str) -> Option<TemporarySession> {
        self.sessions.remove(id)
    }

    /// Takes out a chat that was closed or evicted, and remembers that it was a temporary one.
    pub(crate) fn discard(&mut self, id: &str) {
        let Some(entry) = self.sessions.remove(id) else { return };
        self.discarded.extend(entry.runs.into_iter().map(|r| r.id).chain(entry.sub_runs));
        self.discarded.push_back(entry.session.id);
        let excess = self.discarded.len().saturating_sub(MAX_DISCARDED_IDS);
        self.discarded.drain(..excess);
    }

    /// Is `id` a temporary chat, open or already closed? A saved one is not.
    pub(crate) fn was_temporary(&self, id: &str) -> bool {
        self.sessions.contains_key(id) || self.discarded.iter().any(|d| d == id)
    }

    /// The same for one of their runs, ended or not.
    pub(crate) fn was_temporary_run(&self, run_id: &str) -> bool {
        self.discarded.iter().any(|d| d == run_id)
            || self.sessions.values().any(|s| s.runs.iter().any(|r| r.id == run_id) || s.sub_runs.iter().any(|r| r == run_id))
    }

    pub(crate) fn run_events(&self, run_id: &str) -> Option<Vec<SeqEvent>> {
        self.sessions.values().find_map(|s| s.run_events.get(run_id).cloned())
    }

    pub(crate) fn run_events_from(&self, run_id: &str, from_seq: u64) -> Option<Vec<SeqEvent>> {
        self.sessions.values().find_map(|s| {
            let evs = s.run_events.get(run_id)?;
            let start = evs.partition_point(|e| e.seq < from_seq);
            Some(evs[start..].to_vec())
        })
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
            self.discard(id);
        }
        expired
    }

    /// Ensures the temporary session exists and returns a mutable reference, or `NotFound`.
    #[allow(dead_code)]
    pub(crate) fn require_mut(&mut self, id: &str) -> Result<&mut TemporarySession> {
        self.sessions.get_mut(id).ok_or_else(|| Error::NotFound(format!("sessione {id} non trovata")))
    }
}
