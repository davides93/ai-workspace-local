//! Schema migrations proved from every earlier stage of the database.
//!
//! The DDL below is frozen from the git history of `store.rs` and `store/*.rs` (`git log -p`), not taken from the
//! current code: a stage is what an installation of that time had on disk. Before the schema was stamped, every start
//! ran `CREATE TABLE IF NOT EXISTS` and the schema only grew by new tables (no column was ever added or changed: the
//! `CREATE TABLE` of every table that exists today is the one it was created with). Stages:
//!
//! 1. `a39285f`: documents, sessions, messages, events, runs, audit, workflow_runs.
//! 2. `955ae34`..`008b654`: workflow_state, feedback, eval_runs, a2a_tasks.
//! 3. `196d579`, `31b37b1`: train_jobs, profile_rewards.
//! 4. `4b70465`: memories (+ FTS5 and triggers), proposals.
//! 5. `ca52bad`: kb_collections, kb_documents, kb_chunks (+ FTS5 and triggers).
//! 6. `d78681a`: api_tokens.
//! 7. Thread metadata (`kind`, `parent_id`, `fork_message_id`, `topic`, pin, archive) and `messages_fts`.
//! 8. Rolling thread summary and a cached local embedding for single-stream routing.
//! 9. Persisted compaction checkpoints (`compaction_checkpoints`).
//! 10. Sort indexes on `sessions(updated_at DESC)`, `runs(session_id, started_at)`, and `audit(ts)`.
//! 11. Composite deduplication indexes on `kb_documents` (`collection_id, sha256` and `collection_id, source`).
//! 12. FTS5 prefix index (`prefix='2 3'`) on `kb_chunks_fts`.

use super::*;
use aiw_core::api::ChatMessage;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

const STAGE_1: &str = "
CREATE TABLE documents (kind TEXT NOT NULL, id TEXT NOT NULL, json TEXT NOT NULL, updated_at TEXT NOT NULL, PRIMARY KEY(kind, id));
CREATE TABLE sessions (id TEXT PRIMARY KEY, title TEXT NOT NULL, agent_id TEXT NOT NULL, created_at TEXT NOT NULL, updated_at TEXT NOT NULL, last_status TEXT);
CREATE TABLE messages (id TEXT PRIMARY KEY, session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE, seq INTEGER NOT NULL, json TEXT NOT NULL);
CREATE INDEX messages_session ON messages(session_id, seq);
CREATE TABLE events (run_id TEXT NOT NULL, seq INTEGER NOT NULL, json TEXT NOT NULL, PRIMARY KEY(run_id, seq));
CREATE TABLE runs (id TEXT PRIMARY KEY, session_id TEXT, status TEXT NOT NULL, started_at TEXT NOT NULL, finished_at TEXT);
CREATE TABLE audit (id TEXT PRIMARY KEY, ts TEXT NOT NULL, json TEXT NOT NULL);
CREATE TABLE workflow_runs (id TEXT PRIMARY KEY, workflow_id TEXT NOT NULL, started_at TEXT NOT NULL, json TEXT NOT NULL);
";

const STAGE_2: &str = "
CREATE TABLE workflow_state (run_id TEXT PRIMARY KEY, json TEXT NOT NULL);
CREATE TABLE feedback (id TEXT PRIMARY KEY, session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE, message_id TEXT NOT NULL, run_id TEXT, rating INTEGER NOT NULL, note TEXT, created_at TEXT NOT NULL);
CREATE UNIQUE INDEX feedback_message ON feedback(session_id, message_id);
CREATE TABLE eval_runs (id TEXT PRIMARY KEY, suite_id TEXT NOT NULL, started_at TEXT NOT NULL, json TEXT NOT NULL);
CREATE TABLE a2a_tasks (id TEXT PRIMARY KEY, context_id TEXT NOT NULL, session_id TEXT, json TEXT NOT NULL, updated_at TEXT NOT NULL);
CREATE INDEX a2a_tasks_context ON a2a_tasks(context_id, updated_at);
";

const STAGE_3: &str = "
CREATE TABLE train_jobs (id TEXT PRIMARY KEY, kind TEXT NOT NULL, trainer TEXT NOT NULL, status TEXT NOT NULL, created_at TEXT NOT NULL, json TEXT NOT NULL);
CREATE TABLE profile_rewards (agent_id TEXT NOT NULL, key TEXT NOT NULL, profile_id TEXT NOT NULL, reward REAL NOT NULL, created_at TEXT NOT NULL, PRIMARY KEY(agent_id, key));
";

const STAGE_4: &str = "
CREATE TABLE memories (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    id TEXT NOT NULL UNIQUE,
    text TEXT NOT NULL,
    kind TEXT NOT NULL DEFAULT 'fact',
    scope TEXT NOT NULL DEFAULT 'all',
    pinned INTEGER NOT NULL DEFAULT 0,
    session_id TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    last_used_at TEXT,
    due_at TEXT,
    status TEXT NOT NULL DEFAULT 'active',
    embedding BLOB,
    embedding_model TEXT
);
CREATE INDEX memories_status ON memories(status, scope);
CREATE VIRTUAL TABLE memories_fts USING fts5(text, content='memories', content_rowid='seq', tokenize='unicode61 remove_diacritics 2');
CREATE TRIGGER memories_ai AFTER INSERT ON memories BEGIN
  INSERT INTO memories_fts(rowid, text) VALUES (new.seq, new.text);
END;
CREATE TRIGGER memories_ad AFTER DELETE ON memories BEGIN
  INSERT INTO memories_fts(memories_fts, rowid, text) VALUES ('delete', old.seq, old.text);
END;
CREATE TRIGGER memories_au AFTER UPDATE OF text ON memories BEGIN
  INSERT INTO memories_fts(memories_fts, rowid, text) VALUES ('delete', old.seq, old.text);
  INSERT INTO memories_fts(rowid, text) VALUES (new.seq, new.text);
END;
CREATE TABLE proposals (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    id TEXT NOT NULL UNIQUE,
    kind TEXT NOT NULL,
    title TEXT NOT NULL,
    noticed TEXT NOT NULL,
    instruction TEXT NOT NULL,
    source TEXT NOT NULL,
    agent_id TEXT NOT NULL,
    status TEXT NOT NULL,
    created_at TEXT NOT NULL,
    expires_at TEXT NOT NULL,
    decided_at TEXT,
    run_id TEXT,
    session_id TEXT
);
CREATE INDEX proposals_status ON proposals(status, created_at);
CREATE INDEX proposals_source ON proposals(source);
";

const STAGE_5: &str = "
CREATE TABLE kb_collections (id TEXT PRIMARY KEY, name TEXT NOT NULL, description TEXT NOT NULL DEFAULT '', created_at TEXT NOT NULL);
CREATE TABLE kb_documents (
    id TEXT PRIMARY KEY,
    collection_id TEXT NOT NULL REFERENCES kb_collections(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    source TEXT NOT NULL,
    mime TEXT NOT NULL,
    size INTEGER NOT NULL DEFAULT 0,
    sha256 TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'indexing',
    error TEXT,
    chunk_count INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL
);
CREATE INDEX kb_documents_collection ON kb_documents(collection_id, created_at);
CREATE TABLE kb_chunks (
    rid INTEGER PRIMARY KEY AUTOINCREMENT,
    id TEXT NOT NULL UNIQUE,
    document_id TEXT NOT NULL REFERENCES kb_documents(id) ON DELETE CASCADE,
    seq INTEGER NOT NULL,
    text TEXT NOT NULL,
    vector BLOB,
    embedding_model TEXT
);
CREATE INDEX kb_chunks_document ON kb_chunks(document_id, seq);
CREATE VIRTUAL TABLE kb_chunks_fts USING fts5(text, content='kb_chunks', content_rowid='rid', tokenize='unicode61 remove_diacritics 2');
CREATE TRIGGER kb_chunks_ai AFTER INSERT ON kb_chunks BEGIN
  INSERT INTO kb_chunks_fts(rowid, text) VALUES (new.rid, new.text);
END;
CREATE TRIGGER kb_chunks_ad AFTER DELETE ON kb_chunks BEGIN
  INSERT INTO kb_chunks_fts(kb_chunks_fts, rowid, text) VALUES ('delete', old.rid, old.text);
END;
";

const STAGE_6: &str = "
CREATE TABLE api_tokens (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    kind TEXT NOT NULL,
    device_id TEXT,
    salt TEXT NOT NULL,
    hash TEXT NOT NULL,
    prefix TEXT NOT NULL,
    scopes TEXT NOT NULL,
    created_at TEXT NOT NULL,
    last_used_at TEXT,
    last_used_ip TEXT,
    expires_at TEXT,
    revoked_at TEXT
);
CREATE INDEX api_tokens_prefix ON api_tokens(prefix);
CREATE INDEX api_tokens_device ON api_tokens(device_id);
";

const STAGE_7: &str = "
ALTER TABLE sessions ADD COLUMN kind TEXT NOT NULL DEFAULT 'user';
ALTER TABLE sessions ADD COLUMN parent_id TEXT;
ALTER TABLE sessions ADD COLUMN fork_message_id TEXT;
ALTER TABLE sessions ADD COLUMN topic TEXT;
ALTER TABLE sessions ADD COLUMN pinned_at TEXT;
ALTER TABLE sessions ADD COLUMN archived_at TEXT;
CREATE INDEX sessions_kind_updated ON sessions(kind, updated_at);
CREATE INDEX sessions_parent ON sessions(parent_id);
CREATE VIRTUAL TABLE messages_fts USING fts5(
    session_id UNINDEXED,
    message_id UNINDEXED,
    content,
    tokenize='unicode61 remove_diacritics 2'
);
CREATE TRIGGER messages_ai AFTER INSERT ON messages BEGIN
    INSERT INTO messages_fts(session_id, message_id, content)
    VALUES (new.session_id, new.id, COALESCE(json_extract(new.json, '$.content'), ''));
END;
CREATE TRIGGER messages_ad AFTER DELETE ON messages BEGIN
    DELETE FROM messages_fts WHERE message_id = old.id;
END;
CREATE TRIGGER messages_au AFTER UPDATE OF json ON messages BEGIN
    DELETE FROM messages_fts WHERE message_id = old.id;
    INSERT INTO messages_fts(session_id, message_id, content)
    VALUES (new.session_id, new.id, COALESCE(json_extract(new.json, '$.content'), ''));
END;
";

const STAGE_8: &str = "
ALTER TABLE sessions ADD COLUMN summary TEXT;
ALTER TABLE sessions ADD COLUMN embedding BLOB;
ALTER TABLE sessions ADD COLUMN embedding_model TEXT;
";

const STAGE_9: &str = "
CREATE TABLE compaction_checkpoints (
    session_id TEXT PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE,
    up_to_seq INTEGER NOT NULL,
    summary TEXT NOT NULL,
    created_at TEXT NOT NULL
);
";

const STAGE_10: &str = "
CREATE INDEX sessions_updated ON sessions(updated_at DESC);
CREATE INDEX runs_session_started ON runs(session_id, started_at);
CREATE INDEX audit_ts ON audit(ts);
";

const STAGE_11: &str = "
CREATE INDEX kb_documents_collection_sha256 ON kb_documents(collection_id, sha256);
CREATE INDEX kb_documents_collection_source ON kb_documents(collection_id, source);
";

const STAGE_12: &str = "
DROP TRIGGER IF EXISTS kb_chunks_ai;
DROP TRIGGER IF EXISTS kb_chunks_ad;
DROP TABLE IF EXISTS kb_chunks_fts;
CREATE VIRTUAL TABLE kb_chunks_fts USING fts5(text, content='kb_chunks', content_rowid='rid', tokenize='unicode61 remove_diacritics 2', prefix='2 3');
CREATE TRIGGER kb_chunks_ai AFTER INSERT ON kb_chunks BEGIN
  INSERT INTO kb_chunks_fts(rowid, text) VALUES (new.rid, new.text);
END;
CREATE TRIGGER kb_chunks_ad AFTER DELETE ON kb_chunks BEGIN
  INSERT INTO kb_chunks_fts(kb_chunks_fts, rowid, text) VALUES ('delete', old.rid, old.text);
END;
";

const STAGE_13: &str = "
CREATE TABLE session_image_events (
    session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    run_id TEXT NOT NULL,
    seq INTEGER NOT NULL,
    PRIMARY KEY(run_id, seq)
);
CREATE INDEX session_image_events_session ON session_image_events(session_id);
";

const STAGE_14: &str = "
CREATE INDEX audit_run_ts ON audit(json_extract(json, '$.run_id'), ts);
";

const STAGE_15: &str = "
CREATE TABLE turn_versions (
    id TEXT PRIMARY KEY,
    session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    anchor_message_id TEXT NOT NULL,
    version_index INTEGER NOT NULL,
    created_at TEXT NOT NULL,
    messages_json TEXT NOT NULL
);
CREATE INDEX turn_versions_session_anchor ON turn_versions(session_id, anchor_message_id, version_index);
";

const STAGE_16: &str = "
CREATE TABLE kb_watched_folders (
    id TEXT PRIMARY KEY,
    collection_id TEXT NOT NULL REFERENCES kb_collections(id) ON DELETE CASCADE,
    path TEXT NOT NULL,
    auto_sync INTEGER NOT NULL DEFAULT 1,
    interval_secs INTEGER NOT NULL DEFAULT 300,
    last_synced_at TEXT,
    last_status TEXT,
    last_error TEXT,
    created_at TEXT NOT NULL,
    UNIQUE(collection_id, path)
);
CREATE INDEX kb_watched_folders_collection ON kb_watched_folders(collection_id, created_at);
ALTER TABLE kb_documents ADD COLUMN folder_id TEXT REFERENCES kb_watched_folders(id) ON DELETE SET NULL;
ALTER TABLE kb_documents ADD COLUMN mtime_ns INTEGER;
CREATE INDEX kb_documents_folder ON kb_documents(folder_id, source);
";

const STAGE_17: &str = "
CREATE TABLE compare_groups (
    id TEXT PRIMARY KEY,
    session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    anchor_message_id TEXT NOT NULL,
    status TEXT NOT NULL,
    selected_candidate_id TEXT,
    merged_message_id TEXT,
    created_at TEXT NOT NULL,
    resolved_at TEXT
);
CREATE INDEX compare_groups_session_anchor ON compare_groups(session_id, anchor_message_id, created_at);
CREATE TABLE compare_candidates (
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
CREATE INDEX compare_candidates_group ON compare_candidates(group_id, slot_index);
";

const STAGE_18: &str = "
ALTER TABLE turn_versions ADD COLUMN content_hash TEXT NOT NULL DEFAULT '';
CREATE INDEX turn_versions_session_anchor_hash ON turn_versions(session_id, anchor_message_id, content_hash);
CREATE INDEX turn_versions_session_meta ON turn_versions(session_id, anchor_message_id, version_index, id, created_at, content_hash);
";

const STAGE_19: &str = "
ALTER TABLE kb_collections ADD COLUMN chunk_size INTEGER NOT NULL DEFAULT 1200;
ALTER TABLE kb_collections ADD COLUMN chunk_overlap INTEGER NOT NULL DEFAULT 150;
ALTER TABLE kb_collections ADD COLUMN top_k INTEGER NOT NULL DEFAULT 5;
ALTER TABLE kb_collections ADD COLUMN min_similarity REAL NOT NULL DEFAULT 0.25;
";

const STAGE_20: &str = "
CREATE INDEX documents_id_kind ON documents(id, kind);
CREATE INDEX documents_channel_session_id
    ON documents(CASE WHEN json_valid(json) THEN json_extract(json, '$.session_id') END, kind)
    WHERE kind IN ('channel_conv', 'channel_context') AND json_valid(json);
";

const STAGE_21: &str = "
CREATE TABLE queued_messages (
    id TEXT PRIMARY KEY,
    session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    seq INTEGER NOT NULL,
    payload_json TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE INDEX queued_messages_session_seq ON queued_messages(session_id, seq);
";

const STAGES: [&str; 21] = [
    STAGE_1, STAGE_2, STAGE_3, STAGE_4, STAGE_5, STAGE_6, STAGE_7, STAGE_8, STAGE_9, STAGE_10, STAGE_11, STAGE_12, STAGE_13, STAGE_14,
    STAGE_15, STAGE_16, STAGE_17, STAGE_18, STAGE_19, STAGE_20, STAGE_21,
];

/// Data an installation of stage `stage` could have had, as the app of that time wrote it.
fn data_for(stage: usize) -> &'static str {
    match stage {
        1 => {
            "INSERT INTO documents VALUES ('agent', 'operator', '{\"id\":\"operator\",\"name\":\"Operatore\"}', '2026-11-02T10:00:00Z');
             INSERT INTO documents VALUES ('policy', 'default', '{\"rules\":[]}', '2026-11-02T10:00:01Z');
             INSERT INTO sessions (id, title, agent_id, created_at, updated_at, last_status) VALUES ('ses_1', 'Riassunto del contratto', 'operator', '2026-11-02T10:00:00Z', '2026-11-02T10:05:00Z', 'completed');
             INSERT INTO runs VALUES ('run_1', 'ses_1', 'completed', '2026-11-02T10:00:10Z', '2026-11-02T10:00:40Z');
             INSERT INTO audit VALUES ('aud_1', '2026-11-02T10:00:11Z', '{\"id\":\"aud_1\",\"ts\":\"2026-11-02T10:00:11Z\",\"run_id\":\"run_1\",\"actor\":\"agent\",\"action\":\"fs.read\",\"detail\":\"README.md\"}');
             INSERT INTO workflow_runs VALUES ('wfr_1', 'wf_daily', '2026-11-02T11:00:00Z', '{\"id\":\"wfr_1\"}');"
        }
        2 => {
            "INSERT INTO feedback VALUES ('fb_1', 'ses_1', 'msg_2', 'run_1', 1, 'ottimo', '2026-11-05T09:00:00Z');
             INSERT INTO eval_runs VALUES ('evr_1', 'suite_a', '2026-11-05T09:10:00Z', '{\"passed\":3}');
             INSERT INTO a2a_tasks VALUES ('task_1', 'ctx_1', 'ses_1', '{\"id\":\"task_1\"}', '2026-11-05T09:20:00Z');
             INSERT INTO workflow_state VALUES ('wfr_1', '{\"step\":2}');"
        }
        3 => {
            "INSERT INTO train_jobs VALUES ('job_1', 'sft', 'mlx-lm', 'completed', '2026-11-06T08:00:00Z', '{\"id\":\"job_1\"}');
             INSERT INTO profile_rewards VALUES ('operator', 'thumb:msg_2', 'default', 1.0, '2026-11-06T08:30:00Z');"
        }
        4 => {
            "INSERT INTO memories (id, text, kind, scope, pinned, created_at, updated_at, status) VALUES ('mem_1', 'La caparra del contratto è di 2000 euro', 'fact', 'all', 1, '2026-11-12T08:00:00Z', '2026-11-12T08:00:00Z', 'active');
             INSERT INTO memories (id, text, kind, scope, pinned, created_at, updated_at, status) VALUES ('mem_2', 'Preferisco risposte brevi', 'preference', 'all', 0, '2026-11-12T08:01:00Z', '2026-11-12T08:01:00Z', 'active');
             INSERT INTO proposals (id, kind, title, noticed, instruction, source, agent_id, status, created_at, expires_at) VALUES ('prop_1', 'task', 'Rivedi le scadenze', 'Una scadenza è vicina', 'Controlla il calendario', 'calendar', 'operator', 'pending', '2026-11-12T08:05:00Z', '2026-11-13T08:05:00Z');"
        }
        5 => {
            "INSERT INTO kb_collections (id, name, description, created_at) VALUES ('col_1', 'Contratti', 'Affitti e forniture', '2026-11-12T09:00:00Z');
             INSERT INTO kb_documents (id, collection_id, name, source, mime, size, sha256, status, chunk_count, created_at) VALUES ('doc_1', 'col_1', 'affitto.txt', 'file', 'text/plain', 120, 'abc', 'ready', 1, '2026-11-12T09:01:00Z');
             INSERT INTO kb_chunks (id, document_id, seq, text) VALUES ('chk_1', 'doc_1', 0, 'Il canone mensile è di 800 euro');
             INSERT INTO kb_documents (id, collection_id, name, source, mime, size, sha256, status, created_at) VALUES ('doc_2', 'col_1', 'in-corso.txt', 'file', 'text/plain', 10, 'def', 'indexing', '2026-11-12T09:02:00Z');"
        }
        6 => {
            "INSERT INTO api_tokens (id, name, kind, salt, hash, prefix, scopes, created_at) VALUES ('tok_1', 'Telefono', 'device', 's', 'h', 'aiw_ab', '[\"device\"]', '2026-11-12T10:00:00Z');"
        }
        8 => "UPDATE sessions SET summary = 'Riassunto del contratto di affitto' WHERE id = 'ses_1';",
        9 => {
            "INSERT INTO compaction_checkpoints (session_id, up_to_seq, summary, created_at) VALUES ('ses_1', 1, 'Riassunto iniziale del contratto', '2026-11-12T10:30:00Z');"
        }
        13 => {
            "INSERT INTO session_image_events (session_id, run_id, seq) VALUES ('ses_1', 'run_1', 1);"
        }
        15 => {
            "INSERT INTO turn_versions (id, session_id, anchor_message_id, version_index, created_at, messages_json) VALUES ('ver_1', 'ses_1', 'm1', 1, '2026-11-12T10:35:00Z', '[]');"
        }
        16 => {
            "INSERT INTO kb_watched_folders (id, collection_id, path, auto_sync, interval_secs, last_synced_at, last_status, last_error, created_at)
             VALUES ('kbf_1', 'col_1', '/tmp/casa', 1, 300, '2026-11-12T10:40:00Z', 'ok', NULL, '2026-11-12T10:36:00Z');"
        }
        17 => {
            "INSERT INTO compare_groups (id, session_id, anchor_message_id, status, created_at) VALUES ('cmp_1', 'ses_1', 'msg_1', 'completed', '2026-11-12T10:40:00Z');
             INSERT INTO compare_candidates (id, group_id, session_id, slot_index, profile_id, profile_name, model, runtime_id, routing, run_id, status, content, created_at) VALUES ('cand_1', 'cmp_1', 'ses_1', 0, 'fast', 'Fast', 'qwen2.5:14b', 'ollama', 'local', 'run_c1', 'succeeded', 'Risposta A', '2026-11-12T10:40:00Z');"
        }
        20 => {
            "INSERT INTO documents VALUES ('channel_conv', 'ch_stage20|1', '{\"session_id\":\"ses_1\",\"kind\":\"telegram\"}', '2026-11-12T10:45:00Z');"
        }
        _ => "",
    }
}

fn message(id: &str, role: &str, content: &str) -> String {
    serde_json::to_string(&ChatMessage {
        id: id.into(),
        role: role.into(),
        content: content.into(),
        reasoning: None,
        tool_calls: None,
        tool_call_id: None,
        name: None,
        attachments: None,
        error_code: None,
        error_params: None,
        created_at: "2026-11-02T10:00:20Z".into(),
    })
    .unwrap()
}

/// A database file as the app of `stage` left it (`stamp` is the `user_version`, 0 before the stamp existed).
fn build(path: &Path, stage: usize, stamp: i64) {
    let conn = Connection::open(path).unwrap();
    conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON;").unwrap();
    for ddl in &STAGES[..stage] {
        conn.execute_batch(ddl).unwrap();
    }
    for n in 1..=stage {
        conn.execute_batch(data_for(n)).unwrap();
    }
    let event =
        serde_json::to_string(&aiw_core::events::TimedEvent::now(aiw_core::events::AgEvent::StepStarted { step_name: "leggi".into() }))
            .unwrap();
    let image_event = serde_json::to_string(&aiw_core::events::TimedEvent::now(aiw_core::events::AgEvent::Custom {
        name: aiw_agent::runner::IMAGE_EVENT.into(),
        value: serde_json::json!({"toolCallId": "call_img_1", "mime": "image/png", "data": "iVBORw0KGgo="}),
    }))
    .unwrap();
    conn.execute("INSERT INTO events VALUES ('run_1', 0, ?1)", params![event]).unwrap();
    conn.execute("INSERT INTO events VALUES ('run_1', 1, ?1)", params![image_event]).unwrap();
    conn.execute("INSERT INTO messages VALUES ('msg_1', 'ses_1', 1, ?1)", params![message("msg_1", "user", "Riassumi l'affitto")]).unwrap();
    conn.execute(
        "INSERT INTO messages VALUES ('msg_2', 'ses_1', 2, ?1)",
        params![message("msg_2", "assistant", "Il canone è di 800 euro")],
    )
    .unwrap();
    conn.execute_batch(&format!("PRAGMA user_version = {stamp}")).unwrap();
}

fn schema_objects(conn: &Connection) -> BTreeSet<(String, String)> {
    let mut st = conn.prepare("SELECT type, name FROM sqlite_master WHERE name NOT LIKE 'sqlite_%'").unwrap();
    let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).unwrap();
    rows.map(|r| r.unwrap()).collect()
}

fn count(conn: &Connection, table: &str) -> i64 {
    conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0)).unwrap()
}

fn fresh_objects() -> BTreeSet<(String, String)> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("fresh.db");
    drop(Store::open(&path).unwrap());
    schema_objects(&Connection::open(&path).unwrap())
}

fn sha(path: &Path) -> String {
    format!("{:x}", Sha256::digest(std::fs::read(path).unwrap()))
}

fn dir_names(dir: &Path) -> BTreeSet<String> {
    std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect()
}

#[test]
fn the_steps_are_in_order_and_end_at_the_current_version() {
    let versions: Vec<i64> = MIGRATIONS.iter().map(|m| m.0).collect();
    assert_eq!(versions, (1..=MIGRATIONS.len() as i64).collect::<Vec<_>>(), "versions are consecutive from 1");
    assert_eq!(*versions.last().unwrap(), SCHEMA_VERSION, "a new step must raise SCHEMA_VERSION");
    assert_eq!(STAGES.len() as i64, SCHEMA_VERSION, "a new step needs its stage here, with data and checks");
}

/// Every stage, with and without the stamp: the data survives, the schema ends equal to a new database's, the app can
/// write, and opening again changes nothing.
#[test]
fn every_earlier_stage_migrates_to_the_latest_and_keeps_its_data() {
    let fresh = fresh_objects();
    for stage in 1..=STAGES.len() {
        // 0: installations from before the stamp; `stage`: what a build with the stamp left at that version.
        for stamp in [0, stage as i64] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("aiw.db");
            build(&path, stage, stamp);
            let ctx = format!("stage {stage}, stamp {stamp}");

            let s = Store::open(&path).unwrap_or_else(|e| panic!("{ctx}: {e}"));
            assert_eq!(s.schema_version().unwrap(), SCHEMA_VERSION, "{ctx}");

            // The data of every table the stage had is still there, readable through the store's own API.
            assert_eq!(s.list_docs::<serde_json::Value>("agent").unwrap()[0]["name"], "Operatore", "{ctx}");
            assert_eq!(s.sessions().unwrap()[0].title, "Riassunto del contratto", "{ctx}");
            assert_eq!(s.sessions().unwrap()[0].kind, "user", "{ctx}: existing sessions migrate as kind='user'");
            assert_eq!(
                s.sessions_query(Some("canone"), false, false).unwrap().iter().map(|x| x.id.as_str()).collect::<Vec<_>>(),
                ["ses_1"],
                "{ctx}: messages_fts indexes existing message content"
            );
            let msgs = s.messages("ses_1").unwrap();
            assert_eq!(msgs.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["msg_1", "msg_2"], "{ctx}");
            assert_eq!(s.events("run_1").unwrap().len(), 2, "{ctx}");
            let img_rows = s.session_image_events("ses_1").unwrap();
            assert_eq!(img_rows.len(), 1, "{ctx}: aiw.image event is backfilled into session_image_events");
            assert_eq!(img_rows[0].0, "run_1", "{ctx}");
            assert!(img_rows[0].1.contains("call_img_1"), "{ctx}");
            assert_eq!(s.audit(10).unwrap().len(), 1, "{ctx}");
            assert_eq!(s.session_runs("ses_1").unwrap()[0].status, "completed", "{ctx}");
            if stage >= 2 {
                assert_eq!(s.session_feedback("ses_1").unwrap()[0].note.as_deref(), Some("ottimo"), "{ctx}");
                assert!(s.a2a_get("task_1").unwrap().is_some(), "{ctx}");
            }
            if stage >= 3 {
                assert_eq!(s.profile_rewards("operator").unwrap(), vec![("default".to_string(), 1, 1.0)], "{ctx}");
            }
            if stage >= 4 {
                assert_eq!(
                    s.memory_fts("\"caparra\"*", &MemoryFilter::default(), 5).unwrap().unwrap(),
                    ["mem_1"],
                    "{ctx}: FTS5 index kept"
                );
            }
            if stage >= 5 {
                let col = s.kb_collection("col_1").unwrap().expect("stage 5 collection kept");
                assert_eq!(col.chunk_size, 1200, "{ctx}: default chunk_size after v19 migration");
                assert_eq!(col.chunk_overlap, 150, "{ctx}: default chunk_overlap after v19 migration");
                assert_eq!(col.top_k, 5, "{ctx}: default top_k after v19 migration");
                assert!((col.min_similarity - 0.25).abs() < 1e-6, "{ctx}: default min_similarity after v19 migration");
                assert_eq!(s.kb_fts("\"canone\"*", &KbFilter::default(), 5).unwrap().unwrap(), ["chk_1"], "{ctx}");
                assert_eq!(
                    s.kb_fts("\"can\"*", &KbFilter::default(), 5).unwrap().unwrap(),
                    ["chk_1"],
                    "{ctx}: prefix query after v12 rebuild"
                );
                assert_eq!(s.kb_document("doc_2").unwrap().unwrap().status, "failed", "{ctx}: a document left indexing is failed at start");
            }
            assert!(
                s.kb_fts_ddl().as_deref().is_some_and(|sql| sql.contains("prefix='2 3'")),
                "{ctx}: kb_chunks_fts must include prefix='2 3'"
            );
            if stage >= 6 {
                assert_eq!(s.token_list().unwrap()[0].name, "Telefono", "{ctx}");
            }
            if stage >= 8 {
                assert_eq!(s.session_summary("ses_1").unwrap().as_deref(), Some("Riassunto del contratto di affitto"), "{ctx}");
            }
            if stage >= 9 {
                let cp = s.compaction_checkpoint("ses_1").unwrap().expect("stage 9 checkpoint kept");
                assert_eq!(cp.up_to_seq, 1, "{ctx}");
                assert_eq!(cp.summary, "Riassunto iniziale del contratto", "{ctx}");
            }
            if stage >= 16 {
                let folders = s.kb_watched_folders("col_1").unwrap();
                assert_eq!(folders.len(), 1, "{ctx}");
                assert_eq!(folders[0].path, "/tmp/casa", "{ctx}");
            }
            if stage >= 17 {
                let groups = s.compare_groups("ses_1").unwrap();
                assert_eq!(groups.len(), 1, "{ctx}");
                assert_eq!(groups[0].candidates.len(), 1, "{ctx}");
                assert_eq!(groups[0].candidates[0].content, "Risposta A", "{ctx}");
            }
            if (15..18).contains(&stage) {
                let metas = s.session_turn_version_metas("ses_1").unwrap();
                assert_eq!(metas.len(), 1, "{ctx}: turn_versions row kept");
                assert_eq!(metas[0].id, "ver_1", "{ctx}");
                assert_eq!(metas[0].content_hash, turn_messages_content_hash(&[]).unwrap(), "{ctx}: content_hash backfilled");
            }
            if stage >= 20 {
                let kinds = s.channel_kinds_for_sessions(&["ses_1"]).unwrap();
                assert_eq!(kinds.get("ses_1").map(String::as_str), Some("telegram"), "{ctx}");
            }

            // The tables the stage did not have exist now and work.
            s.put_doc("agent", "nuovo", &serde_json::json!({"x": 1})).unwrap();
            drop(s);

            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(
                "INSERT INTO proposals (id, kind, title, noticed, instruction, source, agent_id, status, created_at, expires_at) VALUES ('zz', 'task', 't', 'n', 'i', 's', 'a', 'pending', 'x', 'y');
                 INSERT INTO kb_collections (id, name, description, created_at) VALUES ('zz', 'Nuova', '', 'x');
                 INSERT INTO api_tokens (id, name, kind, salt, hash, prefix, scopes, created_at) VALUES ('zz', 'n', 'gateway', 's', 'h', 'p', '[]', 'x');
                 INSERT INTO memories (id, text, created_at, updated_at) VALUES ('zz', 'nuova', 'x', 'x');",
            )
            .unwrap_or_else(|e| panic!("{ctx}: the tables of the later stages work: {e}"));
            conn.execute_batch("DELETE FROM proposals WHERE id='zz'; DELETE FROM kb_collections WHERE id='zz'; DELETE FROM api_tokens WHERE id='zz'; DELETE FROM memories WHERE id='zz';").unwrap();
            assert_eq!(schema_objects(&conn), fresh, "{ctx}: the migrated schema is the one of a new database");
            assert!(
                schema_objects(&conn).contains(&("index".into(), "kb_documents_collection_sha256".into()))
                    && schema_objects(&conn).contains(&("index".into(), "kb_documents_collection_source".into()))
                    && schema_objects(&conn).contains(&("index".into(), "audit_run_ts".into()))
                    && schema_objects(&conn).contains(&("index".into(), "turn_versions_session_anchor_hash".into()))
                    && schema_objects(&conn).contains(&("index".into(), "documents_id_kind".into()))
                    && schema_objects(&conn).contains(&("index".into(), "documents_channel_session_id".into())),
                "{ctx}: composite kb_documents dedup indexes, audit_run_ts, turn_versions_session_anchor_hash and documents session indexes exist after migration"
            );
            let before: Vec<i64> = ["documents", "sessions", "messages", "audit", "runs"].iter().map(|t| count(&conn, t)).collect();
            drop(conn);

            // Idempotent: a second and a third start change nothing.
            for _ in 0..2 {
                let s = Store::open(&path).unwrap_or_else(|e| panic!("{ctx}: second open: {e}"));
                assert_eq!(s.schema_version().unwrap(), SCHEMA_VERSION, "{ctx}");
            }
            let conn = Connection::open(&path).unwrap();
            let after: Vec<i64> = ["documents", "sessions", "messages", "audit", "runs"].iter().map(|t| count(&conn, t)).collect();
            assert_eq!(before, after, "{ctx}");
            assert_eq!(schema_objects(&conn), fresh, "{ctx}");
        }
    }
}

#[test]
fn a_database_from_a_newer_build_is_refused_and_the_file_is_not_touched() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("aiw.db");
    build(&path, STAGES.len(), SCHEMA_VERSION + 3);
    // As the newer build left it: its own table the older one does not know.
    Connection::open(&path)
        .unwrap()
        .execute_batch("CREATE TABLE future_things (id TEXT PRIMARY KEY); INSERT INTO future_things VALUES ('x');")
        .unwrap();
    let (hash, names) = (sha(&path), dir_names(dir.path()));

    let err = Store::open(&path).err().expect("a newer schema must be refused");
    let text = err.to_string();
    assert!(matches!(err, Error::Unsupported(_)), "{err:?}");
    assert!(
        text.contains(&format!("schema {}", SCHEMA_VERSION + 3)) && text.contains("più recente") && text.contains("non è stato modificato"),
        "{text}"
    );
    assert_eq!(err.status(), 422);

    assert_eq!(sha(&path), hash, "the database file is byte for byte the same");
    assert_eq!(dir_names(dir.path()), names, "no journal or other file was left behind");
    assert_eq!(schema_version_of(&path).unwrap(), SCHEMA_VERSION + 3);
    let conn = Connection::open(&path).unwrap();
    assert_eq!(count(&conn, "future_things"), 1);
}

#[test]
fn a_step_that_fails_leaves_the_previous_version_and_none_of_its_tables() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("aiw.db");
    build(&path, 1, 1);
    // An object of the wrong kind with the name step 2 wants for an index.
    Connection::open(&path).unwrap().execute_batch("CREATE TABLE a2a_tasks_context (x TEXT);").unwrap();
    let err = Store::open(&path).err().expect("the step cannot run").to_string();
    assert!(err.contains("versione 2") && err.contains("workflow durevoli"), "{err}");
    let conn = Connection::open(&path).unwrap();
    assert_eq!(user_version(&conn).unwrap(), 1, "the stamp stays where the last good step left it");
    assert!(!schema_objects(&conn).contains(&("table".into(), "workflow_state".into())), "the failed step was rolled back whole");
    assert_eq!(count(&conn, "sessions"), 1, "the data is intact");
}

/// The messages FTS setup used to swallow its error and still stamp the schema, so a failed
/// index was never retried. Dropping `messages` makes the trigger fail: the step must roll back
/// and leave the previous version.
#[test]
fn a_failed_messages_fts_setup_does_not_stamp_the_schema() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("aiw.db");
    build(&path, 6, 6);
    Connection::open(&path).unwrap().execute_batch("DROP TABLE messages;").unwrap();
    let err = Store::open(&path).err().expect("the fts triggers need the messages table").to_string();
    assert!(err.contains("versione 7"), "{err}");
    let conn = Connection::open(&path).unwrap();
    assert_eq!(user_version(&conn).unwrap(), 6, "a failed fts setup must not advance the schema");
    assert!(!schema_objects(&conn).iter().any(|(_, name)| name == "messages_fts"), "the partial fts objects were rolled back");
}

#[test]
fn an_empty_or_new_file_gets_the_whole_schema() {
    let dir = tempfile::tempdir().unwrap();
    let empty = dir.path().join("empty.db");
    std::fs::write(&empty, b"").unwrap();
    assert_eq!(Store::open(&empty).unwrap().schema_version().unwrap(), SCHEMA_VERSION);
    let missing = dir.path().join("missing.db");
    assert_eq!(Store::open(&missing).unwrap().schema_version().unwrap(), SCHEMA_VERSION);
    assert_eq!(schema_objects(&Connection::open(&missing).unwrap()), fresh_objects());
}

#[test]
fn table_counts_list_the_data_tables_without_the_index_internals() {
    let s = Store::in_memory().unwrap();
    s.put_doc("agent", "a", &serde_json::json!({})).unwrap();
    let counts = s.table_counts().unwrap();
    let names: Vec<&str> = counts.iter().map(|(n, _)| n.as_str()).collect();
    assert!(
        names.contains(&"documents")
            && names.contains(&"api_tokens")
            && names.contains(&"kb_chunks")
            && names.contains(&"memories")
            && names.contains(&"compaction_checkpoints")
    );
    assert!(!names.iter().any(|n| n.starts_with("sqlite_") || n.contains("_fts_")), "{names:?}");
    assert_eq!(counts.iter().find(|(n, _)| n == "documents").unwrap().1, 1);
}

#[test]
fn deleting_a_session_cascades_to_compaction_checkpoints() {
    let s = Store::in_memory().unwrap();
    let ses = Session {
        id: "ses_del".into(),
        title: "Test".into(),
        agent_id: "operator".into(),
        created_at: "2026-11-12T10:00:00Z".into(),
        updated_at: "2026-11-12T10:00:00Z".into(),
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
    s.upsert_compaction_checkpoint("ses_del", 5, "Summary up to 5").unwrap();
    assert_eq!(s.compaction_checkpoint("ses_del").unwrap().unwrap().up_to_seq, 5);

    s.delete_session("ses_del").unwrap();
    assert!(s.compaction_checkpoint("ses_del").unwrap().is_none());
}

#[test]
fn deleting_a_session_cascades_to_session_image_events_and_migration_skips_orphan_runs() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("orphan.db");
    build(&path, 12, 12);
    {
        let conn = Connection::open(&path).unwrap();
        let img = serde_json::to_string(&aiw_core::events::TimedEvent::now(aiw_core::events::AgEvent::Custom {
            name: aiw_agent::runner::IMAGE_EVENT.into(),
            value: serde_json::json!({"toolCallId": "c_orphan", "mime": "image/png", "data": "AAAA"}),
        }))
        .unwrap();
        // Run with NULL session_id and run referencing a missing session_id must both be skipped cleanly.
        conn.execute("INSERT INTO runs VALUES ('run_null', NULL, 'completed', '2026-11-02T10:01:00Z', '2026-11-02T10:01:10Z')", [])
            .unwrap();
        conn.execute("INSERT INTO events VALUES ('run_null', 0, ?1)", params![&img]).unwrap();
        conn.execute(
            "INSERT INTO runs VALUES ('run_gone', 'ses_deleted', 'completed', '2026-11-02T10:02:00Z', '2026-11-02T10:02:10Z')",
            [],
        )
        .unwrap();
        conn.execute("INSERT INTO events VALUES ('run_gone', 0, ?1)", params![&img]).unwrap();
    }

    let s = Store::open(&path).unwrap();
    assert_eq!(s.schema_version().unwrap(), SCHEMA_VERSION);
    assert_eq!(s.session_image_events("ses_1").unwrap().len(), 1);
    assert!(s.session_image_events("ses_deleted").unwrap().is_empty());

    s.delete_session("ses_1").unwrap();
    assert!(s.session_image_events("ses_1").unwrap().is_empty());
}

#[test]
fn migration_backfills_turn_version_content_hashes_and_creates_index() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v15_turn_versions.db");
    build(&path, 15, 15);
    let tail_a = vec![
        ChatMessage {
            id: "msg_1".into(),
            role: "user".into(),
            content: "Prima versione".into(),
            reasoning: None,
            tool_calls: None,
            tool_call_id: None,
            name: None,
            attachments: None,
            error_code: None,
            error_params: None,
            created_at: "2026-11-02T10:00:20Z".into(),
        },
        ChatMessage {
            id: "msg_2".into(),
            role: "assistant".into(),
            content: "Risposta A".into(),
            reasoning: None,
            tool_calls: None,
            tool_call_id: None,
            name: None,
            attachments: None,
            error_code: None,
            error_params: None,
            created_at: "2026-11-02T10:00:25Z".into(),
        },
    ];
    let tail_b = vec![tail_a[0].clone()];
    {
        let conn = Connection::open(&path).unwrap();
        conn.execute(
            "INSERT INTO turn_versions (id, session_id, anchor_message_id, version_index, created_at, messages_json)
             VALUES ('ver_a', 'ses_1', 'msg_1', 1, '2026-11-12T10:36:00Z', ?1)",
            params![serde_json::to_string(&tail_a).unwrap()],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO turn_versions (id, session_id, anchor_message_id, version_index, created_at, messages_json)
             VALUES ('ver_b', 'ses_1', 'msg_1', 2, '2026-11-12T10:37:00Z', ?1)",
            params![serde_json::to_string(&tail_b).unwrap()],
        )
        .unwrap();
    }

    let s = Store::open(&path).unwrap();
    assert_eq!(s.schema_version().unwrap(), SCHEMA_VERSION);

    let metas = s.turn_version_metas("ses_1", "msg_1").unwrap();
    assert_eq!(metas.len(), 2);
    assert_eq!(metas[0].id, "ver_a");
    assert_eq!(metas[0].content_hash, turn_messages_content_hash(&tail_a).unwrap());
    assert_eq!(metas[1].id, "ver_b");
    assert_eq!(metas[1].content_hash, turn_messages_content_hash(&tail_b).unwrap());
    assert_ne!(metas[0].content_hash, metas[1].content_hash);

    // Re-saving an identical tail deduplicates against the backfilled content_hash.
    let dedup = s.save_turn_version("ses_1", "msg_1", &tail_a).unwrap();
    assert_eq!(dedup.id, "ver_a");
    assert_eq!(s.turn_version_metas("ses_1", "msg_1").unwrap().len(), 2);
}

#[test]
fn an_unreadable_turn_version_does_not_stop_the_migration() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v15_bad_turn_version.db");
    build(&path, 15, 15);
    Connection::open(&path)
        .unwrap()
        .execute(
            "INSERT INTO turn_versions (id, session_id, anchor_message_id, version_index, created_at, messages_json)
             VALUES ('ver_bad', 'ses_1', 'msg_bad', 1, '2026-11-12T10:36:00Z', '[{\"id\":'),
                    ('ver_ok', 'ses_1', 'msg_bad', 2, '2026-11-12T10:37:00Z', '[]')",
            [],
        )
        .unwrap();

    let s = Store::open(&path).expect("one unreadable saved version must not keep the app from starting");
    assert_eq!(s.schema_version().unwrap(), SCHEMA_VERSION);
    let metas = s.turn_version_metas("ses_1", "msg_bad").unwrap();
    assert_eq!(metas.len(), 2, "the unreadable row is kept as it was");
    assert_eq!(metas[0].content_hash, "");
    assert_eq!(metas[1].content_hash, turn_messages_content_hash(&[]).unwrap(), "the rows after it are still filled in");
}

#[test]
fn a_turn_version_that_is_not_text_does_not_stop_the_migration() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v15_not_text_turn_version.db");
    build(&path, 15, 15);
    Connection::open(&path)
        .unwrap()
        .execute(
            "INSERT INTO turn_versions (id, session_id, anchor_message_id, version_index, created_at, messages_json)
             VALUES ('ver_blob', 'ses_1', 'msg_bad', 1, '2026-11-12T10:36:00Z', x'5b5d'),
                    ('ver_utf8', 'ses_1', 'msg_bad', 2, '2026-11-12T10:37:00Z', CAST(x'ff' AS TEXT)),
                    ('ver_ok', 'ses_1', 'msg_bad', 3, '2026-11-12T10:38:00Z', '[]')",
            [],
        )
        .unwrap();

    let s = Store::open(&path).expect("a saved version that is not text must not keep the app from starting");
    assert_eq!(s.schema_version().unwrap(), SCHEMA_VERSION);
    // What opening a chat reads: every row is listed, only the good one has a hash.
    let metas = s.session_turn_version_metas("ses_1").unwrap();
    let hashes: Vec<_> =
        metas.iter().filter(|m| m.anchor_message_id == "msg_bad").map(|m| (m.id.as_str(), m.content_hash.clone())).collect();
    assert_eq!(hashes, [("ver_blob", String::new()), ("ver_utf8", String::new()), ("ver_ok", turn_messages_content_hash(&[]).unwrap())]);
    // Saving next to them still works, and only opening one of them fails.
    assert_eq!(s.save_turn_version("ses_1", "msg_bad", &[]).unwrap().id, "ver_ok");
    assert!(s.turn_version("ses_1", "msg_bad", "ver_blob").is_err());
    assert!(s.turn_version("ses_1", "msg_bad", "ver_utf8").is_err());
    drop(s);

    // The broken rows are left as they were.
    let kept: Vec<(String, String)> = {
        let c = Connection::open(&path).unwrap();
        let mut st = c
            .prepare("SELECT typeof(messages_json), hex(messages_json) FROM turn_versions WHERE id IN ('ver_blob', 'ver_utf8') ORDER BY id")
            .unwrap();
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        rows.map(|r| r.unwrap()).collect()
    };
    assert_eq!(kept, [("blob".to_string(), "5B5D".to_string()), ("text".to_string(), "FF".to_string())]);
}

fn index_ddl(conn: &Connection, name: &str) -> Option<String> {
    conn.query_row("SELECT sql FROM sqlite_master WHERE type = 'index' AND name = ?1", params![name], |r| r.get(0)).optional().unwrap()
}

fn fresh_channel_index_ddl() -> String {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("fresh_idx.db");
    drop(Store::open(&path).unwrap());
    index_ddl(&Connection::open(&path).unwrap(), "documents_channel_session_id").expect("fresh DB must have channel index")
}

#[test]
fn v15_with_malformed_legacy_channel_json_migrates_to_v20_and_keeps_valid_badges() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v15_malformed.db");
    build(&path, 15, 15);
    {
        let conn = Connection::open(&path).unwrap();
        for (kind, id, raw) in [
            ("channel_conv", "bad_json", "{not valid json"),
            ("channel_context", "empty_json", ""),
            ("channel_conv", "array_json", "[1,2,3]"),
            ("channel_conv", "non_string_kind", r#"{"session_id":"ses_bad_kind","kind":123}"#),
            ("channel_conv", "ok_tg", r#"{"session_id":"ses_1","kind":"telegram"}"#),
            ("channel_context", "ok_shared", r#"{"id":"ctx_1","session_id":"ses_shared"}"#),
            ("channel_conv", "ok_shared_conv", r#"{"session_id":"ses_shared","kind":"slack"}"#),
        ] {
            conn.execute(
                "INSERT INTO documents(kind, id, json, updated_at) VALUES(?1, ?2, ?3, '2026-11-12T10:36:00Z')",
                params![kind, id, raw],
            )
            .unwrap();
        }
    }

    let s = Store::open(&path).unwrap();
    assert_eq!(s.schema_version().unwrap(), SCHEMA_VERSION);
    let kinds = s.channel_kinds_for_sessions(&["ses_1", "ses_shared", "ses_bad_kind"]).unwrap();
    assert_eq!(kinds.get("ses_1").map(String::as_str), Some("telegram"));
    assert_eq!(kinds.get("ses_shared").map(String::as_str), Some("shared"));
    assert!(!kinds.contains_key("ses_bad_kind"));

    // Verify compare tables also exist and work after migrating from v15.
    assert!(s.compare_groups("ses_1").unwrap().is_empty());
    drop(s);

    let conn = Connection::open(&path).unwrap();
    assert_eq!(schema_objects(&conn), fresh_objects());
    assert_eq!(index_ddl(&conn, "documents_channel_session_id").as_deref(), Some(fresh_channel_index_ddl().as_str()));
}

#[test]
fn v16_variants_converge_to_identical_v20_schema_and_preserve_data() {
    let fresh = fresh_objects();
    let expected_idx_ddl = fresh_channel_index_ddl();

    // Variant A: database already at v16 from PR #433 (legacy documents indexes without json_valid, no compare tables).
    {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v16_from_433.db");
        build(&path, 15, 15);
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE INDEX documents_id_kind ON documents(id, kind);
                 CREATE INDEX documents_channel_session_id
                     ON documents(json_extract(json, '$.session_id'), kind)
                     WHERE kind IN ('channel_conv', 'channel_context');
                 INSERT INTO documents(kind, id, json, updated_at)
                     VALUES ('channel_conv', 'c433|1', '{\"session_id\":\"ses_1\",\"kind\":\"telegram\"}', '2026-11-12T10:40:00Z');
                 PRAGMA user_version = 16;",
            )
            .unwrap();
        }

        let s = Store::open(&path).unwrap();
        assert_eq!(s.schema_version().unwrap(), SCHEMA_VERSION);
        assert_eq!(s.channel_kinds_for_sessions(&["ses_1"]).unwrap().get("ses_1").map(String::as_str), Some("telegram"));
        // Compare tables were created by convergent v20 and work end-to-end.
        s.insert_compare_group(&aiw_core::api::CompareGroup {
            id: "cmp_from_433".into(),
            session_id: "ses_1".into(),
            anchor_message_id: "msg_1".into(),
            status: "completed".into(),
            selected_candidate_id: None,
            merged_message_id: None,
            created_at: "2026-11-12T10:41:00Z".into(),
            resolved_at: None,
            candidates: vec![],
        })
        .unwrap();
        assert_eq!(s.compare_groups("ses_1").unwrap().len(), 1);
        drop(s);

        // Old v16-#433 index was replaced with the json_valid-guarded one: inserting malformed JSON no longer fails.
        let conn = Connection::open(&path).unwrap();
        assert_eq!(schema_objects(&conn), fresh);
        assert_eq!(index_ddl(&conn, "documents_channel_session_id").as_deref(), Some(expected_idx_ddl.as_str()));
        conn.execute(
            "INSERT INTO documents(kind, id, json, updated_at) VALUES ('channel_conv', 'malformed_post_upgrade', '{broken', '2026-11-12T10:42:00Z')",
            [],
        )
        .unwrap();
        drop(conn);

        // Reopening is idempotent and valid channel badges remain intact alongside the malformed row.
        let s2 = Store::open(&path).unwrap();
        assert_eq!(s2.schema_version().unwrap(), SCHEMA_VERSION);
        assert_eq!(s2.channel_kinds_for_sessions(&["ses_1"]).unwrap().get("ses_1").map(String::as_str), Some("telegram"));
    }

    // Variant B: database already at v16 from PR #442 (compare tables populated, no documents indexes, plus malformed legacy JSON).
    {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v16_from_442.db");
        build(&path, 15, 15);
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(STAGE_17).unwrap();
            conn.execute_batch(data_for(17)).unwrap();
            conn.execute_batch("PRAGMA user_version = 16;").unwrap();
            conn.execute_batch(
                "INSERT INTO documents(kind, id, json, updated_at)
                     VALUES ('channel_conv', 'c442_bad', '{malformed', '2026-11-12T10:40:00Z');
                 INSERT INTO documents(kind, id, json, updated_at)
                     VALUES ('channel_context', 'c442_empty', '', '2026-11-12T10:40:01Z');
                 INSERT INTO documents(kind, id, json, updated_at)
                     VALUES ('channel_conv', 'c442_ok', '{\"session_id\":\"ses_1\",\"kind\":\"slack\"}', '2026-11-12T10:40:02Z');",
            )
            .unwrap();
        }

        let s = Store::open(&path).unwrap();
        assert_eq!(s.schema_version().unwrap(), SCHEMA_VERSION);
        let groups = s.compare_groups("ses_1").unwrap();
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].candidates.len(), 1);
        assert_eq!(groups[0].candidates[0].content, "Risposta A");
        assert_eq!(s.channel_kinds_for_sessions(&["ses_1"]).unwrap().get("ses_1").map(String::as_str), Some("slack"));
        drop(s);

        let conn = Connection::open(&path).unwrap();
        assert_eq!(schema_objects(&conn), fresh);
        assert_eq!(index_ddl(&conn, "documents_channel_session_id").as_deref(), Some(expected_idx_ddl.as_str()));
        drop(conn);

        // Reopening is idempotent.
        let s2 = Store::open(&path).unwrap();
        assert_eq!(s2.schema_version().unwrap(), SCHEMA_VERSION);
        assert_eq!(s2.compare_groups("ses_1").unwrap().len(), 1);
    }

    // A future version is still refused untouched.
    {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v21_future.db");
        build(&path, STAGES.len(), SCHEMA_VERSION + 1);
        let before_sha = sha(&path);
        let err = Store::open(&path).err().expect("a newer version must be refused");
        assert!(matches!(err, Error::Unsupported(_)));
        assert_eq!(sha(&path), before_sha);
    }
}
