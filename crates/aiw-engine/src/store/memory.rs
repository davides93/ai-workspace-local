//! Storage of the long-term memory: the `memories` table, its FTS5 index (when the bundled SQLite
//! has it) and the optional embedding vectors. The ranking lives in [`crate::memory`].

use super::{db, Store};
use aiw_core::api::Memory;
use aiw_core::Result;
use rusqlite::{params, params_from_iter, Connection, OptionalExtension};

const COLUMNS: &str =
    "id, text, kind, scope, pinned, session_id, created_at, updated_at, last_used_at, due_at, status, embedding IS NOT NULL";

/// Which memories a listing keeps. Every field narrows the result.
#[derive(Debug, Clone, Default)]
pub struct MemoryFilter {
    /// Any of these statuses; empty = every status.
    pub statuses: Vec<String>,
    pub kind: Option<String>,
    /// Only what this agent can see: memories for every assistant and those of this agent. `None`
    /// = no restriction (the person looking at their own memories).
    pub agent: Option<String>,
    pub pinned: Option<bool>,
    pub limit: Option<usize>,
}

fn row(r: &rusqlite::Row) -> rusqlite::Result<Memory> {
    Ok(Memory {
        id: r.get(0)?,
        text: r.get(1)?,
        kind: r.get(2)?,
        scope: r.get(3)?,
        pinned: r.get::<_, i64>(4)? != 0,
        session_id: r.get(5)?,
        created_at: r.get(6)?,
        updated_at: r.get(7)?,
        last_used_at: r.get(8)?,
        due_at: r.get(9)?,
        status: r.get(10)?,
        has_embedding: r.get::<_, i64>(11)? != 0,
    })
}

/// `(where clause, parameters)` for a filter; every value is a bound parameter.
fn where_of(f: &MemoryFilter, alias: &str) -> (String, Vec<String>) {
    let mut conds: Vec<String> = vec!["1=1".into()];
    let mut args: Vec<String> = vec![];
    if !f.statuses.is_empty() {
        let marks = vec!["?"; f.statuses.len()].join(",");
        conds.push(format!("{alias}status IN ({marks})"));
        args.extend(f.statuses.iter().cloned());
    }
    if let Some(k) = &f.kind {
        conds.push(format!("{alias}kind = ?"));
        args.push(k.clone());
    }
    if let Some(a) = &f.agent {
        conds.push(format!("({alias}scope = 'all' OR {alias}scope = ?)"));
        args.push(a.clone());
    }
    if let Some(p) = f.pinned {
        conds.push(format!("{alias}pinned = {}", if p { 1 } else { 0 }));
    }
    (conds.join(" AND "), args)
}

pub(crate) fn f32_to_blob(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

pub(crate) fn blob_to_f32(b: &[u8]) -> Vec<f32> {
    b.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
}

/// Creates the table and, when this SQLite has FTS5, the index kept in step by triggers. Every
/// statement is `IF NOT EXISTS`: it runs on each start and leaves an existing database alone.
/// Returns whether the full-text index is available.
pub(super) fn migrate(conn: &Connection) -> Result<bool> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS memories (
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
         CREATE INDEX IF NOT EXISTS memories_status ON memories(status, scope);",
    )
    .map_err(db)?;
    let existed: bool = conn
        .query_row("SELECT 1 FROM sqlite_master WHERE name = 'memories_fts'", [], |_| Ok(true))
        .optional()
        .map_err(db)?
        .unwrap_or(false);
    let fts = conn
        .execute_batch(
            "CREATE VIRTUAL TABLE IF NOT EXISTS memories_fts USING fts5(text, content='memories', content_rowid='seq', tokenize='unicode61 remove_diacritics 2');
             CREATE TRIGGER IF NOT EXISTS memories_ai AFTER INSERT ON memories BEGIN
               INSERT INTO memories_fts(rowid, text) VALUES (new.seq, new.text);
             END;
             CREATE TRIGGER IF NOT EXISTS memories_ad AFTER DELETE ON memories BEGIN
               INSERT INTO memories_fts(memories_fts, rowid, text) VALUES ('delete', old.seq, old.text);
             END;
             CREATE TRIGGER IF NOT EXISTS memories_au AFTER UPDATE OF text ON memories BEGIN
               INSERT INTO memories_fts(memories_fts, rowid, text) VALUES ('delete', old.seq, old.text);
               INSERT INTO memories_fts(rowid, text) VALUES (new.seq, new.text);
             END;",
        )
        .is_ok();
    if fts && !existed {
        // Rows that were there before the index existed.
        conn.execute("INSERT INTO memories_fts(memories_fts) VALUES ('rebuild')", []).map_err(db)?;
    }
    Ok(fts)
}

/// Is the full-text index there (it is created by [`migrate`] when this SQLite has FTS5)?
pub(super) fn has_fts(conn: &Connection) -> Result<bool> {
    Ok(conn.query_row("SELECT 1 FROM sqlite_master WHERE name = 'memories_fts'", [], |_| Ok(true)).optional().map_err(db)?.unwrap_or(false))
}

impl Store {
    pub fn memory_insert(&self, m: &Memory) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO memories (id, text, kind, scope, pinned, session_id, created_at, updated_at, last_used_at, due_at, status)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                m.id,
                m.text,
                m.kind,
                m.scope,
                m.pinned as i64,
                m.session_id,
                m.created_at,
                m.updated_at,
                m.last_used_at,
                m.due_at,
                m.status
            ],
        )
        .map_err(db)?;
        Ok(())
    }

    pub fn memory_get(&self, id: &str) -> Result<Option<Memory>> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(&format!("SELECT {COLUMNS} FROM memories WHERE id = ?1"), [id], row).optional().map_err(db)
    }

    /// Loads all existing memories whose ids are in `ids` (order is unspecified).
    pub fn memory_get_batch(&self, ids: &[String]) -> Result<Vec<Memory>> {
        if ids.is_empty() {
            return Ok(vec![]);
        }
        const CHUNK: usize = 500;
        let conn = self.conn.lock().unwrap();
        let mut out = Vec::with_capacity(ids.len());
        for chunk in ids.chunks(CHUNK) {
            let sql = format!("SELECT {COLUMNS} FROM memories WHERE id IN ({})", vec!["?"; chunk.len()].join(","));
            let mut st = conn.prepare(&sql).map_err(db)?;
            let rows = st.query_map(params_from_iter(chunk.iter()), row).map_err(db)?;
            for m in rows {
                out.push(m.map_err(db)?);
            }
        }
        Ok(out)
    }

    /// Pinned first, then the most recently changed.
    pub fn memory_list(&self, f: &MemoryFilter) -> Result<Vec<Memory>> {
        let (cond, args) = where_of(f, "");
        let limit = f.limit.map(|n| format!(" LIMIT {n}")).unwrap_or_default();
        let sql = format!("SELECT {COLUMNS} FROM memories WHERE {cond} ORDER BY pinned DESC, updated_at DESC, id{limit}");
        let conn = self.conn.lock().unwrap();
        let mut st = conn.prepare(&sql).map_err(db)?;
        let rows = st.query_map(params_from_iter(args.iter()), row).map_err(db)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db)
    }

    /// Writes the changed fields of `m` back (not the embedding: a changed text drops it).
    pub fn memory_save(&self, m: &Memory) -> Result<bool> {
        let conn = self.conn.lock().unwrap();
        let n = conn
            .execute(
                "UPDATE memories SET
                   embedding = CASE WHEN text = ?2 THEN embedding ELSE NULL END,
                   embedding_model = CASE WHEN text = ?2 THEN embedding_model ELSE NULL END,
                   text = ?2, kind = ?3, scope = ?4, pinned = ?5, updated_at = ?6, last_used_at = ?7, due_at = ?8, status = ?9
                 WHERE id = ?1",
                params![m.id, m.text, m.kind, m.scope, m.pinned as i64, m.updated_at, m.last_used_at, m.due_at, m.status],
            )
            .map_err(db)?;
        Ok(n > 0)
    }

    /// Marks memories as used now (they show up first when pinned memories are cut to a budget).
    pub fn memory_touch(&self, ids: &[String], ts: &str) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        const CHUNK: usize = 500;
        let mut conn = self.conn.lock().unwrap();
        let exec_chunk = |c: &Connection, chunk: &[String]| -> Result<()> {
            let placeholders = (0..chunk.len()).map(|i| format!("?{}", i + 2)).collect::<Vec<_>>().join(",");
            let sql = format!("UPDATE memories SET last_used_at = ?1 WHERE id IN ({placeholders})");
            let params = std::iter::once(ts).chain(chunk.iter().map(String::as_str));
            c.execute(&sql, params_from_iter(params)).map_err(db)?;
            Ok(())
        };
        if ids.len() <= CHUNK {
            exec_chunk(&conn, ids)?;
        } else {
            let tx = conn.transaction().map_err(db)?;
            for chunk in ids.chunks(CHUNK) {
                exec_chunk(&tx, chunk)?;
            }
            tx.commit().map_err(db)?;
        }
        Ok(())
    }

    pub fn memory_delete(&self, id: &str) -> Result<bool> {
        let conn = self.conn.lock().unwrap();
        Ok(conn.execute("DELETE FROM memories WHERE id = ?1", [id]).map_err(db)? > 0)
    }

    /// Hard-deletes every memory; returns how many.
    pub fn memory_delete_all(&self) -> Result<usize> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM memories", []).map_err(db)
    }

    pub fn memory_set_embedding(&self, id: &str, model: &str, vector: &[f32]) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute("UPDATE memories SET embedding = ?2, embedding_model = ?3 WHERE id = ?1", params![id, f32_to_blob(vector), model])
            .map_err(db)?;
        Ok(())
    }

    /// Stores embedding vectors for multiple memories in a single transaction.
    pub fn memory_set_embeddings(&self, model: &str, items: &[(String, Vec<f32>)]) -> Result<()> {
        if items.is_empty() {
            return Ok(());
        }
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction().map_err(db)?;
        {
            let mut st = tx.prepare("UPDATE memories SET embedding = ?2, embedding_model = ?3 WHERE id = ?1").map_err(db)?;
            for (id, vector) in items {
                st.execute(params![id, f32_to_blob(vector), model]).map_err(db)?;
            }
        }
        tx.commit().map_err(db)
    }

    /// `(id, text)` of what still needs a vector for `model`: no vector, or one of another model.
    pub fn memory_missing_embeddings(&self, model: &str, limit: usize) -> Result<Vec<(String, String)>> {
        let conn = self.conn.lock().unwrap();
        let mut st = conn
            .prepare(
                "SELECT id, text FROM memories WHERE status != 'forgotten' AND (embedding IS NULL OR embedding_model IS NOT ?1)
                 ORDER BY updated_at DESC, id LIMIT ?2",
            )
            .map_err(db)?;
        let rows = st.query_map(params![model, limit as i64], |r| Ok((r.get(0)?, r.get(1)?))).map_err(db)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db)
    }

    /// Keyset-paginated `(seq, id, text)` of memories after `after_seq` that still need a vector for
    /// `model`, ordered by primary key `seq` so SQLite seeks directly without a temp B-tree sort.
    pub fn memory_missing_embeddings_after(&self, model: &str, after_seq: i64, limit: usize) -> Result<Vec<(i64, String, String)>> {
        let conn = self.conn.lock().unwrap();
        let mut st = conn
            .prepare(
                "SELECT seq, id, text FROM memories
                 WHERE status != 'forgotten' AND (embedding IS NULL OR embedding_model IS NOT ?1) AND seq > ?2
                 ORDER BY seq LIMIT ?3",
            )
            .map_err(db)?;
        let rows = st.query_map(params![model, after_seq, limit as i64], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).map_err(db)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db)
    }

    /// Is there at least one memory matching `f` with a vector of `model`?
    pub fn memory_has_embeddings(&self, f: &MemoryFilter, model: &str) -> Result<bool> {
        let (cond, mut args) = where_of(f, "");
        args.push(model.to_string());
        let sql = format!("SELECT 1 FROM memories WHERE {cond} AND embedding IS NOT NULL AND embedding_model = ? LIMIT 1");
        let conn = self.conn.lock().unwrap();
        conn.query_row(&sql, params_from_iter(args.iter()), |_| Ok(true)).optional().map_err(db).map(|v| v.unwrap_or(false))
    }

    /// The vectors of `model` for the memories the filter keeps, in a stable order.
    pub fn memory_embeddings(&self, f: &MemoryFilter, model: &str) -> Result<Vec<(String, Vec<f32>)>> {
        let (cond, mut args) = where_of(f, "");
        args.push(model.to_string());
        let sql = format!("SELECT id, embedding FROM memories WHERE {cond} AND embedding IS NOT NULL AND embedding_model = ? ORDER BY id");
        let conn = self.conn.lock().unwrap();
        let mut st = conn.prepare(&sql).map_err(db)?;
        let rows = st.query_map(params_from_iter(args.iter()), |r| Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?))).map_err(db)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db)?.into_iter().map(|(id, b)| (id, blob_to_f32(&b))).collect())
    }

    /// Calls `each(id, vector)` for every memory matching `f` with a vector of `model`, in `seq`
    /// order, reading keyset-paginated 256-row batches so the connection lock is released between
    /// batches and decoding/scoring runs outside the mutex.
    pub fn memory_scan_embeddings(&self, f: &MemoryFilter, model: &str, mut each: impl FnMut(&str, &[f32])) -> Result<()> {
        const BATCH_SIZE: usize = 256;
        let (cond, filter_args) = where_of(f, "");
        let sql = format!(
            "SELECT seq, id, embedding FROM memories NOT INDEXED
             WHERE {cond} AND embedding IS NOT NULL AND embedding_model = ? AND seq > ?
             ORDER BY seq LIMIT ?"
        );
        let mut last_seq: i64 = i64::MIN;
        loop {
            let mut args: Vec<rusqlite::types::Value> = filter_args.iter().cloned().map(rusqlite::types::Value::Text).collect();
            args.push(rusqlite::types::Value::Text(model.to_string()));
            args.push(rusqlite::types::Value::Integer(last_seq));
            args.push(rusqlite::types::Value::Integer(BATCH_SIZE as i64));

            let batch: Vec<(i64, String, Vec<u8>)> = {
                let conn = self.conn.lock().unwrap();
                let mut st = conn.prepare(&sql).map_err(db)?;
                let rows = st.query_map(params_from_iter(args.iter()), |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).map_err(db)?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db)?
            };
            let batch_len = batch.len();
            if batch_len == 0 {
                break;
            }
            last_seq = batch.last().unwrap().0;
            for (_, id, blob) in batch {
                each(&id, &blob_to_f32(&blob));
            }
            if batch_len < BATCH_SIZE {
                break;
            }
        }
        Ok(())
    }

    /// Ids matching an FTS5 expression, best first (bm25). `None` when this SQLite has no FTS5.
    pub fn memory_fts(&self, expr: &str, f: &MemoryFilter, limit: usize) -> Result<Option<Vec<String>>> {
        if !self.fts {
            return Ok(None);
        }
        let (cond, mut args) = where_of(f, "m.");
        args.insert(0, expr.to_string());
        let sql = format!(
            "SELECT m.id FROM memories_fts JOIN memories m ON m.seq = memories_fts.rowid
             WHERE memories_fts MATCH ? AND {cond} ORDER BY bm25(memories_fts), m.id LIMIT {limit}"
        );
        let conn = self.conn.lock().unwrap();
        let mut st = conn.prepare(&sql).map_err(db)?;
        let rows = st.query_map(params_from_iter(args.iter()), |r| r.get::<_, String>(0)).map_err(db)?;
        Ok(Some(rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mem(id: &str, text: &str) -> Memory {
        Memory {
            id: id.into(),
            text: text.into(),
            kind: "fact".into(),
            scope: "all".into(),
            pinned: false,
            session_id: None,
            created_at: "2026-01-01T00:00:00Z".into(),
            updated_at: "2026-01-01T00:00:00Z".into(),
            last_used_at: None,
            due_at: None,
            status: "active".into(),
            has_embedding: false,
        }
    }

    #[test]
    fn the_bundled_sqlite_has_fts5() {
        // The brief's check: a plain fts5 table can be created and queried.
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE VIRTUAL TABLE t USING fts5(x); INSERT INTO t(x) VALUES ('ciao mondo');").unwrap();
        let n: i64 = conn.query_row("SELECT count(*) FROM t WHERE t MATCH 'mondo'", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 1);
        assert!(Store::in_memory().unwrap().fts);
    }

    #[test]
    fn migration_is_idempotent_and_indexes_rows_that_predate_the_index() {
        let conn = Connection::open_in_memory().unwrap();
        // A database from before the FTS index: the table exists with rows, the index does not.
        conn.execute_batch(
            "CREATE TABLE memories (seq INTEGER PRIMARY KEY AUTOINCREMENT, id TEXT NOT NULL UNIQUE, text TEXT NOT NULL, kind TEXT NOT NULL DEFAULT 'fact',
              scope TEXT NOT NULL DEFAULT 'all', pinned INTEGER NOT NULL DEFAULT 0, session_id TEXT, created_at TEXT NOT NULL, updated_at TEXT NOT NULL,
              last_used_at TEXT, due_at TEXT, status TEXT NOT NULL DEFAULT 'active', embedding BLOB, embedding_model TEXT);
             INSERT INTO memories (id, text, created_at, updated_at) VALUES ('mem_old', 'amo il caffè', 'x', 'x');",
        )
        .unwrap();
        assert!(migrate(&conn).unwrap());
        assert!(migrate(&conn).unwrap());
        let n: i64 = conn.query_row("SELECT count(*) FROM memories_fts WHERE memories_fts MATCH 'caffe'", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 1, "diacritics are folded and the old row is indexed");
    }

    #[test]
    fn crud_filter_and_index_follow_the_rows() {
        let s = Store::in_memory().unwrap();
        s.memory_insert(&mem("a", "mi chiamo Anna")).unwrap();
        let mut b = mem("b", "preferisco risposte brevi");
        b.scope = "operator".into();
        b.status = "proposed".into();
        s.memory_insert(&b).unwrap();
        assert_eq!(s.memory_list(&MemoryFilter::default()).unwrap().len(), 2);
        let f = MemoryFilter { agent: Some("other".into()), ..Default::default() };
        assert_eq!(s.memory_list(&f).unwrap().iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["a"]);
        let f = MemoryFilter { statuses: vec!["proposed".into()], ..Default::default() };
        assert_eq!(s.memory_list(&f).unwrap()[0].id, "b");
        // FTS follows updates and deletes.
        let all = MemoryFilter::default();
        assert_eq!(s.memory_fts("\"anna\"", &all, 5).unwrap().unwrap(), ["a"]);
        let mut a = s.memory_get("a").unwrap().unwrap();
        a.text = "mi chiamo Marta".into();
        assert!(s.memory_save(&a).unwrap());
        assert!(s.memory_fts("\"anna\"", &all, 5).unwrap().unwrap().is_empty());
        assert_eq!(s.memory_fts("\"marta\"", &all, 5).unwrap().unwrap(), ["a"]);
        assert!(s.memory_delete("a").unwrap());
        assert!(s.memory_fts("\"marta\"", &all, 5).unwrap().unwrap().is_empty());
        assert_eq!(s.memory_delete_all().unwrap(), 1);
    }

    #[test]
    fn embeddings_roundtrip_and_a_changed_text_drops_them() {
        let s = Store::in_memory().unwrap();
        s.memory_insert(&mem("a", "uno")).unwrap();
        assert_eq!(s.memory_missing_embeddings("m1", 10).unwrap().len(), 1);
        s.memory_set_embedding("a", "m1", &[0.5, -1.0, 2.0]).unwrap();
        assert!(s.memory_missing_embeddings("m1", 10).unwrap().is_empty());
        assert_eq!(s.memory_missing_embeddings("m2", 10).unwrap().len(), 1, "another model needs its own vector");
        let got = s.memory_embeddings(&MemoryFilter::default(), "m1").unwrap();
        assert_eq!(got, vec![("a".to_string(), vec![0.5, -1.0, 2.0])]);
        assert!(s.memory_get("a").unwrap().unwrap().has_embedding);
        let mut a = s.memory_get("a").unwrap().unwrap();
        a.pinned = true;
        s.memory_save(&a).unwrap();
        assert!(s.memory_get("a").unwrap().unwrap().has_embedding, "same text keeps its vector");
        a.text = "due".into();
        s.memory_save(&a).unwrap();
        assert!(!s.memory_get("a").unwrap().unwrap().has_embedding);
    }

    #[test]
    fn memory_has_embeddings_respects_filter_and_model() {
        let s = Store::in_memory().unwrap();
        let all = MemoryFilter::default();
        assert!(!s.memory_has_embeddings(&all, "m1").unwrap());

        let mut a = mem("a", "nota operatore");
        a.scope = "operator".into();
        a.kind = "preference".into();
        a.pinned = true;
        s.memory_insert(&a).unwrap();
        assert!(!s.memory_has_embeddings(&all, "m1").unwrap(), "null embedding does not match");

        s.memory_set_embedding("a", "m1", &[1.0, 0.0]).unwrap();
        assert!(s.memory_has_embeddings(&all, "m1").unwrap());
        assert!(!s.memory_has_embeddings(&all, "m2").unwrap(), "wrong model");
        assert!(s.memory_has_embeddings(&MemoryFilter { agent: Some("operator".into()), ..Default::default() }, "m1").unwrap());
        assert!(
            !s.memory_has_embeddings(&MemoryFilter { agent: Some("coder".into()), ..Default::default() }, "m1").unwrap(),
            "different agent scope"
        );
        assert!(
            !s.memory_has_embeddings(&MemoryFilter { statuses: vec!["proposed".into()], ..Default::default() }, "m1").unwrap(),
            "different status"
        );
        assert!(
            !s.memory_has_embeddings(&MemoryFilter { kind: Some("fact".into()), ..Default::default() }, "m1").unwrap(),
            "different kind"
        );
        assert!(
            !s.memory_has_embeddings(&MemoryFilter { pinned: Some(false), ..Default::default() }, "m1").unwrap(),
            "pinned filter mismatch"
        );

        a.text = "testo cambiato".into();
        s.memory_save(&a).unwrap();
        assert!(!s.memory_has_embeddings(&all, "m1").unwrap(), "text edit clears embedding");
    }

    #[test]
    fn memory_get_batch_handles_empty_missing_and_chunked_inputs() {
        use std::sync::{Arc, Mutex};
        let s = Store::in_memory().unwrap();
        for i in 0..520usize {
            s.memory_insert(&mem(&format!("m_{i:04}"), &format!("testo {i}"))).unwrap();
        }

        let log = Arc::new(Mutex::new(Vec::new()));
        s.trace_sql(Some(log.clone()));
        assert!(s.memory_get_batch(&[]).unwrap().is_empty());
        assert!(log.lock().unwrap().is_empty(), "empty input executes zero SQL statements");

        let wanted = vec!["m_0010".into(), "missing".into(), "m_0002".into(), "m_0005".into()];
        let got = s.memory_get_batch(&wanted).unwrap();
        let stmts = log.lock().unwrap().clone();
        assert_eq!(stmts.len(), 1, "expected 1 SQL statement, got {stmts:?}");
        assert!(stmts[0].contains("WHERE id IN ("), "unexpected SQL: {}", stmts[0]);
        let mut got_ids: Vec<String> = got.into_iter().map(|m| m.id).collect();
        got_ids.sort();
        assert_eq!(got_ids, vec!["m_0002", "m_0005", "m_0010"]);

        let many: Vec<String> = (0..520usize).map(|i| format!("m_{i:04}")).collect();
        assert_eq!(s.memory_get_batch(&many).unwrap().len(), 520);
        s.trace_sql(None);
    }

    #[test]
    fn memory_touch_is_noop_when_empty_and_batches_writes() {
        use std::sync::{Arc, Mutex};
        let s = Store::in_memory().unwrap();
        for i in 0..520usize {
            s.memory_insert(&mem(&format!("t_{i:04}"), &format!("nota {i}"))).unwrap();
        }

        let log = Arc::new(Mutex::new(Vec::new()));
        s.trace_sql(Some(log.clone()));
        s.memory_touch(&[], "2026-06-01T00:00:00Z").unwrap();
        assert!(log.lock().unwrap().is_empty(), "empty slice performs zero writes");

        let small: Vec<String> = (0..10usize).map(|i| format!("t_{i:04}")).collect();
        s.memory_touch(&small, "2026-06-01T00:00:00Z").unwrap();
        {
            let stmts = log.lock().unwrap();
            assert_eq!(stmts.len(), 1, "expected single UPDATE statement, got {stmts:?}");
            assert!(stmts[0].starts_with("UPDATE memories SET last_used_at = ?1 WHERE id IN ("));
        }
        for i in 0..10usize {
            assert_eq!(s.memory_get(&format!("t_{i:04}")).unwrap().unwrap().last_used_at.as_deref(), Some("2026-06-01T00:00:00Z"));
        }
        assert_eq!(s.memory_get("t_0010").unwrap().unwrap().last_used_at, None);

        log.lock().unwrap().clear();
        let all: Vec<String> = (0..520usize).map(|i| format!("t_{i:04}")).collect();
        s.memory_touch(&all, "2026-06-02T00:00:00Z").unwrap();
        {
            let stmts = log.lock().unwrap();
            let updates = stmts.iter().filter(|q| q.starts_with("UPDATE memories SET last_used_at = ?1 WHERE id IN (")).count();
            let commits = stmts.iter().filter(|q| q.eq_ignore_ascii_case("COMMIT")).count();
            assert_eq!(updates, 2, "520 IDs should chunk into 2 batches of <=500: {stmts:?}");
            assert_eq!(commits, 1, "chunked batches must commit in a single transaction: {stmts:?}");
        }
        assert_eq!(s.memory_get("t_0000").unwrap().unwrap().last_used_at.as_deref(), Some("2026-06-02T00:00:00Z"));
        assert_eq!(s.memory_get("t_0519").unwrap().unwrap().last_used_at.as_deref(), Some("2026-06-02T00:00:00Z"));
        s.trace_sql(None);
    }

    #[test]
    fn memory_scan_embeddings_paginates_across_batches_and_releases_lock_before_callback() {
        let s = Store::in_memory().unwrap();
        // Bulk-seed 600 memories in one transaction:
        // - 512 active memories for model "m1" (exact multiple of 256 batch size)
        // - 38 active memories for model "m1" with scope "operator" (total 550 > 2 batches)
        // - 30 active memories for model "m2"
        // - 20 proposed memories for model "m1"
        {
            let mut conn = s.conn.lock().unwrap();
            let tx = conn.transaction().unwrap();
            {
                let mut st = tx
                    .prepare(
                        "INSERT INTO memories (id, text, kind, scope, pinned, created_at, updated_at, status, embedding, embedding_model)
                         VALUES (?1, ?2, 'fact', ?3, 0, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', ?4, ?5, ?6)",
                    )
                    .unwrap();
                for i in 0..600usize {
                    let (scope, status, model) = if i < 512 {
                        ("all", "active", "m1")
                    } else if i < 550 {
                        ("operator", "active", "m1")
                    } else if i < 580 {
                        ("all", "active", "m2")
                    } else {
                        ("all", "proposed", "m1")
                    };
                    let blob = f32_to_blob(&[i as f32, 1.0]);
                    st.execute(params![format!("m_{i:04}"), format!("nota {i}"), scope, status, blob, model]).unwrap();
                }
            }
            tx.commit().unwrap();
        }

        // Exact 2-batch multiple (512 rows): scope = 'all' when agent = "other", status = "active", model = "m1".
        let exact_filter = MemoryFilter { statuses: vec!["active".into()], agent: Some("other".into()), ..Default::default() };
        let mut seen_exact = Vec::new();
        s.memory_scan_embeddings(&exact_filter, "m1", |id, v| seen_exact.push((id.to_string(), v.to_vec()))).unwrap();
        let expected_exact: Vec<(String, Vec<f32>)> = (0..512usize).map(|i| (format!("m_{i:04}"), vec![i as f32, 1.0])).collect();
        assert_eq!(seen_exact, expected_exact, "exact batch multiple (512) must scan cleanly without drops or duplicates");

        // Non-multiple across 3 batches (550 rows): agent = "operator" sees both 'all' and 'operator'.
        let op_filter = MemoryFilter { statuses: vec!["active".into()], agent: Some("operator".into()), ..Default::default() };
        let mut seen_op = Vec::new();
        s.memory_scan_embeddings(&op_filter, "m1", |id, v| {
            // Re-acquiring Store.conn inside the callback would deadlock if the mutex were held.
            if seen_op.len() % 128 == 0 {
                assert!(s.memory_get(id).unwrap().is_some());
            }
            seen_op.push((id.to_string(), v.to_vec()));
        })
        .unwrap();
        let expected_op: Vec<(String, Vec<f32>)> = (0..550usize).map(|i| (format!("m_{i:04}"), vec![i as f32, 1.0])).collect();
        assert_eq!(seen_op, expected_op, "multi-batch scan (550) must return every matching row in seq order");

        // Verify keyset pagination seeks directly on INTEGER PRIMARY KEY without a temp B-tree sort.
        let conn = s.conn.lock().unwrap();
        let mut st = conn
            .prepare(
                "EXPLAIN QUERY PLAN SELECT seq, id, embedding FROM memories NOT INDEXED
                 WHERE 1=1 AND status IN ('active') AND embedding IS NOT NULL AND embedding_model = 'm1' AND seq > 0
                 ORDER BY seq LIMIT 256",
            )
            .unwrap();
        let plan: Vec<String> = st.query_map([], |r| r.get::<_, String>(3)).unwrap().map(|r| r.unwrap()).collect();
        assert!(plan.iter().any(|l| l.contains("INTEGER PRIMARY KEY")), "expected INTEGER PRIMARY KEY seek, got: {plan:?}");
        assert!(!plan.iter().any(|l| l.contains("TEMP B-TREE")), "unexpected TEMP B-TREE sort in keyset scan: {plan:?}");
    }

    #[test]
    fn memory_set_embeddings_batches_in_one_tx_and_missing_after_advances_monotonically() {
        use std::sync::{Arc, Mutex};
        let s = Store::in_memory().unwrap();
        for i in 0..5usize {
            let mut m = mem(&format!("k_{i}"), &format!("nota {i}"));
            if i == 2 {
                m.status = "forgotten".into();
            }
            s.memory_insert(&m).unwrap();
        }
        // Row k_3 already embedded for m1, row k_4 embedded for another model m0.
        s.memory_set_embedding("k_3", "m1", &[9.0, 9.0]).unwrap();
        s.memory_set_embedding("k_4", "m0", &[8.0, 8.0]).unwrap();

        // Keyset pagination advances monotonically by seq and skips forgotten + already-embedded rows.
        let page1 = s.memory_missing_embeddings_after("m1", 0, 2).unwrap();
        assert_eq!(page1.len(), 2);
        assert_eq!(page1.iter().map(|(_, id, _)| id.as_str()).collect::<Vec<_>>(), ["k_0", "k_1"]);
        assert!(page1[0].0 < page1[1].0);

        let page2 = s.memory_missing_embeddings_after("m1", page1.last().unwrap().0, 2).unwrap();
        assert_eq!(page2.len(), 1);
        assert_eq!(page2[0].1, "k_4");
        assert!(page2[0].0 > page1[1].0);

        let page3 = s.memory_missing_embeddings_after("m1", page2.last().unwrap().0, 2).unwrap();
        assert!(page3.is_empty());

        // Empty batch is a no-op; non-empty batch writes atomically in one COMMIT.
        let log = Arc::new(Mutex::new(Vec::new()));
        s.trace_sql(Some(log.clone()));
        s.memory_set_embeddings("m1", &[]).unwrap();
        assert!(log.lock().unwrap().is_empty(), "empty batch should execute zero SQL statements");

        let batch = vec![("k_0".to_string(), vec![1.0, 0.0]), ("k_1".to_string(), vec![0.0, 1.0]), ("k_4".to_string(), vec![0.5, 0.5])];
        s.memory_set_embeddings("m1", &batch).unwrap();
        {
            let stmts = log.lock().unwrap();
            let commits = stmts.iter().filter(|q| q.eq_ignore_ascii_case("COMMIT")).count();
            assert_eq!(commits, 1, "expected a single COMMIT for the batch, got: {stmts:?}");
        }
        s.trace_sql(None);

        assert!(s.memory_missing_embeddings_after("m1", 0, 10).unwrap().is_empty());
        assert_eq!(s.memory_embeddings(&MemoryFilter::default(), "m1").unwrap().len(), 4);

        // Verify EXPLAIN QUERY PLAN uses INTEGER PRIMARY KEY and has no TEMP B-TREE sort.
        let conn = s.conn.lock().unwrap();
        let mut st = conn
            .prepare(
                "EXPLAIN QUERY PLAN SELECT seq, id, text FROM memories
                 WHERE status != 'forgotten' AND (embedding IS NULL OR embedding_model IS NOT 'm1') AND seq > 0
                 ORDER BY seq LIMIT 16",
            )
            .unwrap();
        let plan: Vec<String> = st.query_map([], |r| r.get::<_, String>(3)).unwrap().map(|r| r.unwrap()).collect();
        assert!(plan.iter().any(|l| l.contains("INTEGER PRIMARY KEY")), "expected INTEGER PRIMARY KEY seek, got: {plan:?}");
        assert!(!plan.iter().any(|l| l.contains("TEMP B-TREE")), "unexpected TEMP B-TREE sort: {plan:?}");
    }
}
