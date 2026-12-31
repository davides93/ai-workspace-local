//! Durable storage for OpenAI Responses API (`POST /v1/responses`, `GET/DELETE /v1/responses/{id}`).
//!
//! Completed responses are persisted in the SQLite `documents` table under kind `oai_response`,
//! enabling multi-turn `previous_response_id` follow-ups across server restarts while enforcing
//! bounded retention (maximum count and expiration window). Requests with `store: false` never
//! touch this module.

use crate::Engine;
use aiw_core::Result;
use aiw_runtimes::Msg;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Kind of the document rows in the SQLite `documents` table.
const RESPONSE_KIND: &str = "oai_response";

/// Maximum number of stored responses kept in local SQLite storage.
pub const MAX_STORED_RESPONSES: usize = 500;

/// Retention window (in seconds) before a stored response expires (7 days).
pub const RESPONSE_TTL_SECS: i64 = 7 * 24 * 60 * 60;

/// Durable record of a completed `/v1/responses` turn.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct StoredResponse {
    pub id: String,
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
    /// Loads a stored response by ID, returning `None` if missing or expired.
    pub fn get_oai_response(&self, id: &str) -> Result<Option<StoredResponse>> {
        self.get_oai_response_at(id, now_unix_secs(), RESPONSE_TTL_SECS)
    }

    pub(crate) fn get_oai_response_at(&self, id: &str, now_unix: i64, ttl_secs: i64) -> Result<Option<StoredResponse>> {
        let Some(rec) = self.0.store.get_doc::<StoredResponse>(RESPONSE_KIND, id)? else {
            return Ok(None);
        };
        if rec.is_expired(now_unix, ttl_secs) {
            let _ = self.0.store.delete_doc(RESPONSE_KIND, id);
            return Ok(None);
        }
        Ok(Some(rec))
    }

    /// Persists a completed response record and enforces bounded retention (TTL + max count).
    pub fn save_oai_response(&self, record: &StoredResponse) -> Result<()> {
        self.0.store.put_doc(RESPONSE_KIND, &record.id, record)?;
        let _ = self.prune_oai_responses_with(MAX_STORED_RESPONSES, RESPONSE_TTL_SECS, now_unix_secs());
        Ok(())
    }

    /// Deletes a stored response by ID, returning `true` if a record was removed.
    pub fn delete_oai_response(&self, id: &str) -> Result<bool> {
        self.0.store.delete_doc(RESPONSE_KIND, id)
    }

    /// Removes expired stored responses and trims the oldest entries beyond `max_count`.
    pub fn prune_oai_responses_with(&self, max_count: usize, ttl_secs: i64, now_unix: i64) -> Result<usize> {
        let all = self.0.store.list_docs::<StoredResponse>(RESPONSE_KIND)?;
        let mut removed = 0usize;
        let mut active = Vec::with_capacity(all.len());
        for rec in all {
            if rec.is_expired(now_unix, ttl_secs) {
                if self.0.store.delete_doc(RESPONSE_KIND, &rec.id)? {
                    removed += 1;
                }
            } else {
                active.push(rec);
            }
        }
        if active.len() > max_count {
            // Sort oldest first by `(created_at, id)` so sortable `resp_` IDs break ties deterministically.
            active.sort_by(|a, b| a.created_at.cmp(&b.created_at).then_with(|| a.id.cmp(&b.id)));
            let excess = active.len() - max_count;
            for rec in active.into_iter().take(excess) {
                if self.0.store.delete_doc(RESPONSE_KIND, &rec.id)? {
                    removed += 1;
                }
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

    fn sample(id: &str, created_at: i64) -> StoredResponse {
        StoredResponse {
            id: id.into(),
            model: "default".into(),
            created_at,
            previous_response_id: None,
            instructions: Some("Be concise".into()),
            messages: vec![Msg::user("hello"), Msg::assistant("world")],
            output: vec![json!({"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": "world"}]})],
            response: json!({"id": id, "object": "response", "status": "completed", "output_text": "world"}),
        }
    }

    #[tokio::test]
    async fn stored_response_persists_across_engine_restarts_and_deletes() {
        let dir = tempfile::tempdir().unwrap();
        let ws = tempfile::tempdir().unwrap();
        let now = now_unix_secs();
        let rec = sample("resp_0001", now);

        {
            let e = test_engine(dir.path(), ws.path()).await;
            assert!(e.get_oai_response("resp_0001").unwrap().is_none());
            e.save_oai_response(&rec).unwrap();
            assert_eq!(e.get_oai_response("resp_0001").unwrap(), Some(rec.clone()));
        }

        // Reopen Engine on the same data_dir (simulates server restart).
        {
            let e = test_engine(dir.path(), ws.path()).await;
            assert_eq!(e.get_oai_response("resp_0001").unwrap(), Some(rec));
            assert!(e.delete_oai_response("resp_0001").unwrap());
            assert!(!e.delete_oai_response("resp_0001").unwrap());
            assert!(e.get_oai_response("resp_0001").unwrap().is_none());
        }
    }

    #[tokio::test]
    async fn retention_prunes_expired_and_oldest_beyond_max_count() {
        let dir = tempfile::tempdir().unwrap();
        let ws = tempfile::tempdir().unwrap();
        let e = test_engine(dir.path(), ws.path()).await;
        let now = 1_700_000_000i64;

        // Save 1 expired and 4 fresh responses.
        e.0.store.put_doc(RESPONSE_KIND, "resp_expired", &sample("resp_expired", now - 1000)).unwrap();
        e.0.store.put_doc(RESPONSE_KIND, "resp_1", &sample("resp_1", now - 40)).unwrap();
        e.0.store.put_doc(RESPONSE_KIND, "resp_2", &sample("resp_2", now - 30)).unwrap();
        e.0.store.put_doc(RESPONSE_KIND, "resp_3", &sample("resp_3", now - 20)).unwrap();
        e.0.store.put_doc(RESPONSE_KIND, "resp_4", &sample("resp_4", now - 10)).unwrap();

        let removed = e.prune_oai_responses_with(2, 500, now).unwrap();
        assert_eq!(removed, 3, "1 expired + 2 oldest active records should be pruned");
        assert!(e.get_oai_response_at("resp_expired", now, 500).unwrap().is_none());
        assert!(e.get_oai_response_at("resp_1", now, 500).unwrap().is_none());
        assert!(e.get_oai_response_at("resp_2", now, 500).unwrap().is_none());
        assert!(e.get_oai_response_at("resp_3", now, 500).unwrap().is_some());
        assert!(e.get_oai_response_at("resp_4", now, 500).unwrap().is_some());

        // Reading an expired record directly deletes it and returns None.
        assert!(e.get_oai_response_at("resp_3", now + 1000, 500).unwrap().is_none());
        assert!(e.0.store.get_doc::<StoredResponse>(RESPONSE_KIND, "resp_3").unwrap().is_none());
    }
}
