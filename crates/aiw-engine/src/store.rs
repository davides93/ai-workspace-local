//! SQLite persistence: documents (agents, profiles, workflows, MCP servers, settings), sessions,
//! messages, run events (replay), audit trail and workflow runs.

use aiw_core::api::{
    AttachmentUpload, AuditEntry, ChatMessage, Feedback, QueuedAttachmentMeta, QueuedMessage, Session, SessionSearchHit, ThinkingMode,
    WebSearchMode, WorkflowRun, MAX_QUEUED_BYTES, MAX_QUEUED_MESSAGES,
};
use aiw_core::events::SeqEvent;
use aiw_core::sealed::{is_sealed, SecretCodec, SecretRead};
use aiw_core::{Error, Result};
use aiw_workflow::WorkflowState;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::borrow::Cow;
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};

/// One row of the `runs` table.
#[derive(Debug, Clone)]
pub struct RunRow {
    pub id: String,
    pub status: String,
    pub started_at: String,
    pub finished_at: Option<String>,
}

/// Latest persisted compaction checkpoint for a session (`compaction_checkpoints`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompactionCheckpoint {
    pub session_id: String,
    pub up_to_seq: i64,
    pub summary: String,
    pub created_at: String,
}

/// One persisted turn snapshot (`turn_versions`).
#[derive(Debug, Clone)]
pub struct TurnVersionRow {
    pub id: String,
    pub session_id: String,
    pub anchor_message_id: String,
    pub version_index: i64,
    pub created_at: String,
    pub messages_json: String,
    pub content_hash: String,
}

/// Compact metadata projection for one persisted turn snapshot (`turn_versions` without `messages_json`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnVersionMeta {
    pub id: String,
    pub anchor_message_id: String,
    pub version_index: i64,
    pub created_at: String,
    pub content_hash: String,
}

/// Full internal representation of a queued follow-up message (persisted in SQLite or held in memory for temporary chats).
#[derive(Debug, Clone, PartialEq)]
pub struct StoredQueuedMessage {
    pub id: String,
    pub session_id: String,
    pub seq: i64,
    pub input: String,
    pub attachments: Vec<AttachmentUpload>,
    pub attachment_metas: Vec<QueuedAttachmentMeta>,
    pub knowledge_collections: Vec<String>,
    pub thinking: Option<ThinkingMode>,
    pub web_search: Option<WebSearchMode>,
    pub origin_owner: bool,
    pub created_at: String,
    pub updated_at: String,
}

impl StoredQueuedMessage {
    /// What the message takes in the queue: the bytes of its payload as it is stored, for temporary chats too.
    pub(crate) fn stored_bytes(&self) -> Result<usize> {
        Ok(self.to_payload_json()?.len())
    }

    /// Refuses a message of `own` bytes the queue has no room for; `count` and `bytes` are what the other messages take.
    pub(crate) fn check_room(own: usize, count: usize, bytes: usize) -> Result<()> {
        if count >= MAX_QUEUED_MESSAGES {
            return Err(Error::Conflict(format!("la coda è piena: al massimo {MAX_QUEUED_MESSAGES} messaggi per chat")));
        }
        if bytes.saturating_add(own) > MAX_QUEUED_BYTES {
            return Err(Error::Conflict("la coda è piena: i messaggi in attesa occupano troppo spazio".into()));
        }
        Ok(())
    }

    pub fn to_public(&self) -> QueuedMessage {
        QueuedMessage {
            id: self.id.clone(),
            session_id: self.session_id.clone(),
            seq: self.seq,
            input: self.input.clone(),
            attachments: self.attachment_metas.clone(),
            knowledge_collections: self.knowledge_collections.clone(),
            thinking: self.thinking,
            web_search: self.web_search,
            created_at: self.created_at.clone(),
            updated_at: self.updated_at.clone(),
        }
    }
}

/// How many messages the queue of a session holds besides `except`, and the bytes they take (`LENGTH` of a text counts
/// its characters, of a blob its bytes).
fn queue_usage(c: &Connection, session_id: &str, except: &str) -> Result<(usize, usize)> {
    c.query_row(
        "SELECT COUNT(*), COALESCE(SUM(LENGTH(CAST(payload_json AS BLOB))), 0) FROM queued_messages WHERE session_id = ?1 AND id <> ?2",
        params![session_id, except],
        |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
    )
    .map(|(n, b)| (n.max(0) as usize, b.max(0) as usize))
    .map_err(db)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct QueuedMessagePayload<'a> {
    input: Cow<'a, str>,
    #[serde(default)]
    attachments: Cow<'a, [AttachmentUpload]>,
    #[serde(default)]
    attachment_metas: Cow<'a, [QueuedAttachmentMeta]>,
    #[serde(default)]
    knowledge_collections: Cow<'a, [String]>,
    #[serde(default)]
    thinking: Option<ThinkingMode>,
    #[serde(default)]
    web_search: Option<WebSearchMode>,
    #[serde(default)]
    origin_owner: bool,
}

impl StoredQueuedMessage {
    fn to_payload_json(&self) -> Result<String> {
        let payload = QueuedMessagePayload {
            input: self.input.as_str().into(),
            attachments: self.attachments.as_slice().into(),
            attachment_metas: self.attachment_metas.as_slice().into(),
            knowledge_collections: self.knowledge_collections.as_slice().into(),
            thinking: self.thinking,
            web_search: self.web_search,
            origin_owner: self.origin_owner,
        };
        Ok(serde_json::to_string(&payload)?)
    }

    fn from_row(id: String, session_id: String, seq: i64, payload_json: &str, created_at: String, updated_at: String) -> Result<Self> {
        let payload: QueuedMessagePayload = serde_json::from_str(payload_json)?;
        Ok(Self {
            id,
            session_id,
            seq,
            input: payload.input.into_owned(),
            attachments: payload.attachments.into_owned(),
            attachment_metas: payload.attachment_metas.into_owned(),
            knowledge_collections: payload.knowledge_collections.into_owned(),
            thinking: payload.thinking,
            web_search: payload.web_search,
            origin_owner: payload.origin_owner,
            created_at,
            updated_at,
        })
    }
}

const TURN_VERSION_EMPTY_TAG: &[u8] = b"aiw.turn_version.empty.v1";
const TURN_VERSION_MSG_TAG: &[u8] = b"aiw.turn_version.msg.v1:";
const TURN_VERSION_SUFFIX_TAG: &[u8] = b"aiw.turn_version.suffix.v1:";

fn hex_encode_digest(digest: &[u8; 32]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(64);
    for &b in digest {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn empty_turn_suffix_digest() -> [u8; 32] {
    Sha256::digest(TURN_VERSION_EMPTY_TAG).into()
}

fn hash_turn_message(msg: &ChatMessage, buf: &mut Vec<u8>) -> Result<[u8; 32]> {
    buf.clear();
    serde_json::to_writer(&mut *buf, msg)?;
    let mut h = Sha256::new();
    h.update(TURN_VERSION_MSG_TAG);
    h.update(&buf);
    Ok(h.finalize().into())
}

fn fold_turn_suffix(msg_digest: &[u8; 32], next_suffix: &[u8; 32]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(TURN_VERSION_SUFFIX_TAG);
    h.update(msg_digest);
    h.update(next_suffix);
    h.finalize().into()
}

/// Deterministic suffix SHA-256 digest over a slice of turn messages.
///
/// Each message's canonical JSON is hashed once and folded backward from the last message so that
/// `H(msgs[i..])` depends only on `H(msgs[i])` and `H(msgs[i+1..])`.
pub fn turn_messages_content_hash(messages: &[ChatMessage]) -> Result<String> {
    turn_messages_content_hash_iter(messages.iter())
}

/// Deterministic suffix SHA-256 digest over any double-ended iterator of message references,
/// without cloning the messages.
pub(crate) fn turn_messages_content_hash_iter<'a, I>(messages: I) -> Result<String>
where
    I: DoubleEndedIterator<Item = &'a ChatMessage>,
{
    let mut acc = empty_turn_suffix_digest();
    let mut buf = Vec::with_capacity(512);
    for msg in messages.rev() {
        let msg_digest = hash_turn_message(msg, &mut buf)?;
        acc = fold_turn_suffix(&msg_digest, &acc);
    }
    Ok(hex_encode_digest(&acc))
}

/// Computes suffix content hashes for every index in `start_idx..msgs.len()` in a single reverse pass,
/// returning a `Vec<String>` where element `k` is the suffix digest of `msgs[start_idx + k..]`.
pub(crate) fn turn_suffix_hashes_from(msgs: &[(i64, ChatMessage)], start_idx: usize) -> Result<Vec<String>> {
    if start_idx >= msgs.len() {
        return Ok(Vec::new());
    }
    let len = msgs.len() - start_idx;
    let mut out = vec![String::new(); len];
    let mut acc = empty_turn_suffix_digest();
    let mut buf = Vec::with_capacity(512);
    for (offset, (_, msg)) in msgs[start_idx..].iter().enumerate().rev() {
        let msg_digest = hash_turn_message(msg, &mut buf)?;
        acc = fold_turn_suffix(&msg_digest, &acc);
        out[offset] = hex_encode_digest(&acc);
    }
    Ok(out)
}

mod memory;
pub use memory::MemoryFilter;
mod kb;
#[cfg(test)]
mod migration_tests;
mod proposals;
mod tokens;
pub use kb::{KbChunkRow, KbCollectionRef, KbFilter, KbFolderDocMeta, KbIngestOutcome, KbPreparedContent, KbPreparedDocument, KbRagParams};
pub use tokens::TokenRow;

/// Refusals of a comparison resolution, shared by the check made before asking a model and by the one made while writing.
pub(crate) const COMPARE_ANCHOR_GONE: &str =
    "il messaggio di partenza di questo confronto non è più in questa chat (divisa o modificata): avvia un nuovo confronto";
pub(crate) const COMPARE_ANCHOR_ANSWERED: &str =
    "la conversazione è andata avanti dopo questo confronto (o il messaggio ha già una risposta): avvia un nuovo confronto";

/// What [`Store::resolve_compare`] writes.
pub struct CompareResolution<'a> {
    pub session_id: &'a str,
    pub group_id: &'a str,
    pub anchor_message_id: &'a str,
    /// Final state of the group: `selected` or `merged`.
    pub status: &'a str,
    pub selected_candidate_id: Option<&'a str>,
    pub merged_message_id: Option<&'a str>,
    /// Replies kept as versions of the turn, in version order.
    pub archived: &'a [ChatMessage],
    /// Count-only cloud/privacy audit system messages persisted right before `reply`.
    pub audit_messages: &'a [ChatMessage],
    /// The reply that joins the history.
    pub reply: &'a ChatMessage,
    pub resolved_at: &'a str,
}

/// Body of [`Store::save_turn_version`], to be part of a larger transaction too.
fn insert_turn_version(tx: &Connection, session_id: &str, anchor_message_id: &str, messages: &[ChatMessage]) -> Result<TurnVersionRow> {
    let content_hash = turn_messages_content_hash(messages)?;
    let messages_json = serde_json::to_string(messages)?;
    let existing: Option<TurnVersionRow> = {
        let mut st = tx
            .prepare(
                "SELECT id, session_id, anchor_message_id, version_index, created_at, messages_json, content_hash
                 FROM turn_versions
                 WHERE session_id=?1 AND anchor_message_id=?2 AND content_hash=?3
                 ORDER BY version_index ASC",
            )
            .map_err(db)?;
        let mut rows = st
            .query_map(params![session_id, anchor_message_id, &content_hash], |r| {
                Ok(TurnVersionRow {
                    id: r.get(0)?,
                    session_id: r.get(1)?,
                    anchor_message_id: r.get(2)?,
                    version_index: r.get(3)?,
                    created_at: r.get(4)?,
                    messages_json: r.get(5)?,
                    content_hash: r.get(6)?,
                })
            })
            .map_err(db)?;
        let mut matched = None;
        for row in rows.by_ref() {
            let row = row.map_err(db)?;
            if row.messages_json == messages_json {
                matched = Some(row);
                break;
            }
        }
        matched
    };
    if let Some(row) = existing {
        return Ok(row);
    }
    let next_idx: i64 = tx
        .query_row(
            "SELECT COALESCE(MAX(version_index), 0) + 1 FROM turn_versions WHERE session_id=?1 AND anchor_message_id=?2",
            params![session_id, anchor_message_id],
            |r| r.get(0),
        )
        .map_err(db)?;
    let row = TurnVersionRow {
        id: aiw_core::ids::new_id("ver"),
        session_id: session_id.into(),
        anchor_message_id: anchor_message_id.into(),
        version_index: next_idx,
        created_at: aiw_core::now_rfc3339(),
        messages_json,
        content_hash,
    };
    tx.execute(
        "INSERT INTO turn_versions(id, session_id, anchor_message_id, version_index, created_at, messages_json, content_hash)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            &row.id,
            &row.session_id,
            &row.anchor_message_id,
            row.version_index,
            &row.created_at,
            &row.messages_json,
            &row.content_hash
        ],
    )
    .map_err(db)?;
    Ok(row)
}

pub struct Store {
    conn: Mutex<Connection>,
    /// Whether the bundled SQLite has FTS5 (the memory search falls back to Rust when not).
    fts: bool,
    /// Same for the knowledge-base passages.
    kb_fts: bool,
    /// Same for the chat messages full-text index.
    msg_fts: bool,
    /// Seals and opens the secrets of the documents of the kinds in `vault::rules` (see [`Store::set_codec`]). Without one,
    /// documents are stored exactly as they are given.
    codec: RwLock<Option<Arc<dyn SecretCodec>>>,
    #[cfg(test)]
    kb_count_queries: AtomicUsize,
    #[cfg(test)]
    kb_scope_queries: AtomicUsize,
    #[cfg(test)]
    kb_batch_commits: AtomicUsize,
    query_count: AtomicUsize,
    /// Number of `a2a_get` SQLite reads executed on this store (observability and regression tests).
    a2a_get_count: AtomicU64,
    /// Monotonic counter incremented on every document insert, update, or delete.
    doc_revision: AtomicU64,
}

fn db<E: std::fmt::Display>(e: E) -> Error {
    Error::Other(format!("errore del database: {e}"))
}

fn feedback_row(r: &rusqlite::Row) -> rusqlite::Result<Feedback> {
    Ok(Feedback {
        id: r.get(0)?,
        session_id: r.get(1)?,
        message_id: r.get(2)?,
        run_id: r.get(3)?,
        rating: r.get(4)?,
        note: r.get(5)?,
        created_at: r.get(6)?,
    })
}

/// Version of the database schema that this build reads and writes (`PRAGMA user_version`).
///
/// Before this number existed the schema was never stamped (`user_version` 0): every start ran
/// `CREATE TABLE IF NOT EXISTS` for everything, and the schema only ever grew by new tables. Those
/// databases are version 0 and go through every step, which is harmless because each step of
/// 1..=6 is idempotent. **A step added after 6 must be idempotent too** (check that a column is
/// missing before `ALTER TABLE ... ADD COLUMN`): a database from before the stamp jumps from 0 to
/// the latest version and finds its old tables already there.
///
/// A database stamped with a higher number was written by a newer build: it is refused and not touched.
pub const SCHEMA_VERSION: i64 = 21;

type Step = fn(&Connection) -> Result<()>;

const COMPARE_SCHEMA_DDL: &str = "
CREATE TABLE IF NOT EXISTS compare_groups (
    id TEXT PRIMARY KEY,
    session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    anchor_message_id TEXT NOT NULL,
    status TEXT NOT NULL,
    selected_candidate_id TEXT,
    merged_message_id TEXT,
    created_at TEXT NOT NULL,
    resolved_at TEXT
);
CREATE INDEX IF NOT EXISTS compare_groups_session_anchor
    ON compare_groups(session_id, anchor_message_id, created_at);
CREATE TABLE IF NOT EXISTS compare_candidates (
    id TEXT PRIMARY KEY,
    group_id TEXT NOT NULL REFERENCES compare_groups(id) ON DELETE CASCADE,
    session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    slot_index INTEGER NOT NULL,
    profile_id TEXT NOT NULL,
    profile_name TEXT NOT NULL,
    model TEXT,
    runtime_id TEXT NOT NULL,
    routing TEXT NOT NULL,
    run_id TEXT NOT NULL,
    status TEXT NOT NULL,
    content TEXT NOT NULL DEFAULT '',
    reasoning TEXT,
    stats_json TEXT,
    error_text TEXT,
    created_at TEXT NOT NULL,
    finished_at TEXT
);
CREATE INDEX IF NOT EXISTS compare_candidates_group
    ON compare_candidates(group_id, slot_index);";

/// Partial-index predicate and expression shared by `migrate_v20` and `channel_kinds_for_sessions`
/// so SQLite matches `documents_channel_session_id` while safely ignoring legacy malformed JSON rows.
const CHANNEL_DOC_KINDS_PREDICATE: &str = "kind IN ('channel_conv', 'channel_context') AND json_valid(json)";
const CHANNEL_SESSION_ID_EXPR: &str = "CASE WHEN json_valid(json) THEN json_extract(json, '$.session_id') END";

/// Answers the retention questions about the stored `/v1/responses` without reading their JSON. It is no step of the schema:
/// it is derived data, created at the start if missing, and an older build ignores it.
const OAI_RESPONSE_INDEX: &str = "CREATE INDEX IF NOT EXISTS documents_oai_response
    ON documents(kind, json_extract(json, '$.created_at'), id, json_extract(json, '$.owner'), length(CAST(json AS BLOB)))
    WHERE kind = 'oai_response'";
const OAI_RESPONSE_METAS: &str = "SELECT id, json_extract(json, '$.owner'), json_extract(json, '$.created_at'), length(CAST(json AS BLOB))
     FROM documents INDEXED BY documents_oai_response WHERE kind = 'oai_response' ORDER BY json_extract(json, '$.created_at') DESC, id DESC";

/// What retention needs to know of a stored response.
pub(crate) struct OaiResponseMeta {
    pub id: String,
    pub owner: String,
    pub created_at: i64,
    pub bytes: u64,
}

/// The schema steps in order: `(version, what it adds, how)`. A step runs when the database is below its version.
/// The history is in `git log -p -- crates/aiw-engine/src/store*`; `migration_tests` rebuilds each stage from it.
const MIGRATIONS: [(i64, &str, Step); 21] = [
    (1, "tabelle di base: documenti, sessioni, messaggi, eventi, run, audit, workflow", migrate_v1),
    (2, "workflow durevoli, feedback, valutazioni e task A2A", migrate_v2),
    (3, "addestramento e router a bandit", migrate_v3),
    (4, "memoria (con indice FTS5) e proposte", |c| {
        memory::migrate(c)?;
        proposals::migrate(c)
    }),
    (5, "basi di conoscenza (con indice FTS5)", |c| kb::migrate(c).map(|_| ())),
    (6, "token di accesso", tokens::migrate),
    (7, "metadati thread (kind, parent, fork, topic, pin, archivio) e indice FTS5 dei messaggi", migrate_v7),
    (8, "riassunto del thread e embedding locale per il routing della inbox", migrate_v8),
    (9, "checkpoint di compattazione delle sessioni", migrate_v9),
    (10, "indici di ordinamento su sessions, runs e audit", migrate_v10),
    (11, "indici compositi di deduplicazione per kb_documents", kb::migrate_dedup_indexes),
    (12, "indice a prefissi FTS5 (prefix='2 3') per i passaggi della base di conoscenza", kb::migrate_fts_prefix),
    (13, "indice degli eventi immagine per sessione", migrate_v13),
    (14, "indice su run_id e ts per audit", migrate_v14),
    (15, "versioni dei turni per modifica e rigenerazione", migrate_v15),
    (16, "cartelle collegate e metadati di sincronizzazione incrementale per la base di conoscenza", kb::migrate_watched_folders),
    (17, "confronto tra modelli per turno (compare_groups e compare_candidates)", migrate_v17),
    (18, "hash del contenuto e indice di deduplicazione per turn_versions", migrate_v18),
    (19, "parametri RAG per raccolta (chunk_size, chunk_overlap, top_k, min_similarity)", kb::migrate_rag_settings),
    (20, "convergenza degli schemi v16 e indici su documents(id, kind) e session_id dei canali", migrate_v20),
    (21, "coda dei messaggi per sessione (queued_messages)", migrate_v21),
];

fn migrate_v1(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS documents (kind TEXT NOT NULL, id TEXT NOT NULL, json TEXT NOT NULL, updated_at TEXT NOT NULL, PRIMARY KEY(kind, id));
         CREATE TABLE IF NOT EXISTS sessions (id TEXT PRIMARY KEY, title TEXT NOT NULL, agent_id TEXT NOT NULL, created_at TEXT NOT NULL, updated_at TEXT NOT NULL, last_status TEXT);
         CREATE TABLE IF NOT EXISTS messages (id TEXT PRIMARY KEY, session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE, seq INTEGER NOT NULL, json TEXT NOT NULL);
         CREATE INDEX IF NOT EXISTS messages_session ON messages(session_id, seq);
         CREATE TABLE IF NOT EXISTS events (run_id TEXT NOT NULL, seq INTEGER NOT NULL, json TEXT NOT NULL, PRIMARY KEY(run_id, seq));
         CREATE TABLE IF NOT EXISTS runs (id TEXT PRIMARY KEY, session_id TEXT, status TEXT NOT NULL, started_at TEXT NOT NULL, finished_at TEXT);
         CREATE TABLE IF NOT EXISTS audit (id TEXT PRIMARY KEY, ts TEXT NOT NULL, json TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS workflow_runs (id TEXT PRIMARY KEY, workflow_id TEXT NOT NULL, started_at TEXT NOT NULL, json TEXT NOT NULL);",
    )
    .map_err(db)
}

fn migrate_v2(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS workflow_state (run_id TEXT PRIMARY KEY, json TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS feedback (id TEXT PRIMARY KEY, session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE, message_id TEXT NOT NULL, run_id TEXT, rating INTEGER NOT NULL, note TEXT, created_at TEXT NOT NULL);
         CREATE UNIQUE INDEX IF NOT EXISTS feedback_message ON feedback(session_id, message_id);
         CREATE TABLE IF NOT EXISTS eval_runs (id TEXT PRIMARY KEY, suite_id TEXT NOT NULL, started_at TEXT NOT NULL, json TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS a2a_tasks (id TEXT PRIMARY KEY, context_id TEXT NOT NULL, session_id TEXT, json TEXT NOT NULL, updated_at TEXT NOT NULL);
         CREATE INDEX IF NOT EXISTS a2a_tasks_context ON a2a_tasks(context_id, updated_at);",
    )
    .map_err(db)
}

fn migrate_v3(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS train_jobs (id TEXT PRIMARY KEY, kind TEXT NOT NULL, trainer TEXT NOT NULL, status TEXT NOT NULL, created_at TEXT NOT NULL, json TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS profile_rewards (agent_id TEXT NOT NULL, key TEXT NOT NULL, profile_id TEXT NOT NULL, reward REAL NOT NULL, created_at TEXT NOT NULL, PRIMARY KEY(agent_id, key));",
    )
    .map_err(db)
}

fn migrate_v7(conn: &Connection) -> Result<()> {
    let existing_cols: std::collections::HashSet<String> = {
        let mut st = conn.prepare("PRAGMA table_info(sessions)").map_err(db)?;
        let rows = st.query_map([], |r| r.get::<_, String>(1)).map_err(db)?;
        rows.collect::<std::result::Result<_, _>>().map_err(db)?
    };
    let add_cols = [
        ("kind", "ALTER TABLE sessions ADD COLUMN kind TEXT NOT NULL DEFAULT 'user'"),
        ("parent_id", "ALTER TABLE sessions ADD COLUMN parent_id TEXT"),
        ("fork_message_id", "ALTER TABLE sessions ADD COLUMN fork_message_id TEXT"),
        ("topic", "ALTER TABLE sessions ADD COLUMN topic TEXT"),
        ("pinned_at", "ALTER TABLE sessions ADD COLUMN pinned_at TEXT"),
        ("archived_at", "ALTER TABLE sessions ADD COLUMN archived_at TEXT"),
    ];
    for (col, ddl) in add_cols {
        if !existing_cols.contains(col) {
            conn.execute_batch(ddl).map_err(db)?;
        }
    }
    conn.execute_batch(
        "UPDATE sessions SET kind = 'internal' WHERE kind = 'user' AND agent_id LIKE 'proactive:%';
         CREATE INDEX IF NOT EXISTS sessions_kind_updated ON sessions(kind, updated_at);
         CREATE INDEX IF NOT EXISTS sessions_parent ON sessions(parent_id);",
    )
    .map_err(db)?;

    let fts_existed: bool = conn
        .query_row("SELECT 1 FROM sqlite_master WHERE name = 'messages_fts'", [], |_| Ok(true))
        .optional()
        .map_err(db)?
        .unwrap_or(false);
    // A failed FTS setup must fail the step. The caller stamps the schema version only after
    // this returns, and each step is one transaction, so the next start retries instead of
    // leaving search without an index forever.
    conn.execute_batch(
        "CREATE VIRTUAL TABLE IF NOT EXISTS messages_fts USING fts5(
            session_id UNINDEXED,
            message_id UNINDEXED,
            content,
            tokenize='unicode61 remove_diacritics 2'
         );
         CREATE TRIGGER IF NOT EXISTS messages_ai AFTER INSERT ON messages BEGIN
            INSERT INTO messages_fts(session_id, message_id, content)
            VALUES (new.session_id, new.id, COALESCE(json_extract(new.json, '$.content'), ''));
         END;
         CREATE TRIGGER IF NOT EXISTS messages_ad AFTER DELETE ON messages BEGIN
            DELETE FROM messages_fts WHERE message_id = old.id;
         END;
         CREATE TRIGGER IF NOT EXISTS messages_au AFTER UPDATE OF json ON messages BEGIN
            DELETE FROM messages_fts WHERE message_id = old.id;
            INSERT INTO messages_fts(session_id, message_id, content)
            VALUES (new.session_id, new.id, COALESCE(json_extract(new.json, '$.content'), ''));
         END;",
    )
    .map_err(db)?;
    if !fts_existed {
        conn.execute(
            "INSERT INTO messages_fts(session_id, message_id, content)
             SELECT session_id, id, COALESCE(json_extract(json, '$.content'), '') FROM messages",
            [],
        )
        .map_err(db)?;
    }
    Ok(())
}

fn migrate_v8(conn: &Connection) -> Result<()> {
    let existing_cols: std::collections::HashSet<String> = {
        let mut st = conn.prepare("PRAGMA table_info(sessions)").map_err(db)?;
        let rows = st.query_map([], |r| r.get::<_, String>(1)).map_err(db)?;
        rows.collect::<std::result::Result<_, _>>().map_err(db)?
    };
    for (col, ddl) in [
        ("summary", "ALTER TABLE sessions ADD COLUMN summary TEXT"),
        ("embedding", "ALTER TABLE sessions ADD COLUMN embedding BLOB"),
        ("embedding_model", "ALTER TABLE sessions ADD COLUMN embedding_model TEXT"),
    ] {
        if !existing_cols.contains(col) {
            conn.execute_batch(ddl).map_err(db)?;
        }
    }
    Ok(())
}

fn has_messages_fts(conn: &Connection) -> Result<bool> {
    Ok(conn.query_row("SELECT 1 FROM sqlite_master WHERE name = 'messages_fts'", [], |_| Ok(true)).optional().map_err(db)?.unwrap_or(false))
}

fn fts_match_query(raw: &str) -> Option<String> {
    let mut terms = Vec::new();
    let mut cur = String::new();
    for ch in raw.chars() {
        if ch.is_alphanumeric() {
            for lc in ch.to_lowercase() {
                cur.push(lc);
            }
        } else if !cur.is_empty() {
            terms.push(format!("\"{}\"*", std::mem::take(&mut cur)));
        }
    }
    if !cur.is_empty() {
        terms.push(format!("\"{cur}\"*"));
    }
    (!terms.is_empty()).then(|| terms.join(" "))
}

fn escape_like(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '\\' | '%' | '_' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out
}

/// Safe marker delimiters used in search snippets (STX / ETX) so the UI can render `<mark>` spans without HTML parsing.
pub const SNIPPET_MARK_START: char = '\u{0002}';
pub const SNIPPET_MARK_END: char = '\u{0003}';

fn sanitize_snippet_text(raw: &str) -> String {
    raw.chars()
        .filter(|&c| c != SNIPPET_MARK_START && c != SNIPPET_MARK_END)
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn build_fallback_snippet(content: &str, needle: &str) -> String {
    let clean = sanitize_snippet_text(content);
    if clean.is_empty() {
        return String::new();
    }
    let clean_chars: Vec<char> = clean.chars().collect();
    let needle_lower: Vec<char> = sanitize_snippet_text(needle).to_lowercase().chars().collect();
    let match_pos = if needle_lower.is_empty() {
        None
    } else {
        let lower_chars: Vec<char> = clean_chars.iter().flat_map(|c| c.to_lowercase()).collect();
        if lower_chars.len() == clean_chars.len() {
            lower_chars.windows(needle_lower.len()).position(|w| w == needle_lower.as_slice())
        } else {
            None
        }
    };

    const CONTEXT_BEFORE: usize = 48;
    const CONTEXT_AFTER: usize = 72;
    const MAX_PLAIN: usize = 120;

    let Some(start_idx) = match_pos else {
        let mut out: String = clean_chars.iter().take(MAX_PLAIN).collect();
        if clean_chars.len() > MAX_PLAIN {
            out.push('…');
        }
        return out;
    };

    let end_idx = (start_idx + needle_lower.len()).min(clean_chars.len());
    let win_start = start_idx.saturating_sub(CONTEXT_BEFORE);
    let win_end = (end_idx + CONTEXT_AFTER).min(clean_chars.len());
    let mut out = String::new();
    if win_start > 0 {
        out.push('…');
    }
    for &c in &clean_chars[win_start..start_idx] {
        out.push(c);
    }
    out.push(SNIPPET_MARK_START);
    for &c in &clean_chars[start_idx..end_idx] {
        out.push(c);
    }
    out.push(SNIPPET_MARK_END);
    for &c in &clean_chars[end_idx..win_end] {
        out.push(c);
    }
    if win_end < clean_chars.len() {
        out.push('…');
    }
    out
}

const SESSION_COLUMNS: &str =
    "id, title, agent_id, created_at, updated_at, last_status, kind, parent_id, fork_message_id, topic, pinned_at, archived_at";

fn session_row(r: &rusqlite::Row) -> rusqlite::Result<Session> {
    Ok(Session {
        id: r.get(0)?,
        title: r.get(1)?,
        agent_id: r.get(2)?,
        created_at: r.get(3)?,
        updated_at: r.get(4)?,
        last_status: r.get(5)?,
        kind: r.get::<_, Option<String>>(6)?.unwrap_or_else(|| "user".into()),
        parent_id: r.get(7)?,
        fork_message_id: r.get(8)?,
        topic: r.get(9)?,
        pinned_at: r.get(10)?,
        archived_at: r.get(11)?,
        topic_suggestion: None,
        worktree: None,
        channel: None,
        profile: None,
        mode: None,
        routing_mode: None,
        ephemeral: false,
        inference_overrides: None,
        system_prompt: None,
    })
}

fn migrate_v9(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS compaction_checkpoints (
             session_id TEXT PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE,
             up_to_seq INTEGER NOT NULL,
             summary TEXT NOT NULL,
             created_at TEXT NOT NULL
         );",
    )
    .map_err(db)
}

fn migrate_v10(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE INDEX IF NOT EXISTS sessions_updated ON sessions(updated_at DESC);
         CREATE INDEX IF NOT EXISTS runs_session_started ON runs(session_id, started_at);
         CREATE INDEX IF NOT EXISTS audit_ts ON audit(ts);",
    )
    .map_err(db)
}

fn migrate_v13(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS session_image_events (
             session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
             run_id TEXT NOT NULL,
             seq INTEGER NOT NULL,
             PRIMARY KEY(run_id, seq)
         );
         CREATE INDEX IF NOT EXISTS session_image_events_session ON session_image_events(session_id);
         INSERT OR IGNORE INTO session_image_events (session_id, run_id, seq)
         SELECT r.session_id, e.run_id, e.seq
         FROM events e
         JOIN runs r ON r.id = e.run_id
         JOIN sessions s ON s.id = r.session_id
         WHERE e.json LIKE '%\"aiw.image\"%'
           AND json_extract(e.json, '$.type') = 'CUSTOM'
           AND json_extract(e.json, '$.name') = 'aiw.image';",
    )
    .map_err(db)
}

fn migrate_v14(conn: &Connection) -> Result<()> {
    conn.execute_batch("CREATE INDEX IF NOT EXISTS audit_run_ts ON audit(json_extract(json, '$.run_id'), ts);").map_err(db)
}

fn migrate_v15(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS turn_versions (
             id TEXT PRIMARY KEY,
             session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
             anchor_message_id TEXT NOT NULL,
             version_index INTEGER NOT NULL,
             created_at TEXT NOT NULL,
             messages_json TEXT NOT NULL
         );
         CREATE INDEX IF NOT EXISTS turn_versions_session_anchor ON turn_versions(session_id, anchor_message_id, version_index);",
    )
    .map_err(db)
}

fn migrate_v17(conn: &Connection) -> Result<()> {
    conn.execute_batch(COMPARE_SCHEMA_DDL).map_err(db)
}

/// Convergent migration to v20, for the databases that a development build stamped 16 with other tables:
/// - Ensures the linked folders (v16) and `compare_groups` / `compare_candidates` (v17) exist.
/// - Ensures `documents_id_kind` exists.
/// - Drops and recreates `documents_channel_session_id` with the `json_valid(json)` guard, so an earlier index
///   without it converges to the same malformed-JSON-safe partial index.
fn migrate_v20(conn: &Connection) -> Result<()> {
    kb::migrate_watched_folders(conn)?;
    let sql = format!(
        "{COMPARE_SCHEMA_DDL}
         CREATE INDEX IF NOT EXISTS documents_id_kind ON documents(id, kind);
         DROP INDEX IF EXISTS documents_channel_session_id;
         CREATE INDEX documents_channel_session_id
             ON documents({CHANNEL_SESSION_ID_EXPR}, kind)
             WHERE {CHANNEL_DOC_KINDS_PREDICATE};"
    );
    conn.execute_batch(&sql).map_err(db)
}

fn migrate_v21(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS queued_messages (
            id TEXT PRIMARY KEY,
            session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
            seq INTEGER NOT NULL,
            payload_json TEXT NOT NULL,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
         );
         CREATE INDEX IF NOT EXISTS queued_messages_session_seq ON queued_messages(session_id, seq);",
    )
    .map_err(db)
}

fn text_col(r: &rusqlite::Row<'_>, idx: usize) -> rusqlite::Result<Option<String>> {
    match r.get_ref(idx)? {
        rusqlite::types::ValueRef::Text(bytes) => Ok(std::str::from_utf8(bytes).ok().map(str::to_owned)),
        _ => Ok(None),
    }
}

fn migrate_v18(conn: &Connection) -> Result<()> {
    let existing_cols: std::collections::HashSet<String> = {
        let mut st = conn.prepare("PRAGMA table_info(turn_versions)").map_err(db)?;
        let rows = st.query_map([], |r| r.get::<_, String>(1)).map_err(db)?;
        rows.collect::<std::result::Result<_, _>>().map_err(db)?
    };
    if !existing_cols.contains("content_hash") {
        conn.execute_batch("ALTER TABLE turn_versions ADD COLUMN content_hash TEXT NOT NULL DEFAULT ''").map_err(db)?;
    }
    // The column is read one row at a time: a BLOB or bytes that are not UTF-8 are that row's error, not the query's.
    let pending: Vec<(String, rusqlite::Result<String>)> = {
        let mut st = conn.prepare("SELECT id, messages_json FROM turn_versions WHERE content_hash = ''").map_err(db)?;
        let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)))).map_err(db)?;
        rows.collect::<std::result::Result<Vec<_>, _>>().map_err(db)?
    };
    if !pending.is_empty() {
        let mut upd = conn.prepare("UPDATE turn_versions SET content_hash = ?1 WHERE id = ?2").map_err(db)?;
        for (id, messages_json) in pending {
            // A row that cannot be read is left without a hash: it fails when opened, as before, and nothing else does.
            let read = messages_json
                .map_err(|e| e.to_string())
                .and_then(|text| serde_json::from_str::<Vec<ChatMessage>>(&text).map_err(|e| e.to_string()));
            let msgs = match read {
                Ok(msgs) => msgs,
                Err(e) => {
                    tracing::warn!("versione salvata {id} illeggibile, lasciata senza hash del contenuto: {e}");
                    continue;
                }
            };
            let hash = turn_messages_content_hash(&msgs)?;
            upd.execute(params![hash, id]).map_err(db)?;
        }
    }
    conn.execute_batch(
        "CREATE INDEX IF NOT EXISTS turn_versions_session_anchor_hash ON turn_versions(session_id, anchor_message_id, content_hash);
         CREATE INDEX IF NOT EXISTS turn_versions_session_meta ON turn_versions(session_id, anchor_message_id, version_index, id, created_at, content_hash);",
    )
    .map_err(db)
}

fn user_version(conn: &Connection) -> Result<i64> {
    conn.query_row("PRAGMA user_version", [], |r| r.get(0)).map_err(db)
}

fn newer_schema_error(found: i64) -> Error {
    Error::Unsupported(format!(
        "il database dei dati ha lo schema {found}, scritto da una versione più recente di AI Workspace Local: questa versione conosce fino allo schema {SCHEMA_VERSION}. Il file non è stato modificato: aggiorna l'app, oppure ripristina un backup più vecchio"
    ))
}

/// The schema version stamped in a database file, read without writing anything (`0`: a database from before the stamp,
/// or an empty one). Used before opening, so that a file from a newer build is refused untouched, and by backup and restore.
///
/// A database with no write-ahead log has its version in the file header (4 bytes at offset 60), which is read directly:
/// opening it with SQLite, even read-only, leaves `-wal` and `-shm` files next to it. With a log that holds changes the
/// header may be behind, and SQLite reads it.
pub fn schema_version_of(path: &Path) -> Result<i64> {
    use std::io::Read;
    let mut wal = path.as_os_str().to_owned();
    wal.push("-wal");
    let has_log = std::fs::metadata(&wal).map(|m| m.len() > 0).unwrap_or(false);
    if !has_log {
        let mut header = [0u8; 100];
        let mut f = std::fs::File::open(path)?;
        let n = f.read(&mut header)?;
        if n == 0 {
            return Ok(0);
        }
        if n == header.len() && header.starts_with(b"SQLite format 3\0") {
            return Ok(i64::from(u32::from_be_bytes([header[60], header[61], header[62], header[63]])));
        }
    }
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(db)?;
    user_version(&conn)
}

/// Migrates a database file to this build's schema and folds its write-ahead log into it, so that the file stands alone.
/// Returns the schema version before and after. A file from a newer build is refused untouched, like in [`Store::open`].
pub fn migrate_file(path: &Path) -> Result<(i64, i64)> {
    let from = schema_version_of(path)?;
    let store = Store::open(path)?;
    store.conn.lock().unwrap().query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(())).map_err(db)?;
    Ok((from, store.schema_version()?))
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        // A database written by a newer build is refused before a read-write connection exists: opening it
        // read-write could convert the journal or checkpoint, and the point is to leave it as it is.
        if path.metadata().map(|m| m.len() > 0).unwrap_or(false) {
            let found = schema_version_of(path)?;
            if found > SCHEMA_VERSION {
                return Err(newer_schema_error(found));
            }
        }
        let conn = Connection::open(path).map_err(db)?;
        Self::init(conn)
    }
    pub fn in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory().map_err(db)?)
    }
    fn init(conn: Connection) -> Result<Self> {
        let found = user_version(&conn)?;
        if found > SCHEMA_VERSION {
            return Err(newer_schema_error(found));
        }
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA foreign_keys=ON;").map_err(db)?;
        // Each step and its stamp are one transaction: a step that fails leaves the database at the previous version.
        for (version, what, step) in MIGRATIONS {
            if found >= version {
                continue;
            }
            let tx = conn.unchecked_transaction().map_err(db)?;
            step(&conn).map_err(|e| Error::Other(format!("migrazione dello schema alla versione {version} ({what}) non riuscita: {e}")))?;
            conn.execute_batch(&format!("PRAGMA user_version = {version}")).map_err(db)?;
            tx.commit().map_err(db)?;
        }
        // Not part of any step: what runs at every start, and what depends on this build's SQLite.
        let fts = memory::has_fts(&conn)?;
        let kb_fts = kb::start(&conn)?;
        let msg_fts = has_messages_fts(&conn)?;
        conn.execute_batch(OAI_RESPONSE_INDEX).map_err(db)?;
        Ok(Self {
            conn: Mutex::new(conn),
            fts,
            kb_fts,
            msg_fts,
            codec: RwLock::new(None),
            #[cfg(test)]
            kb_count_queries: AtomicUsize::new(0),
            #[cfg(test)]
            kb_scope_queries: AtomicUsize::new(0),
            #[cfg(test)]
            kb_batch_commits: AtomicUsize::new(0),
            query_count: AtomicUsize::new(0),
            a2a_get_count: AtomicU64::new(0),
            doc_revision: AtomicU64::new(0),
        })
    }

    #[cfg(test)]
    pub(crate) fn reset_kb_query_counts(&self) {
        self.kb_count_queries.store(0, Ordering::Relaxed);
        self.kb_scope_queries.store(0, Ordering::Relaxed);
    }

    #[cfg(test)]
    pub(crate) fn kb_query_counts(&self) -> (usize, usize) {
        (self.kb_count_queries.load(Ordering::Relaxed), self.kb_scope_queries.load(Ordering::Relaxed))
    }

    fn count_query(&self) {
        self.query_count.fetch_add(1, Ordering::Relaxed);
    }

    #[doc(hidden)]
    pub fn reset_query_count(&self) {
        self.query_count.store(0, Ordering::Relaxed);
    }

    #[doc(hidden)]
    pub fn query_count(&self) -> usize {
        self.query_count.load(Ordering::Relaxed)
    }

    /// The schema version of this database (always [`SCHEMA_VERSION`] once it is open).
    pub fn schema_version(&self) -> Result<i64> {
        user_version(&self.conn.lock().unwrap())
    }

    /// Executes arbitrary SQL on the underlying connection for regression tests (e.g. injecting triggers).
    #[cfg(test)]
    pub(crate) fn exec_test_sql(&self, sql: &str) {
        self.conn.lock().unwrap().execute_batch(sql).expect("exec_test_sql");
    }

    /// Installs (or clears when `None`) a SQLite `trace_v2` statement hook for regression tests.
    #[cfg(test)]
    pub(crate) fn trace_sql(&self, log: Option<Arc<Mutex<Vec<String>>>>) {
        let mut conn = self.conn.lock().unwrap();
        match log {
            Some(log) => {
                conn.trace_v2(
                    rusqlite::trace::TraceEventCodes::SQLITE_TRACE_STMT,
                    Some(move |ev: rusqlite::trace::TraceEvent<'_>| {
                        if let rusqlite::trace::TraceEvent::Stmt(_, sql) = ev {
                            log.lock().unwrap().push(sql.to_string());
                        }
                    }),
                )
                .expect("trace_v2");
            }
            None => {
                conn.trace_v2(rusqlite::trace::TraceEventCodes::empty(), None::<fn(rusqlite::trace::TraceEvent<'_>)>)
                    .expect("clear trace_v2");
            }
        }
    }

    /// Row counts of the tables that hold data (the index shadow tables of FTS5 are left out), by name.
    pub fn table_counts(&self) -> Result<Vec<(String, u64)>> {
        let c = self.conn.lock().unwrap();
        let names: Vec<String> = {
            let mut st = c
                .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT GLOB 'sqlite_*' AND name NOT GLOB '*_fts' AND name NOT GLOB '*_fts_*' ORDER BY name")
                .map_err(db)?;
            let rows = st.query_map([], |r| r.get::<_, String>(0)).map_err(db)?;
            rows.collect::<std::result::Result<_, _>>().map_err(db)?
        };
        let mut out = Vec::with_capacity(names.len());
        for n in names {
            let count: i64 = c.query_row(&format!("SELECT COUNT(*) FROM \"{}\"", n.replace('"', "\"\"")), [], |r| r.get(0)).map_err(db)?;
            out.push((n, count as u64));
        }
        Ok(out)
    }

    // ---------------- A2A tasks (served to other agents; they expire)
    pub fn a2a_put(&self, task: &serde_json::Value, session: Option<&str>) -> Result<()> {
        let id = task["id"].as_str().unwrap_or_default();
        let context = task["contextId"].as_str().unwrap_or_default();
        self.conn
            .lock()
            .unwrap()
            .execute(
                "INSERT INTO a2a_tasks(id,context_id,session_id,json,updated_at) VALUES(?1,?2,?3,?4,?5) ON CONFLICT(id) DO UPDATE SET session_id=excluded.session_id, json=excluded.json, updated_at=excluded.updated_at",
                params![id, context, session, task.to_string(), aiw_core::now_rfc3339()],
            )
            .map_err(db)?;
        Ok(())
    }
    pub fn a2a_get(&self, id: &str) -> Result<Option<(serde_json::Value, Option<String>)>> {
        self.a2a_get_count.fetch_add(1, Ordering::Relaxed);
        let row: Option<(String, Option<String>)> = self
            .conn
            .lock()
            .unwrap()
            .query_row("SELECT json, session_id FROM a2a_tasks WHERE id=?1", params![id], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()
            .map_err(db)?;
        row.map(|(j, s)| Ok((serde_json::from_str(&j)?, s))).transpose()
    }
    #[doc(hidden)]
    pub fn a2a_get_count(&self) -> u64 {
        self.a2a_get_count.load(Ordering::Relaxed)
    }
    /// Read-modify-write of one task under the connection lock, so that a cancellation and the end of the
    /// run cannot overwrite each other. Returns what `f` returned, or `None` when the task does not exist.
    pub fn a2a_update<R>(&self, id: &str, f: impl FnOnce(&mut serde_json::Value, &mut Option<String>) -> R) -> Result<Option<R>> {
        let conn = self.conn.lock().unwrap();
        let row: Option<(String, Option<String>)> = conn
            .query_row("SELECT json, session_id FROM a2a_tasks WHERE id=?1", params![id], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()
            .map_err(db)?;
        let Some((json, mut session)) = row else { return Ok(None) };
        let mut task: serde_json::Value = serde_json::from_str(&json)?;
        let out = f(&mut task, &mut session);
        conn.execute(
            "UPDATE a2a_tasks SET json=?2, session_id=?3, updated_at=?4 WHERE id=?1",
            params![id, task.to_string(), session, aiw_core::now_rfc3339()],
        )
        .map_err(db)?;
        Ok(Some(out))
    }
    /// The local session that a conversation (`contextId`) continues in, if the context is known.
    pub fn a2a_context_session(&self, context: &str) -> Result<Option<String>> {
        let s: Option<Option<String>> = self
            .conn
            .lock()
            .unwrap()
            .query_row(
                "SELECT session_id FROM a2a_tasks WHERE context_id=?1 AND session_id IS NOT NULL ORDER BY updated_at DESC LIMIT 1",
                params![context],
                |r| r.get(0),
            )
            .optional()
            .map_err(db)?;
        Ok(s.flatten())
    }
    /// Deletes the tasks not touched since `cutoff` (RFC 3339); returns how many.
    pub fn a2a_cleanup(&self, cutoff: &str) -> Result<usize> {
        self.conn.lock().unwrap().execute("DELETE FROM a2a_tasks WHERE updated_at < ?1", params![cutoff]).map_err(db)
    }

    // ---------------- documents
    //
    // The one place where documents are written and read, and so the one place where secrets are sealed and opened: a document
    // of a kind in `vault::rules` has its secret strings sealed on the way in and opened on the way out, whoever calls. A caller
    // sees plain values both ways. What cannot be opened (the key is not reachable, or lost) comes back as the stored sealed
    // string and goes back in unchanged, so reading and saving a document never destroys a value that cannot be read.

    /// Hands the store the codec of the secrets at rest. Without it nothing is sealed or opened.
    pub fn set_codec(&self, codec: Arc<dyn SecretCodec>) {
        *self.codec.write().unwrap() = Some(codec);
    }

    fn codec(&self) -> Option<Arc<dyn SecretCodec>> {
        self.codec.read().unwrap().clone()
    }

    fn seal_doc(&self, kind: &str, v: &mut serde_json::Value) {
        let Some(codec) = self.codec() else { return };
        crate::vault::rules::visit_secrets(kind, v, &mut |s| {
            if !s.is_empty() && !is_sealed(s) {
                if let Some(sealed) = codec.seal(s) {
                    *s = sealed;
                }
            }
        });
    }

    fn open_doc(&self, kind: &str, v: &mut serde_json::Value) {
        let Some(codec) = self.codec() else { return };
        crate::vault::rules::visit_secrets(kind, v, &mut |s| {
            if is_sealed(s) {
                if let SecretRead::Opened(plain) = codec.open(s) {
                    *s = plain;
                }
            }
        });
    }

    fn parse_doc<T: DeserializeOwned>(&self, kind: &str, text: &str) -> Result<T> {
        if crate::vault::rules::rule_for(kind).is_none() {
            return serde_json::from_str(text).map_err(Error::from);
        }
        let mut v: serde_json::Value = serde_json::from_str(text)?;
        self.open_doc(kind, &mut v);
        serde_json::from_value(v).map_err(Error::from)
    }

    /// Current document revision counter; increments on every document write or deletion.
    pub fn doc_revision(&self) -> u64 {
        self.doc_revision.load(Ordering::Acquire)
    }

    pub fn put_doc<T: Serialize>(&self, kind: &str, id: &str, v: &T) -> Result<()> {
        let json = if crate::vault::rules::rule_for(kind).is_some() {
            let mut value = serde_json::to_value(v)?;
            self.seal_doc(kind, &mut value);
            serde_json::to_string(&value)?
        } else {
            serde_json::to_string(v)?
        };
        self.conn
            .lock()
            .unwrap()
            .execute("INSERT INTO documents(kind,id,json,updated_at) VALUES(?1,?2,?3,?4) ON CONFLICT(kind,id) DO UPDATE SET json=excluded.json, updated_at=excluded.updated_at", params![kind, id, json, aiw_core::now_rfc3339()])
            .map_err(db)?;
        self.doc_revision.fetch_add(1, Ordering::Release);
        Ok(())
    }
    pub fn get_doc<T: DeserializeOwned>(&self, kind: &str, id: &str) -> Result<Option<T>> {
        self.count_query();
        let s: Option<String> = self
            .conn
            .lock()
            .unwrap()
            .query_row("SELECT json FROM documents WHERE kind=?1 AND id=?2", params![kind, id], |r| r.get(0))
            .optional()
            .map_err(db)?;
        s.map(|s| self.parse_doc(kind, &s)).transpose()
    }
    pub fn list_docs<T: DeserializeOwned>(&self, kind: &str) -> Result<Vec<T>> {
        self.count_query();
        let texts: Vec<String> = {
            let c = self.conn.lock().unwrap();
            let mut st = c.prepare("SELECT json FROM documents WHERE kind=?1 ORDER BY rowid").map_err(db)?;
            let rows = st.query_map(params![kind], |r| r.get::<_, String>(0)).map_err(db)?;
            rows.collect::<std::result::Result<_, _>>().map_err(db)?
        };
        let mut out = Vec::new();
        for text in texts {
            match self.parse_doc(kind, &text) {
                Ok(v) => out.push(v),
                Err(e) => tracing::warn!(kind, "skipping invalid document: {e}"),
            }
        }
        Ok(out)
    }
    pub fn list_docs_map<T: DeserializeOwned>(&self, kind: &str) -> Result<HashMap<String, T>> {
        self.count_query();
        let rows: Vec<(String, String)> = {
            let c = self.conn.lock().unwrap();
            let mut st = c.prepare("SELECT id, json FROM documents WHERE kind=?1 ORDER BY rowid").map_err(db)?;
            let rows = st.query_map(params![kind], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).map_err(db)?;
            rows.collect::<std::result::Result<_, _>>().map_err(db)?
        };
        let mut out = HashMap::with_capacity(rows.len());
        for (id, text) in rows {
            match self.parse_doc(kind, &text) {
                Ok(v) => {
                    out.insert(id, v);
                }
                Err(e) => tracing::warn!(kind, id, "skipping invalid document: {e}"),
            }
        }
        Ok(out)
    }
    /// Fetches all documents matching any of `kinds` in a single SQLite query under one lock.
    pub fn list_docs_by_kinds(&self, kinds: &[&str]) -> Result<Vec<(String, serde_json::Value)>> {
        if kinds.is_empty() {
            return Ok(Vec::new());
        }
        self.count_query();
        let placeholders = (1..=kinds.len()).map(|i| format!("?{i}")).collect::<Vec<_>>().join(", ");
        let sql = format!("SELECT kind, json FROM documents WHERE kind IN ({placeholders}) ORDER BY rowid");
        let rows: Vec<(String, String)> = {
            let c = self.conn.lock().unwrap();
            let mut st = c.prepare(&sql).map_err(db)?;
            let mapped = st
                .query_map(rusqlite::params_from_iter(kinds.iter().copied()), |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
                .map_err(db)?;
            mapped.collect::<std::result::Result<_, _>>().map_err(db)?
        };
        let mut out = Vec::with_capacity(rows.len());
        for (kind, text) in rows {
            match self.parse_doc::<serde_json::Value>(&kind, &text) {
                Ok(v) => out.push((kind, v)),
                Err(e) => tracing::warn!(kind, "skipping invalid document: {e}"),
            }
        }
        Ok(out)
    }

    /// Fetches documents matching any of `ids` and any of `kinds` in a single SQLite query (chunked
    /// to stay well below SQLite's bind-variable limit) under one lock.
    pub fn list_docs_by_ids_and_kinds(&self, ids: &[&str], kinds: &[&str]) -> Result<Vec<(String, String, serde_json::Value)>> {
        const ID_CHUNK_SIZE: usize = 500;
        if ids.is_empty() || kinds.is_empty() {
            return Ok(Vec::new());
        }
        let mut rows: Vec<(String, String, String)> = Vec::new();
        {
            let c = self.conn.lock().unwrap();
            for chunk in ids.chunks(ID_CHUNK_SIZE) {
                self.count_query();
                let id_pred = if chunk.len() == 1 {
                    "id = ?1".to_string()
                } else {
                    let ph = (1..=chunk.len()).map(|i| format!("?{i}")).collect::<Vec<_>>().join(", ");
                    format!("id IN ({ph})")
                };
                let kind_offset = chunk.len();
                let kind_ph = (1..=kinds.len()).map(|i| format!("?{}", kind_offset + i)).collect::<Vec<_>>().join(", ");
                let sql = format!("SELECT id, kind, json FROM documents WHERE {id_pred} AND kind IN ({kind_ph})");
                let mut st = c.prepare(&sql).map_err(db)?;
                let params = rusqlite::params_from_iter(chunk.iter().copied().chain(kinds.iter().copied()));
                let mapped =
                    st.query_map(params, |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))).map_err(db)?;
                for row in mapped {
                    rows.push(row.map_err(db)?);
                }
            }
        }
        let mut out = Vec::with_capacity(rows.len());
        for (id, kind, text) in rows {
            match self.parse_doc::<serde_json::Value>(&kind, &text) {
                Ok(v) => out.push((id, kind, v)),
                Err(e) => tracing::warn!(kind, id, "skipping invalid document: {e}"),
            }
        }
        Ok(out)
    }

    /// Resolves `session_id -> channel kind` only for the requested `session_ids`, using the
    /// partial `documents_channel_session_id` index. `channel_context` rows map to `"shared"` and
    /// always take precedence over `channel_conv` rows for the same session. Legacy rows with
    /// malformed JSON or non-string fields are skipped without failing the batch.
    pub fn channel_kinds_for_sessions(&self, session_ids: &[&str]) -> Result<HashMap<String, String>> {
        const ID_CHUNK_SIZE: usize = 500;
        if session_ids.is_empty() {
            return Ok(HashMap::new());
        }
        let mut out = HashMap::new();
        let c = self.conn.lock().unwrap();
        for chunk in session_ids.chunks(ID_CHUNK_SIZE) {
            self.count_query();
            let pred = if chunk.len() == 1 {
                format!("{CHANNEL_SESSION_ID_EXPR} = ?1")
            } else {
                let ph = (1..=chunk.len()).map(|i| format!("?{i}")).collect::<Vec<_>>().join(", ");
                format!("{CHANNEL_SESSION_ID_EXPR} IN ({ph})")
            };
            let sql = format!(
                "SELECT {CHANNEL_SESSION_ID_EXPR}, kind,
                        CASE
                            WHEN kind = 'channel_context' THEN 'shared'
                            WHEN json_valid(json) AND json_type(json, '$.kind') = 'text' THEN json_extract(json, '$.kind')
                            ELSE NULL
                        END
                 FROM documents
                 WHERE {CHANNEL_DOC_KINDS_PREDICATE}
                   AND {pred}"
            );
            let mut st = c.prepare(&sql).map_err(db)?;
            let mapped = st
                .query_map(rusqlite::params_from_iter(chunk.iter().copied()), |r| {
                    Ok((text_col(r, 0)?, r.get::<_, String>(1)?, text_col(r, 2)?))
                })
                .map_err(db)?;
            for row in mapped {
                let (Some(sid), doc_kind, Some(ch_kind)) = row.map_err(db)? else {
                    continue;
                };
                if doc_kind == "channel_context" {
                    out.insert(sid, "shared".to_string());
                } else if out.get(&sid).map(String::as_str) != Some("shared") {
                    out.insert(sid, ch_kind);
                }
            }
        }
        Ok(out)
    }

    pub fn delete_doc(&self, kind: &str, id: &str) -> Result<bool> {
        let deleted =
            self.conn.lock().unwrap().execute("DELETE FROM documents WHERE kind=?1 AND id=?2", params![kind, id]).map_err(db)? > 0;
        if deleted {
            self.doc_revision.fetch_add(1, Ordering::Release);
        }
        Ok(deleted)
    }

    /// The metadata of every stored `/v1/responses` record, newest first.
    pub(crate) fn oai_response_metas(&self) -> Result<Vec<OaiResponseMeta>> {
        self.count_query();
        let c = self.conn.lock().unwrap();
        let mut st = c.prepare_cached(OAI_RESPONSE_METAS).map_err(db)?;
        let rows = st
            .query_map([], |r| {
                Ok(OaiResponseMeta {
                    id: r.get(0)?,
                    owner: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                    created_at: r.get::<_, Option<i64>>(2)?.unwrap_or_default(),
                    bytes: r.get::<_, i64>(3)? as u64,
                })
            })
            .map_err(db)?;
        rows.collect::<std::result::Result<_, _>>().map_err(db)
    }

    /// Writes a document only if there is none of that kind and id yet; says whether it did. Two processes starting together
    /// race on this (see the vault): the loser reads what the winner wrote.
    pub(crate) fn insert_doc_if_absent<T: Serialize>(&self, kind: &str, id: &str, v: &T) -> Result<bool> {
        let json = serde_json::to_string(v)?;
        let n = self
            .conn
            .lock()
            .unwrap()
            .execute(
                "INSERT INTO documents(kind,id,json,updated_at) VALUES(?1,?2,?3,?4) ON CONFLICT(kind,id) DO NOTHING",
                params![kind, id, json, aiw_core::now_rfc3339()],
            )
            .map_err(db)?;
        if n > 0 {
            self.doc_revision.fetch_add(1, Ordering::Release);
        }
        Ok(n > 0)
    }

    /// Every secret string of every document of the kinds that hold secrets, as stored (sealed or not), with its kind. Read
    /// only: it is what the status counts.
    pub(crate) fn stored_secret_strings(&self) -> Result<Vec<(String, String)>> {
        let mut out = vec![];
        let c = self.conn.lock().unwrap();
        for kind in crate::vault::rules::secret_kinds() {
            let mut st = c.prepare("SELECT json FROM documents WHERE kind=?1").map_err(db)?;
            let rows = st.query_map(params![kind], |r| r.get::<_, String>(0)).map_err(db)?;
            for text in rows {
                let Ok(mut v) = serde_json::from_str::<serde_json::Value>(&text.map_err(db)?) else { continue };
                crate::vault::rules::visit_secrets(kind, &mut v, &mut |s| {
                    if !s.is_empty() {
                        out.push((kind.to_string(), s.clone()));
                    }
                });
            }
        }
        Ok(out)
    }

    /// Rewrites, in one transaction, every document of the kinds that hold secrets for which `f` says it changed it (the
    /// migration that seals what was plain, and the one that unseals it). `f` works on the stored form, not through the codec.
    /// The pages that held the old values are overwritten (`secure_delete`), the file is compacted (`VACUUM`, which also drops the
    /// free pages that kept earlier versions of a value) and the log is truncated, so that a plain value does not stay behind. Returns how many documents were rewritten.
    pub(crate) fn rewrite_secret_docs(&self, f: &mut dyn FnMut(&str, &mut serde_json::Value) -> bool) -> Result<usize> {
        let c = self.conn.lock().unwrap();
        let before: i64 = c.query_row("PRAGMA secure_delete", [], |r| r.get(0)).map_err(db)?;
        c.execute_batch("PRAGMA secure_delete = ON").map_err(db)?;
        let done = (|| -> Result<usize> {
            let tx = c.unchecked_transaction().map_err(db)?;
            let mut changed = 0;
            for kind in crate::vault::rules::secret_kinds() {
                let rows: Vec<(String, String)> = {
                    let mut st = tx.prepare("SELECT id, json FROM documents WHERE kind=?1").map_err(db)?;
                    let r = st.query_map(params![kind], |r| Ok((r.get(0)?, r.get(1)?))).map_err(db)?;
                    r.collect::<std::result::Result<_, _>>().map_err(db)?
                };
                for (id, text) in rows {
                    let Ok(mut v) = serde_json::from_str::<serde_json::Value>(&text) else { continue };
                    if f(kind, &mut v) {
                        tx.execute("UPDATE documents SET json=?3 WHERE kind=?1 AND id=?2", params![kind, id, v.to_string()]).map_err(db)?;
                        changed += 1;
                    }
                }
            }
            tx.commit().map_err(db)?;
            Ok(changed)
        })();
        if matches!(done, Ok(n) if n > 0) {
            self.doc_revision.fetch_add(1, Ordering::Release);
            // Rewriting the rows overwrites their cells, but the pages that held EARLIER versions of a value (a token that was
            // rotated, an account that was deleted, a document saved several times before the upgrade) are free pages that
            // still hold it. Compacting the file drops them; then the log is truncated so that none of it stays in the `-wal`.
            // Best effort: a reader in another process can make either fail, and the docs say so.
            let _ = c.execute_batch("VACUUM");
            let _ = c.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
        }
        c.execute_batch(&format!("PRAGMA secure_delete = {before}")).map_err(db)?;
        done
    }

    // ---------------- sessions & messages
    pub fn upsert_session(&self, s: &Session) -> Result<()> {
        let kind = if s.kind.trim().is_empty() { "user" } else { s.kind.as_str() };
        self.conn
            .lock()
            .unwrap()
            .execute(
                "INSERT INTO sessions(id,title,agent_id,created_at,updated_at,last_status,kind,parent_id,fork_message_id,topic,pinned_at,archived_at)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)
                 ON CONFLICT(id) DO UPDATE SET
                   title=excluded.title,
                   agent_id=excluded.agent_id,
                   updated_at=excluded.updated_at,
                   last_status=excluded.last_status,
                   kind=excluded.kind,
                   parent_id=excluded.parent_id,
                   fork_message_id=excluded.fork_message_id,
                   topic=excluded.topic,
                   pinned_at=excluded.pinned_at,
                   archived_at=excluded.archived_at",
                params![
                    s.id,
                    s.title,
                    s.agent_id,
                    s.created_at,
                    s.updated_at,
                    s.last_status,
                    kind,
                    s.parent_id,
                    s.fork_message_id,
                    s.topic,
                    s.pinned_at,
                    s.archived_at
                ],
            )
            .map_err(db)?;
        Ok(())
    }
    /// Atomically persists a temporary (in-memory) session and all of its messages, compaction
    /// checkpoint, per-session settings, runs, events, and feedback inside one SQLite transaction.
    /// Inserting rows into `messages` automatically fires `messages_ai` to populate `messages_fts`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn save_temporary_session_atomic(
        &self,
        s: &Session,
        messages: &[(i64, ChatMessage)],
        compaction: Option<&CompactionCheckpoint>,
        runs: &[RunRow],
        run_events: &HashMap<String, Vec<SeqEvent>>,
        feedback: &[Feedback],
        turn_versions: &[TurnVersionRow],
        queued_messages: &[StoredQueuedMessage],
    ) -> Result<()> {
        let kind = if s.kind.trim().is_empty() { "user" } else { s.kind.as_str() };
        let mut c = self.conn.lock().unwrap();
        let tx = c.transaction().map_err(db)?;
        tx.execute(
            "INSERT INTO sessions(id,title,agent_id,created_at,updated_at,last_status,kind,parent_id,fork_message_id,topic,pinned_at,archived_at)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)
             ON CONFLICT(id) DO UPDATE SET
               title=excluded.title,
               agent_id=excluded.agent_id,
               updated_at=excluded.updated_at,
               last_status=excluded.last_status,
               kind=excluded.kind,
               parent_id=excluded.parent_id,
               fork_message_id=excluded.fork_message_id,
               topic=excluded.topic,
               pinned_at=excluded.pinned_at,
               archived_at=excluded.archived_at",
            params![
                s.id,
                s.title,
                s.agent_id,
                s.created_at,
                s.updated_at,
                s.last_status,
                kind,
                s.parent_id,
                s.fork_message_id,
                s.topic,
                s.pinned_at,
                s.archived_at
            ],
        )
        .map_err(db)?;
        for (seq, m) in messages {
            let json = serde_json::to_string(m)?;
            tx.execute("INSERT OR REPLACE INTO messages(id,session_id,seq,json) VALUES(?1,?2,?3,?4)", params![m.id, s.id, seq, json])
                .map_err(db)?;
        }
        if let Some(cp) = compaction {
            tx.execute(
                "INSERT INTO compaction_checkpoints(session_id, up_to_seq, summary, created_at)
                 VALUES(?1, ?2, ?3, ?4)
                 ON CONFLICT(session_id) DO UPDATE SET
                   up_to_seq = excluded.up_to_seq,
                   summary = excluded.summary,
                   created_at = excluded.created_at",
                params![s.id, cp.up_to_seq, cp.summary, cp.created_at],
            )
            .map_err(db)?;
        }
        let now = aiw_core::now_rfc3339();
        if let Some(p) = &s.profile {
            tx.execute(
                "INSERT INTO documents(kind,id,json,updated_at) VALUES(?1,?2,?3,?4)
                 ON CONFLICT(kind,id) DO UPDATE SET json=excluded.json, updated_at=excluded.updated_at",
                params!["session_profile", s.id, serde_json::to_string(p)?, now],
            )
            .map_err(db)?;
        }
        if let Some(m) = &s.mode {
            tx.execute(
                "INSERT INTO documents(kind,id,json,updated_at) VALUES(?1,?2,?3,?4)
                 ON CONFLICT(kind,id) DO UPDATE SET json=excluded.json, updated_at=excluded.updated_at",
                params!["session_mode", s.id, serde_json::to_string(m)?, now],
            )
            .map_err(db)?;
        }
        if let Some(rm) = &s.routing_mode {
            tx.execute(
                "INSERT INTO documents(kind,id,json,updated_at) VALUES(?1,?2,?3,?4)
                 ON CONFLICT(kind,id) DO UPDATE SET json=excluded.json, updated_at=excluded.updated_at",
                params!["session_routing_mode", s.id, serde_json::to_string(rm)?, now],
            )
            .map_err(db)?;
        }
        if let Some(ov) = &s.inference_overrides {
            if !ov.is_empty() {
                tx.execute(
                    "INSERT INTO documents(kind,id,json,updated_at) VALUES(?1,?2,?3,?4)
                     ON CONFLICT(kind,id) DO UPDATE SET json=excluded.json, updated_at=excluded.updated_at",
                    params!["session_inference_overrides", s.id, serde_json::to_string(ov)?, now],
                )
                .map_err(db)?;
            }
        }
        if let Some(sp) = s.system_prompt.as_deref().filter(|p| !p.trim().is_empty()) {
            tx.execute(
                "INSERT INTO documents(kind,id,json,updated_at) VALUES(?1,?2,?3,?4)
                 ON CONFLICT(kind,id) DO UPDATE SET json=excluded.json, updated_at=excluded.updated_at",
                params!["session_system_prompt", s.id, serde_json::to_string(sp)?, now],
            )
            .map_err(db)?;
        }
        for r in runs {
            tx.execute(
                "INSERT OR REPLACE INTO runs(id,session_id,status,started_at,finished_at) VALUES(?1,?2,?3,?4,?5)",
                params![r.id, s.id, r.status, r.started_at, r.finished_at],
            )
            .map_err(db)?;
        }
        for (run_id, evs) in run_events {
            for e in evs {
                tx.execute(
                    "INSERT OR REPLACE INTO events(run_id,seq,json) VALUES(?1,?2,?3)",
                    params![run_id, e.seq as i64, serde_json::to_string(&e.event)?],
                )
                .map_err(db)?;
                if matches!(
                    &e.event.event,
                    aiw_core::events::AgEvent::Custom { name, .. } if name == aiw_agent::runner::IMAGE_EVENT
                ) {
                    tx.execute(
                        "INSERT OR REPLACE INTO session_image_events(session_id, run_id, seq) VALUES(?1, ?2, ?3)",
                        params![s.id, run_id, e.seq as i64],
                    )
                    .map_err(db)?;
                }
            }
        }
        for f in feedback {
            tx.execute(
                "INSERT INTO feedback(id,session_id,message_id,run_id,rating,note,created_at) VALUES(?1,?2,?3,?4,?5,?6,?7)
                 ON CONFLICT(session_id,message_id) DO UPDATE SET rating=excluded.rating, note=excluded.note, run_id=excluded.run_id, created_at=excluded.created_at",
                params![f.id, s.id, f.message_id, f.run_id, f.rating, f.note, f.created_at],
            )
            .map_err(db)?;
        }
        for tv in turn_versions {
            tx.execute(
                "INSERT OR REPLACE INTO turn_versions(id, session_id, anchor_message_id, version_index, created_at, messages_json, content_hash)
                 VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    &tv.id,
                    &s.id,
                    &tv.anchor_message_id,
                    tv.version_index,
                    &tv.created_at,
                    &tv.messages_json,
                    &tv.content_hash
                ],
            )
            .map_err(db)?;
        }
        for qm in queued_messages {
            let payload_json = qm.to_payload_json()?;
            tx.execute(
                "INSERT OR REPLACE INTO queued_messages(id, session_id, seq, payload_json, created_at, updated_at)
                 VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
                params![&qm.id, &s.id, qm.seq, payload_json, &qm.created_at, &qm.updated_at],
            )
            .map_err(db)?;
        }
        tx.commit().map_err(db)
    }

    /// Lists all queued messages for a saved session in FIFO (`seq ASC`) order.
    pub fn list_queued_messages(&self, session_id: &str) -> Result<Vec<StoredQueuedMessage>> {
        let c = self.conn.lock().unwrap();
        let mut st = c
            .prepare(
                "SELECT id, session_id, seq, payload_json, created_at, updated_at
                 FROM queued_messages WHERE session_id = ?1 ORDER BY seq ASC",
            )
            .map_err(db)?;
        let rows = st
            .query_map(params![session_id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                ))
            })
            .map_err(db)?;
        let mut out = Vec::new();
        for row in rows {
            let (id, sid, seq, payload_json, created_at, updated_at) = row.map_err(db)?;
            out.push(StoredQueuedMessage::from_row(id, sid, seq, &payload_json, created_at, updated_at)?);
        }
        Ok(out)
    }

    /// Fetches a single queued message for a saved session.
    pub fn get_queued_message(&self, session_id: &str, id: &str) -> Result<Option<StoredQueuedMessage>> {
        let c = self.conn.lock().unwrap();
        let row = c
            .query_row(
                "SELECT id, session_id, seq, payload_json, created_at, updated_at
                 FROM queued_messages WHERE session_id = ?1 AND id = ?2",
                params![session_id, id],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, String>(5)?,
                    ))
                },
            )
            .optional()
            .map_err(db)?;
        match row {
            Some((id, sid, seq, payload_json, created_at, updated_at)) => {
                Ok(Some(StoredQueuedMessage::from_row(id, sid, seq, &payload_json, created_at, updated_at)?))
            }
            None => Ok(None),
        }
    }

    /// Appends a queued message to a saved session with the next FIFO sequence number.
    pub fn enqueue_message(&self, mut item: StoredQueuedMessage) -> Result<StoredQueuedMessage> {
        let mut c = self.conn.lock().unwrap();
        let tx = c.transaction().map_err(db)?;
        let next_seq: i64 = tx
            .query_row("SELECT COALESCE(MAX(seq), 0) + 1 FROM queued_messages WHERE session_id = ?1", params![&item.session_id], |r| {
                r.get(0)
            })
            .map_err(db)?;
        item.seq = next_seq;
        let payload_json = item.to_payload_json()?;
        let (count, bytes) = queue_usage(&tx, &item.session_id, &item.id)?;
        StoredQueuedMessage::check_room(payload_json.len(), count, bytes)?;
        tx.execute(
            "INSERT INTO queued_messages(id, session_id, seq, payload_json, created_at, updated_at)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
            params![&item.id, &item.session_id, item.seq, payload_json, &item.created_at, &item.updated_at],
        )
        .map_err(db)?;
        tx.commit().map_err(db)?;
        Ok(item)
    }

    /// Replaces the payload and `updated_at` timestamp of an existing queued message.
    pub fn update_queued_message(&self, item: &StoredQueuedMessage) -> Result<bool> {
        let payload_json = item.to_payload_json()?;
        let c = self.conn.lock().unwrap();
        let (count, bytes) = queue_usage(&c, &item.session_id, &item.id)?;
        StoredQueuedMessage::check_room(payload_json.len(), count, bytes)?;
        let n = c
            .execute(
                "UPDATE queued_messages SET payload_json = ?3, updated_at = ?4 WHERE session_id = ?1 AND id = ?2",
                params![&item.session_id, &item.id, payload_json, &item.updated_at],
            )
            .map_err(db)?;
        Ok(n > 0)
    }

    /// Puts back a message taken from the queue whose run could not start, in the place it had.
    /// A message queued meanwhile may have been given the same number: it moves behind.
    pub fn requeue_message(&self, item: &StoredQueuedMessage) -> Result<()> {
        let payload_json = item.to_payload_json()?;
        let mut c = self.conn.lock().unwrap();
        let tx = c.transaction().map_err(db)?;
        let taken: bool = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM queued_messages WHERE session_id = ?1 AND seq = ?2)",
                params![&item.session_id, item.seq],
                |r| r.get(0),
            )
            .map_err(db)?;
        if taken {
            tx.execute("UPDATE queued_messages SET seq = seq + 1 WHERE session_id = ?1 AND seq >= ?2", params![&item.session_id, item.seq])
                .map_err(db)?;
        }
        tx.execute(
            "INSERT INTO queued_messages(id, session_id, seq, payload_json, created_at, updated_at)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
            params![&item.id, &item.session_id, item.seq, payload_json, &item.created_at, &item.updated_at],
        )
        .map_err(db)?;
        tx.commit().map_err(db)
    }

    /// Removes a queued message from a saved session. Returns `true` if a row was deleted.
    pub fn delete_queued_message(&self, session_id: &str, id: &str) -> Result<bool> {
        let n = self
            .conn
            .lock()
            .unwrap()
            .execute("DELETE FROM queued_messages WHERE session_id = ?1 AND id = ?2", params![session_id, id])
            .map_err(db)?;
        Ok(n > 0)
    }

    /// Atomically pops the head (lowest `seq`) queued message for a saved session.
    pub fn take_head_queued_message(&self, session_id: &str) -> Result<Option<StoredQueuedMessage>> {
        let mut c = self.conn.lock().unwrap();
        let tx = c.transaction().map_err(db)?;
        let row = tx
            .query_row(
                "SELECT id, session_id, seq, payload_json, created_at, updated_at
                 FROM queued_messages WHERE session_id = ?1 ORDER BY seq ASC LIMIT 1",
                params![session_id],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, String>(5)?,
                    ))
                },
            )
            .optional()
            .map_err(db)?;
        let Some((id, sid, seq, payload_json, created_at, updated_at)) = row else {
            return Ok(None);
        };
        tx.execute("DELETE FROM queued_messages WHERE session_id = ?1 AND id = ?2", params![session_id, &id]).map_err(db)?;
        tx.commit().map_err(db)?;
        Ok(Some(StoredQueuedMessage::from_row(id, sid, seq, &payload_json, created_at, updated_at)?))
    }

    /// Atomically pops a specific queued message by ID for a saved session.
    pub fn take_queued_message_by_id(&self, session_id: &str, id: &str) -> Result<Option<StoredQueuedMessage>> {
        let mut c = self.conn.lock().unwrap();
        let tx = c.transaction().map_err(db)?;
        let row = tx
            .query_row(
                "SELECT id, session_id, seq, payload_json, created_at, updated_at
                 FROM queued_messages WHERE session_id = ?1 AND id = ?2",
                params![session_id, id],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, String>(5)?,
                    ))
                },
            )
            .optional()
            .map_err(db)?;
        let Some((id, sid, seq, payload_json, created_at, updated_at)) = row else {
            return Ok(None);
        };
        tx.execute("DELETE FROM queued_messages WHERE session_id = ?1 AND id = ?2", params![session_id, &id]).map_err(db)?;
        tx.commit().map_err(db)?;
        Ok(Some(StoredQueuedMessage::from_row(id, sid, seq, &payload_json, created_at, updated_at)?))
    }
    /// Changes only the title: renaming is not activity, so `updated_at` (the sort key) stays.
    pub fn rename_session(&self, id: &str, title: &str) -> Result<()> {
        let n = self.conn.lock().unwrap().execute("UPDATE sessions SET title=?2 WHERE id=?1", params![id, title]).map_err(db)?;
        if n == 0 {
            return Err(Error::NotFound(format!("sessione {id} non trovata")));
        }
        Ok(())
    }
    /// Sets or clears `pinned_at` without touching `updated_at`.
    pub fn set_session_pinned(&self, id: &str, pinned_at: Option<&str>) -> Result<()> {
        let n = self.conn.lock().unwrap().execute("UPDATE sessions SET pinned_at=?2 WHERE id=?1", params![id, pinned_at]).map_err(db)?;
        if n == 0 {
            return Err(Error::NotFound(format!("sessione {id} non trovata")));
        }
        Ok(())
    }
    /// Sets or clears `archived_at` without touching `updated_at`.
    pub fn set_session_archived(&self, id: &str, archived_at: Option<&str>) -> Result<()> {
        let n =
            self.conn.lock().unwrap().execute("UPDATE sessions SET archived_at=?2 WHERE id=?1", params![id, archived_at]).map_err(db)?;
        if n == 0 {
            return Err(Error::NotFound(format!("sessione {id} non trovata")));
        }
        Ok(())
    }
    /// Sets or clears `topic` without touching `updated_at`.
    pub fn set_session_topic(&self, id: &str, topic: Option<&str>) -> Result<()> {
        let n = self.conn.lock().unwrap().execute("UPDATE sessions SET topic=?2 WHERE id=?1", params![id, topic]).map_err(db)?;
        if n == 0 {
            return Err(Error::NotFound(format!("sessione {id} non trovata")));
        }
        Ok(())
    }
    /// Sets only the outcome of the last turn. Writing the whole row from a copy read earlier would undo a rename,
    /// a pin or an archiving made meanwhile, and bring back a deleted chat (here nothing happens for it).
    pub fn set_session_status(&self, id: &str, status: &str, updated_at: &str) -> Result<()> {
        self.conn
            .lock()
            .unwrap()
            .execute("UPDATE sessions SET last_status=?2, updated_at=?3 WHERE id=?1", params![id, status, updated_at])
            .map_err(db)?;
        Ok(())
    }
    /// Marks the chat as running a new turn and gives it its automatic title, unless it already has one.
    pub fn set_session_turn_started(&self, id: &str, automatic_title: &str, updated_at: &str) -> Result<()> {
        let n = self
            .conn
            .lock()
            .unwrap()
            .execute(
                "UPDATE sessions SET title=CASE WHEN title='Nuova sessione' THEN ?2 ELSE title END,
                 last_status='running', updated_at=?3 WHERE id=?1",
                params![id, automatic_title, updated_at],
            )
            .map_err(db)?;
        if n == 0 {
            return Err(Error::NotFound(format!("sessione {id} non trovata")));
        }
        Ok(())
    }
    /// Rolling one-line summary used by single-stream routing. Not part of the session API payload.
    pub fn session_summary(&self, id: &str) -> Result<Option<String>> {
        #[cfg(test)]
        self.count_query();
        self.conn.lock().unwrap().query_row("SELECT summary FROM sessions WHERE id=?1", params![id], |r| r.get(0)).map_err(db)
    }
    /// Fetches non-null rolling summaries for the requested session IDs in a single primary-key query.
    pub fn session_summaries(&self, ids: &[&str]) -> Result<HashMap<String, String>> {
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        #[cfg(test)]
        self.count_query();
        let placeholders = (1..=ids.len()).map(|i| format!("?{i}")).collect::<Vec<_>>().join(",");
        let sql = format!("SELECT id, summary FROM sessions WHERE summary IS NOT NULL AND id IN ({placeholders})");
        let c = self.conn.lock().unwrap();
        let mut st = c.prepare(&sql).map_err(db)?;
        let rows = st
            .query_map(rusqlite::params_from_iter(ids.iter().copied()), |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(db)?;
        rows.collect::<std::result::Result<HashMap<_, _>, _>>().map_err(db)
    }
    /// Sets or clears `summary` without touching `updated_at`.
    pub fn set_session_summary(&self, id: &str, summary: Option<&str>) -> Result<()> {
        let n = self.conn.lock().unwrap().execute("UPDATE sessions SET summary=?2 WHERE id=?1", params![id, summary]).map_err(db)?;
        if n == 0 {
            return Err(Error::NotFound(format!("sessione {id} non trovata")));
        }
        Ok(())
    }
    /// Caches the local embedding of a thread so routing can score it without re-embedding history.
    pub fn set_session_embedding(&self, id: &str, model: &str, vec: &[f32]) -> Result<()> {
        let blob = memory::f32_to_blob(vec);
        let n = self
            .conn
            .lock()
            .unwrap()
            .execute("UPDATE sessions SET embedding=?2, embedding_model=?3 WHERE id=?1", params![id, blob, model])
            .map_err(db)?;
        if n == 0 {
            return Err(Error::NotFound(format!("sessione {id} non trovata")));
        }
        Ok(())
    }
    pub fn session_embeddings(&self, model: &str) -> Result<Vec<(String, Vec<f32>)>> {
        #[cfg(test)]
        self.count_query();
        let c = self.conn.lock().unwrap();
        let mut st = c
            .prepare(
                "SELECT id, embedding FROM sessions WHERE kind != 'internal' AND archived_at IS NULL AND embedding IS NOT NULL AND embedding_model = ?1",
            )
            .map_err(db)?;
        let rows =
            st.query_map(params![model], |r| Ok((r.get::<_, String>(0)?, memory::blob_to_f32(&r.get::<_, Vec<u8>>(1)?)))).map_err(db)?;
        rows.collect::<std::result::Result<Vec<_>, _>>().map_err(db)
    }
    /// Loads cached embeddings for the specified candidate session IDs only, using the `sessions` primary key.
    pub fn session_embeddings_for_ids(&self, model: &str, ids: &[&str]) -> Result<Vec<(String, Vec<f32>)>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        #[cfg(test)]
        self.count_query();
        let placeholders = (0..ids.len()).map(|i| format!("?{}", i + 2)).collect::<Vec<_>>().join(",");
        let sql = format!(
            "SELECT id, embedding FROM sessions WHERE kind != 'internal' AND archived_at IS NULL AND embedding IS NOT NULL AND embedding_model = ?1 AND id IN ({placeholders})"
        );
        let c = self.conn.lock().unwrap();
        let mut st = c.prepare(&sql).map_err(db)?;
        let rows = st
            .query_map(rusqlite::params_from_iter(std::iter::once(model).chain(ids.iter().copied())), |r| {
                Ok((r.get::<_, String>(0)?, memory::blob_to_f32(&r.get::<_, Vec<u8>>(1)?)))
            })
            .map_err(db)?;
        rows.collect::<std::result::Result<Vec<_>, _>>().map_err(db)
    }
    /// Checks whether a persisted session with `id` exists using a single primary-key lookup.
    pub fn session_exists(&self, id: &str) -> Result<bool> {
        self.count_query();
        self.conn
            .lock()
            .unwrap()
            .query_row("SELECT 1 FROM sessions WHERE id=?1", params![id], |_| Ok(true))
            .optional()
            .map_err(db)
            .map(|row| row.unwrap_or(false))
    }
    pub fn session(&self, id: &str) -> Result<Session> {
        self.count_query();
        self.conn
            .lock()
            .unwrap()
            .query_row(&format!("SELECT {SESSION_COLUMNS} FROM sessions WHERE id=?1"), params![id], session_row)
            .optional()
            .map_err(db)?
            .ok_or_else(|| Error::NotFound(format!("sessione {id} non trovata")))
    }
    /// Default user-facing session list: excludes `internal` threads (e.g. `proactive:<id>`) and archived threads.
    pub fn sessions(&self) -> Result<Vec<Session>> {
        self.sessions_query(None, false, false)
    }
    /// Query sessions with optional full-text search (titles, topics, and FTS5 message contents),
    /// archived visibility, and internal visibility.
    pub fn sessions_query(&self, query: Option<&str>, include_archived: bool, include_internal: bool) -> Result<Vec<Session>> {
        self.count_query();
        let c = self.conn.lock().unwrap();
        let trimmed = query.map(str::trim).filter(|q| !q.is_empty());
        let mut conds: Vec<String> = Vec::new();
        if !include_internal {
            conds.push("kind = 'user'".into());
        }
        if !include_archived {
            conds.push("archived_at IS NULL".into());
        }
        let base_where = if conds.is_empty() { "1=1".to_string() } else { conds.join(" AND ") };
        let order =
            "ORDER BY CASE WHEN pinned_at IS NOT NULL THEN 0 ELSE 1 END, COALESCE(pinned_at, updated_at) DESC, updated_at DESC LIMIT 500";

        let Some(q) = trimmed else {
            let sql = format!("SELECT {SESSION_COLUMNS} FROM sessions WHERE {base_where} {order}");
            let mut st = c.prepare(&sql).map_err(db)?;
            let rows = st.query_map([], session_row).map_err(db)?;
            return rows.collect::<std::result::Result<Vec<_>, _>>().map_err(db);
        };

        let like = format!("%{}%", q.to_lowercase());
        if self.msg_fts {
            if let Some(fts_q) = fts_match_query(q) {
                let sql = format!(
                    "SELECT {SESSION_COLUMNS} FROM sessions
                     WHERE {base_where}
                       AND (
                         LOWER(title) LIKE ?1
                         OR LOWER(COALESCE(topic, '')) LIKE ?1
                         OR LOWER(agent_id) LIKE ?1
                         OR id IN (SELECT DISTINCT session_id FROM messages_fts WHERE messages_fts MATCH ?2)
                       )
                     {order}"
                );
                let mut st = c.prepare(&sql).map_err(db)?;
                let rows = st.query_map(params![like, fts_q], session_row).map_err(db)?;
                return rows.collect::<std::result::Result<Vec<_>, _>>().map_err(db);
            }
        }

        // Fallback when FTS5 is unavailable or query has only punctuation.
        let sql = format!(
            "SELECT {SESSION_COLUMNS} FROM sessions
             WHERE {base_where}
               AND (
                 LOWER(title) LIKE ?1
                 OR LOWER(COALESCE(topic, '')) LIKE ?1
                 OR LOWER(agent_id) LIKE ?1
                 OR EXISTS (
                   SELECT 1 FROM messages m
                   WHERE m.session_id = sessions.id
                     AND LOWER(COALESCE(json_extract(m.json, '$.content'), '')) LIKE ?1
                 )
               )
             {order}"
        );
        let mut st = c.prepare(&sql).map_err(db)?;
        let rows = st.query_map(params![like], session_row).map_err(db)?;
        rows.collect::<std::result::Result<Vec<_>, _>>().map_err(db)
    }

    /// Full-text search across user messages (with FTS5 `snippet()` and `bm25()` ranking) plus
    /// substring fallback for punctuation/symbol queries and title/topic-only session matches.
    pub fn search_messages(
        &self,
        query: &str,
        limit: usize,
        include_archived: bool,
        include_internal: bool,
    ) -> Result<Vec<SessionSearchHit>> {
        #[cfg(test)]
        self.count_query();
        let trimmed = query.trim();
        if trimmed.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let c = self.conn.lock().unwrap();
        let mut conds: Vec<&str> = Vec::new();
        if !include_internal {
            conds.push("s.kind = 'user'");
        }
        if !include_archived {
            conds.push("s.archived_at IS NULL");
        }
        let base_where = if conds.is_empty() { "1=1".to_string() } else { conds.join(" AND ") };
        let like = format!("%{}%", escape_like(&trimmed.to_lowercase()));
        let mut hits: Vec<SessionSearchHit> = Vec::new();
        let mut seen = std::collections::HashSet::<String>::new();

        if self.msg_fts {
            if let Some(fts_q) = fts_match_query(trimmed) {
                let sql = format!(
                    "WITH raw AS (
                       SELECT
                         messages_fts.session_id AS session_id,
                         messages_fts.message_id AS message_id,
                         snippet(messages_fts, 2, char(2), char(3), '…', 18) AS snippet,
                         bm25(messages_fts) AS rank,
                         s.title AS session_title,
                         s.agent_id AS agent_id,
                         s.updated_at AS updated_at
                       FROM messages_fts
                       JOIN sessions s ON s.id = messages_fts.session_id
                       WHERE {base_where}
                         AND messages_fts MATCH ?1
                     ),
                     ranked AS (
                       SELECT
                         session_id,
                         session_title,
                         agent_id,
                         message_id,
                         snippet,
                         updated_at,
                         rank,
                         ROW_NUMBER() OVER (PARTITION BY session_id ORDER BY rank ASC, message_id DESC) AS rn,
                         COUNT(*) OVER (PARTITION BY session_id) AS match_count
                       FROM raw
                     )
                     SELECT session_id, session_title, agent_id, message_id, snippet, updated_at, match_count
                     FROM ranked
                     WHERE rn = 1
                     ORDER BY rank ASC, updated_at DESC
                     LIMIT ?2"
                );
                let mut st = c.prepare(&sql).map_err(db)?;
                let rows = st
                    .query_map(params![fts_q, limit as i64], |r| {
                        Ok(SessionSearchHit {
                            session_id: r.get(0)?,
                            session_title: r.get(1)?,
                            agent_id: r.get(2)?,
                            message_id: r.get(3)?,
                            snippet: r.get::<_, Option<String>>(4)?.unwrap_or_default(),
                            updated_at: r.get(5)?,
                            match_count: r.get::<_, i64>(6)?.max(1) as usize,
                        })
                    })
                    .map_err(db)?;
                for row in rows {
                    let hit = row.map_err(db)?;
                    seen.insert(hit.session_id.clone());
                    hits.push(hit);
                }
            } else {
                // Punctuation/symbol-only query: fall back to case-insensitive substring matching on message contents.
                let sql = format!(
                    "SELECT s.id, s.title, s.agent_id, m.id, COALESCE(json_extract(m.json, '$.content'), ''), s.updated_at
                     FROM messages m
                     JOIN sessions s ON s.id = m.session_id
                     WHERE {base_where}
                       AND LOWER(COALESCE(json_extract(m.json, '$.content'), '')) LIKE ?1 ESCAPE '\\'
                     ORDER BY s.updated_at DESC, m.seq DESC"
                );
                let mut st = c.prepare(&sql).map_err(db)?;
                let rows = st
                    .query_map(params![&like], |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                            r.get::<_, String>(3)?,
                            r.get::<_, String>(4)?,
                            r.get::<_, String>(5)?,
                        ))
                    })
                    .map_err(db)?;
                let mut by_session: HashMap<String, usize> = HashMap::new();
                for row in rows {
                    let (session_id, session_title, agent_id, message_id, content, updated_at) = row.map_err(db)?;
                    if let Some(&idx) = by_session.get(&session_id) {
                        hits[idx].match_count += 1;
                    } else if hits.len() < limit {
                        let idx = hits.len();
                        by_session.insert(session_id.clone(), idx);
                        seen.insert(session_id.clone());
                        hits.push(SessionSearchHit {
                            session_id,
                            session_title,
                            agent_id,
                            message_id,
                            snippet: build_fallback_snippet(&content, trimmed),
                            updated_at,
                            match_count: 1,
                        });
                    }
                }
            }
        } else {
            // FTS5 unavailable: substring matching on message contents.
            let sql = format!(
                "SELECT s.id, s.title, s.agent_id, m.id, COALESCE(json_extract(m.json, '$.content'), ''), s.updated_at
                 FROM messages m
                 JOIN sessions s ON s.id = m.session_id
                 WHERE {base_where}
                   AND LOWER(COALESCE(json_extract(m.json, '$.content'), '')) LIKE ?1 ESCAPE '\\'
                 ORDER BY s.updated_at DESC, m.seq DESC"
            );
            let mut st = c.prepare(&sql).map_err(db)?;
            let rows = st
                .query_map(params![&like], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, String>(5)?,
                    ))
                })
                .map_err(db)?;
            let mut by_session: HashMap<String, usize> = HashMap::new();
            for row in rows {
                let (session_id, session_title, agent_id, message_id, content, updated_at) = row.map_err(db)?;
                if let Some(&idx) = by_session.get(&session_id) {
                    hits[idx].match_count += 1;
                } else if hits.len() < limit {
                    let idx = hits.len();
                    by_session.insert(session_id.clone(), idx);
                    seen.insert(session_id.clone());
                    hits.push(SessionSearchHit {
                        session_id,
                        session_title,
                        agent_id,
                        message_id,
                        snippet: build_fallback_snippet(&content, trimmed),
                        updated_at,
                        match_count: 1,
                    });
                }
            }
        }

        // Also include sessions whose title, topic, or agent_id match when not already present via message hits.
        if hits.len() < limit {
            let remaining = limit - hits.len();
            let sql = format!(
                "SELECT s.id, s.title, s.agent_id, COALESCE(s.topic, ''), s.updated_at
                 FROM sessions s
                 WHERE {base_where}
                   AND (
                     LOWER(s.title) LIKE ?1 ESCAPE '\\'
                     OR LOWER(COALESCE(s.topic, '')) LIKE ?1 ESCAPE '\\'
                     OR LOWER(s.agent_id) LIKE ?1 ESCAPE '\\'
                   )
                 ORDER BY s.updated_at DESC
                 LIMIT ?2"
            );
            let mut st = c.prepare(&sql).map_err(db)?;
            let rows = st
                .query_map(params![&like, (remaining + seen.len()) as i64], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                    ))
                })
                .map_err(db)?;
            for row in rows {
                if hits.len() >= limit {
                    break;
                }
                let (session_id, session_title, agent_id, topic, updated_at) = row.map_err(db)?;
                if !seen.insert(session_id.clone()) {
                    continue;
                }
                let source = if !topic.is_empty() && topic.to_lowercase().contains(&trimmed.to_lowercase()) {
                    topic.as_str()
                } else {
                    session_title.as_str()
                };
                let snippet = build_fallback_snippet(source, trimmed);
                hits.push(SessionSearchHit {
                    session_id,
                    session_title,
                    agent_id,
                    message_id: String::new(),
                    snippet,
                    updated_at,
                    match_count: 1,
                });
            }
        }

        Ok(hits)
    }
    /// Every session, most recently active first (no cap, includes internal and archived): for exports and diagnostics.
    pub fn all_sessions(&self) -> Result<Vec<Session>> {
        self.all_sessions_filtered(None, None)
    }
    /// Every session matching optional `agent_id` and `last_status` filters, most recently active first
    /// (no cap, includes internal and archived): for trace exports and diagnostics.
    pub fn all_sessions_filtered(&self, agent_id: Option<&str>, last_status: Option<&str>) -> Result<Vec<Session>> {
        #[cfg(test)]
        self.count_query();
        let c = self.conn.lock().unwrap();
        let mut conds: Vec<&str> = Vec::new();
        let mut vals: Vec<&str> = Vec::new();
        if let Some(agent) = agent_id {
            vals.push(agent);
            conds.push(if vals.len() == 1 { "agent_id = ?1" } else { "agent_id = ?2" });
        }
        if let Some(status) = last_status {
            vals.push(status);
            conds.push(if vals.len() == 1 { "last_status = ?1" } else { "last_status = ?2" });
        }
        let sql = if conds.is_empty() {
            format!("SELECT {SESSION_COLUMNS} FROM sessions ORDER BY updated_at DESC")
        } else {
            format!("SELECT {SESSION_COLUMNS} FROM sessions WHERE {} ORDER BY updated_at DESC", conds.join(" AND "))
        };
        let mut st = c.prepare(&sql).map_err(db)?;
        let rows = st.query_map(rusqlite::params_from_iter(vals), session_row).map_err(db)?;
        rows.collect::<std::result::Result<Vec<_>, _>>().map_err(db)
    }
    pub fn delete_session(&self, id: &str) -> Result<()> {
        let c = self.conn.lock().unwrap();
        c.execute("DELETE FROM messages WHERE session_id=?1", params![id]).map_err(db)?;
        c.execute("DELETE FROM sessions WHERE id=?1", params![id]).map_err(db)?;
        Ok(())
    }
    pub fn append_messages(&self, session_id: &str, msgs: &[ChatMessage]) -> Result<()> {
        let mut c = self.conn.lock().unwrap();
        let tx = c.transaction().map_err(db)?;
        let base: i64 = tx
            .query_row("SELECT COALESCE(MAX(seq), 0) FROM messages WHERE session_id=?1", params![session_id], |r| r.get(0))
            .map_err(db)?;
        for (i, m) in msgs.iter().enumerate() {
            tx.execute(
                "INSERT OR REPLACE INTO messages(id,session_id,seq,json) VALUES(?1,?2,?3,?4)",
                params![m.id, session_id, base + 1 + i as i64, serde_json::to_string(m)?],
            )
            .map_err(db)?;
        }
        tx.commit().map_err(db)
    }
    /// Loads all exportable user sessions (`updated_at DESC`) and their messages (`seq ASC`)
    /// in a single `Store::conn` lock acquisition and at most two batched SQLite queries.
    /// Excludes internal sessions (`kind = 'internal'`), proactive sessions (`agent_id LIKE 'proactive:%'`),
    /// and archived sessions unless `include_archived` is true.
    pub fn exportable_sessions_with_messages(&self, include_archived: bool) -> Result<Vec<(Session, Vec<ChatMessage>)>> {
        let c = self.conn.lock().unwrap();
        #[cfg(test)]
        self.count_query();
        let sessions_sql = if include_archived {
            format!(
                "SELECT {SESSION_COLUMNS} FROM sessions
                 WHERE kind != 'internal' AND agent_id NOT LIKE 'proactive:%'
                 ORDER BY updated_at DESC"
            )
        } else {
            format!(
                "SELECT {SESSION_COLUMNS} FROM sessions
                 WHERE kind != 'internal' AND agent_id NOT LIKE 'proactive:%' AND archived_at IS NULL
                 ORDER BY updated_at DESC"
            )
        };
        let sessions: Vec<Session> = {
            let mut st = c.prepare_cached(&sessions_sql).map_err(db)?;
            let rows = st.query_map([], session_row).map_err(db)?;
            rows.collect::<std::result::Result<Vec<_>, _>>().map_err(db)?
        };
        if sessions.is_empty() {
            return Ok(Vec::new());
        }

        #[cfg(test)]
        self.count_query();
        let messages_sql = if include_archived {
            "SELECT m.session_id, m.json
             FROM messages m
             JOIN sessions s ON s.id = m.session_id
             WHERE s.kind != 'internal' AND s.agent_id NOT LIKE 'proactive:%'
             ORDER BY m.session_id, m.seq"
        } else {
            "SELECT m.session_id, m.json
             FROM messages m
             JOIN sessions s ON s.id = m.session_id
             WHERE s.kind != 'internal' AND s.agent_id NOT LIKE 'proactive:%' AND s.archived_at IS NULL
             ORDER BY m.session_id, m.seq"
        };
        let mut by_session: HashMap<String, Vec<ChatMessage>> = HashMap::with_capacity(sessions.len());
        {
            let mut st = c.prepare_cached(messages_sql).map_err(db)?;
            let mut rows = st.query([]).map_err(db)?;
            let mut current_sid: Option<String> = None;
            let mut current_msgs: Vec<ChatMessage> = Vec::new();
            while let Some(row) = rows.next().map_err(db)? {
                let sid = row.get_ref(0).map_err(db)?.as_str().map_err(db)?;
                let json = row.get_ref(1).map_err(db)?.as_str().map_err(db)?;
                let msg: ChatMessage = serde_json::from_str(json)?;
                if current_sid.as_deref() != Some(sid) {
                    if let Some(prev_sid) = current_sid.replace(sid.to_owned()) {
                        by_session.insert(prev_sid, std::mem::take(&mut current_msgs));
                    }
                }
                current_msgs.push(msg);
            }
            if let Some(prev_sid) = current_sid {
                by_session.insert(prev_sid, current_msgs);
            }
        }
        drop(c);

        Ok(sessions
            .into_iter()
            .map(|s| {
                let msgs = by_session.remove(&s.id).unwrap_or_default();
                (s, msgs)
            })
            .collect())
    }
    /// Persists a newly imported session and all its ordered messages in a single SQLite transaction.
    /// Existing rows are never overwritten; `messages_ai` trigger indexes every message into `messages_fts`.
    pub fn import_session_with_messages(&self, s: &Session, msgs: &[ChatMessage]) -> Result<()> {
        let kind = if s.kind.trim().is_empty() { "user" } else { s.kind.as_str() };
        let mut c = self.conn.lock().unwrap();
        let tx = c.transaction().map_err(db)?;
        tx.execute(
            "INSERT INTO sessions(id,title,agent_id,created_at,updated_at,last_status,kind,parent_id,fork_message_id,topic,pinned_at,archived_at)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
            params![
                s.id,
                s.title,
                s.agent_id,
                s.created_at,
                s.updated_at,
                s.last_status,
                kind,
                s.parent_id,
                s.fork_message_id,
                s.topic,
                s.pinned_at,
                s.archived_at
            ],
        )
        .map_err(db)?;
        for (i, m) in msgs.iter().enumerate() {
            tx.execute(
                "INSERT INTO messages(id,session_id,seq,json) VALUES(?1,?2,?3,?4)",
                params![m.id, s.id, (i + 1) as i64, serde_json::to_string(m)?],
            )
            .map_err(db)?;
        }
        tx.commit().map_err(db)
    }
    /// Persists a batch of imported sessions and their ordered messages in a single SQLite transaction
    /// using cached prepared statements. Each session is wrapped in a `SAVEPOINT` so a persistence
    /// error rolls back only that session and returns `Err` at its index while valid sessions commit together.
    /// Existing rows are never overwritten; `messages_ai` trigger indexes every committed message into `messages_fts`.
    pub fn import_sessions_with_messages(&self, items: &[(Session, Vec<ChatMessage>)]) -> Result<Vec<Result<()>>> {
        if items.is_empty() {
            return Ok(Vec::new());
        }
        // Pre-serialize message JSON before acquiring the SQLite connection lock.
        let serialized: Vec<Result<Vec<String>>> =
            items.iter().map(|(_, msgs)| msgs.iter().map(|m| serde_json::to_string(m).map_err(Error::from)).collect()).collect();

        let mut c = self.conn.lock().unwrap();
        let mut tx = c.transaction().map_err(db)?;
        let mut outcomes = Vec::with_capacity(items.len());
        for ((s, msgs), msg_jsons) in items.iter().zip(serialized) {
            let msg_jsons = match msg_jsons {
                Ok(v) => v,
                Err(e) => {
                    outcomes.push(Err(e));
                    continue;
                }
            };
            let sp = tx.savepoint().map_err(db)?;
            let res: Result<()> = (|| {
                let kind = if s.kind.trim().is_empty() { "user" } else { s.kind.as_str() };
                {
                    let mut insert_session = sp
                        .prepare_cached(
                            "INSERT INTO sessions(id,title,agent_id,created_at,updated_at,last_status,kind,parent_id,fork_message_id,topic,pinned_at,archived_at)
                             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
                        )
                        .map_err(db)?;
                    insert_session
                        .execute(params![
                            s.id,
                            s.title,
                            s.agent_id,
                            s.created_at,
                            s.updated_at,
                            s.last_status,
                            kind,
                            s.parent_id,
                            s.fork_message_id,
                            s.topic,
                            s.pinned_at,
                            s.archived_at
                        ])
                        .map_err(db)?;
                }
                if !msgs.is_empty() {
                    let mut insert_message =
                        sp.prepare_cached("INSERT INTO messages(id,session_id,seq,json) VALUES(?1,?2,?3,?4)").map_err(db)?;
                    for (i, (m, json)) in msgs.iter().zip(msg_jsons.iter()).enumerate() {
                        insert_message.execute(params![m.id, s.id, (i + 1) as i64, json]).map_err(db)?;
                    }
                }
                Ok(())
            })();
            match res {
                Ok(()) => {
                    sp.commit().map_err(db)?;
                    outcomes.push(Ok(()));
                }
                Err(e) => {
                    sp.finish().map_err(db)?;
                    outcomes.push(Err(e));
                }
            }
        }
        tx.commit().map_err(db)?;
        Ok(outcomes)
    }
    /// Rewrites a stored message in place (same id and position).
    pub fn replace_message(&self, session_id: &str, m: &ChatMessage) -> Result<()> {
        let c = self.conn.lock().unwrap();
        c.execute("UPDATE messages SET json=?3 WHERE id=?1 AND session_id=?2", params![m.id, session_id, serde_json::to_string(m)?])
            .map_err(db)?;
        Ok(())
    }
    /// Removes a message and every later message in the session (splitting a routed turn into a new thread).
    pub fn remove_messages_from(&self, session_id: &str, message_id: &str) -> Result<Vec<ChatMessage>> {
        let mut c = self.conn.lock().unwrap();
        let tx = c.transaction().map_err(db)?;
        let seq: Option<i64> = tx
            .query_row("SELECT seq FROM messages WHERE session_id=?1 AND id=?2", params![session_id, message_id], |r| r.get(0))
            .optional()
            .map_err(db)?;
        let Some(seq) = seq else {
            return Ok(Vec::new());
        };
        let mut st = tx.prepare("SELECT json FROM messages WHERE session_id=?1 AND seq >= ?2 ORDER BY seq").map_err(db)?;
        let rows = st.query_map(params![session_id, seq], |r| r.get::<_, String>(0)).map_err(db)?;
        let mut removed = Vec::new();
        for raw in rows {
            removed.push(serde_json::from_str(&raw.map_err(db)?)?);
        }
        drop(st);
        tx.execute("DELETE FROM messages WHERE session_id=?1 AND seq >= ?2", params![session_id, seq]).map_err(db)?;
        tx.execute("DELETE FROM compaction_checkpoints WHERE session_id=?1 AND up_to_seq >= ?2", params![session_id, seq]).map_err(db)?;
        tx.commit().map_err(db)?;
        Ok(removed)
    }
    /// Atomically creates a forked child session with its copied messages, optional remapped
    /// compaction checkpoint, and (for `suffix_extract`) parent truncation + checkpoint invalidation.
    pub fn create_forked_session(
        &self,
        child: &Session,
        parent_id: &str,
        msgs: &[ChatMessage],
        child_checkpoint: Option<(i64, &str)>,
        remove_from_parent_seq: Option<i64>,
        // Per-session settings stored as documents (profile, routing mode, ...): written in the same transaction as the
        // child, so a failure can never leave a child without e.g. its «Solo locale» routing.
        docs: &[(&str, serde_json::Value)],
    ) -> Result<()> {
        let kind = if child.kind.trim().is_empty() { "user" } else { child.kind.as_str() };
        let mut c = self.conn.lock().unwrap();
        let tx = c.transaction().map_err(db)?;
        tx.execute(
            "INSERT INTO sessions(id,title,agent_id,created_at,updated_at,last_status,kind,parent_id,fork_message_id,topic,pinned_at,archived_at)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
            params![
                child.id,
                child.title,
                child.agent_id,
                child.created_at,
                child.updated_at,
                child.last_status,
                kind,
                child.parent_id,
                child.fork_message_id,
                child.topic,
                child.pinned_at,
                child.archived_at
            ],
        )
        .map_err(db)?;
        for (i, m) in msgs.iter().enumerate() {
            tx.execute(
                "INSERT INTO messages(id,session_id,seq,json) VALUES(?1,?2,?3,?4)",
                params![m.id, child.id, 1 + i as i64, serde_json::to_string(m)?],
            )
            .map_err(db)?;
        }
        if let Some((up_to_seq, summary)) = child_checkpoint {
            tx.execute(
                "INSERT INTO compaction_checkpoints(session_id, up_to_seq, summary, created_at) VALUES(?1, ?2, ?3, ?4)",
                params![child.id, up_to_seq, summary, aiw_core::now_rfc3339()],
            )
            .map_err(db)?;
        }
        if let Some(remove_seq) = remove_from_parent_seq {
            tx.execute("DELETE FROM messages WHERE session_id=?1 AND seq >= ?2", params![parent_id, remove_seq]).map_err(db)?;
            tx.execute("DELETE FROM compaction_checkpoints WHERE session_id=?1 AND up_to_seq >= ?2", params![parent_id, remove_seq])
                .map_err(db)?;
        }
        for (doc_kind, value) in docs {
            tx.execute(
                "INSERT INTO documents(kind,id,json,updated_at) VALUES(?1,?2,?3,?4) ON CONFLICT(kind,id) DO UPDATE SET json=excluded.json, updated_at=excluded.updated_at",
                params![doc_kind, child.id, serde_json::to_string(value)?, aiw_core::now_rfc3339()],
            )
            .map_err(db)?;
        }
        tx.commit().map_err(db)?;
        if !docs.is_empty() {
            self.doc_revision.fetch_add(1, Ordering::Release);
        }
        Ok(())
    }
    pub fn messages(&self, session_id: &str) -> Result<Vec<ChatMessage>> {
        #[cfg(test)]
        self.count_query();
        let c = self.conn.lock().unwrap();
        let mut st = c.prepare("SELECT json FROM messages WHERE session_id=?1 ORDER BY seq").map_err(db)?;
        let rows = st.query_map(params![session_id], |r| r.get::<_, String>(0)).map_err(db)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(serde_json::from_str(&r.map_err(db)?)?);
        }
        Ok(out)
    }
    /// Fetches up to `per_session` most recent messages (by `seq DESC`, regardless of role) for each
    /// session ID in a single query, returned in ascending `seq` order per session.
    pub fn recent_messages_for_sessions(&self, ids: &[&str], per_session: usize) -> Result<HashMap<String, Vec<ChatMessage>>> {
        if ids.is_empty() || per_session == 0 {
            return Ok(HashMap::new());
        }
        #[cfg(test)]
        self.count_query();
        let placeholders = (0..ids.len()).map(|i| format!("?{}", i + 2)).collect::<Vec<_>>().join(",");
        let sql = format!(
            "SELECT m.session_id, m.json
             FROM (
               SELECT rowid AS rid, session_id, seq,
                      ROW_NUMBER() OVER (PARTITION BY session_id ORDER BY seq DESC) AS rn
               FROM messages
               WHERE session_id IN ({placeholders})
             ) top
             JOIN messages m ON m.rowid = top.rid
             WHERE top.rn <= ?1
             ORDER BY top.session_id, top.seq ASC"
        );
        let limit = per_session as i64;
        let mut bind_params: Vec<&dyn rusqlite::ToSql> = Vec::with_capacity(ids.len() + 1);
        bind_params.push(&limit);
        for id in ids {
            bind_params.push(id);
        }
        let c = self.conn.lock().unwrap();
        let mut st = c.prepare(&sql).map_err(db)?;
        let rows =
            st.query_map(rusqlite::params_from_iter(bind_params), |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).map_err(db)?;
        let mut out: HashMap<String, Vec<ChatMessage>> = HashMap::new();
        for r in rows {
            let (session_id, json) = r.map_err(db)?;
            out.entry(session_id).or_default().push(serde_json::from_str(&json)?);
        }
        Ok(out)
    }
    /// Returns `true` if `session_id` has at least one stored message.
    pub fn has_messages(&self, session_id: &str) -> Result<bool> {
        #[cfg(test)]
        self.count_query();
        let found: Option<i64> = self
            .conn
            .lock()
            .unwrap()
            .query_row("SELECT 1 FROM messages WHERE session_id=?1 LIMIT 1", params![session_id], |r| r.get(0))
            .optional()
            .map_err(db)?;
        Ok(found.is_some())
    }
    /// Returns the ID of the most recent `user` message in `session_id`, if any.
    pub fn last_user_message_id(&self, session_id: &str) -> Result<Option<String>> {
        #[cfg(test)]
        self.count_query();
        self.conn
            .lock()
            .unwrap()
            .query_row(
                "SELECT id FROM messages WHERE session_id=?1 AND json_extract(json, '$.role') = 'user' ORDER BY seq DESC LIMIT 1",
                params![session_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(db)
    }
    /// Stored messages of a session with `seq > after_seq`, together with their sequence numbers.
    pub fn messages_with_seq(&self, session_id: &str, after_seq: i64) -> Result<Vec<(i64, ChatMessage)>> {
        let c = self.conn.lock().unwrap();
        let mut st = c.prepare("SELECT seq, json FROM messages WHERE session_id=?1 AND seq > ?2 ORDER BY seq").map_err(db)?;
        let rows = st.query_map(params![session_id, after_seq], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))).map_err(db)?;
        let mut out = Vec::new();
        for r in rows {
            let (seq, json) = r.map_err(db)?;
            out.push((seq, serde_json::from_str(&json)?));
        }
        Ok(out)
    }
    /// Highest `seq` currently stored in `messages` for `session_id` (`0` if empty).
    pub fn max_message_seq(&self, session_id: &str) -> Result<i64> {
        self.conn
            .lock()
            .unwrap()
            .query_row("SELECT COALESCE(MAX(seq), 0) FROM messages WHERE session_id=?1", params![session_id], |r| r.get(0))
            .map_err(db)
    }
    /// Latest compaction checkpoint for `session_id`, if any.
    pub fn compaction_checkpoint(&self, session_id: &str) -> Result<Option<CompactionCheckpoint>> {
        self.conn
            .lock()
            .unwrap()
            .query_row(
                "SELECT session_id, up_to_seq, summary, created_at FROM compaction_checkpoints WHERE session_id=?1",
                params![session_id],
                |r| Ok(CompactionCheckpoint { session_id: r.get(0)?, up_to_seq: r.get(1)?, summary: r.get(2)?, created_at: r.get(3)? }),
            )
            .optional()
            .map_err(db)
    }
    /// Persists or advances the compaction checkpoint for `session_id`.
    pub fn upsert_compaction_checkpoint(&self, session_id: &str, up_to_seq: i64, summary: &str) -> Result<()> {
        self.conn
            .lock()
            .unwrap()
            .execute(
                "INSERT INTO compaction_checkpoints(session_id, up_to_seq, summary, created_at) VALUES(?1, ?2, ?3, ?4)
                 ON CONFLICT(session_id) DO UPDATE SET
                     up_to_seq=excluded.up_to_seq,
                     summary=excluded.summary,
                     created_at=excluded.created_at
                 WHERE excluded.up_to_seq >= compaction_checkpoints.up_to_seq",
                params![session_id, up_to_seq, summary, aiw_core::now_rfc3339()],
            )
            .map_err(db)?;
        Ok(())
    }
    /// Deletes the compaction checkpoint for `session_id` if its `up_to_seq >= from_seq`
    /// so truncated or edited turns never feed stale summaries to subsequent runs.
    pub fn invalidate_compaction_checkpoint_from(&self, session_id: &str, from_seq: i64) -> Result<()> {
        self.conn
            .lock()
            .unwrap()
            .execute("DELETE FROM compaction_checkpoints WHERE session_id=?1 AND up_to_seq >= ?2", params![session_id, from_seq])
            .map_err(db)?;
        Ok(())
    }
    /// Saves a turn tail snapshot for `(session_id, anchor_message_id)` if an identical snapshot does not already exist.
    pub fn save_turn_version(&self, session_id: &str, anchor_message_id: &str, messages: &[ChatMessage]) -> Result<TurnVersionRow> {
        let mut c = self.conn.lock().unwrap();
        let tx = c.transaction().map_err(db)?;
        let row = insert_turn_version(&tx, session_id, anchor_message_id, messages)?;
        tx.commit().map_err(db)?;
        Ok(row)
    }

    /// Writes the outcome of a chosen or merged comparison in one transaction: the archived replies, the reply that
    /// joins the history, the state of the group and of the chat. The chat, the group and the compare message are
    /// checked again inside it, so that a chat split, edited or deleted meanwhile is left exactly as it was.
    /// Returns the compare message as stored.
    pub fn resolve_compare(&self, r: &CompareResolution<'_>) -> Result<ChatMessage> {
        let mut c = self.conn.lock().unwrap();
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(db)?;
        let session: Option<i64> =
            tx.query_row("SELECT 1 FROM sessions WHERE id=?1", params![r.session_id], |row| row.get(0)).optional().map_err(db)?;
        if session.is_none() {
            return Err(Error::NotFound(format!("sessione {} non trovata", r.session_id)));
        }
        let group: Option<String> = tx
            .query_row("SELECT status FROM compare_groups WHERE id=?1 AND session_id=?2", params![r.group_id, r.session_id], |row| {
                row.get(0)
            })
            .optional()
            .map_err(db)?;
        match group.as_deref() {
            None => return Err(Error::NotFound(format!("confronto {} non trovato", r.group_id))),
            Some("selected" | "merged") => return Err(Error::Conflict("questo confronto è già stato risolto".into())),
            Some(_) => {}
        }
        let anchor: Option<String> = tx
            .query_row("SELECT json FROM messages WHERE session_id=?1 AND id=?2", params![r.session_id, r.anchor_message_id], |row| {
                row.get(0)
            })
            .optional()
            .map_err(db)?;
        let anchor: ChatMessage = match anchor {
            Some(json) => serde_json::from_str(&json)?,
            None => return Err(Error::Conflict(COMPARE_ANCHOR_GONE.into())),
        };
        let (last_id, last_seq): (String, i64) = tx
            .query_row("SELECT id, seq FROM messages WHERE session_id=?1 ORDER BY seq DESC LIMIT 1", params![r.session_id], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .map_err(db)?;
        if last_id != r.anchor_message_id {
            return Err(Error::Conflict(COMPARE_ANCHOR_ANSWERED.into()));
        }
        for archived in r.archived {
            insert_turn_version(&tx, r.session_id, r.anchor_message_id, &[anchor.clone(), archived.clone()])?;
        }
        let mut next_seq = last_seq + 1;
        for audit_msg in r.audit_messages {
            tx.execute(
                "INSERT INTO messages(id,session_id,seq,json) VALUES(?1,?2,?3,?4)",
                params![audit_msg.id, r.session_id, next_seq, serde_json::to_string(audit_msg)?],
            )
            .map_err(db)?;
            next_seq += 1;
        }
        tx.execute(
            "INSERT INTO messages(id,session_id,seq,json) VALUES(?1,?2,?3,?4)",
            params![r.reply.id, r.session_id, next_seq, serde_json::to_string(r.reply)?],
        )
        .map_err(db)?;
        tx.execute(
            "UPDATE compare_groups
             SET status=?1, selected_candidate_id=COALESCE(?2, selected_candidate_id), merged_message_id=COALESCE(?3, merged_message_id), resolved_at=?4
             WHERE id=?5",
            params![r.status, r.selected_candidate_id, r.merged_message_id, r.resolved_at, r.group_id],
        )
        .map_err(db)?;
        tx.execute("UPDATE sessions SET last_status='succeeded', updated_at=?2 WHERE id=?1", params![r.session_id, r.resolved_at])
            .map_err(db)?;
        tx.commit().map_err(db)?;
        Ok(anchor)
    }

    /// Lists persisted turn versions for `(session_id, anchor_message_id)` ordered by `version_index ASC`.
    pub fn turn_versions(&self, session_id: &str, anchor_message_id: &str) -> Result<Vec<TurnVersionRow>> {
        #[cfg(test)]
        self.count_query();
        let c = self.conn.lock().unwrap();
        let mut st = c
            .prepare(
                "SELECT id, session_id, anchor_message_id, version_index, created_at, messages_json, content_hash
                 FROM turn_versions
                 WHERE session_id=?1 AND anchor_message_id=?2
                 ORDER BY version_index ASC",
            )
            .map_err(db)?;
        let rows = st
            .query_map(params![session_id, anchor_message_id], |r| {
                Ok(TurnVersionRow {
                    id: r.get(0)?,
                    session_id: r.get(1)?,
                    anchor_message_id: r.get(2)?,
                    version_index: r.get(3)?,
                    created_at: r.get(4)?,
                    messages_json: r.get(5)?,
                    content_hash: r.get(6)?,
                })
            })
            .map_err(db)?;
        rows.collect::<std::result::Result<Vec<_>, _>>().map_err(db)
    }
    /// Lists compact metadata for all persisted turn versions in `session_id`,
    /// ordered by `(anchor_message_id ASC, version_index ASC)` without reading `messages_json`.
    pub fn session_turn_version_metas(&self, session_id: &str) -> Result<Vec<TurnVersionMeta>> {
        #[cfg(test)]
        self.count_query();
        let c = self.conn.lock().unwrap();
        let mut st = c
            .prepare(
                "SELECT id, anchor_message_id, version_index, created_at, content_hash
                 FROM turn_versions
                 WHERE session_id=?1
                 ORDER BY anchor_message_id ASC, version_index ASC",
            )
            .map_err(db)?;
        let rows = st
            .query_map(params![session_id], |r| {
                Ok(TurnVersionMeta {
                    id: r.get(0)?,
                    anchor_message_id: r.get(1)?,
                    version_index: r.get(2)?,
                    created_at: r.get(3)?,
                    content_hash: r.get(4)?,
                })
            })
            .map_err(db)?;
        rows.collect::<std::result::Result<Vec<_>, _>>().map_err(db)
    }
    /// Lists compact metadata for persisted turn versions of `(session_id, anchor_message_id)`,
    /// ordered by `version_index ASC` without reading `messages_json`.
    pub fn turn_version_metas(&self, session_id: &str, anchor_message_id: &str) -> Result<Vec<TurnVersionMeta>> {
        #[cfg(test)]
        self.count_query();
        let c = self.conn.lock().unwrap();
        let mut st = c
            .prepare(
                "SELECT id, anchor_message_id, version_index, created_at, content_hash
                 FROM turn_versions
                 WHERE session_id=?1 AND anchor_message_id=?2
                 ORDER BY version_index ASC",
            )
            .map_err(db)?;
        let rows = st
            .query_map(params![session_id, anchor_message_id], |r| {
                Ok(TurnVersionMeta {
                    id: r.get(0)?,
                    anchor_message_id: r.get(1)?,
                    version_index: r.get(2)?,
                    created_at: r.get(3)?,
                    content_hash: r.get(4)?,
                })
            })
            .map_err(db)?;
        rows.collect::<std::result::Result<Vec<_>, _>>().map_err(db)
    }
    /// Looks up a specific persisted turn version by id (including `messages_json` for restoration).
    pub fn turn_version(&self, session_id: &str, anchor_message_id: &str, version_id: &str) -> Result<Option<TurnVersionRow>> {
        #[cfg(test)]
        self.count_query();
        self.conn
            .lock()
            .unwrap()
            .query_row(
                "SELECT id, session_id, anchor_message_id, version_index, created_at, messages_json, content_hash
                 FROM turn_versions
                 WHERE session_id=?1 AND anchor_message_id=?2 AND id=?3",
                params![session_id, anchor_message_id, version_id],
                |r| {
                    Ok(TurnVersionRow {
                        id: r.get(0)?,
                        session_id: r.get(1)?,
                        anchor_message_id: r.get(2)?,
                        version_index: r.get(3)?,
                        created_at: r.get(4)?,
                        messages_json: r.get(5)?,
                        content_hash: r.get(6)?,
                    })
                },
            )
            .optional()
            .map_err(db)
    }
    /// Distinct anchor message IDs in `session_id` that have at least one saved turn version.
    pub fn session_turn_version_anchors(&self, session_id: &str) -> Result<Vec<String>> {
        #[cfg(test)]
        self.count_query();
        let c = self.conn.lock().unwrap();
        let mut st = c.prepare("SELECT DISTINCT anchor_message_id FROM turn_versions WHERE session_id=?1").map_err(db)?;
        let rows = st.query_map(params![session_id], |r| r.get::<_, String>(0)).map_err(db)?;
        rows.collect::<std::result::Result<Vec<_>, _>>().map_err(db)
    }

    // ---------------- compare groups & candidates
    pub fn insert_compare_group(&self, group: &aiw_core::api::CompareGroup) -> Result<()> {
        let mut c = self.conn.lock().unwrap();
        let tx = c.transaction().map_err(db)?;
        tx.execute(
            "INSERT INTO compare_groups(id, session_id, anchor_message_id, status, selected_candidate_id, merged_message_id, created_at, resolved_at)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                &group.id,
                &group.session_id,
                &group.anchor_message_id,
                &group.status,
                &group.selected_candidate_id,
                &group.merged_message_id,
                &group.created_at,
                &group.resolved_at
            ],
        )
        .map_err(db)?;
        for cand in &group.candidates {
            let stats_json = cand.stats.as_ref().map(serde_json::to_string).transpose()?;
            tx.execute(
                "INSERT INTO compare_candidates(id, group_id, session_id, slot_index, profile_id, profile_name, model, runtime_id, routing, run_id, status, content, reasoning, stats_json, error_text, created_at, finished_at)
                 VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
                params![
                    &cand.id,
                    &cand.group_id,
                    &group.session_id,
                    cand.slot_index as i64,
                    &cand.profile_id,
                    &cand.profile_name,
                    &cand.model,
                    &cand.runtime_id,
                    &cand.routing,
                    &cand.run_id,
                    &cand.status,
                    &cand.content,
                    &cand.reasoning,
                    &stats_json,
                    &cand.error,
                    &cand.created_at,
                    &cand.finished_at
                ],
            )
            .map_err(db)?;
        }
        tx.commit().map_err(db)
    }

    pub fn update_compare_candidate(&self, cand: &aiw_core::api::CompareCandidate) -> Result<()> {
        let stats_json = cand.stats.as_ref().map(serde_json::to_string).transpose()?;
        self.conn
            .lock()
            .unwrap()
            .execute(
                "UPDATE compare_candidates
                 SET status=?1, content=?2, reasoning=?3, stats_json=?4, error_text=?5, finished_at=?6
                 WHERE id=?7",
                params![&cand.status, &cand.content, &cand.reasoning, &stats_json, &cand.error, &cand.finished_at, &cand.id],
            )
            .map_err(db)?;
        Ok(())
    }

    /// Ends a comparison whose models have all stopped: the group and the outcome shown on the chat, together.
    /// A group the user has chosen or merged meanwhile is not `running` any more, and then neither is touched.
    pub fn finish_compare_group(
        &self,
        session_id: &str,
        group_id: &str,
        group_status: &str,
        chat_status: &str,
        updated_at: &str,
    ) -> Result<()> {
        let mut c = self.conn.lock().unwrap();
        let tx = c.transaction().map_err(db)?;
        let ended = tx
            .execute("UPDATE compare_groups SET status=?2 WHERE id=?1 AND status='running'", params![group_id, group_status])
            .map_err(db)?;
        if ended > 0 {
            tx.execute("UPDATE sessions SET last_status=?2, updated_at=?3 WHERE id=?1", params![session_id, chat_status, updated_at])
                .map_err(db)?;
        }
        tx.commit().map_err(db)
    }

    fn load_compare_candidates(c: &Connection, group_id: &str) -> Result<Vec<aiw_core::api::CompareCandidate>> {
        let mut st = c
            .prepare(
                "SELECT id, group_id, slot_index, profile_id, profile_name, model, runtime_id, routing, run_id, status, content, reasoning, stats_json, error_text, created_at, finished_at
                 FROM compare_candidates
                 WHERE group_id=?1
                 ORDER BY slot_index ASC",
            )
            .map_err(db)?;
        let rows = st
            .query_map(params![group_id], |r| {
                let stats_raw: Option<String> = r.get(12)?;
                let stats = stats_raw.and_then(|s| serde_json::from_str(&s).ok());
                Ok(aiw_core::api::CompareCandidate {
                    id: r.get(0)?,
                    group_id: r.get(1)?,
                    slot_index: r.get::<_, i64>(2)?.max(0) as usize,
                    profile_id: r.get(3)?,
                    profile_name: r.get(4)?,
                    model: r.get(5)?,
                    runtime_id: r.get(6)?,
                    routing: r.get(7)?,
                    run_id: r.get(8)?,
                    status: r.get(9)?,
                    content: r.get(10)?,
                    reasoning: r.get(11)?,
                    stats,
                    error: r.get(13)?,
                    created_at: r.get(14)?,
                    finished_at: r.get(15)?,
                })
            })
            .map_err(db)?;
        rows.collect::<std::result::Result<Vec<_>, _>>().map_err(db)
    }

    pub fn compare_groups(&self, session_id: &str) -> Result<Vec<aiw_core::api::CompareGroup>> {
        let c = self.conn.lock().unwrap();
        let mut st = c
            .prepare(
                "SELECT id, session_id, anchor_message_id, status, selected_candidate_id, merged_message_id, created_at, resolved_at
                 FROM compare_groups
                 WHERE session_id=?1
                 ORDER BY created_at ASC",
            )
            .map_err(db)?;
        let mut groups: Vec<aiw_core::api::CompareGroup> = st
            .query_map(params![session_id], |r| {
                Ok(aiw_core::api::CompareGroup {
                    id: r.get(0)?,
                    session_id: r.get(1)?,
                    anchor_message_id: r.get(2)?,
                    status: r.get(3)?,
                    selected_candidate_id: r.get(4)?,
                    merged_message_id: r.get(5)?,
                    created_at: r.get(6)?,
                    resolved_at: r.get(7)?,
                    candidates: Vec::new(),
                })
            })
            .map_err(db)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(db)?;
        for g in &mut groups {
            g.candidates = Self::load_compare_candidates(&c, &g.id)?;
        }
        Ok(groups)
    }

    pub fn compare_group(&self, session_id: &str, group_id: &str) -> Result<aiw_core::api::CompareGroup> {
        let c = self.conn.lock().unwrap();
        let mut group: aiw_core::api::CompareGroup = c
            .query_row(
                "SELECT id, session_id, anchor_message_id, status, selected_candidate_id, merged_message_id, created_at, resolved_at
                 FROM compare_groups
                 WHERE session_id=?1 AND id=?2",
                params![session_id, group_id],
                |r| {
                    Ok(aiw_core::api::CompareGroup {
                        id: r.get(0)?,
                        session_id: r.get(1)?,
                        anchor_message_id: r.get(2)?,
                        status: r.get(3)?,
                        selected_candidate_id: r.get(4)?,
                        merged_message_id: r.get(5)?,
                        created_at: r.get(6)?,
                        resolved_at: r.get(7)?,
                        candidates: Vec::new(),
                    })
                },
            )
            .optional()
            .map_err(db)?
            .ok_or_else(|| Error::NotFound(format!("confronto {group_id} non trovato")))?;
        group.candidates = Self::load_compare_candidates(&c, &group.id)?;
        Ok(group)
    }

    // ---------------- feedback
    /// Sets the rating of a message; a second call for the same message replaces the first
    /// (the row keeps its id).
    pub fn upsert_feedback(&self, f: &Feedback) -> Result<Feedback> {
        let c = self.conn.lock().unwrap();
        c.execute(
            "INSERT INTO feedback(id,session_id,message_id,run_id,rating,note,created_at) VALUES(?1,?2,?3,?4,?5,?6,?7)
             ON CONFLICT(session_id,message_id) DO UPDATE SET run_id=excluded.run_id, rating=excluded.rating, note=excluded.note, created_at=excluded.created_at",
            params![f.id, f.session_id, f.message_id, f.run_id, f.rating, f.note, f.created_at],
        )
        .map_err(db)?;
        c.query_row(
            "SELECT id,session_id,message_id,run_id,rating,note,created_at FROM feedback WHERE session_id=?1 AND message_id=?2",
            params![f.session_id, f.message_id],
            feedback_row,
        )
        .map_err(db)
    }
    pub fn delete_feedback(&self, session_id: &str, message_id: &str) -> Result<bool> {
        let n = self
            .conn
            .lock()
            .unwrap()
            .execute("DELETE FROM feedback WHERE session_id=?1 AND message_id=?2", params![session_id, message_id])
            .map_err(db)?;
        Ok(n > 0)
    }
    /// The ratings of a session, in the order they were given.
    pub fn session_feedback(&self, session_id: &str) -> Result<Vec<Feedback>> {
        let c = self.conn.lock().unwrap();
        let mut st = c
            .prepare("SELECT id,session_id,message_id,run_id,rating,note,created_at FROM feedback WHERE session_id=?1 ORDER BY created_at, rowid")
            .map_err(db)?;
        let rows = st.query_map(params![session_id], feedback_row).map_err(db)?;
        rows.collect::<std::result::Result<Vec<_>, _>>().map_err(db)
    }

    // ---------------- runs & events
    pub fn start_run(&self, id: &str, session_id: Option<&str>) -> Result<()> {
        self.conn
            .lock()
            .unwrap()
            .execute(
                "INSERT OR REPLACE INTO runs(id,session_id,status,started_at) VALUES(?1,?2,'running',?3)",
                params![id, session_id, aiw_core::now_rfc3339()],
            )
            .map_err(db)?;
        Ok(())
    }
    pub fn finish_run(&self, id: &str, status: &str) -> Result<()> {
        self.conn
            .lock()
            .unwrap()
            .execute("UPDATE runs SET status=?2, finished_at=?3 WHERE id=?1", params![id, status, aiw_core::now_rfc3339()])
            .map_err(db)?;
        Ok(())
    }
    /// Ids of the runs of a session, newest first.
    pub fn session_run_ids(&self, session_id: &str) -> Result<Vec<String>> {
        let c = self.conn.lock().unwrap();
        let mut st = c.prepare("SELECT id FROM runs WHERE session_id=?1 ORDER BY started_at DESC").map_err(db)?;
        let rows = st.query_map(params![session_id], |r| r.get::<_, String>(0)).map_err(db)?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }
    /// Runs still marked `running` when the process starts were interrupted by a crash or a kill:
    /// mark them failed (and the sessions that were running them), so nothing waits forever.
    /// A comparison of models ends the same way; the answers it already had stay there to be chosen.
    pub fn fail_interrupted_runs(&self) -> Result<usize> {
        let c = self.conn.lock().unwrap();
        let now = aiw_core::now_rfc3339();
        c.execute("UPDATE compare_candidates SET status='failed', finished_at=?1 WHERE status IN ('running','queued')", params![now])
            .map_err(db)?;
        c.execute("UPDATE compare_groups SET status='completed' WHERE status='running'", []).map_err(db)?;
        let n = c.execute("UPDATE runs SET status='failed', finished_at=?1 WHERE status='running'", params![now]).map_err(db)?;
        Ok(n)
    }
    /// The top-level runs of a session, oldest first.
    pub fn session_runs(&self, session_id: &str) -> Result<Vec<RunRow>> {
        let c = self.conn.lock().unwrap();
        let mut st =
            c.prepare("SELECT id,status,started_at,finished_at FROM runs WHERE session_id=?1 ORDER BY started_at, rowid").map_err(db)?;
        let rows = st
            .query_map(params![session_id], |r| {
                Ok(RunRow { id: r.get(0)?, status: r.get(1)?, started_at: r.get(2)?, finished_at: r.get(3)? })
            })
            .map_err(db)?;
        rows.collect::<std::result::Result<Vec<_>, _>>().map_err(db)
    }
    pub fn save_events(&self, run_id: &str, evs: &[SeqEvent]) -> Result<()> {
        let mut c = self.conn.lock().unwrap();
        let tx = c.transaction().map_err(db)?;
        let mut image_seqs: Vec<i64> = Vec::new();
        for e in evs {
            tx.execute(
                "INSERT OR REPLACE INTO events(run_id,seq,json) VALUES(?1,?2,?3)",
                params![run_id, e.seq as i64, serde_json::to_string(&e.event)?],
            )
            .map_err(db)?;
            if matches!(
                &e.event.event,
                aiw_core::events::AgEvent::Custom { name, .. } if name == aiw_agent::runner::IMAGE_EVENT
            ) {
                image_seqs.push(e.seq as i64);
            }
        }
        if !image_seqs.is_empty() {
            let session_id: Option<String> = tx
                .query_row("SELECT r.session_id FROM runs r JOIN sessions s ON s.id = r.session_id WHERE r.id = ?1", params![run_id], |r| {
                    r.get(0)
                })
                .optional()
                .map_err(db)?;
            if let Some(session_id) = session_id {
                let mut st = tx
                    .prepare_cached("INSERT OR REPLACE INTO session_image_events(session_id, run_id, seq) VALUES(?1, ?2, ?3)")
                    .map_err(db)?;
                for seq in image_seqs {
                    st.execute(params![&session_id, run_id, seq]).map_err(db)?;
                }
            }
        }
        tx.commit().map_err(db)
    }
    /// Persisted `aiw.image` event payloads of a session, newest first (`(run_id, json)`).
    pub fn session_image_events(&self, session_id: &str) -> Result<Vec<(String, String)>> {
        let c = self.conn.lock().unwrap();
        let mut st = c
            .prepare(
                "SELECT si.run_id, e.json
                 FROM session_image_events si
                 JOIN runs r ON r.id = si.run_id
                 JOIN events e ON e.run_id = si.run_id AND e.seq = si.seq
                 WHERE si.session_id = ?1
                 ORDER BY r.started_at DESC, r.rowid DESC, si.seq DESC",
            )
            .map_err(db)?;
        let rows = st.query_map(params![session_id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).map_err(db)?;
        rows.collect::<std::result::Result<Vec<_>, _>>().map_err(db)
    }
    pub fn events(&self, run_id: &str) -> Result<Vec<SeqEvent>> {
        let c = self.conn.lock().unwrap();
        let mut st = c.prepare("SELECT seq,json FROM events WHERE run_id=?1 ORDER BY seq").map_err(db)?;
        let rows = st.query_map(params![run_id], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))).map_err(db)?;
        let mut out = Vec::new();
        for r in rows {
            let (seq, json) = r.map_err(db)?;
            out.push(SeqEvent { seq: seq as u64, event: serde_json::from_str(&json)? });
        }
        Ok(out)
    }
    pub fn events_from(&self, run_id: &str, from_seq: u64) -> Result<Vec<SeqEvent>> {
        let Ok(from) = i64::try_from(from_seq) else {
            return Ok(Vec::new());
        };
        let c = self.conn.lock().unwrap();
        let mut st = c.prepare("SELECT seq,json FROM events WHERE run_id=?1 AND seq>=?2 ORDER BY seq").map_err(db)?;
        let rows = st.query_map(params![run_id, from], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))).map_err(db)?;
        let mut out = Vec::new();
        for r in rows {
            let (seq, json) = r.map_err(db)?;
            out.push(SeqEvent { seq: seq as u64, event: serde_json::from_str(&json)? });
        }
        Ok(out)
    }

    // ---------------- audit & workflow runs
    pub fn add_audit(&self, e: &AuditEntry) -> Result<()> {
        self.conn
            .lock()
            .unwrap()
            .execute("INSERT OR REPLACE INTO audit(id,ts,json) VALUES(?1,?2,?3)", params![e.id, e.ts, serde_json::to_string(e)?])
            .map_err(db)?;
        Ok(())
    }
    pub fn audit(&self, limit: usize) -> Result<Vec<AuditEntry>> {
        let c = self.conn.lock().unwrap();
        let mut st = c.prepare("SELECT json FROM audit ORDER BY ts DESC, rowid DESC LIMIT ?1").map_err(db)?;
        let rows = st.query_map(params![limit as i64], |r| r.get::<_, String>(0)).map_err(db)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(serde_json::from_str(&r.map_err(db)?)?);
        }
        Ok(out)
    }
    /// The audit entries of one run, oldest first.
    pub fn audit_for_run(&self, run_id: &str) -> Result<Vec<AuditEntry>> {
        #[cfg(test)]
        self.count_query();
        let c = self.conn.lock().unwrap();
        let mut st = c.prepare("SELECT json FROM audit WHERE json_extract(json, '$.run_id')=?1 ORDER BY ts, rowid").map_err(db)?;
        let rows = st.query_map(params![run_id], |r| r.get::<_, String>(0)).map_err(db)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(serde_json::from_str(&r.map_err(db)?)?);
        }
        Ok(out)
    }
    /// The audit entries for all runs of a session in one query, ordered by run start then audit timestamp.
    pub fn audit_for_session_runs(&self, session_id: &str) -> Result<Vec<AuditEntry>> {
        #[cfg(test)]
        self.count_query();
        let c = self.conn.lock().unwrap();
        let mut st = c
            .prepare(
                "SELECT a.json
                 FROM runs r
                 JOIN audit a ON json_extract(a.json, '$.run_id') = +r.id
                 WHERE r.session_id = ?1
                 ORDER BY r.started_at, r.rowid, a.ts, a.rowid",
            )
            .map_err(db)?;
        let rows = st.query_map(params![session_id], |r| r.get::<_, String>(0)).map_err(db)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(serde_json::from_str(&r.map_err(db)?)?);
        }
        Ok(out)
    }
    // ---------------- evaluation reports
    pub fn save_eval_report<T: Serialize>(&self, id: &str, suite_id: &str, started_at: &str, report: &T) -> Result<()> {
        self.conn
            .lock()
            .unwrap()
            .execute(
                "INSERT OR REPLACE INTO eval_runs(id,suite_id,started_at,json) VALUES(?1,?2,?3,?4)",
                params![id, suite_id, started_at, serde_json::to_string(report)?],
            )
            .map_err(db)?;
        Ok(())
    }
    pub fn eval_report<T: DeserializeOwned>(&self, id: &str) -> Result<Option<T>> {
        let s: Option<String> = self
            .conn
            .lock()
            .unwrap()
            .query_row("SELECT json FROM eval_runs WHERE id=?1", params![id], |r| r.get(0))
            .optional()
            .map_err(db)?;
        s.map(|s| serde_json::from_str(&s).map_err(Error::from)).transpose()
    }
    /// The most recent reports first.
    pub fn eval_reports<T: DeserializeOwned>(&self, limit: usize) -> Result<Vec<T>> {
        let c = self.conn.lock().unwrap();
        let mut st = c.prepare("SELECT json FROM eval_runs ORDER BY started_at DESC, rowid DESC LIMIT ?1").map_err(db)?;
        let rows = st.query_map(params![limit as i64], |r| r.get::<_, String>(0)).map_err(db)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(serde_json::from_str(&r.map_err(db)?)?);
        }
        Ok(out)
    }
    // ---------------- bandit router
    /// Sets the reward of `key` (a thumb, an evaluation attempt) for a profile of an agent; the same key
    /// again replaces it, so a changed thumb is counted once.
    pub fn set_profile_reward(&self, agent_id: &str, profile_id: &str, key: &str, reward: f64) -> Result<()> {
        self.conn
            .lock()
            .unwrap()
            .execute(
                "INSERT OR REPLACE INTO profile_rewards(agent_id,key,profile_id,reward,created_at) VALUES(?1,?2,?3,?4,?5)",
                params![agent_id, key, profile_id, reward, aiw_core::now_rfc3339()],
            )
            .map_err(db)?;
        Ok(())
    }
    /// Removes the reward of `key` (a thumb taken back).
    pub fn delete_profile_reward(&self, key: &str) -> Result<()> {
        self.conn.lock().unwrap().execute("DELETE FROM profile_rewards WHERE key=?1", params![key]).map_err(db)?;
        Ok(())
    }
    /// `(profile, n, reward_sum)` of an agent.
    pub fn profile_rewards(&self, agent_id: &str) -> Result<Vec<(String, u64, f64)>> {
        let c = self.conn.lock().unwrap();
        let mut st =
            c.prepare("SELECT profile_id, COUNT(*), SUM(reward) FROM profile_rewards WHERE agent_id=?1 GROUP BY profile_id").map_err(db)?;
        let rows = st
            .query_map(params![agent_id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? as u64, r.get::<_, f64>(2)?)))
            .map_err(db)?;
        rows.map(|r| r.map_err(db)).collect()
    }
    pub fn reset_profile_rewards(&self, agent_id: &str) -> Result<()> {
        self.conn.lock().unwrap().execute("DELETE FROM profile_rewards WHERE agent_id=?1", params![agent_id]).map_err(db)?;
        Ok(())
    }

    // ---------------- fine-tuning jobs
    /// Inserts or replaces a job; `kind` is the method (`sft`, `dpo`, `grpo`).
    pub fn save_train_job<T: Serialize>(&self, id: &str, kind: &str, trainer: &str, status: &str, created_at: &str, job: &T) -> Result<()> {
        self.conn
            .lock()
            .unwrap()
            .execute(
                "INSERT OR REPLACE INTO train_jobs(id,kind,trainer,status,created_at,json) VALUES(?1,?2,?3,?4,?5,?6)",
                params![id, kind, trainer, status, created_at, serde_json::to_string(job)?],
            )
            .map_err(db)?;
        Ok(())
    }
    pub fn train_job<T: DeserializeOwned>(&self, id: &str) -> Result<Option<T>> {
        let s: Option<String> = self
            .conn
            .lock()
            .unwrap()
            .query_row("SELECT json FROM train_jobs WHERE id=?1", params![id], |r| r.get(0))
            .optional()
            .map_err(db)?;
        s.map(|s| serde_json::from_str(&s).map_err(Error::from)).transpose()
    }
    /// The most recent jobs first.
    pub fn train_jobs<T: DeserializeOwned>(&self, limit: usize) -> Result<Vec<T>> {
        let c = self.conn.lock().unwrap();
        let mut st = c.prepare("SELECT json FROM train_jobs ORDER BY created_at DESC, rowid DESC LIMIT ?1").map_err(db)?;
        let rows = st.query_map(params![limit as i64], |r| r.get::<_, String>(0)).map_err(db)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(serde_json::from_str(&r.map_err(db)?)?);
        }
        Ok(out)
    }

    pub fn save_workflow_run(&self, r: &WorkflowRun) -> Result<()> {
        self.conn
            .lock()
            .unwrap()
            .execute(
                "INSERT OR REPLACE INTO workflow_runs(id,workflow_id,started_at,json) VALUES(?1,?2,?3,?4)",
                params![r.id, r.workflow_id, r.started_at, serde_json::to_string(r)?],
            )
            .map_err(db)?;
        Ok(())
    }
    pub fn workflow_run(&self, id: &str) -> Result<Option<WorkflowRun>> {
        let s: Option<String> = self
            .conn
            .lock()
            .unwrap()
            .query_row("SELECT json FROM workflow_runs WHERE id=?1", params![id], |r| r.get(0))
            .optional()
            .map_err(db)?;
        Ok(s.map(|j| serde_json::from_str(&j)).transpose()?)
    }
    /// The resumable state of a workflow run that has not finished.
    pub fn save_workflow_state(&self, st: &WorkflowState) -> Result<()> {
        self.conn
            .lock()
            .unwrap()
            .execute("INSERT OR REPLACE INTO workflow_state(run_id,json) VALUES(?1,?2)", params![st.run.id, serde_json::to_string(st)?])
            .map_err(db)?;
        Ok(())
    }
    pub fn clear_workflow_state(&self, run_id: &str) -> Result<()> {
        self.conn.lock().unwrap().execute("DELETE FROM workflow_state WHERE run_id=?1", params![run_id]).map_err(db)?;
        Ok(())
    }
    pub fn workflow_state(&self, run_id: &str) -> Result<Option<WorkflowState>> {
        let s: Option<String> = self
            .conn
            .lock()
            .unwrap()
            .query_row("SELECT json FROM workflow_state WHERE run_id=?1", params![run_id], |r| r.get(0))
            .optional()
            .map_err(db)?;
        Ok(s.map(|j| serde_json::from_str(&j)).transpose()?)
    }
    /// States that cannot be read (a format from another version) are skipped.
    pub fn workflow_states(&self) -> Result<Vec<WorkflowState>> {
        let c = self.conn.lock().unwrap();
        let mut st = c.prepare("SELECT json FROM workflow_state").map_err(db)?;
        let rows = st.query_map([], |r| r.get::<_, String>(0)).map_err(db)?;
        let mut out = Vec::new();
        for r in rows {
            if let Ok(s) = serde_json::from_str(&r.map_err(db)?) {
                out.push(s);
            }
        }
        Ok(out)
    }
    pub fn workflow_runs(&self, limit: usize) -> Result<Vec<WorkflowRun>> {
        let c = self.conn.lock().unwrap();
        let mut st = c.prepare("SELECT json FROM workflow_runs ORDER BY started_at DESC LIMIT ?1").map_err(db)?;
        let rows = st.query_map(params![limit as i64], |r| r.get::<_, String>(0)).map_err(db)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(serde_json::from_str(&r.map_err(db)?)?);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aiw_core::events::{AgEvent, TimedEvent};

    #[test]
    fn retention_of_stored_responses_reads_only_the_index() {
        let s = Store::in_memory().unwrap();
        let doc = serde_json::json!({"id": "r", "owner": "tok_a", "created_at": 7, "text": "è"});
        s.put_doc("oai_response", "r", &doc).unwrap();
        s.put_doc("agent", "a", &doc).unwrap();
        let metas = s.oai_response_metas().unwrap();
        assert_eq!(metas.len(), 1);
        let m = &metas[0];
        assert_eq!((m.id.as_str(), m.owner.as_str(), m.created_at, m.bytes), ("r", "tok_a", 7, doc.to_string().len() as u64));
        let c = s.conn.lock().unwrap();
        let plan: String = c.query_row(&format!("EXPLAIN QUERY PLAN {OAI_RESPONSE_METAS}"), [], |r| r.get(3)).unwrap();
        assert!(plan.contains("COVERING INDEX documents_oai_response"), "{plan}");
    }

    #[test]
    fn roundtrips_everything() {
        let s = Store::in_memory().unwrap();
        s.put_doc("agent", "a", &serde_json::json!({"x": 1})).unwrap();
        s.put_doc("agent", "a", &serde_json::json!({"x": 2})).unwrap();
        assert_eq!(s.list_docs::<serde_json::Value>("agent").unwrap(), vec![serde_json::json!({"x": 2})]);
        let ses = Session {
            id: "ses".into(),
            title: "T".into(),
            agent_id: "a".into(),
            created_at: "1".into(),
            updated_at: "1".into(),
            last_status: None,
            kind: "user".into(),
            parent_id: None,
            fork_message_id: None,
            topic: None,
            pinned_at: None,
            archived_at: None,
            topic_suggestion: None,
            worktree: None,
            channel: None,
            profile: None,
            mode: None,
            routing_mode: None,
            ephemeral: false,
            inference_overrides: None,
            system_prompt: None,
        };
        s.upsert_session(&ses).unwrap();
        let m = |id: &str| ChatMessage {
            id: id.into(),
            role: "user".into(),
            content: id.into(),
            reasoning: None,
            tool_calls: None,
            tool_call_id: None,
            name: None,
            attachments: None,
            error_code: None,
            error_params: None,
            created_at: "1".into(),
        };
        s.append_messages("ses", &[m("1"), m("2")]).unwrap();
        s.append_messages("ses", &[m("3")]).unwrap();
        assert_eq!(s.messages("ses").unwrap().iter().map(|m| m.id.clone()).collect::<Vec<_>>(), vec!["1", "2", "3"]);
        s.save_events("r", &[SeqEvent { seq: 0, event: TimedEvent::now(AgEvent::StepStarted { step_name: "x".into() }) }]).unwrap();
        assert_eq!(s.events("r").unwrap().len(), 1);
        s.delete_session("ses").unwrap();
        assert!(s.messages("ses").unwrap().is_empty());
    }

    #[test]
    fn list_docs_map_keys_by_id_and_skips_malformed_json() {
        let s = Store::in_memory().unwrap();
        s.put_doc("session_profile", "ses_1", &"profile_a".to_string()).unwrap();
        s.put_doc("session_profile", "ses_2", &"profile_b".to_string()).unwrap();
        // Inject a malformed JSON row directly to verify graceful skipping.
        s.conn
            .lock()
            .unwrap()
            .execute(
                "INSERT INTO documents(kind, id, json, updated_at) VALUES('session_profile', 'ses_bad', '{not-json', '2026-01-01T00:00:00Z')",
                [],
            )
            .unwrap();
        // Also insert an unrelated kind to ensure kind filtering works.
        s.put_doc("session_mode", "ses_1", &"plan".to_string()).unwrap();

        let map = s.list_docs_map::<String>("session_profile").unwrap();
        assert_eq!(map.len(), 2);
        assert_eq!(map.get("ses_1").map(String::as_str), Some("profile_a"));
        assert_eq!(map.get("ses_2").map(String::as_str), Some("profile_b"));
        assert!(!map.contains_key("ses_bad"));
        assert!(s.list_docs_map::<String>("worktree").unwrap().is_empty());
    }

    #[test]
    fn sort_indexes_avoid_temp_btrees_in_query_plans() {
        let s = Store::in_memory().unwrap();
        let explain = |sql: &str| -> String {
            let c = s.conn.lock().unwrap();
            let mut st = c.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
            let rows = st.query_map([], |r| r.get::<_, String>(3)).unwrap();
            rows.map(|r| r.unwrap()).collect::<Vec<_>>().join(" | ")
        };

        let all_sessions_plan = explain(&format!("SELECT {SESSION_COLUMNS} FROM sessions ORDER BY updated_at DESC"));
        assert!(all_sessions_plan.contains("sessions_updated"), "expected sessions_updated index: {all_sessions_plan}");
        assert!(!all_sessions_plan.contains("USE TEMP B-TREE"), "unexpected temp B-tree: {all_sessions_plan}");

        let run_ids_plan = explain("SELECT id FROM runs WHERE session_id='ses_1' ORDER BY started_at DESC");
        assert!(run_ids_plan.contains("runs_session_started"), "expected runs_session_started index: {run_ids_plan}");
        assert!(!run_ids_plan.contains("USE TEMP B-TREE"), "unexpected temp B-tree: {run_ids_plan}");

        let runs_plan = explain("SELECT id,status,started_at,finished_at FROM runs WHERE session_id='ses_1' ORDER BY started_at, rowid");
        assert!(runs_plan.contains("runs_session_started"), "expected runs_session_started index: {runs_plan}");
        assert!(!runs_plan.contains("USE TEMP B-TREE"), "unexpected temp B-tree: {runs_plan}");

        let audit_plan = explain("SELECT json FROM audit ORDER BY ts DESC, rowid DESC LIMIT 50");
        assert!(audit_plan.contains("audit_ts"), "expected audit_ts index: {audit_plan}");
        assert!(!audit_plan.contains("USE TEMP B-TREE"), "unexpected temp B-tree: {audit_plan}");

        let audit_for_run_plan = explain("SELECT json FROM audit WHERE json_extract(json, '$.run_id')='run_1' ORDER BY ts, rowid");
        assert!(audit_for_run_plan.contains("audit_run_ts"), "expected audit_run_ts index: {audit_for_run_plan}");
        assert!(!audit_for_run_plan.contains("SCAN audit"), "unexpected full scan of audit: {audit_for_run_plan}");
        assert!(!audit_for_run_plan.contains("USE TEMP B-TREE"), "unexpected temp B-tree: {audit_for_run_plan}");

        let audit_for_session_runs_plan = explain(
            "SELECT a.json FROM runs r JOIN audit a ON json_extract(a.json, '$.run_id') = +r.id WHERE r.session_id = 'ses_1' ORDER BY r.started_at, r.rowid, a.ts, a.rowid",
        );
        assert!(
            audit_for_session_runs_plan.contains("runs_session_started"),
            "expected runs_session_started index: {audit_for_session_runs_plan}"
        );
        assert!(audit_for_session_runs_plan.contains("audit_run_ts"), "expected audit_run_ts index: {audit_for_session_runs_plan}");
        assert!(
            !audit_for_session_runs_plan.contains("SCAN audit") && !audit_for_session_runs_plan.contains("SCAN a "),
            "unexpected full scan of audit: {audit_for_session_runs_plan}"
        );
        assert!(!audit_for_session_runs_plan.contains("USE TEMP B-TREE"), "unexpected temp B-tree: {audit_for_session_runs_plan}");
    }

    #[test]
    fn events_from_uses_primary_key_and_skips_earlier_rows() {
        let s = Store::in_memory().unwrap();
        let plan: String = {
            let c = s.conn.lock().unwrap();
            let mut st = c.prepare("EXPLAIN QUERY PLAN SELECT seq,json FROM events WHERE run_id='run_1' AND seq>=10 ORDER BY seq").unwrap();
            let rows = st.query_map([], |r| r.get::<_, String>(3)).unwrap();
            rows.map(|r| r.unwrap()).collect::<Vec<_>>().join(" | ")
        };
        assert!(plan.contains("SEARCH events USING"), "expected indexed search on events: {plan}");
        assert!(plan.contains("run_id=? AND seq>?"), "expected (run_id, seq) range predicate in query plan: {plan}");
        assert!(!plan.contains("SCAN events"), "unexpected full table scan: {plan}");
        assert!(!plan.contains("USE TEMP B-TREE"), "unexpected temp B-tree: {plan}");

        // Insert malformed JSON for seq 0..=2 and valid events for seq 3..=4.
        // If events_from ever scans or parses rows with seq < from_seq, serde_json will fail.
        let valid_ev = |delta: &str| {
            serde_json::to_string(&aiw_core::events::TimedEvent::now(aiw_core::events::AgEvent::TextMessageContent {
                message_id: "m1".into(),
                delta: delta.into(),
            }))
            .unwrap()
        };
        {
            let c = s.conn.lock().unwrap();
            for seq in 0..=2i64 {
                c.execute("INSERT INTO events(run_id,seq,json) VALUES(?1,?2,?3)", params!["run_1", seq, "{corrupt-json"]).unwrap();
            }
            c.execute("INSERT INTO events(run_id,seq,json) VALUES(?1,?2,?3)", params!["run_1", 3i64, valid_ev("a")]).unwrap();
            c.execute("INSERT INTO events(run_id,seq,json) VALUES(?1,?2,?3)", params!["run_1", 4i64, valid_ev("b")]).unwrap();
        }

        // Full read hits the malformed earlier rows, proving the trap works.
        assert!(s.events("run_1").is_err(), "full Store::events should fail on corrupt early rows");

        // Offset read skips seq 0..=2 completely and parses only seq >= 3.
        let tail = s.events_from("run_1", 3).unwrap();
        let seqs: Vec<u64> = tail.iter().map(|e| e.seq).collect();
        assert_eq!(seqs, vec![3, 4]);

        // Past-the-end and u64::MAX offsets return empty without wrapping to negative i64.
        assert!(s.events_from("run_1", 5).unwrap().is_empty());
        assert!(s.events_from("run_1", u64::MAX).unwrap().is_empty());
    }

    #[test]
    fn search_messages_returns_fts5_snippets_counts_and_respects_filters() {
        let s = Store::in_memory().unwrap();
        let mk_msg = |id: &str, role: &str, content: &str| ChatMessage {
            id: id.into(),
            role: role.into(),
            content: content.into(),
            reasoning: None,
            tool_calls: None,
            tool_call_id: None,
            name: None,
            attachments: None,
            created_at: aiw_core::now_rfc3339(),
            error_code: None,
            error_params: None,
        };
        let s1 = Session {
            id: "ses_1".into(),
            title: "Riordino PDF in Downloads".into(),
            agent_id: "operator".into(),
            created_at: "2026-01-01T10:00:00Z".into(),
            updated_at: "2026-01-01T12:00:00Z".into(),
            last_status: Some("succeeded".into()),
            kind: "user".into(),
            parent_id: None,
            fork_message_id: None,
            topic: Some("Documenti".into()),
            pinned_at: None,
            archived_at: None,
            topic_suggestion: None,
            worktree: None,
            channel: None,
            profile: None,
            mode: None,
            routing_mode: None,
            ephemeral: false,
            inference_overrides: None,
            system_prompt: None,
        };
        let mut s_arch = s1.clone();
        s_arch.id = "ses_arch".into();
        s_arch.title = "Archivio casa".into();
        s_arch.archived_at = Some("2026-01-01T11:00:00Z".into());
        let mut s_internal = s1.clone();
        s_internal.id = "ses_int".into();
        s_internal.title = "Proactive check".into();
        s_internal.kind = "internal".into();

        s.upsert_session(&s1).unwrap();
        s.upsert_session(&s_arch).unwrap();
        s.upsert_session(&s_internal).unwrap();

        s.append_messages(
            "ses_1",
            &[
                mk_msg("m1", "user", "Controlla progetto-casa-2026.pdf nei download"),
                mk_msg("m2", "assistant", "Il file progetto-casa-2026.pdf pesa 12.8 MB e usa :: separator"),
            ],
        )
        .unwrap();
        s.append_messages("ses_arch", &[mk_msg("m_a1", "user", "Vecchio progetto-casa archiviato")]).unwrap();
        s.append_messages("ses_int", &[mk_msg("m_i1", "assistant", "progetto-casa interno")]).unwrap();

        // Default excludes archived and internal sessions, returns snippet markers and match_count = 2.
        let hits = s.search_messages("progetto-casa", 10, false, false).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].session_id, "ses_1");
        assert_eq!(hits[0].match_count, 2);
        assert!(hits[0].message_id == "m1" || hits[0].message_id == "m2");
        assert!(hits[0].snippet.contains(SNIPPET_MARK_START), "snippet should contain start marker: {:?}", hits[0].snippet);
        assert!(hits[0].snippet.contains(SNIPPET_MARK_END), "snippet should contain end marker: {:?}", hits[0].snippet);

        // include_archived=true surfaces the archived session while still hiding internal sessions.
        let with_archived = s.search_messages("progetto-casa", 10, true, false).unwrap();
        assert_eq!(with_archived.len(), 2);
        assert!(with_archived.iter().any(|h| h.session_id == "ses_arch"));
        assert!(!with_archived.iter().any(|h| h.session_id == "ses_int"));

        // Punctuation-only query falls back to substring matching with markers.
        let punct = s.search_messages("::", 10, false, false).unwrap();
        assert_eq!(punct.len(), 1);
        assert_eq!(punct[0].session_id, "ses_1");
        assert_eq!(punct[0].message_id, "m2");
        assert!(punct[0].snippet.contains(&format!("{SNIPPET_MARK_START}::{SNIPPET_MARK_END}")));

        // Empty/whitespace query returns empty list.
        assert!(s.search_messages("   ", 10, false, false).unwrap().is_empty());
    }

    #[test]
    fn session_hydration_and_channel_lookup_use_v20_indexes() {
        let s = Store::in_memory().unwrap();
        let explain = |sql: &str| -> String {
            let c = s.conn.lock().unwrap();
            let mut st = c.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
            let rows = st.query_map([], |r| r.get::<_, String>(3)).unwrap();
            rows.map(|r| r.unwrap()).collect::<Vec<_>>().join(" | ")
        };

        let single_doc_plan = explain(
            "SELECT id, kind, json FROM documents WHERE id = 'ses_1' AND kind IN ('worktree', 'session_profile', 'session_mode', 'session_routing_mode', 'session_inference_overrides', 'session_system_prompt', 'session_topic_suggestion')",
        );
        assert!(single_doc_plan.contains("documents_id_kind"), "expected documents_id_kind index: {single_doc_plan}");
        assert!(!single_doc_plan.contains("SCAN documents"), "unexpected full scan of documents: {single_doc_plan}");

        let single_ch_plan = explain(&format!(
            "SELECT {CHANNEL_SESSION_ID_EXPR}, kind, CASE WHEN kind = 'channel_context' THEN 'shared' WHEN json_valid(json) AND json_type(json, '$.kind') = 'text' THEN json_extract(json, '$.kind') ELSE NULL END FROM documents WHERE {CHANNEL_DOC_KINDS_PREDICATE} AND {CHANNEL_SESSION_ID_EXPR} = 'ses_1'"
        ));
        assert!(single_ch_plan.contains("documents_channel_session_id"), "expected documents_channel_session_id index: {single_ch_plan}");
        assert!(!single_ch_plan.contains("SCAN documents"), "unexpected full scan of documents: {single_ch_plan}");

        let multi_ch_plan = explain(&format!(
            "SELECT {CHANNEL_SESSION_ID_EXPR}, kind, CASE WHEN kind = 'channel_context' THEN 'shared' WHEN json_valid(json) AND json_type(json, '$.kind') = 'text' THEN json_extract(json, '$.kind') ELSE NULL END FROM documents WHERE {CHANNEL_DOC_KINDS_PREDICATE} AND {CHANNEL_SESSION_ID_EXPR} IN ('ses_1', 'ses_2')"
        ));
        assert!(
            multi_ch_plan.contains("documents_channel_session_id"),
            "expected documents_channel_session_id index for IN query: {multi_ch_plan}"
        );
        assert!(!multi_ch_plan.contains("SCAN documents"), "unexpected full scan of documents: {multi_ch_plan}");
    }

    #[test]
    fn channel_kinds_for_sessions_tolerates_malformed_and_non_string_json() {
        let s = Store::in_memory().unwrap();
        {
            let c = s.conn.lock().unwrap();
            for (kind, id, raw) in [
                ("channel_conv", "legacy_bad_json", "{not valid json"),
                ("channel_context", "legacy_empty", ""),
                ("channel_conv", "legacy_null", "null"),
                ("channel_conv", "legacy_array", "[1, 2, 3]"),
                ("channel_conv", "legacy_num_sid", r#"{"session_id": 123, "kind": "telegram"}"#),
                ("channel_conv", "legacy_num_kind", r#"{"session_id": "ses_bad_kind", "kind": 123}"#),
                ("channel_conv", "legacy_bool_kind", r#"{"session_id": "ses_bool_kind", "kind": true}"#),
                ("channel_conv", "legacy_shared_bad", r#"{"session_id": "ses_shared", "kind": 99}"#),
            ] {
                c.execute(
                    "INSERT INTO documents(kind, id, json, updated_at) VALUES(?1, ?2, ?3, '2026-01-01T00:00:00Z')",
                    params![kind, id, raw],
                )
                .unwrap();
            }
        }
        s.put_doc("channel_conv", "ch1|ok", &serde_json::json!({"session_id": "ses_ok", "kind": "telegram"})).unwrap();
        s.put_doc("channel_context", "ctx_shared", &serde_json::json!({"id": "ctx_shared", "session_id": "ses_shared"})).unwrap();

        let got = s.channel_kinds_for_sessions(&["ses_ok", "ses_bad_kind", "ses_bool_kind", "ses_shared", "ses_missing"]).unwrap();
        assert_eq!(got.get("ses_ok").map(String::as_str), Some("telegram"));
        assert_eq!(got.get("ses_shared").map(String::as_str), Some("shared"));
        assert!(!got.contains_key("ses_bad_kind"));
        assert!(!got.contains_key("ses_bool_kind"));
        assert!(!got.contains_key("ses_missing"));

        // Even if SQLite falls back to a full scan (NOT INDEXED), the shared expression never errors on malformed JSON.
        let c = s.conn.lock().unwrap();
        let scan_sql = format!(
            "SELECT COUNT(*) FROM documents NOT INDEXED WHERE {CHANNEL_DOC_KINDS_PREDICATE} AND {CHANNEL_SESSION_ID_EXPR} = 'ses_ok'"
        );
        let n: i64 = c.query_row(&scan_sql, [], |r| r.get(0)).unwrap();
        assert_eq!(n, 1);
    }

    #[test]
    fn list_docs_by_ids_and_kinds_chunks_and_skips_malformed_json() {
        let s = Store::in_memory().unwrap();
        s.reset_query_count();
        assert!(s.list_docs_by_ids_and_kinds(&[], &["session_mode"]).unwrap().is_empty());
        assert!(s.list_docs_by_ids_and_kinds(&["ses_1"], &[]).unwrap().is_empty());
        assert_eq!(s.query_count(), 0, "empty inputs must execute zero SQLite queries");

        let ids: Vec<String> = (0..505).map(|i| format!("ses_{i}")).collect();
        s.put_doc("session_mode", "ses_0", &"plan".to_string()).unwrap();
        s.put_doc("session_mode", "ses_504", &"ask".to_string()).unwrap();
        s.put_doc("session_profile", "ses_504", &"default".to_string()).unwrap();
        s.put_doc("session_mode", "ses_other", &"yolo".to_string()).unwrap();
        s.conn
            .lock()
            .unwrap()
            .execute(
                "INSERT INTO documents(kind, id, json, updated_at) VALUES('session_mode', 'ses_1', '{bad-json', '2026-01-01T00:00:00Z')",
                [],
            )
            .unwrap();

        let id_refs: Vec<&str> = ids.iter().map(String::as_str).collect();
        s.reset_query_count();
        let docs = s.list_docs_by_ids_and_kinds(&id_refs, &["session_mode", "session_profile"]).unwrap();
        assert_eq!(s.query_count(), 2, "505 IDs should chunk into 2 queries");
        assert_eq!(docs.len(), 3);
        assert!(docs.iter().any(|(id, kind, v)| id == "ses_0" && kind == "session_mode" && v == "plan"));
        assert!(docs.iter().any(|(id, kind, v)| id == "ses_504" && kind == "session_mode" && v == "ask"));
        assert!(docs.iter().any(|(id, kind, v)| id == "ses_504" && kind == "session_profile" && v == "default"));
    }

    #[test]
    fn channel_kinds_for_sessions_preserves_shared_precedence_and_scopes_to_ids() {
        let s = Store::in_memory().unwrap();
        s.reset_query_count();
        assert!(s.channel_kinds_for_sessions(&[]).unwrap().is_empty());
        assert_eq!(s.query_count(), 0);

        // Insert channel_context BEFORE channel_conv for ses_both to prove precedence is order-independent.
        s.put_doc("channel_context", "ctx_1", &serde_json::json!({"id": "ctx_1", "session_id": "ses_both"})).unwrap();
        s.put_doc("channel_conv", "ch1|1", &serde_json::json!({"session_id": "ses_both", "kind": "telegram"})).unwrap();
        s.put_doc("channel_conv", "ch1|2", &serde_json::json!({"session_id": "ses_tg", "kind": "telegram"})).unwrap();
        s.put_doc("channel_conv", "ch2|3", &serde_json::json!({"session_id": "ses_ignored", "kind": "slack"})).unwrap();

        s.reset_query_count();
        let got = s.channel_kinds_for_sessions(&["ses_both", "ses_tg", "ses_none"]).unwrap();
        assert_eq!(s.query_count(), 1);
        assert_eq!(got.get("ses_both").map(String::as_str), Some("shared"));
        assert_eq!(got.get("ses_tg").map(String::as_str), Some("telegram"));
        assert!(!got.contains_key("ses_none"));
        assert!(!got.contains_key("ses_ignored"));
    }
}
