//! Storage of the knowledge base: collections, documents and their passages (chunks), the FTS5
//! index on the passages (when the bundled SQLite has it) and the optional embedding vectors.
//! Ranking and ingestion live in [`crate::kb`].
//!
//! Deleting a collection deletes its documents, deleting a document deletes its passages (foreign
//! keys with `ON DELETE CASCADE`; the triggers keep the FTS index in step).

use super::memory::{blob_to_f32, f32_to_blob};
use super::{db, Store};
use aiw_core::api::{KbCollection, KbDocument, KbWatchedFolder};
use aiw_core::Result;
use rusqlite::{params, params_from_iter, Connection, OptionalExtension};
use std::collections::HashSet;

const DOC_COLUMNS: &str =
    "d.id, d.collection_id, d.name, d.source, d.mime, d.size, d.sha256, d.status, d.error, d.chunk_count, d.created_at,
     (SELECT count(*) FROM kb_chunks c WHERE c.document_id = d.id AND c.vector IS NOT NULL)";

/// Lightweight collection identity (`id`, `name`) and retrieval settings used for search scoping
/// and prompts without running document/chunk count subqueries.
#[derive(Debug, Clone, PartialEq)]
pub struct KbCollectionRef {
    pub id: String,
    pub name: String,
    pub top_k: usize,
    pub min_similarity: f32,
}

/// Per-collection RAG parameters persisted on `kb_collections`.
#[derive(Debug, Clone, Copy)]
pub struct KbRagParams {
    pub chunk_size: usize,
    pub chunk_overlap: usize,
    pub top_k: usize,
    pub min_similarity: f32,
}

/// A passage with the names needed to show it.
#[derive(Debug, Clone, PartialEq)]
pub struct KbChunkRow {
    pub id: String,
    pub document_id: String,
    pub document_name: String,
    pub collection_id: String,
    pub collection_name: String,
    pub seq: usize,
    pub text: String,
}

/// Which passages a search looks at: only those of documents that are ready, in these collections
/// (empty = every collection).
#[derive(Debug, Clone, Default)]
pub struct KbFilter {
    pub collections: Vec<String>,
}

/// Prepared content for a document ready to be committed in a batch transaction.
#[derive(Debug, Clone)]
pub enum KbPreparedContent {
    Ready(Vec<(String, String)>),
    Failed(String),
}

/// A document whose file bytes have already been read, hashed, extracted, and chunked outside the
/// SQLite mutex.
#[derive(Debug, Clone)]
pub struct KbPreparedDocument {
    pub id: String,
    pub name: String,
    pub source: String,
    pub mime: String,
    pub size: u64,
    pub sha256: String,
    pub created_at: String,
    pub folder_id: Option<String>,
    pub mtime_ns: Option<i64>,
    pub content: KbPreparedContent,
}

/// Lightweight metadata for incremental folder sync comparison.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KbFolderDocMeta {
    pub id: String,
    pub source: String,
    pub size: u64,
    pub mtime_ns: Option<i64>,
    pub sha256: String,
    pub status: String,
    pub folder_id: Option<String>,
}

/// Result of committing one prepared document inside [`Store::kb_ingest_batch`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KbIngestOutcome {
    Added,
    Replaced,
    Unchanged,
    Failed,
}

/// `(where clause, parameters)`: every value is a bound parameter. Aliases: `c` chunks, `d` documents.
fn where_of(f: &KbFilter) -> (String, Vec<String>) {
    let mut cond = "d.status = 'ready'".to_string();
    let mut args = vec![];
    if !f.collections.is_empty() {
        cond.push_str(&format!(" AND d.collection_id IN ({})", vec!["?"; f.collections.len()].join(",")));
        args.extend(f.collections.iter().cloned());
    }
    (cond, args)
}

fn doc_row(r: &rusqlite::Row) -> rusqlite::Result<KbDocument> {
    Ok(KbDocument {
        id: r.get(0)?,
        collection_id: r.get(1)?,
        name: r.get(2)?,
        source: r.get(3)?,
        mime: r.get(4)?,
        size: r.get::<_, i64>(5)? as u64,
        sha256: r.get(6)?,
        status: r.get(7)?,
        error: r.get(8)?,
        chunks: r.get::<_, i64>(9)? as usize,
        created_at: r.get(10)?,
        embedded_chunks: r.get::<_, i64>(11)? as usize,
    })
}

fn chunk_row(r: &rusqlite::Row) -> rusqlite::Result<KbChunkRow> {
    Ok(KbChunkRow {
        id: r.get(0)?,
        document_id: r.get(1)?,
        document_name: r.get(2)?,
        collection_id: r.get(3)?,
        collection_name: r.get(4)?,
        seq: r.get::<_, i64>(5)? as usize,
        text: r.get(6)?,
    })
}

/// Creates the tables and, when this SQLite has FTS5, the index kept in step by triggers. Every
/// statement is `IF NOT EXISTS`: it runs on each start and leaves an existing database alone.
/// Documents left `indexing` by a previous run are marked failed (no job survives a restart).
/// Returns whether the full-text index is available.
pub(super) fn migrate(conn: &Connection) -> Result<bool> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS kb_collections (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            description TEXT NOT NULL DEFAULT '',
            created_at TEXT NOT NULL
         );
         CREATE TABLE IF NOT EXISTS kb_documents (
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
         CREATE INDEX IF NOT EXISTS kb_documents_collection ON kb_documents(collection_id, created_at);
         CREATE TABLE IF NOT EXISTS kb_chunks (
            rid INTEGER PRIMARY KEY AUTOINCREMENT,
            id TEXT NOT NULL UNIQUE,
            document_id TEXT NOT NULL REFERENCES kb_documents(id) ON DELETE CASCADE,
            seq INTEGER NOT NULL,
            text TEXT NOT NULL,
            vector BLOB,
            embedding_model TEXT
         );
         CREATE INDEX IF NOT EXISTS kb_chunks_document ON kb_chunks(document_id, seq);",
    )
    .map_err(db)?;
    conn.execute(
        "UPDATE kb_documents SET status = 'failed', error = 'Interrotto da un riavvio: aggiungilo di nuovo.' WHERE status = 'indexing'",
        [],
    )
    .map_err(db)?;
    let existed: bool = conn
        .query_row("SELECT 1 FROM sqlite_master WHERE name = 'kb_chunks_fts'", [], |_| Ok(true))
        .optional()
        .map_err(db)?
        .unwrap_or(false);
    let fts = conn
        .execute_batch(
            "CREATE VIRTUAL TABLE IF NOT EXISTS kb_chunks_fts USING fts5(text, content='kb_chunks', content_rowid='rid', tokenize='unicode61 remove_diacritics 2');
             CREATE TRIGGER IF NOT EXISTS kb_chunks_ai AFTER INSERT ON kb_chunks BEGIN
               INSERT INTO kb_chunks_fts(rowid, text) VALUES (new.rid, new.text);
             END;
             CREATE TRIGGER IF NOT EXISTS kb_chunks_ad AFTER DELETE ON kb_chunks BEGIN
               INSERT INTO kb_chunks_fts(kb_chunks_fts, rowid, text) VALUES ('delete', old.rid, old.text);
             END;",
        )
        .is_ok();
    if fts && !existed {
        conn.execute("INSERT INTO kb_chunks_fts(kb_chunks_fts) VALUES ('rebuild')", []).map_err(db)?;
    }
    Ok(fts)
}

const KB_CHUNKS_FTS_TRIGGERS: &str = "
    CREATE TRIGGER IF NOT EXISTS kb_chunks_ai AFTER INSERT ON kb_chunks BEGIN
      INSERT INTO kb_chunks_fts(rowid, text) VALUES (new.rid, new.text);
    END;
    CREATE TRIGGER IF NOT EXISTS kb_chunks_ad AFTER DELETE ON kb_chunks BEGIN
      INSERT INTO kb_chunks_fts(kb_chunks_fts, rowid, text) VALUES ('delete', old.rid, old.text);
    END;
";

/// Idempotent schema migration that recreates `kb_chunks_fts` with `prefix='2 3'`, restores its
/// triggers, and rebuilds the index from `kb_chunks`.
pub(super) fn migrate_fts_prefix(conn: &Connection) -> Result<()> {
    let current_sql: Option<String> = conn
        .query_row("SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'kb_chunks_fts'", [], |r| r.get(0))
        .optional()
        .map_err(db)?;
    if current_sql.as_deref().is_some_and(|s| s.contains("prefix='2 3'")) {
        conn.execute_batch(KB_CHUNKS_FTS_TRIGGERS).map_err(db)?;
        return Ok(());
    }
    let fts_ok = conn
        .execute_batch(
            "DROP TRIGGER IF EXISTS kb_chunks_ai;
             DROP TRIGGER IF EXISTS kb_chunks_ad;
             DROP TABLE IF EXISTS kb_chunks_fts;
             CREATE VIRTUAL TABLE kb_chunks_fts USING fts5(text, content='kb_chunks', content_rowid='rid', tokenize='unicode61 remove_diacritics 2', prefix='2 3');",
        )
        .is_ok();
    if fts_ok {
        conn.execute_batch(KB_CHUNKS_FTS_TRIGGERS).map_err(db)?;
        conn.execute("INSERT INTO kb_chunks_fts(kb_chunks_fts) VALUES ('rebuild')", []).map_err(db)?;
    }
    Ok(())
}

/// Adds composite deduplication indexes on `kb_documents` (schema version 11).
pub(super) fn migrate_dedup_indexes(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE INDEX IF NOT EXISTS kb_documents_collection_sha256 ON kb_documents(collection_id, sha256);
         CREATE INDEX IF NOT EXISTS kb_documents_collection_source ON kb_documents(collection_id, source);",
    )
    .map_err(db)
}

/// Adds persisted watched folders (`kb_watched_folders`) and incremental sync metadata columns
/// (`folder_id`, `mtime_ns`) on `kb_documents` (schema version 16). Idempotent.
pub(super) fn migrate_watched_folders(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS kb_watched_folders (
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
         CREATE INDEX IF NOT EXISTS kb_watched_folders_collection ON kb_watched_folders(collection_id, created_at);",
    )
    .map_err(db)?;
    let existing_cols: HashSet<String> = {
        let mut st = conn.prepare("PRAGMA table_info(kb_documents)").map_err(db)?;
        let rows = st.query_map([], |r| r.get::<_, String>(1)).map_err(db)?;
        rows.collect::<std::result::Result<_, _>>().map_err(db)?
    };
    for (col, ddl) in [
        ("folder_id", "ALTER TABLE kb_documents ADD COLUMN folder_id TEXT REFERENCES kb_watched_folders(id) ON DELETE SET NULL"),
        ("mtime_ns", "ALTER TABLE kb_documents ADD COLUMN mtime_ns INTEGER"),
    ] {
        if !existing_cols.contains(col) {
            conn.execute_batch(ddl).map_err(db)?;
        }
    }
    conn.execute_batch("CREATE INDEX IF NOT EXISTS kb_documents_folder ON kb_documents(folder_id, source);").map_err(db)
}

/// Idempotently adds per-collection RAG configuration columns to `kb_collections` (schema version 19).
pub(super) fn migrate_rag_settings(conn: &Connection) -> Result<()> {
    let existing_cols: std::collections::HashSet<String> = {
        let mut st = conn.prepare("PRAGMA table_info(kb_collections)").map_err(db)?;
        let rows = st.query_map([], |r| r.get::<_, String>(1)).map_err(db)?;
        rows.collect::<std::result::Result<_, _>>().map_err(db)?
    };
    let add_cols = [
        ("chunk_size", "ALTER TABLE kb_collections ADD COLUMN chunk_size INTEGER NOT NULL DEFAULT 1200"),
        ("chunk_overlap", "ALTER TABLE kb_collections ADD COLUMN chunk_overlap INTEGER NOT NULL DEFAULT 150"),
        ("top_k", "ALTER TABLE kb_collections ADD COLUMN top_k INTEGER NOT NULL DEFAULT 5"),
        ("min_similarity", "ALTER TABLE kb_collections ADD COLUMN min_similarity REAL NOT NULL DEFAULT 0.25"),
    ];
    for (col, sql) in add_cols {
        if !existing_cols.contains(col) {
            conn.execute(sql, []).map_err(db)?;
        }
    }
    Ok(())
}

fn insert_document(conn: &Connection, d: &KbDocument, folder_id: Option<&str>, mtime_ns: Option<i64>) -> Result<()> {
    conn.execute(
        "INSERT INTO kb_documents (id, collection_id, name, source, mime, size, sha256, status, error, chunk_count, created_at, folder_id, mtime_ns)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
        params![
            d.id,
            d.collection_id,
            d.name,
            d.source,
            d.mime,
            d.size as i64,
            d.sha256,
            d.status,
            d.error,
            d.chunks as i64,
            d.created_at,
            folder_id,
            mtime_ns
        ],
    )
    .map_err(db)?;
    Ok(())
}

fn insert_chunks(conn: &Connection, document_id: &str, chunks: &[(String, String)]) -> Result<()> {
    let mut ins = conn.prepare_cached("INSERT INTO kb_chunks (id, document_id, seq, text) VALUES (?1, ?2, ?3, ?4)").map_err(db)?;
    for (i, (id, text)) in chunks.iter().enumerate() {
        ins.execute(params![id, document_id, (i + 1) as i64, text]).map_err(db)?;
    }
    Ok(())
}

/// What the knowledge base does at every start, whatever the schema version: documents left `indexing` by a previous
/// run are marked failed (no job survives a restart). Returns whether the full-text index is there.
pub(super) fn start(conn: &Connection) -> Result<bool> {
    conn.execute(
        "UPDATE kb_documents SET status = 'failed', error = 'Interrotto da un riavvio: aggiungilo di nuovo.' WHERE status = 'indexing'",
        [],
    )
    .map_err(db)?;
    Ok(conn
        .query_row("SELECT 1 FROM sqlite_master WHERE name = 'kb_chunks_fts'", [], |_| Ok(true))
        .optional()
        .map_err(db)?
        .unwrap_or(false))
}

impl Store {
    // ------------------------------------------------------------ collections
    pub fn kb_collection_insert(&self, c: &KbCollection) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO kb_collections (id, name, description, created_at, chunk_size, chunk_overlap, top_k, min_similarity)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                c.id,
                c.name,
                c.description,
                c.created_at,
                c.chunk_size as i64,
                c.chunk_overlap as i64,
                c.top_k as i64,
                f64::from(c.min_similarity)
            ],
        )
        .map_err(db)?;
        Ok(())
    }

    fn collections_where(&self, cond: &str, args: &[&str]) -> Result<Vec<KbCollection>> {
        #[cfg(test)]
        self.kb_count_queries.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let sql = format!(
            "SELECT k.id, k.name, k.description, k.created_at,
                    (SELECT count(*) FROM kb_documents d WHERE d.collection_id = k.id),
                    (SELECT count(*) FROM kb_chunks c JOIN kb_documents d ON d.id = c.document_id WHERE d.collection_id = k.id AND d.status = 'ready'),
                    (SELECT count(*) FROM kb_chunks c JOIN kb_documents d ON d.id = c.document_id WHERE d.collection_id = k.id AND d.status = 'ready' AND c.vector IS NOT NULL),
                    k.chunk_size, k.chunk_overlap, k.top_k, k.min_similarity
             FROM kb_collections k WHERE {cond} ORDER BY k.created_at, k.id"
        );
        let conn = self.conn.lock().unwrap();
        let mut st = conn.prepare(&sql).map_err(db)?;
        let rows = st
            .query_map(params_from_iter(args.iter()), |r| {
                Ok(KbCollection {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    description: r.get(2)?,
                    created_at: r.get(3)?,
                    documents: r.get::<_, i64>(4)? as usize,
                    chunks: r.get::<_, i64>(5)? as usize,
                    embedded_chunks: r.get::<_, i64>(6)? as usize,
                    chunk_size: r.get::<_, i64>(7)? as usize,
                    chunk_overlap: r.get::<_, i64>(8)? as usize,
                    top_k: r.get::<_, i64>(9)? as usize,
                    min_similarity: r.get::<_, f64>(10)? as f32,
                })
            })
            .map_err(db)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db)
    }

    /// All collections as lightweight references without running count subqueries.
    pub fn kb_collection_refs(&self) -> Result<Vec<KbCollectionRef>> {
        #[cfg(test)]
        self.kb_scope_queries.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let conn = self.conn.lock().unwrap();
        let mut st = conn.prepare("SELECT id, name, top_k, min_similarity FROM kb_collections ORDER BY created_at, id").map_err(db)?;
        let rows = st
            .query_map([], |r| {
                Ok(KbCollectionRef {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    top_k: r.get::<_, i64>(2)? as usize,
                    min_similarity: r.get::<_, f64>(3)? as f32,
                })
            })
            .map_err(db)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db)
    }

    /// Lightweight references for the listed collection ids that exist.
    pub fn kb_collection_refs_by_ids(&self, ids: &[String]) -> Result<Vec<KbCollectionRef>> {
        #[cfg(test)]
        self.kb_scope_queries.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if ids.is_empty() {
            return Ok(vec![]);
        }
        let sql = format!(
            "SELECT id, name, top_k, min_similarity FROM kb_collections WHERE id IN ({}) ORDER BY created_at, id",
            vec!["?"; ids.len()].join(",")
        );
        let conn = self.conn.lock().unwrap();
        let mut st = conn.prepare(&sql).map_err(db)?;
        let rows = st
            .query_map(params_from_iter(ids.iter()), |r| {
                Ok(KbCollectionRef {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    top_k: r.get::<_, i64>(2)? as usize,
                    min_similarity: r.get::<_, f64>(3)? as f32,
                })
            })
            .map_err(db)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db)
    }

    /// Lightweight lookup of a single collection by id, or by name ignoring case.
    pub fn kb_collection_ref(&self, id_or_name: &str) -> Result<Option<KbCollectionRef>> {
        let conn = self.conn.lock().unwrap();
        if let Some(c) = conn
            .query_row("SELECT id, name, top_k, min_similarity FROM kb_collections WHERE id = ?1", [id_or_name], |r| {
                Ok(KbCollectionRef {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    top_k: r.get::<_, i64>(2)? as usize,
                    min_similarity: r.get::<_, f64>(3)? as f32,
                })
            })
            .optional()
            .map_err(db)?
        {
            return Ok(Some(c));
        }
        conn.query_row(
            "SELECT id, name, top_k, min_similarity FROM kb_collections WHERE lower(name) = lower(?1) ORDER BY created_at, id LIMIT 1",
            [id_or_name],
            |r| {
                Ok(KbCollectionRef {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    top_k: r.get::<_, i64>(2)? as usize,
                    min_similarity: r.get::<_, f64>(3)? as f32,
                })
            },
        )
        .optional()
        .map_err(db)
    }

    /// Whether at least one ready passage exists in any of the given collections.
    pub fn kb_has_ready_chunks(&self, collection_ids: &[String]) -> Result<bool> {
        if collection_ids.is_empty() {
            return Ok(false);
        }
        let sql = format!(
            "SELECT EXISTS(
                 SELECT 1 FROM kb_chunks c
                 JOIN kb_documents d ON d.id = c.document_id
                 WHERE d.status = 'ready' AND d.collection_id IN ({})
             )",
            vec!["?"; collection_ids.len()].join(",")
        );
        let conn = self.conn.lock().unwrap();
        conn.query_row(&sql, params_from_iter(collection_ids.iter()), |r| r.get::<_, i64>(0)).map(|v| v != 0).map_err(db)
    }

    #[cfg(test)]
    pub(crate) fn kb_fts_ddl(&self) -> Option<String> {
        let conn = self.conn.lock().unwrap();
        conn.query_row("SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'kb_chunks_fts'", [], |r| r.get(0))
            .optional()
            .unwrap()
    }

    pub fn kb_collections(&self) -> Result<Vec<KbCollection>> {
        self.collections_where("1=1", &[])
    }

    pub fn kb_collection(&self, id: &str) -> Result<Option<KbCollection>> {
        Ok(self.collections_where("k.id = ?", &[id])?.into_iter().next())
    }

    /// A collection by name, ignoring case.
    pub fn kb_collection_by_name(&self, name: &str) -> Result<Option<KbCollection>> {
        Ok(self.collections_where("lower(k.name) = lower(?)", &[name])?.into_iter().next())
    }

    pub fn kb_collection_update(&self, id: &str, name: &str, description: &str, rag: KbRagParams) -> Result<bool> {
        let conn = self.conn.lock().unwrap();
        Ok(conn
            .execute(
                "UPDATE kb_collections
                 SET name = ?2, description = ?3, chunk_size = ?4, chunk_overlap = ?5, top_k = ?6, min_similarity = ?7
                 WHERE id = ?1",
                params![
                    id,
                    name,
                    description,
                    rag.chunk_size as i64,
                    rag.chunk_overlap as i64,
                    rag.top_k as i64,
                    f64::from(rag.min_similarity)
                ],
            )
            .map_err(db)?
            > 0)
    }

    pub fn kb_collection_delete(&self, id: &str) -> Result<bool> {
        let conn = self.conn.lock().unwrap();
        Ok(conn.execute("DELETE FROM kb_collections WHERE id = ?1", [id]).map_err(db)? > 0)
    }

    // ------------------------------------------------------------ documents
    pub fn kb_document_insert(&self, d: &KbDocument) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        insert_document(&conn, d, None, None)
    }

    /// Documents in the order they were added. `created_at` only has millisecond resolution and
    /// ids end in random characters, so two documents added in the same millisecond would come
    /// out in a random order: `rowid` (assigned in insertion order) breaks the tie.
    fn documents_where(&self, cond: &str, args: &[&str]) -> Result<Vec<KbDocument>> {
        let sql = format!("SELECT {DOC_COLUMNS} FROM kb_documents d WHERE {cond} ORDER BY d.created_at, d.rowid");
        let conn = self.conn.lock().unwrap();
        let mut st = conn.prepare(&sql).map_err(db)?;
        let rows = st.query_map(params_from_iter(args.iter()), doc_row).map_err(db)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db)
    }

    fn document_where_one(&self, cond: &str, args: &[&str]) -> Result<Option<KbDocument>> {
        let sql = format!("SELECT {DOC_COLUMNS} FROM kb_documents d WHERE {cond} LIMIT 1");
        let conn = self.conn.lock().unwrap();
        conn.query_row(&sql, params_from_iter(args.iter()), doc_row).optional().map_err(db)
    }

    pub fn kb_document(&self, id: &str) -> Result<Option<KbDocument>> {
        self.document_where_one("d.id = ?", &[id])
    }

    pub fn kb_documents(&self, collection_id: &str) -> Result<Vec<KbDocument>> {
        self.documents_where("d.collection_id = ?", &[collection_id])
    }

    /// Commits a batch of prepared documents in a single SQLite transaction.
    ///
    /// Deduplication by `(collection_id, sha256)` and replacement by `(collection_id, source)`
    /// run inside the transaction so intra-batch duplicates and replacements behave identically
    /// to per-document ingestion.
    pub fn kb_ingest_batch(
        &self,
        collection_id: &str,
        batch: &[KbPreparedDocument],
        uploaded_source: &str,
    ) -> Result<Vec<KbIngestOutcome>> {
        self.kb_ingest_batch_with_force(collection_id, batch, uploaded_source, false)
    }

    /// Like [`Store::kb_ingest_batch`], but when `force_rechunk` is true, local-path documents
    /// (`item.source != uploaded_source`) bypass SHA-256 deduplication so their passages are
    /// rebuilt with updated chunking parameters.
    pub fn kb_ingest_batch_with_force(
        &self,
        collection_id: &str,
        batch: &[KbPreparedDocument],
        uploaded_source: &str,
        force_rechunk: bool,
    ) -> Result<Vec<KbIngestOutcome>> {
        if batch.is_empty() {
            return Ok(Vec::new());
        }
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction().map_err(db)?;
        let mut outcomes = Vec::with_capacity(batch.len());

        for item in batch {
            // Same content already there: nothing to do (unless that attempt had failed or
            // force_rechunk is requested for a local-path file).
            if !(force_rechunk && item.source != uploaded_source) {
                let by_hash: Option<(String, String, String)> = {
                    let mut st = tx
                        .prepare_cached("SELECT id, status, source FROM kb_documents WHERE collection_id = ?1 AND sha256 = ?2 LIMIT 1")
                        .map_err(db)?;
                    st.query_row(params![collection_id, item.sha256], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional().map_err(db)?
                };
                if let Some((existing_id, status, existing_source)) = by_hash {
                    if status != "failed" {
                        // Preserve chunks & vectors; if this is the same path from a watched folder, refresh metadata.
                        if existing_source == item.source
                            && existing_source != uploaded_source
                            && (item.folder_id.is_some() || item.mtime_ns.is_some())
                        {
                            tx.prepare_cached(
                            "UPDATE kb_documents SET folder_id = COALESCE(?2, folder_id), size = ?3, mtime_ns = COALESCE(?4, mtime_ns) WHERE id = ?1",
                        )
                        .map_err(db)?
                        .execute(params![existing_id, item.folder_id, item.size as i64, item.mtime_ns])
                        .map_err(db)?;
                        }
                        outcomes.push(KbIngestOutcome::Unchanged);
                        continue;
                    }
                    tx.prepare_cached("DELETE FROM kb_documents WHERE id = ?1").map_err(db)?.execute([&existing_id]).map_err(db)?;
                }
            }

            // A changed file at the same path takes the place of the old document.
            // It stays linked to its watched folder, or the next sync would not follow the file any more.
            let mut replaced = false;
            let mut folder_id = item.folder_id.clone();
            if item.source != uploaded_source {
                let by_source: Option<(String, Option<String>)> = {
                    let mut st = tx
                        .prepare_cached("SELECT id, folder_id FROM kb_documents WHERE collection_id = ?1 AND source = ?2 LIMIT 1")
                        .map_err(db)?;
                    st.query_row(params![collection_id, item.source], |r| Ok((r.get(0)?, r.get(1)?))).optional().map_err(db)?
                };
                if let Some((old_id, old_folder)) = by_source {
                    tx.prepare_cached("DELETE FROM kb_documents WHERE id = ?1").map_err(db)?.execute([&old_id]).map_err(db)?;
                    replaced = true;
                    folder_id = folder_id.or(old_folder);
                }
            }

            match &item.content {
                KbPreparedContent::Ready(chunks) => {
                    let doc = KbDocument {
                        id: item.id.clone(),
                        collection_id: collection_id.to_string(),
                        name: item.name.clone(),
                        source: item.source.clone(),
                        mime: item.mime.clone(),
                        size: item.size,
                        sha256: item.sha256.clone(),
                        status: "ready".into(),
                        error: None,
                        chunks: chunks.len(),
                        embedded_chunks: 0,
                        created_at: item.created_at.clone(),
                    };
                    insert_document(&tx, &doc, folder_id.as_deref(), item.mtime_ns)?;
                    insert_chunks(&tx, &doc.id, chunks)?;
                    outcomes.push(if replaced { KbIngestOutcome::Replaced } else { KbIngestOutcome::Added });
                }
                KbPreparedContent::Failed(reason) => {
                    let doc = KbDocument {
                        id: item.id.clone(),
                        collection_id: collection_id.to_string(),
                        name: item.name.clone(),
                        source: item.source.clone(),
                        mime: item.mime.clone(),
                        size: item.size,
                        sha256: item.sha256.clone(),
                        status: "failed".into(),
                        error: Some(reason.clone()),
                        chunks: 0,
                        embedded_chunks: 0,
                        created_at: item.created_at.clone(),
                    };
                    insert_document(&tx, &doc, folder_id.as_deref(), item.mtime_ns)?;
                    outcomes.push(KbIngestOutcome::Failed);
                }
            }
        }

        tx.commit().map_err(db)?;
        #[cfg(test)]
        self.kb_batch_commits.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok(outcomes)
    }

    #[cfg(test)]
    pub(crate) fn kb_batch_commits(&self) -> usize {
        self.kb_batch_commits.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Stores the passages of a document and marks it ready, in one transaction.
    pub fn kb_document_ready(&self, document_id: &str, chunks: &[(String, String)]) -> Result<()> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction().map_err(db)?;
        insert_chunks(&tx, document_id, chunks)?;
        tx.execute(
            "UPDATE kb_documents SET status = 'ready', error = NULL, chunk_count = ?2 WHERE id = ?1",
            params![document_id, chunks.len() as i64],
        )
        .map_err(db)?;
        tx.commit().map_err(db)
    }

    pub fn kb_document_failed(&self, document_id: &str, error: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute("UPDATE kb_documents SET status = 'failed', error = ?2 WHERE id = ?1", params![document_id, error]).map_err(db)?;
        Ok(())
    }

    pub fn kb_document_delete(&self, id: &str) -> Result<bool> {
        let conn = self.conn.lock().unwrap();
        Ok(conn.execute("DELETE FROM kb_documents WHERE id = ?1", [id]).map_err(db)? > 0)
    }

    // ------------------------------------------------------------ passages
    /// The passages with these ids, with the names of their document and collection.
    pub fn kb_chunks(&self, ids: &[String]) -> Result<Vec<KbChunkRow>> {
        if ids.is_empty() {
            return Ok(vec![]);
        }
        let sql = format!(
            "SELECT c.id, d.id, d.name, k.id, k.name, c.seq, c.text FROM kb_chunks c
             JOIN kb_documents d ON d.id = c.document_id JOIN kb_collections k ON k.id = d.collection_id
             WHERE c.id IN ({})",
            vec!["?"; ids.len()].join(",")
        );
        let conn = self.conn.lock().unwrap();
        let mut st = conn.prepare(&sql).map_err(db)?;
        let rows = st.query_map(params_from_iter(ids.iter()), chunk_row).map_err(db)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db)
    }

    /// Ids of the passages matching an FTS5 expression, best first (bm25). `None` when this
    /// SQLite has no FTS5.
    pub fn kb_fts(&self, expr: &str, f: &KbFilter, limit: usize) -> Result<Option<Vec<String>>> {
        if !self.kb_fts {
            return Ok(None);
        }
        let (cond, mut args) = where_of(f);
        args.insert(0, expr.to_string());
        let sql = format!(
            "SELECT c.id FROM kb_chunks_fts JOIN kb_chunks c ON c.rid = kb_chunks_fts.rowid JOIN kb_documents d ON d.id = c.document_id
             WHERE kb_chunks_fts MATCH ? AND {cond} ORDER BY bm25(kb_chunks_fts), c.id LIMIT {limit}"
        );
        let conn = self.conn.lock().unwrap();
        let mut st = conn.prepare(&sql).map_err(db)?;
        let rows = st.query_map(params_from_iter(args.iter()), |r| r.get::<_, String>(0)).map_err(db)?;
        Ok(Some(rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db)?))
    }

    /// Calls `f(id, text)` for every searchable passage, in a stable order, without holding them
    /// all in memory (the keyword search when this SQLite has no FTS5).
    pub fn kb_scan_texts(&self, f: &KbFilter, mut each: impl FnMut(&str, &str)) -> Result<()> {
        let (cond, args) = where_of(f);
        let sql = format!("SELECT c.id, c.text FROM kb_chunks c JOIN kb_documents d ON d.id = c.document_id WHERE {cond} ORDER BY c.rid");
        let conn = self.conn.lock().unwrap();
        let mut st = conn.prepare(&sql).map_err(db)?;
        let mut rows = st.query(params_from_iter(args.iter())).map_err(db)?;
        while let Some(r) = rows.next().map_err(db)? {
            each(&r.get::<_, String>(0).map_err(db)?, &r.get::<_, String>(1).map_err(db)?);
        }
        Ok(())
    }

    /// Calls `each(id, vector)` for every searchable passage with a vector of `model`, in a stable
    /// order, reading keyset-paginated batches so the connection lock is released between batches
    /// and decoding/scoring runs outside the mutex.
    pub fn kb_scan_vectors(&self, f: &KbFilter, model: &str, mut each: impl FnMut(&str, &[f32])) -> Result<()> {
        self.kb_scan_vectors_with_collection(f, model, |id, _collection_id, vec| each(id, vec))
    }

    /// Like [`Store::kb_scan_vectors`], also passing the owning `collection_id` to `each`.
    pub fn kb_scan_vectors_with_collection(&self, f: &KbFilter, model: &str, mut each: impl FnMut(&str, &str, &[f32])) -> Result<()> {
        const BATCH_SIZE: usize = 256;
        let (cond, filter_args) = where_of(f);
        let sql = format!(
            "SELECT c.rid, c.id, d.collection_id, c.vector FROM kb_chunks c JOIN kb_documents d ON d.id = c.document_id
             WHERE {cond} AND c.vector IS NOT NULL AND c.embedding_model = ? AND c.rid > ?
             ORDER BY c.rid LIMIT ?"
        );
        let mut last_rid: i64 = i64::MIN;
        loop {
            let mut args: Vec<rusqlite::types::Value> = filter_args.iter().cloned().map(rusqlite::types::Value::Text).collect();
            args.push(rusqlite::types::Value::Text(model.to_string()));
            args.push(rusqlite::types::Value::Integer(last_rid));
            args.push(rusqlite::types::Value::Integer(BATCH_SIZE as i64));

            let batch: Vec<(i64, String, String, Vec<u8>)> = {
                let conn = self.conn.lock().unwrap();
                let mut st = conn.prepare(&sql).map_err(db)?;
                let rows = st.query_map(params_from_iter(args.iter()), |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).map_err(db)?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db)?
            };
            let batch_len = batch.len();
            if batch_len == 0 {
                break;
            }
            last_rid = batch.last().unwrap().0;
            for (_, id, col_id, blob) in batch {
                each(&id, &col_id, &blob_to_f32(&blob));
            }
            if batch_len < BATCH_SIZE {
                break;
            }
        }
        Ok(())
    }

    /// Is there at least one searchable passage with a vector of `model`?
    pub fn kb_has_vectors(&self, model: &str) -> Result<bool> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT 1 FROM kb_chunks c JOIN kb_documents d ON d.id = c.document_id
             WHERE d.status = 'ready' AND c.vector IS NOT NULL AND c.embedding_model = ?1 LIMIT 1",
            [model],
            |_| Ok(true),
        )
        .optional()
        .map_err(db)
        .map(|v| v.unwrap_or(false))
    }

    pub fn kb_set_embedding(&self, id: &str, model: &str, vector: &[f32]) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute("UPDATE kb_chunks SET vector = ?2, embedding_model = ?3 WHERE id = ?1", params![id, f32_to_blob(vector), model])
            .map_err(db)?;
        Ok(())
    }

    /// Stores embedding vectors for multiple passages in a single transaction.
    pub fn kb_set_embeddings(&self, model: &str, items: &[(String, Vec<f32>)]) -> Result<()> {
        if items.is_empty() {
            return Ok(());
        }
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction().map_err(db)?;
        {
            let mut st = tx.prepare("UPDATE kb_chunks SET vector = ?2, embedding_model = ?3 WHERE id = ?1").map_err(db)?;
            for (id, vector) in items {
                st.execute(params![id, f32_to_blob(vector), model]).map_err(db)?;
            }
        }
        tx.commit().map_err(db)
    }

    /// `(id, text)` of the passages of ready documents that still need a vector for `model`: no
    /// vector, or one of another model.
    pub fn kb_missing_embeddings(&self, model: &str, limit: usize) -> Result<Vec<(String, String)>> {
        let conn = self.conn.lock().unwrap();
        let mut st = conn
            .prepare(
                "SELECT c.id, c.text FROM kb_chunks c JOIN kb_documents d ON d.id = c.document_id
                 WHERE d.status = 'ready' AND (c.vector IS NULL OR c.embedding_model IS NOT ?1) ORDER BY c.rid LIMIT ?2",
            )
            .map_err(db)?;
        let rows = st.query_map(params![model, limit as i64], |r| Ok((r.get(0)?, r.get(1)?))).map_err(db)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db)
    }

    /// Keyset-paginated `(rid, id, text)` of passages of ready documents after `after_rid` that
    /// still need a vector for `model`, ordered by primary key `c.rid`.
    pub fn kb_missing_embeddings_after(&self, model: &str, after_rid: i64, limit: usize) -> Result<Vec<(i64, String, String)>> {
        let conn = self.conn.lock().unwrap();
        let mut st = conn
            .prepare(
                "SELECT c.rid, c.id, c.text FROM kb_chunks c JOIN kb_documents d ON d.id = c.document_id
                 WHERE d.status = 'ready' AND (c.vector IS NULL OR c.embedding_model IS NOT ?1) AND c.rid > ?2
                 ORDER BY c.rid LIMIT ?3",
            )
            .map_err(db)?;
        let rows = st.query_map(params![model, after_rid, limit as i64], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).map_err(db)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db)
    }

    /// Forgets the vectors of a collection (they are computed again by the next embedding pass).
    pub fn kb_clear_embeddings(&self, collection_id: &str) -> Result<usize> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE kb_chunks SET vector = NULL, embedding_model = NULL
             WHERE vector IS NOT NULL AND document_id IN (SELECT id FROM kb_documents WHERE collection_id = ?1)",
            [collection_id],
        )
        .map_err(db)
    }

    /// Passages in the whole base (all statuses): tests and the cascade checks.
    pub fn kb_chunk_count(&self) -> Result<usize> {
        let conn = self.conn.lock().unwrap();
        conn.query_row("SELECT count(*) FROM kb_chunks", [], |r| r.get::<_, i64>(0)).map(|n| n as usize).map_err(db)
    }

    // ------------------------------------------------------------ watched folders
    fn watched_folders_where(&self, cond: &str, args: &[&str]) -> Result<Vec<KbWatchedFolder>> {
        let sql = format!(
            "SELECT f.id, f.collection_id, f.path, f.auto_sync, f.interval_secs, f.last_synced_at, f.last_status, f.last_error, f.created_at,
                    (SELECT count(*) FROM kb_documents d WHERE d.folder_id = f.id)
             FROM kb_watched_folders f WHERE {cond} ORDER BY f.created_at, f.id"
        );
        let conn = self.conn.lock().unwrap();
        let mut st = conn.prepare(&sql).map_err(db)?;
        let rows = st
            .query_map(params_from_iter(args.iter()), |r| {
                Ok(KbWatchedFolder {
                    id: r.get(0)?,
                    collection_id: r.get(1)?,
                    path: r.get(2)?,
                    auto_sync: r.get::<_, i64>(3)? != 0,
                    interval_secs: r.get::<_, i64>(4)? as u64,
                    last_synced_at: r.get(5)?,
                    last_status: r.get(6)?,
                    last_error: r.get(7)?,
                    created_at: r.get(8)?,
                    file_count: r.get::<_, i64>(9)? as usize,
                })
            })
            .map_err(db)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db)
    }

    pub fn kb_watched_folders(&self, collection_id: &str) -> Result<Vec<KbWatchedFolder>> {
        self.watched_folders_where("f.collection_id = ?", &[collection_id])
    }

    pub fn kb_all_watched_folders(&self) -> Result<Vec<KbWatchedFolder>> {
        self.watched_folders_where("1=1", &[])
    }

    pub fn kb_watched_folder(&self, id: &str) -> Result<Option<KbWatchedFolder>> {
        Ok(self.watched_folders_where("f.id = ?", &[id])?.into_iter().next())
    }

    pub fn kb_watched_folder_by_path(&self, collection_id: &str, path: &str) -> Result<Option<KbWatchedFolder>> {
        Ok(self.watched_folders_where("f.collection_id = ? AND f.path = ?", &[collection_id, path])?.into_iter().next())
    }

    pub fn kb_watched_folder_insert(&self, f: &KbWatchedFolder) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO kb_watched_folders (id, collection_id, path, auto_sync, interval_secs, last_synced_at, last_status, last_error, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                f.id,
                f.collection_id,
                f.path,
                i64::from(f.auto_sync),
                f.interval_secs as i64,
                f.last_synced_at,
                f.last_status,
                f.last_error,
                f.created_at
            ],
        )
        .map_err(db)?;
        Ok(())
    }

    pub fn kb_watched_folder_update(&self, id: &str, auto_sync: bool, interval_secs: u64) -> Result<bool> {
        let conn = self.conn.lock().unwrap();
        Ok(conn
            .execute(
                "UPDATE kb_watched_folders SET auto_sync = ?2, interval_secs = ?3 WHERE id = ?1",
                params![id, i64::from(auto_sync), interval_secs as i64],
            )
            .map_err(db)?
            > 0)
    }

    pub fn kb_watched_folder_record_sync(&self, id: &str, synced_at: &str, status: &str, error: Option<&str>) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE kb_watched_folders SET last_synced_at = ?2, last_status = ?3, last_error = ?4 WHERE id = ?1",
            params![id, synced_at, status, error],
        )
        .map_err(db)?;
        Ok(())
    }

    pub fn kb_watched_folder_delete(&self, id: &str) -> Result<bool> {
        let conn = self.conn.lock().unwrap();
        Ok(conn.execute("DELETE FROM kb_watched_folders WHERE id = ?1", [id]).map_err(db)? > 0)
    }

    /// Document metadata for incremental folder delta sync: all non-uploaded documents in the
    /// collection (so previously-added files at the same path can be adopted into `folder_id`
    /// without re-embedding, and all `folder_id` rows can be checked for deletion).
    pub fn kb_folder_doc_meta(&self, collection_id: &str, uploaded_source: &str) -> Result<Vec<KbFolderDocMeta>> {
        let conn = self.conn.lock().unwrap();
        let mut st = conn
            .prepare(
                "SELECT id, source, size, mtime_ns, sha256, status, folder_id
                 FROM kb_documents
                 WHERE collection_id = ?1 AND source != ?2",
            )
            .map_err(db)?;
        let rows = st
            .query_map(params![collection_id, uploaded_source], |r| {
                Ok(KbFolderDocMeta {
                    id: r.get(0)?,
                    source: r.get(1)?,
                    size: r.get::<_, i64>(2)? as u64,
                    mtime_ns: r.get(3)?,
                    sha256: r.get(4)?,
                    status: r.get(5)?,
                    folder_id: r.get(6)?,
                })
            })
            .map_err(db)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db)
    }

    /// Updates `folder_id`, `size`, and `mtime_ns` on an existing document whose content hash is
    /// unchanged, preserving its chunks and embedding vectors.
    pub fn kb_document_touch_meta(&self, id: &str, folder_id: Option<&str>, size: u64, mtime_ns: Option<i64>) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE kb_documents SET folder_id = COALESCE(?2, folder_id), size = ?3, mtime_ns = ?4 WHERE id = ?1",
            params![id, folder_id, size as i64, mtime_ns],
        )
        .map_err(db)?;
        Ok(())
    }

    /// The file of a document was renamed or moved: same content, new path and name. A document
    /// of the same folder that was at that path is replaced.
    pub fn kb_document_move(&self, id: &str, folder_id: &str, source: &str, name: &str, size: u64, mtime_ns: Option<i64>) -> Result<()> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction().map_err(db)?;
        tx.execute("DELETE FROM kb_documents WHERE folder_id = ?1 AND source = ?2 AND id != ?3", params![folder_id, source, id])
            .map_err(db)?;
        tx.execute(
            "UPDATE kb_documents SET source = ?2, name = ?3, size = ?4, mtime_ns = ?5 WHERE id = ?1",
            params![id, source, name, size as i64, mtime_ns],
        )
        .map_err(db)?;
        tx.commit().map_err(db)
    }

    /// Deletes documents linked to `folder_id` whose `source` is no longer in `keep_sources`.
    /// Never deletes uploaded documents (`uploaded_source`). Cascades to `kb_chunks` and `kb_chunks_fts`.
    pub fn kb_prune_folder_documents(&self, folder_id: &str, keep_sources: &HashSet<String>, uploaded_source: &str) -> Result<usize> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction().map_err(db)?;
        let to_delete: Vec<String> = {
            let mut st = tx.prepare("SELECT id, source FROM kb_documents WHERE folder_id = ?1 AND source != ?2").map_err(db)?;
            let rows =
                st.query_map(params![folder_id, uploaded_source], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).map_err(db)?;
            let mut ids = Vec::new();
            for row in rows {
                let (id, source) = row.map_err(db)?;
                if !keep_sources.contains(&source) {
                    ids.push(id);
                }
            }
            ids
        };
        let mut deleted = 0;
        {
            let mut del = tx.prepare_cached("DELETE FROM kb_documents WHERE id = ?1").map_err(db)?;
            for id in &to_delete {
                deleted += del.execute([id]).map_err(db)?;
            }
        }
        tx.commit().map_err(db)?;
        Ok(deleted)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn coll(id: &str, name: &str) -> KbCollection {
        KbCollection {
            id: id.into(),
            name: name.into(),
            description: String::new(),
            created_at: "2026-01-01T00:00:00Z".into(),
            documents: 0,
            chunks: 0,
            embedded_chunks: 0,
            chunk_size: aiw_core::api::DEFAULT_KB_CHUNK_SIZE,
            chunk_overlap: aiw_core::api::DEFAULT_KB_CHUNK_OVERLAP,
            top_k: aiw_core::api::DEFAULT_KB_TOP_K,
            min_similarity: aiw_core::api::DEFAULT_KB_MIN_SIMILARITY,
        }
    }

    fn doc(id: &str, coll: &str, name: &str) -> KbDocument {
        KbDocument {
            id: id.into(),
            collection_id: coll.into(),
            name: name.into(),
            source: "caricato".into(),
            mime: "text/plain".into(),
            size: 3,
            sha256: format!("h-{id}"),
            status: "indexing".into(),
            error: None,
            chunks: 0,
            embedded_chunks: 0,
            created_at: "2026-01-01T00:00:00Z".into(),
        }
    }

    fn ch(id: &str, text: &str) -> (String, String) {
        (id.into(), text.into())
    }

    #[test]
    fn migration_is_idempotent_and_fails_documents_left_indexing() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys=ON;").unwrap();
        assert!(migrate(&conn).unwrap());
        conn.execute("INSERT INTO kb_collections VALUES ('c', 'C', '', 'x')", []).unwrap();
        conn.execute("INSERT INTO kb_documents (id, collection_id, name, source, mime, sha256, created_at) VALUES ('d', 'c', 'n', 's', 'm', 'h', 'x')", [])
            .unwrap();
        assert!(migrate(&conn).unwrap());
        let status: String = conn.query_row("SELECT status FROM kb_documents WHERE id = 'd'", [], |r| r.get(0)).unwrap();
        assert_eq!(status, "failed", "no job survives a restart");
    }

    #[test]
    fn documents_added_at_the_same_instant_come_back_in_insertion_order() {
        let s = Store::in_memory().unwrap();
        s.kb_collection_insert(&coll("c1", "Cartella")).unwrap();
        // Same `created_at` (the helper uses a fixed one) and ids that sort the other way round.
        for (id, name) in [("kbd_z", "a.md"), ("kbd_m", "sotto/b.rs"), ("kbd_a", "sotto/c.rs")] {
            s.kb_document_insert(&doc(id, "c1", name)).unwrap();
        }
        let names = |docs: Vec<KbDocument>| docs.into_iter().map(|d| d.name).collect::<Vec<_>>();
        assert_eq!(names(s.kb_documents("c1").unwrap()), ["a.md", "sotto/b.rs", "sotto/c.rs"]);
        // Replacing one (delete, then add again) puts the new document last.
        assert!(s.kb_document_delete("kbd_z").unwrap());
        s.kb_document_insert(&doc("kbd_b", "c1", "a.md")).unwrap();
        assert_eq!(names(s.kb_documents("c1").unwrap()), ["sotto/b.rs", "sotto/c.rs", "a.md"]);
    }

    #[test]
    fn deleting_a_document_or_a_collection_deletes_its_passages_and_index_entries() {
        let s = Store::in_memory().unwrap();
        s.kb_collection_insert(&coll("c1", "Contratti")).unwrap();
        s.kb_collection_insert(&coll("c2", "Ricette")).unwrap();
        for (d, c, text) in [("d1", "c1", "il canone mensile"), ("d2", "c1", "la caparra"), ("d3", "c2", "la pasta al forno")] {
            s.kb_document_insert(&doc(d, c, d)).unwrap();
            s.kb_document_ready(d, &[ch(&format!("{d}-1"), text)]).unwrap();
        }
        let all = KbFilter::default();
        assert_eq!(s.kb_chunk_count().unwrap(), 3);
        assert_eq!(s.kb_fts("\"canone\"*", &all, 5).unwrap().unwrap(), ["d1-1"]);
        // A document goes: its passage and its index entry go with it.
        assert!(s.kb_document_delete("d1").unwrap());
        assert!(s.kb_fts("\"canone\"*", &all, 5).unwrap().unwrap().is_empty());
        assert_eq!(s.kb_chunk_count().unwrap(), 2);
        // A collection goes: documents, passages, index.
        assert!(s.kb_collection_delete("c1").unwrap());
        assert!(s.kb_document("d2").unwrap().is_none());
        assert!(s.kb_fts("\"caparra\"*", &all, 5).unwrap().unwrap().is_empty());
        assert_eq!(s.kb_chunk_count().unwrap(), 1);
        assert_eq!(s.kb_fts("\"pasta\"*", &all, 5).unwrap().unwrap(), ["d3-1"]);
        assert!(!s.kb_collection_delete("c1").unwrap());
    }

    #[test]
    fn counts_filters_and_embeddings_follow_the_rows() {
        let s = Store::in_memory().unwrap();
        s.kb_collection_insert(&coll("c1", "Uno")).unwrap();
        s.kb_collection_insert(&coll("c2", "Due")).unwrap();
        s.kb_document_insert(&doc("d1", "c1", "a.txt")).unwrap();
        s.kb_document_insert(&doc("d2", "c2", "b.txt")).unwrap();
        // A document still indexing has no passages in search.
        s.kb_document_ready("d1", &[ch("p1", "alfa"), ch("p2", "beta")]).unwrap();
        let c = s.kb_collection("c1").unwrap().unwrap();
        assert_eq!((c.documents, c.chunks, c.embedded_chunks), (1, 2, 0));
        assert_eq!(s.kb_collection_by_name("UNO").unwrap().unwrap().id, "c1", "names ignore case");
        assert!(s.kb_fts("\"alfa\"*", &KbFilter { collections: vec!["c2".into()] }, 5).unwrap().unwrap().is_empty());
        assert_eq!(s.kb_documents("c1").unwrap()[0].chunks, 2);
        // Embeddings.
        assert_eq!(s.kb_missing_embeddings("m1", 10).unwrap().len(), 2);
        s.kb_set_embedding("p1", "m1", &[1.0, 0.5]).unwrap();
        assert_eq!(s.kb_missing_embeddings("m1", 10).unwrap().len(), 1);
        assert_eq!(s.kb_missing_embeddings("m2", 10).unwrap().len(), 2, "another model needs its own vectors");
        assert!(s.kb_has_vectors("m1").unwrap() && !s.kb_has_vectors("m2").unwrap());
        let mut seen = vec![];
        s.kb_scan_vectors(&KbFilter::default(), "m1", |id, v| seen.push((id.to_string(), v.to_vec()))).unwrap();
        assert_eq!(seen, vec![("p1".to_string(), vec![1.0, 0.5])]);
        assert_eq!(s.kb_documents("c1").unwrap()[0].embedded_chunks, 1);
        assert_eq!(s.kb_clear_embeddings("c1").unwrap(), 1);
        assert!(!s.kb_has_vectors("m1").unwrap());
        // Failure keeps the error.
        s.kb_document_failed("d2", "illeggibile").unwrap();
        let d2 = s.kb_document("d2").unwrap().unwrap();
        assert_eq!((d2.status.as_str(), d2.error.as_deref()), ("failed", Some("illeggibile")));
    }

    #[test]
    fn without_fts5_the_index_is_absent_and_the_passages_can_still_be_scanned() {
        let mut s = Store::in_memory().unwrap();
        s.kb_collection_insert(&coll("c1", "Uno")).unwrap();
        s.kb_document_insert(&doc("d1", "c1", "a.txt")).unwrap();
        s.kb_document_ready("d1", &[ch("p1", "il canone"), ch("p2", "la caparra")]).unwrap();
        s.kb_fts = false;
        assert_eq!(s.kb_fts("\"canone\"*", &KbFilter::default(), 5).unwrap(), None, "the engine falls back to a Rust score");
        let mut seen = vec![];
        s.kb_scan_texts(&KbFilter::default(), |id, t| seen.push(format!("{id}:{t}"))).unwrap();
        assert_eq!(seen, ["p1:il canone", "p2:la caparra"]);
        // Passages of a document that is not ready are not scanned.
        s.kb_document_insert(&doc("d2", "c1", "b.txt")).unwrap();
        let mut n = 0;
        s.kb_scan_texts(&KbFilter::default(), |_, _| n += 1).unwrap();
        assert_eq!(n, 2);
    }

    #[test]
    fn lightweight_scope_queries_and_ready_chunk_exists_work() {
        let s = Store::in_memory().unwrap();
        s.kb_collection_insert(&coll("c1", "Alfa")).unwrap();
        s.kb_collection_insert(&coll("c2", "Beta")).unwrap();
        s.kb_document_insert(&doc("d1", "c1", "a.txt")).unwrap();
        // Still indexing: no ready chunks yet.
        assert!(!s.kb_has_ready_chunks(&[]).unwrap());
        assert!(!s.kb_has_ready_chunks(&["c1".into(), "c2".into()]).unwrap());
        s.kb_document_ready("d1", &[ch("p1", "ciao mondo")]).unwrap();
        assert!(s.kb_has_ready_chunks(&["c1".into()]).unwrap());
        assert!(s.kb_has_ready_chunks(&["c2".into(), "c1".into()]).unwrap());
        assert!(!s.kb_has_ready_chunks(&["c2".into()]).unwrap());

        s.reset_kb_query_counts();
        let all = s.kb_collection_refs().unwrap();
        assert_eq!(
            all,
            vec![
                KbCollectionRef {
                    id: "c1".into(),
                    name: "Alfa".into(),
                    top_k: aiw_core::api::DEFAULT_KB_TOP_K,
                    min_similarity: aiw_core::api::DEFAULT_KB_MIN_SIMILARITY,
                },
                KbCollectionRef {
                    id: "c2".into(),
                    name: "Beta".into(),
                    top_k: aiw_core::api::DEFAULT_KB_TOP_K,
                    min_similarity: aiw_core::api::DEFAULT_KB_MIN_SIMILARITY,
                },
            ]
        );
        let subset = s.kb_collection_refs_by_ids(&["c2".into(), "missing".into()]).unwrap();
        assert_eq!(
            subset,
            vec![KbCollectionRef {
                id: "c2".into(),
                name: "Beta".into(),
                top_k: aiw_core::api::DEFAULT_KB_TOP_K,
                min_similarity: aiw_core::api::DEFAULT_KB_MIN_SIMILARITY,
            }]
        );
        assert!(s.kb_collection_refs_by_ids(&[]).unwrap().is_empty());
        assert_eq!(s.kb_collection_ref("c1").unwrap().unwrap().name, "Alfa");
        assert_eq!(s.kb_collection_ref("BETA").unwrap().unwrap().id, "c2");
        assert!(s.kb_collection_ref("none").unwrap().is_none());
        let (count_queries, _) = s.kb_query_counts();
        assert_eq!(count_queries, 0, "lightweight scope helpers never run collections_where");
    }

    #[test]
    fn migrate_fts_prefix_is_idempotent_and_rebuilds_existing_chunks() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys=ON;").unwrap();
        assert!(migrate(&conn).unwrap());
        conn.execute("INSERT INTO kb_collections VALUES ('c1', 'C', '', 'x')", []).unwrap();
        conn.execute(
            "INSERT INTO kb_documents (id, collection_id, name, source, mime, sha256, status, chunk_count, created_at) VALUES ('d1', 'c1', 'n', 's', 'm', 'h', 'ready', 1, 'x')",
            [],
        )
        .unwrap();
        conn.execute("INSERT INTO kb_chunks (id, document_id, seq, text) VALUES ('p1', 'd1', 1, 'gatti dormono')", []).unwrap();

        migrate_fts_prefix(&conn).unwrap();
        let sql: String = conn.query_row("SELECT sql FROM sqlite_master WHERE name = 'kb_chunks_fts'", [], |r| r.get(0)).unwrap();
        assert!(sql.contains("prefix='2 3'"), "{sql}");
        let hit: String = conn
            .query_row(
                "SELECT c.id FROM kb_chunks_fts JOIN kb_chunks c ON c.rid = kb_chunks_fts.rowid WHERE kb_chunks_fts MATCH '\"gat\"*'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(hit, "p1");
        // Second call is a no-op and preserves the index and triggers.
        migrate_fts_prefix(&conn).unwrap();
        conn.execute("INSERT INTO kb_chunks (id, document_id, seq, text) VALUES ('p2', 'd1', 2, 'cani corrono')", []).unwrap();
        let hit2: String = conn
            .query_row(
                "SELECT c.id FROM kb_chunks_fts JOIN kb_chunks c ON c.rid = kb_chunks_fts.rowid WHERE kb_chunks_fts MATCH '\"can\"*'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(hit2, "p2");
    }

    #[test]
    fn kb_scan_vectors_preserves_order_and_all_rows_across_batch_boundaries() {
        let s = Store::in_memory().unwrap();
        s.kb_collection_insert(&coll("c1", "Uno")).unwrap();
        s.kb_collection_insert(&coll("c2", "Due")).unwrap();
        s.kb_document_insert(&doc("d1", "c1", "a.txt")).unwrap();
        s.kb_document_insert(&doc("d2", "c2", "b.txt")).unwrap();

        // 600 chunks in d1 (> 2 batches of 256) and 10 chunks in d2 to test both exact boundaries and collection filtering.
        let d1_chunks: Vec<(String, String)> = (0..600).map(|i| ch(&format!("p-{i:04}"), &format!("testo {i}"))).collect();
        let d2_chunks: Vec<(String, String)> = (0..10).map(|i| ch(&format!("other-{i:02}"), &format!("altro {i}"))).collect();
        s.kb_document_ready("d1", &d1_chunks).unwrap();
        s.kb_document_ready("d2", &d2_chunks).unwrap();

        // Bulk-populate embeddings in one transaction for test speed.
        {
            let mut conn = s.conn.lock().unwrap();
            let tx = conn.transaction().unwrap();
            {
                let mut st = tx.prepare("UPDATE kb_chunks SET vector = ?2, embedding_model = ?3 WHERE id = ?1").unwrap();
                for i in 0..600 {
                    let model = if i % 10 == 0 { "m2" } else { "m1" };
                    let blob = f32_to_blob(&[i as f32, 1.0]);
                    st.execute(params![format!("p-{i:04}"), blob, model]).unwrap();
                }
                for i in 0..10 {
                    let blob = f32_to_blob(&[i as f32, 2.0]);
                    st.execute(params![format!("other-{i:02}"), blob, "m1"]).unwrap();
                }
            }
            tx.commit().unwrap();
        }

        // Exact-multiple boundary check: 512 chunks in c1 for m1? Here 540 chunks in c1 + 10 in c2 = 550 for m1 (> 2 batches).
        let expected_c1: Vec<(String, Vec<f32>)> =
            (0..600).filter(|i| i % 10 != 0).map(|i| (format!("p-{i:04}"), vec![i as f32, 1.0])).collect();
        let mut seen_c1 = vec![];
        s.kb_scan_vectors(&KbFilter { collections: vec!["c1".into()] }, "m1", |id, v| seen_c1.push((id.to_string(), v.to_vec()))).unwrap();
        assert_eq!(seen_c1, expected_c1, "all rows across batch boundaries must stay in exact rid order without drops or duplicates");

        // All collections for m1.
        let mut seen_all = vec![];
        s.kb_scan_vectors(&KbFilter::default(), "m1", |id, _| seen_all.push(id.to_string())).unwrap();
        assert_eq!(seen_all.len(), expected_c1.len() + 10);
        assert_eq!(&seen_all[..expected_c1.len()], expected_c1.iter().map(|(id, _)| id.clone()).collect::<Vec<_>>().as_slice());
        assert_eq!(seen_all.last().map(String::as_str), Some("other-09"));
    }

    #[test]
    fn kb_scan_vectors_releases_store_lock_before_invoking_callback() {
        let s = Store::in_memory().unwrap();
        s.kb_collection_insert(&coll("c1", "Uno")).unwrap();
        s.kb_document_insert(&doc("d1", "c1", "a.txt")).unwrap();
        let chunks: Vec<(String, String)> = (0..300).map(|i| ch(&format!("k-{i:03}"), "x")).collect();
        s.kb_document_ready("d1", &chunks).unwrap();
        {
            let mut conn = s.conn.lock().unwrap();
            let tx = conn.transaction().unwrap();
            {
                let mut st = tx.prepare("UPDATE kb_chunks SET vector = ?2, embedding_model = ?3 WHERE id = ?1").unwrap();
                for i in 0..300 {
                    st.execute(params![format!("k-{i:03}"), f32_to_blob(&[1.0, i as f32]), "m1"]).unwrap();
                }
            }
            tx.commit().unwrap();
        }
        // Acquiring `self.conn` inside the callback would deadlock if the mutex were held across decoding/callback.
        let mut seen = 0usize;
        s.kb_scan_vectors(&KbFilter::default(), "m1", |_id, v| {
            assert_eq!(v.len(), 2);
            if seen % 100 == 0 {
                assert_eq!(s.kb_chunk_count().unwrap(), 300);
            }
            seen += 1;
        })
        .unwrap();
        assert_eq!(seen, 300);
    }

    #[test]
    fn file_store_opens_with_wal_and_synchronous_normal() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sync.db");
        let s = Store::open(&path).unwrap();
        let conn = s.conn.lock().unwrap();
        let journal: String = conn.query_row("PRAGMA journal_mode", [], |r| r.get(0)).unwrap();
        let sync_mode: i64 = conn.query_row("PRAGMA synchronous", [], |r| r.get(0)).unwrap();
        assert_eq!(journal.to_lowercase(), "wal");
        assert_eq!(sync_mode, 1, "PRAGMA synchronous=NORMAL returns 1");
    }

    #[test]
    fn dedup_lookups_use_composite_indexes() {
        let s = Store::in_memory().unwrap();
        let conn = s.conn.lock().unwrap();
        let plan = |cond: &str, args: [&str; 2]| -> Vec<String> {
            let sql = format!("EXPLAIN QUERY PLAN SELECT {DOC_COLUMNS} FROM kb_documents d WHERE {cond} LIMIT 1");
            let mut st = conn.prepare(&sql).unwrap();
            st.query_map(params_from_iter(args.iter()), |r| r.get::<_, String>(3)).unwrap().map(|r| r.unwrap()).collect()
        };
        let hash_plan = plan("d.collection_id = ? AND d.sha256 = ?", ["c1", "abc"]);
        assert!(
            hash_plan.iter().any(|line| line.contains("USING INDEX kb_documents_collection_sha256")),
            "expected composite hash index scan, got: {hash_plan:?}"
        );
        let source_plan = plan("d.collection_id = ? AND d.source = ?", ["c1", "/tmp/a.txt"]);
        assert!(
            source_plan.iter().any(|line| line.contains("USING INDEX kb_documents_collection_source")),
            "expected composite source index scan, got: {source_plan:?}"
        );
    }

    #[test]
    fn ingest_batch_handles_added_unchanged_replaced_and_failed_atomically() {
        let s = Store::in_memory().unwrap();
        s.kb_collection_insert(&coll("c1", "Batch")).unwrap();

        let prepared = |id: &str, name: &str, source: &str, sha: &str, content: KbPreparedContent| KbPreparedDocument {
            id: id.into(),
            name: name.into(),
            source: source.into(),
            mime: "text/plain".into(),
            size: 10,
            sha256: sha.into(),
            created_at: "2026-01-01T00:00:00Z".into(),
            folder_id: None,
            mtime_ns: None,
            content,
        };

        let first = s
            .kb_ingest_batch(
                "c1",
                &[
                    prepared("d1", "a.txt", "/p/a.txt", "h1", KbPreparedContent::Ready(vec![ch("k1", "primo testo")])),
                    // Intra-batch duplicate hash -> Unchanged
                    prepared("d2", "dup.txt", "/p/dup.txt", "h1", KbPreparedContent::Ready(vec![ch("k2", "primo testo")])),
                    // Failed extraction -> Failed
                    prepared("d3", "bad.pdf", "/p/bad.pdf", "h_bad", KbPreparedContent::Failed("illeggibile".into())),
                ],
                "caricato",
            )
            .unwrap();
        assert_eq!(first, vec![KbIngestOutcome::Added, KbIngestOutcome::Unchanged, KbIngestOutcome::Failed]);
        assert_eq!(s.kb_documents("c1").unwrap().len(), 2);
        assert_eq!(s.kb_fts("\"primo\"*", &KbFilter::default(), 5).unwrap().unwrap(), ["k1"]);

        // Second batch: replace /p/a.txt with new content, retry failed hash (now ready), unchanged hash.
        let second = s
            .kb_ingest_batch(
                "c1",
                &[
                    prepared("d4", "a.txt", "/p/a.txt", "h2", KbPreparedContent::Ready(vec![ch("k4", "secondo testo")])),
                    prepared("d5", "bad.pdf", "/p/bad.pdf", "h_bad", KbPreparedContent::Ready(vec![ch("k5", "recuperato")])),
                    prepared("d6", "same.txt", "caricato", "h2", KbPreparedContent::Ready(vec![ch("k6", "secondo testo")])),
                ],
                "caricato",
            )
            .unwrap();
        assert_eq!(second, vec![KbIngestOutcome::Replaced, KbIngestOutcome::Added, KbIngestOutcome::Unchanged]);
        assert!(s.kb_fts("\"primo\"*", &KbFilter::default(), 5).unwrap().unwrap().is_empty());
        assert_eq!(s.kb_fts("\"secondo\"*", &KbFilter::default(), 5).unwrap().unwrap(), ["k4"]);
        assert_eq!(s.kb_fts("\"recuperato\"*", &KbFilter::default(), 5).unwrap().unwrap(), ["k5"]);
    }

    #[test]
    fn kb_missing_embeddings_after_advances_monotonically_and_skips_non_ready_docs() {
        let s = Store::in_memory().unwrap();
        s.kb_collection_insert(&coll("c1", "Uno")).unwrap();
        s.kb_document_insert(&doc("d_ready", "c1", "ready.txt")).unwrap();
        s.kb_document_insert(&doc("d_indexing", "c1", "indexing.txt")).unwrap();
        s.kb_document_insert(&doc("d_failed", "c1", "failed.txt")).unwrap();
        s.kb_document_ready("d_ready", &[ch("p1", "uno"), ch("p2", "due"), ch("p3", "tre"), ch("p4", "quattro")]).unwrap();
        // Insert chunks for non-ready documents directly to verify the status = 'ready' filter.
        {
            let conn = s.conn.lock().unwrap();
            conn.execute("INSERT INTO kb_chunks (id, document_id, seq, text) VALUES ('idx1', 'd_indexing', 1, 'in corso')", []).unwrap();
            conn.execute("INSERT INTO kb_chunks (id, document_id, seq, text) VALUES ('fail1', 'd_failed', 1, 'fallito')", []).unwrap();
        }
        s.kb_document_failed("d_failed", "errore").unwrap();

        // p2 already embedded for m1; p3 embedded for another model m0.
        s.kb_set_embedding("p2", "m1", &[1.0, 0.0]).unwrap();
        s.kb_set_embedding("p3", "m0", &[0.0, 1.0]).unwrap();

        let page1 = s.kb_missing_embeddings_after("m1", 0, 2).unwrap();
        assert_eq!(page1.iter().map(|(_, id, _)| id.as_str()).collect::<Vec<_>>(), ["p1", "p3"]);
        assert!(page1[0].0 < page1[1].0);

        let page2 = s.kb_missing_embeddings_after("m1", page1.last().unwrap().0, 2).unwrap();
        assert_eq!(page2.iter().map(|(_, id, _)| id.as_str()).collect::<Vec<_>>(), ["p4"]);
        assert!(page2[0].0 > page1[1].0);

        let page3 = s.kb_missing_embeddings_after("m1", page2.last().unwrap().0, 2).unwrap();
        assert!(page3.is_empty());

        // Verify EXPLAIN QUERY PLAN does not use a temp B-tree sort.
        let conn = s.conn.lock().unwrap();
        let mut st = conn
            .prepare(
                "EXPLAIN QUERY PLAN SELECT c.rid, c.id, c.text FROM kb_chunks c JOIN kb_documents d ON d.id = c.document_id
                 WHERE d.status = 'ready' AND (c.vector IS NULL OR c.embedding_model IS NOT 'm1') AND c.rid > 0
                 ORDER BY c.rid LIMIT 16",
            )
            .unwrap();
        let plan: Vec<String> = st.query_map([], |r| r.get::<_, String>(3)).unwrap().map(|r| r.unwrap()).collect();
        assert!(!plan.iter().any(|l| l.contains("TEMP B-TREE")), "unexpected TEMP B-TREE sort: {plan:?}");
    }
}
