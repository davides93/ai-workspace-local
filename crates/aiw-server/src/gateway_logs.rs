//! In-memory bounded ring buffer and live broadcast stream for `/v1/*` gateway traffic.
//!
//! Privacy and memory guardrails:
//! - Entries live strictly in memory (never written to disk or `tracing` logs).
//! - Sensitive headers (`authorization`, `x-api-key`, `cookie`, `set-cookie`, `proxy-authorization`)
//!   are stripped before storing or broadcasting.
//! - Ring buffer is capped at [`MAX_LOG_ENTRIES`] (500).
//! - Request and response payload capture is disabled by default (`capture_payloads == false`)
//!   until explicitly enabled for the active session, and previews are truncated at
//!   [`MAX_PAYLOAD_BYTES`] (64 KiB).

use axum::http::HeaderMap;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::broadcast;

/// Maximum number of gateway log entries retained in the in-memory ring buffer.
pub const MAX_LOG_ENTRIES: usize = 500;

/// Maximum byte length of a captured request or response payload preview (64 KiB).
pub const MAX_PAYLOAD_BYTES: usize = 64 * 1024;

/// Broadcast channel capacity for live SSE subscribers.
const BROADCAST_CAPACITY: usize = 256;

/// Sensitive header names stripped before any entry is stored or streamed.
const REDACTED_HEADERS: &[&str] = &["authorization", "x-api-key", "cookie", "set-cookie", "proxy-authorization"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GatewayProtocol {
    Openai,
    Anthropic,
    Audio,
}

impl GatewayProtocol {
    pub fn from_path(path: &str) -> Self {
        if path.starts_with("/v1/messages") {
            Self::Anthropic
        } else if path.starts_with("/v1/audio/") {
            Self::Audio
        } else {
            Self::Openai
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GatewayLogEntry {
    pub id: String,
    pub timestamp: String,
    pub protocol: GatewayProtocol,
    pub method: String,
    pub path: String,
    pub status: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub requested_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolved_model: Option<String>,
    pub latency_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ttft_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub completion_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tokens_per_sec: Option<f64>,
    pub stream: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_body: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub response_body: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GatewayLogSnapshot {
    pub capture_payloads: bool,
    pub entries: Vec<GatewayLogEntry>,
}

struct Inner {
    entries: Mutex<VecDeque<GatewayLogEntry>>,
    tx: broadcast::Sender<GatewayLogEntry>,
    capture_payloads: AtomicBool,
}

#[derive(Clone)]
pub struct GatewayLogStore {
    inner: Arc<Inner>,
}

impl Default for GatewayLogStore {
    fn default() -> Self {
        Self::new()
    }
}

impl GatewayLogStore {
    pub fn new() -> Self {
        let (tx, _) = broadcast::channel(BROADCAST_CAPACITY);
        Self {
            inner: Arc::new(Inner {
                entries: Mutex::new(VecDeque::with_capacity(MAX_LOG_ENTRIES)),
                tx,
                capture_payloads: AtomicBool::new(false),
            }),
        }
    }

    pub fn capture_payloads(&self) -> bool {
        self.inner.capture_payloads.load(Ordering::Relaxed)
    }

    pub fn set_capture_payloads(&self, enabled: bool) -> bool {
        self.inner.capture_payloads.store(enabled, Ordering::Relaxed);
        enabled
    }

    pub fn subscribe(&self) -> broadcast::Receiver<GatewayLogEntry> {
        self.inner.tx.subscribe()
    }

    pub fn snapshot(&self) -> GatewayLogSnapshot {
        let entries = self.inner.entries.lock().unwrap_or_else(|e| e.into_inner()).iter().cloned().collect();
        GatewayLogSnapshot { capture_payloads: self.capture_payloads(), entries }
    }

    pub fn clear(&self) {
        self.inner.entries.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }

    /// Stores a sanitized entry in the bounded ring buffer and broadcasts it to live subscribers.
    pub fn push(&self, mut entry: GatewayLogEntry) {
        // Defense in depth: strip any sensitive header keys even if a caller constructed headers manually.
        entry.headers.retain(|k, _| !is_redacted_header(k));
        if !self.capture_payloads() {
            entry.request_body = None;
            entry.response_body = None;
            entry.truncated = false;
        } else {
            let mut truncated = entry.truncated;
            if let Some(req) = entry.request_body.take() {
                let (s, t) = truncate_preview(&req, MAX_PAYLOAD_BYTES);
                entry.request_body = Some(s);
                truncated |= t;
            }
            if let Some(res) = entry.response_body.take() {
                let (s, t) = truncate_preview(&res, MAX_PAYLOAD_BYTES);
                entry.response_body = Some(s);
                truncated |= t;
            }
            entry.truncated = truncated;
        }
        {
            let mut guard = self.inner.entries.lock().unwrap_or_else(|e| e.into_inner());
            if guard.len() >= MAX_LOG_ENTRIES {
                guard.pop_front();
            }
            guard.push_back(entry.clone());
        }
        let _ = self.inner.tx.send(entry);
    }

    /// Records a rejected `/v1/*` request (e.g. 401 unauthorized or 403 CORS/origin/scope denial).
    pub fn record_rejection(&self, method: &str, path: &str, headers: &HeaderMap, status: u16, reason: &str, latency_ms: u64) {
        if !is_gateway_path(path) {
            return;
        }
        self.push(GatewayLogEntry {
            id: aiw_core::ids::new_id("gwlog"),
            timestamp: jiff::Timestamp::now().to_string(),
            protocol: GatewayProtocol::from_path(path),
            method: method.to_string(),
            path: path.to_string(),
            status,
            requested_model: None,
            resolved_model: None,
            latency_ms,
            ttft_ms: None,
            prompt_tokens: None,
            completion_tokens: None,
            tokens_per_sec: None,
            stream: false,
            error: Some(reason.to_string()),
            headers: sanitize_headers(headers),
            request_body: None,
            response_body: None,
            truncated: false,
        });
    }
}

pub fn is_gateway_path(path: &str) -> bool {
    path.starts_with("/v1/")
}

pub fn is_redacted_header(name: &str) -> bool {
    REDACTED_HEADERS.iter().any(|h| name.eq_ignore_ascii_case(h))
}

/// Copies request headers into a sorted map while stripping credentials and cookies.
pub fn sanitize_headers(headers: &HeaderMap) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for (name, value) in headers {
        let key = name.as_str();
        if is_redacted_header(key) {
            continue;
        }
        if let Ok(v) = value.to_str() {
            out.insert(key.to_string(), v.to_string());
        }
    }
    out
}

/// Truncates `s` to at most `max_bytes` on a valid UTF-8 char boundary.
pub fn truncate_preview(s: &str, max_bytes: usize) -> (String, bool) {
    if s.len() <= max_bytes {
        return (s.to_string(), false);
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    (s[..end].to_string(), true)
}

/// Computes tokens/sec rounded to one decimal place when both tokens and duration are positive.
pub fn compute_tokens_per_sec(completion_tokens: Option<u64>, latency_ms: u64) -> Option<f64> {
    let tokens = completion_tokens?;
    if tokens == 0 || latency_ms == 0 {
        return None;
    }
    let tps = (tokens as f64) / (latency_ms as f64 / 1000.0);
    Some((tps * 10.0).round() / 10.0)
}

/// Helper to capture a preview string only when payload capture is active.
pub fn capture_if_enabled(store: &GatewayLogStore, value: &serde_json::Value) -> Option<String> {
    store.capture_payloads().then(|| {
        let s = value.to_string();
        truncate_preview(&s, MAX_PAYLOAD_BYTES).0
    })
}

/// Appends streaming text into an optional bounded buffer without exceeding `MAX_PAYLOAD_BYTES`.
pub fn push_stream_preview(buf: &mut Option<(String, bool)>, chunk: &str) {
    let Some((ref mut s, ref mut truncated)) = buf else {
        return;
    };
    if *truncated || chunk.is_empty() {
        return;
    }
    let remaining = MAX_PAYLOAD_BYTES.saturating_sub(s.len());
    if chunk.len() <= remaining {
        s.push_str(chunk);
    } else {
        let (part, _) = truncate_preview(chunk, remaining);
        s.push_str(&part);
        *truncated = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::{HeaderName, HeaderValue};

    fn sample_entry(idx: usize) -> GatewayLogEntry {
        GatewayLogEntry {
            id: format!("gwlog_{idx}"),
            timestamp: "2026-12-31T00:00:00Z".into(),
            protocol: GatewayProtocol::Openai,
            method: "POST".into(),
            path: "/v1/chat/completions".into(),
            status: 200,
            requested_model: Some("qwen3".into()),
            resolved_model: Some("qwen3-q8".into()),
            latency_ms: 120,
            ttft_ms: Some(30),
            prompt_tokens: Some(10),
            completion_tokens: Some(24),
            tokens_per_sec: Some(200.0),
            stream: false,
            error: None,
            headers: BTreeMap::new(),
            request_body: Some("{\"prompt\":\"hello\"}".into()),
            response_body: Some("{\"reply\":\"world\"}".into()),
            truncated: false,
        }
    }

    #[test]
    fn ring_buffer_caps_at_500_entries() {
        let store = GatewayLogStore::new();
        for i in 0..525 {
            store.push(sample_entry(i));
        }
        let snap = store.snapshot();
        assert_eq!(snap.entries.len(), MAX_LOG_ENTRIES);
        assert_eq!(snap.entries.first().map(|e| e.id.as_str()), Some("gwlog_25"));
        assert_eq!(snap.entries.last().map(|e| e.id.as_str()), Some("gwlog_524"));
    }

    #[test]
    fn strips_sensitive_headers() {
        let mut h = HeaderMap::new();
        h.insert(HeaderName::from_static("authorization"), HeaderValue::from_static("Bearer secret-token"));
        h.insert(HeaderName::from_static("x-api-key"), HeaderValue::from_static("sk-secret"));
        h.insert(HeaderName::from_static("cookie"), HeaderValue::from_static("session=abc"));
        h.insert(HeaderName::from_static("origin"), HeaderValue::from_static("http://evil.example"));
        h.insert(HeaderName::from_static("content-type"), HeaderValue::from_static("application/json"));

        let clean = sanitize_headers(&h);
        assert!(!clean.contains_key("authorization"));
        assert!(!clean.contains_key("x-api-key"));
        assert!(!clean.contains_key("cookie"));
        assert_eq!(clean.get("origin").map(String::as_str), Some("http://evil.example"));
        assert_eq!(clean.get("content-type").map(String::as_str), Some("application/json"));
    }

    #[test]
    fn payload_capture_is_off_by_default_and_truncates_at_64_kib() {
        let store = GatewayLogStore::new();
        assert!(!store.capture_payloads());
        store.push(sample_entry(1));
        let snap = store.snapshot();
        assert!(snap.entries[0].request_body.is_none());
        assert!(snap.entries[0].response_body.is_none());

        store.set_capture_payloads(true);
        let mut big = sample_entry(2);
        big.request_body = Some("a".repeat(MAX_PAYLOAD_BYTES + 1024));
        big.response_body = Some("€".repeat(MAX_PAYLOAD_BYTES)); // multi-byte UTF-8
        store.push(big);
        let snap = store.snapshot();
        let last = snap.entries.last().unwrap();
        assert!(last.truncated);
        assert_eq!(last.request_body.as_ref().unwrap().len(), MAX_PAYLOAD_BYTES);
        assert!(last.response_body.as_ref().unwrap().len() <= MAX_PAYLOAD_BYTES);
    }

    #[test]
    fn protocol_inferred_from_path() {
        assert_eq!(GatewayProtocol::from_path("/v1/chat/completions"), GatewayProtocol::Openai);
        assert_eq!(GatewayProtocol::from_path("/v1/embeddings"), GatewayProtocol::Openai);
        assert_eq!(GatewayProtocol::from_path("/v1/models"), GatewayProtocol::Openai);
        assert_eq!(GatewayProtocol::from_path("/v1/messages"), GatewayProtocol::Anthropic);
        assert_eq!(GatewayProtocol::from_path("/v1/messages/count_tokens"), GatewayProtocol::Anthropic);
        assert_eq!(GatewayProtocol::from_path("/v1/audio/speech"), GatewayProtocol::Audio);
        assert_eq!(GatewayProtocol::from_path("/v1/audio/transcriptions"), GatewayProtocol::Audio);
    }
}
