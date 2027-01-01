//! Durable storage for OpenAI Responses API (`POST /v1/responses`, `GET/DELETE /v1/responses/{id}`).
//!
//! Completed responses are persisted in the SQLite `documents` table under kind `oai_response`,
//! enabling multi-turn `previous_response_id` follow-ups across server restarts while enforcing
//! bounded retention (expiration window, number and bytes, per owner and in total). Requests with
//! `store: false` never touch this module.

use crate::Engine;
use aiw_core::Result;
use aiw_runtimes::Msg;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;

/// Kind of the document rows in the SQLite `documents` table.
pub(crate) const RESPONSE_KIND: &str = "oai_response";

/// Retention window (in seconds) before a stored response expires (7 days).
pub const RESPONSE_TTL_SECS: i64 = 7 * 24 * 60 * 60;

const MIB: u64 = 1024 * 1024;

/// How much of the stored responses is kept. Each owner has its own bound, so that one app cannot push out the
/// conversations of another one; the total bounds the disk, whatever the number of owners.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Limits {
    pub ttl_secs: i64,
    pub record_bytes: u64,
    pub owner_count: usize,
    pub owner_bytes: u64,
    pub total_count: usize,
    pub total_bytes: u64,
}

pub(crate) const LIMITS: Limits = Limits {
    ttl_secs: RESPONSE_TTL_SECS,
    record_bytes: 8 * MIB,
    owner_count: 500,
    owner_bytes: 64 * MIB,
    total_count: 2000,
    total_bytes: 256 * MIB,
};

/// Durable record of a completed `/v1/responses` turn.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct StoredResponse {
    pub id: String,
    /// Id of the token that created it (`tok_owner`: the person at this computer).
    pub owner: String,
    pub model: String,
    pub created_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_response_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions: Option<String>,
    /// Conversation message chain up to and including this turn's assistant output
    /// (excluding ephemeral per-request `instructions`), ready for `previous_response_id` replay.
    #[serde(default)]
    pub messages: Vec<Msg>,
    /// Responses API `output` items produced by this turn.
    #[serde(default)]
    pub output: Vec<Value>,
    /// Complete Responses API JSON object returned by `GET /v1/responses/{id}`.
    pub response: Value,
}

impl StoredResponse {
    pub fn is_expired(&self, now_unix: i64, ttl_secs: i64) -> bool {
        now_unix.saturating_sub(self.created_at) > ttl_secs
    }
}

fn now_unix_secs() -> i64 {
    aiw_core::datetime::unix_seconds(jiff::Timestamp::now())
}

impl Engine {
    /// Loads a stored response by ID, returning `None` if missing, expired or of another owner (`owner: None` sees all).
    pub fn get_oai_response(&self, id: &str, owner: Option<&str>) -> Result<Option<StoredResponse>> {
        self.get_oai_response_at(id, owner, now_unix_secs(), RESPONSE_TTL_SECS)
    }

    pub(crate) fn get_oai_response_at(
        &self,
        id: &str,
        owner: Option<&str>,
        now_unix: i64,
        ttl_secs: i64,
    ) -> Result<Option<StoredResponse>> {
        let Some(rec) = self.0.store.get_doc::<StoredResponse>(RESPONSE_KIND, id)? else {
            return Ok(None);
        };
        if rec.is_expired(now_unix, ttl_secs) {
            let _ = self.0.store.delete_doc(RESPONSE_KIND, id);
            return Ok(None);
        }
        Ok(Some(rec).filter(|r| owner.is_none_or(|o| o == r.owner)))
    }

    /// Persists a completed response record and enforces bounded retention. `false`: too large, not stored.
    pub fn save_oai_response(&self, record: &StoredResponse) -> Result<bool> {
        self.save_oai_response_with(record, &LIMITS, now_unix_secs())
    }

    pub(crate) fn save_oai_response_with(&self, record: &StoredResponse, limits: &Limits, now_unix: i64) -> Result<bool> {
        if serde_json::to_vec(record)?.len() as u64 > limits.record_bytes {
            return Ok(false);
        }
        self.0.store.put_doc(RESPONSE_KIND, &record.id, record)?;
        if let Err(e) = self.prune_oai_responses_with(limits, now_unix) {
            tracing::warn!("stored responses not pruned: {e}");
        }
        Ok(true)
    }

    /// Deletes a stored response by ID, returning `true` if a live record of `owner` (`None`: anyone's) was removed.
    pub fn delete_oai_response(&self, id: &str, owner: Option<&str>) -> Result<bool> {
        Ok(self.get_oai_response(id, owner)?.is_some() && self.0.store.delete_doc(RESPONSE_KIND, id)?)
    }

    /// Applies the retention limits: at startup, and then every minute.
    pub(crate) fn prune_oai_responses(&self) {
        if let Err(e) = self.prune_oai_responses_with(&LIMITS, now_unix_secs()) {
            tracing::warn!("stored responses not pruned: {e}");
        }
    }

    /// Removes expired stored responses, then the oldest beyond the limits of their owner and the total ones. It reads
    /// only metadata, from an index: no record is loaded.
    pub(crate) fn prune_oai_responses_with(&self, limits: &Limits, now_unix: i64) -> Result<usize> {
        let (mut removed, mut count, mut bytes) = (0usize, 0usize, 0u64);
        let mut owners: HashMap<String, (usize, u64)> = HashMap::new();
        for m in self.0.store.oai_response_metas()? {
            let expired = now_unix.saturating_sub(m.created_at) > limits.ttl_secs;
            let keep = !expired
                && {
                    let own = owners.entry(m.owner).or_default();
                    *own = (own.0 + 1, own.1 + m.bytes);
                    own.0 <= limits.owner_count && own.1 <= limits.owner_bytes
                }
                && {
                    (count, bytes) = (count + 1, bytes + m.bytes);
                    count <= limits.total_count && bytes <= limits.total_bytes
                };
            if !keep && self.0.store.delete_doc(RESPONSE_KIND, &m.id)? {
                removed += 1;
            }
        }
        Ok(removed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    async fn test_engine(data_dir: &std::path::Path, ws: &std::path::Path) -> Engine {
        Engine::new(crate::EngineOptions {
            data_dir: Some(data_dir.into()),
            workspace_root: Some(ws.into()),
            mode: "daemon".into(),
            offline: true,
            ..Default::default()
        })
        .await
        .unwrap()
    }

    const ME: Option<&str> = Some("tok_a");

    fn sample(id: &str, created_at: i64) -> StoredResponse {
        StoredResponse {
            id: id.into(),
            owner: "tok_a".into(),
            model: "default".into(),
            created_at,
            previous_response_id: None,
            instructions: Some("Be concise".into()),
            messages: vec![Msg::user("hello"), Msg::assistant("world")],
            output: vec![json!({"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": "world"}]})],
            response: json!({"id": id, "object": "response", "status": "completed", "output_text": "world"}),
        }
    }

    fn owned(id: &str, owner: &str, created_at: i64) -> StoredResponse {
        StoredResponse { owner: owner.into(), ..sample(id, created_at) }
    }

    /// Writes a record as it is, without the retention of `save_oai_response`.
    fn put(e: &Engine, rec: &StoredResponse) {
        e.0.store.put_doc(RESPONSE_KIND, &rec.id, rec).unwrap();
    }

    fn stored(e: &Engine) -> Vec<String> {
        let mut ids: Vec<String> = e.0.store.oai_response_metas().unwrap().into_iter().map(|m| m.id).collect();
        ids.sort();
        ids
    }

    #[tokio::test]
    async fn stored_response_persists_across_engine_restarts_and_deletes() {
        let dir = tempfile::tempdir().unwrap();
        let ws = tempfile::tempdir().unwrap();
        let now = now_unix_secs();
        let rec = sample("resp_0001", now);

        {
            let e = test_engine(dir.path(), ws.path()).await;
            assert!(e.get_oai_response("resp_0001", ME).unwrap().is_none());
            assert!(e.save_oai_response(&rec).unwrap());
            assert_eq!(e.get_oai_response("resp_0001", ME).unwrap(), Some(rec.clone()));
        }

        // Reopen Engine on the same data_dir (simulates server restart).
        {
            let e = test_engine(dir.path(), ws.path()).await;
            assert_eq!(e.get_oai_response("resp_0001", ME).unwrap(), Some(rec));
            assert!(e.delete_oai_response("resp_0001", ME).unwrap());
            assert!(!e.delete_oai_response("resp_0001", ME).unwrap());
            assert!(e.get_oai_response("resp_0001", ME).unwrap().is_none());
        }
    }

    #[tokio::test]
    async fn another_owner_neither_reads_nor_deletes_and_expired_records_are_gone() {
        let (dir, ws) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let e = test_engine(dir.path(), ws.path()).await;
        let now = now_unix_secs();
        put(&e, &sample("resp_1", now));
        assert!(e.get_oai_response("resp_1", Some("tok_b")).unwrap().is_none());
        assert!(!e.delete_oai_response("resp_1", Some("tok_b")).unwrap());
        assert!(e.get_oai_response("resp_1", ME).unwrap().is_some());
        assert!(e.delete_oai_response("resp_1", None).unwrap(), "the person at this computer manages all of them");

        put(&e, &sample("resp_old", now - RESPONSE_TTL_SECS - 1));
        assert!(!e.delete_oai_response("resp_old", ME).unwrap(), "an expired record does not exist any more");
        assert!(stored(&e).is_empty());
    }

    #[tokio::test]
    async fn retention_prunes_expired_then_per_owner_then_total() {
        let (dir, ws) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let e = test_engine(dir.path(), ws.path()).await;
        let now = 1_700_000_000i64;
        let limits = Limits { ttl_secs: 500, owner_count: 2, total_count: 3, ..LIMITS };
        put(&e, &sample("resp_expired", now - 1000));
        for (id, owner, age) in [("a1", "tok_a", 40), ("a2", "tok_a", 30), ("a3", "tok_a", 20), ("b1", "tok_b", 50)] {
            put(&e, &owned(id, owner, now - age));
        }
        assert_eq!(e.prune_oai_responses_with(&limits, now).unwrap(), 2);
        assert_eq!(stored(&e), ["a2", "a3", "b1"], "the busy app loses its own oldest, not the record of the other one");

        put(&e, &owned("c1", "tok_c", now - 10));
        assert_eq!(e.prune_oai_responses_with(&limits, now).unwrap(), 1);
        assert_eq!(stored(&e), ["a2", "a3", "c1"], "beyond the total the oldest goes");

        // Reading an expired record directly deletes it and returns None.
        assert!(e.get_oai_response_at("a3", ME, now + 1000, 500).unwrap().is_none());
        assert_eq!(stored(&e), ["a2", "c1"]);
    }

    #[tokio::test]
    async fn bytes_are_bounded_per_record_per_owner_and_in_total() {
        let (dir, ws) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let e = test_engine(dir.path(), ws.path()).await;
        let now = 1_700_000_000i64;
        let one = serde_json::to_vec(&sample("a1", now)).unwrap().len() as u64;
        let save = |rec: &StoredResponse, l: &Limits| e.save_oai_response_with(rec, l, now).unwrap();

        assert!(!save(&sample("a0", now), &Limits { record_bytes: one - 1, ..LIMITS }), "too large: refused");
        assert!(stored(&e).is_empty());

        let per_owner = Limits { owner_bytes: one * 2, ..LIMITS };
        for (id, age) in [("a1", 30), ("a2", 20), ("a3", 10)] {
            assert!(save(&sample(id, now - age), &per_owner));
        }
        assert!(save(&owned("b1", "tok_b", now - 40), &per_owner));
        assert_eq!(stored(&e), ["a2", "a3", "b1"]);

        assert!(save(&owned("c1", "tok_c", now), &Limits { total_bytes: one * 2, ..LIMITS }));
        assert_eq!(stored(&e), ["a3", "c1"]);
    }

    #[tokio::test]
    async fn expired_records_go_at_startup_and_in_the_periodic_sweep() {
        let (dir, ws) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let now = now_unix_secs();
        put(&test_engine(dir.path(), ws.path()).await, &sample("resp_old", now - RESPONSE_TTL_SECS - 1));
        let e = test_engine(dir.path(), ws.path()).await;
        assert!(stored(&e).is_empty(), "the startup removes it");

        put(&e, &sample("resp_old", now - RESPONSE_TTL_SECS - 1));
        put(&e, &sample("resp_new", now));
        e.periodic_eviction();
        assert_eq!(stored(&e), ["resp_new"]);
    }
}
