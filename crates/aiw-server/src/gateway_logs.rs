//! In-memory bounded ring buffer and live broadcast stream for `/v1/*` gateway traffic.
//!
//! Privacy and memory guardrails:
//! - Entries live strictly in memory (never written to disk or `tracing` logs).
//! - Only the harmless headers of [`LOGGED_HEADERS`] are kept: a header nobody thought of is not logged.
//! - Ring buffer is capped at [`MAX_LOG_ENTRIES`] (500).
//! - Request and response payload capture is disabled by default (`capture_payloads == false`)
//!   until explicitly enabled for the active session, and previews are truncated at
//!   [`MAX_PAYLOAD_BYTES`] (64 KiB). Turning it off deletes what was captured.
//! - Only a request that came in while capture was on, and ended before it was turned off, keeps its texts. Turning it
//!   on does not reach a body still on its way, and turning it off and on again does not bring back the texts of a
//!   request still running.
//! - While capture is off an error is logged as a fixed category: its text may quote the prompt.

use axum::http::HeaderMap;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tokio::sync::broadcast;

/// Maximum number of gateway log entries retained in the in-memory ring buffer.
pub const MAX_LOG_ENTRIES: usize = 500;

/// Maximum byte length of a captured request or response payload preview (64 KiB).
pub const MAX_PAYLOAD_BYTES: usize = 64 * 1024;

/// Maximum byte length of the other client-supplied texts of an entry (model, path, error, each header).
pub const MAX_TEXT_BYTES: usize = 2 * 1024;

/// nginx's "client closed request": the client went away before the end of the answer.
const CLIENT_CLOSED: u16 = 499;

/// Broadcast channel capacity for live SSE subscribers.
const BROADCAST_CAPACITY: usize = 256;

/// The only headers stored or streamed. Clients send keys under many names (`api-key`, `x-goog-api-key`…), so no denylist.
const LOGGED_HEADERS: &[&str] = &[
    "accept",
    "accept-encoding",
    "accept-language",
    "access-control-request-headers",
    "access-control-request-method",
    "anthropic-beta",
    "anthropic-version",
    "content-length",
    "content-type",
    "host",
    "openai-beta",
    "origin",
    "sec-fetch-mode",
    "sec-fetch-site",
    "user-agent",
    "x-request-id",
];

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
    /// Most entries kept ([`MAX_LOG_ENTRIES`]).
    pub capacity: usize,
    pub entries: Vec<GatewayLogEntry>,
}

/// An entry as it is kept and as it waits for the live subscribers.
#[derive(Clone)]
pub(crate) struct Stored {
    entry: GatewayLogEntry,
    /// The capture it was pushed in (when that one was turned on): it holds bodies or the full text of an error.
    captured: Option<Instant>,
    /// How many times the log had been emptied when it was pushed.
    clears: u64,
}

struct Inner {
    entries: Mutex<VecDeque<Stored>>,
    tx: broadcast::Sender<Stored>,
    /// When capture was last turned on, `None` while it is off. Changed only while `entries` is locked.
    capture_since: Mutex<Option<Instant>>,
    /// How many times the log has been emptied. Changed only while `entries` is locked.
    clears: AtomicU64,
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
                capture_since: Mutex::new(None),
                clears: AtomicU64::new(0),
            }),
        }
    }

    fn capture_since(&self) -> Option<Instant> {
        *self.inner.capture_since.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn capture_payloads(&self) -> bool {
        self.capture_since().is_some()
    }

    /// The capture that covers a request started then: it was already on, and nobody has turned it off since.
    fn capture_of(&self, started: Instant) -> Option<Instant> {
        self.capture_since().filter(|since| *since <= started)
    }

    /// Turning capture off also deletes what it had captured.
    pub fn set_capture_payloads(&self, enabled: bool) -> bool {
        let mut guard = self.inner.entries.lock().unwrap_or_else(|e| e.into_inner());
        if enabled != self.capture_payloads() {
            *self.inner.capture_since.lock().unwrap_or_else(|e| e.into_inner()) = enabled.then(Instant::now);
        }
        if !enabled {
            for stored in guard.iter_mut() {
                if stored.captured.take().is_some() {
                    drop_captured(&mut stored.entry);
                }
            }
        }
        enabled
    }

    /// What is broadcast goes through [`Self::live_entry`] before it leaves.
    pub(crate) fn subscribe(&self) -> broadcast::Receiver<Stored> {
        self.inner.tx.subscribe()
    }

    pub fn snapshot(&self) -> GatewayLogSnapshot {
        // One lock for both: the rows always match the capture state they come with.
        let guard = self.inner.entries.lock().unwrap_or_else(|e| e.into_inner());
        let entries = guard.iter().map(|s| s.entry.clone()).collect();
        GatewayLogSnapshot { capture_payloads: self.capture_payloads(), capacity: MAX_LOG_ENTRIES, entries }
    }

    /// Empties the log and says how many entries it held. What still waits for a live subscriber goes too.
    pub fn clear(&self) -> usize {
        let mut guard = self.inner.entries.lock().unwrap_or_else(|e| e.into_inner());
        self.inner.clears.fetch_add(1, Ordering::SeqCst);
        guard.drain(..).count()
    }

    /// Stores a sanitized entry in the bounded ring buffer and broadcasts it to live subscribers. `started`: when the
    /// request came in, which decides whether its texts may be kept.
    pub fn push(&self, started: Instant, entry: GatewayLogEntry) {
        self.store(entry, Some(started));
    }

    /// Without `started` the error is one of our own sentences, safe to log with capture off.
    fn store(&self, mut entry: GatewayLogEntry, started: Option<Instant>) {
        // Defense in depth, even if a caller built the headers by hand.
        entry.headers.retain(|k, _| is_logged_header(k));
        for text in entry.headers.values_mut().chain([&mut entry.path, &mut entry.method]) {
            cap_text(text);
        }
        for text in [&mut entry.requested_model, &mut entry.resolved_model, &mut entry.error].into_iter().flatten() {
            cap_text(text);
        }
        for body in [&mut entry.request_body, &mut entry.response_body].into_iter().flatten() {
            let (cut, truncated) = truncate_preview(body, MAX_PAYLOAD_BYTES);
            if truncated {
                *body = cut;
                entry.truncated = true;
            }
        }
        let stored = {
            let mut guard = self.inner.entries.lock().unwrap_or_else(|e| e.into_inner());
            // Read under the lock: an entry cannot slip in after `set_capture_payloads(false)` cleaned the buffer.
            let captured = started.and_then(|at| self.capture_of(at));
            if started.is_some() && captured.is_none() {
                drop_captured(&mut entry);
            }
            if guard.len() >= MAX_LOG_ENTRIES {
                guard.pop_front();
            }
            let stored = Stored { entry, captured, clears: self.inner.clears.load(Ordering::SeqCst) };
            guard.push_back(stored.clone());
            stored
        };
        let _ = self.inner.tx.send(stored);
    }

    /// The entry to send to a live subscriber. It may have waited in a slow reader's queue while the log was emptied:
    /// then there is nothing to send. Or while its capture was turned off: then it loses its texts here too, even if
    /// capture is on again.
    pub(crate) fn live_entry(&self, stored: Stored) -> Option<GatewayLogEntry> {
        let Stored { mut entry, captured, clears } = stored;
        if clears != self.inner.clears.load(Ordering::SeqCst) {
            return None;
        }
        if captured.is_some() && captured != self.capture_since() {
            drop_captured(&mut entry);
        }
        Some(entry)
    }

    /// Records a rejected `/v1/*` request (e.g. 401 unauthorized or 403 CORS/origin/scope denial).
    pub fn record_rejection(&self, method: &str, path: &str, headers: &HeaderMap, status: u16, reason: &str, latency_ms: u64) {
        if !is_gateway_path(path) {
            return;
        }
        let entry = GatewayLogEntry {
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
        };
        self.store(entry, None);
    }
}

/// Records one streamed answer, exactly once: at its end, or on drop when the client goes away before it.
pub(crate) struct StreamTracker {
    store: GatewayLogStore,
    path: &'static str,
    started: Instant,
    headers: BTreeMap<String, String>,
    requested_model: Option<String>,
    resolved_model: Option<String>,
    request_body: Option<String>,
    response_preview: Option<(String, bool)>,
    ttft_ms: Option<u64>,
    pub(crate) prompt_tokens: Option<u64>,
    pub(crate) completion_tokens: Option<u64>,
    pub(crate) error: Option<String>,
    /// The model finished its answer: a client that hangs up now has received all of it.
    pub(crate) complete: bool,
    recorded: bool,
}

impl StreamTracker {
    pub(crate) fn new(
        store: &GatewayLogStore,
        path: &'static str,
        started: Instant,
        headers: BTreeMap<String, String>,
        requested_model: Option<String>,
        resolved_model: Option<String>,
        request_body: Option<String>,
    ) -> Self {
        Self {
            store: store.clone(),
            path,
            started,
            headers,
            requested_model,
            resolved_model,
            request_body,
            response_preview: store.capture_of(started).map(|_| (String::new(), false)),
            ttft_ms: None,
            prompt_tokens: None,
            completion_tokens: None,
            error: None,
            complete: false,
            recorded: false,
        }
    }

    pub(crate) fn mark_first_token(&mut self) {
        if self.ttft_ms.is_none() {
            self.ttft_ms = Some(self.started.elapsed().as_millis() as u64);
        }
    }

    /// Text sent to the client: the first token, and the preview when capture is on. Once capture is turned off what was
    /// kept so far goes, and nothing more is kept until the end.
    pub(crate) fn text(&mut self, chunk: &str) {
        self.mark_first_token();
        if self.response_preview.is_some() && self.store.capture_of(self.started).is_none() {
            self.response_preview = None;
            self.request_body = None;
        }
        push_stream_preview(&mut self.response_preview, chunk);
    }

    pub(crate) fn finish(&mut self) {
        self.complete = true;
        self.record();
    }

    fn record(&mut self) {
        if self.recorded {
            return;
        }
        self.recorded = true;
        let latency_ms = self.started.elapsed().as_millis() as u64;
        let (response_body, truncated) = match self.response_preview.take() {
            Some((s, t)) => (Some(s), t),
            None => (None, false),
        };
        let status = match (&self.error, self.complete) {
            (Some(_), _) => 502,
            (None, true) => 200,
            (None, false) => CLIENT_CLOSED,
        };
        self.store.push(
            self.started,
            GatewayLogEntry {
                id: aiw_core::ids::new_id("gwlog"),
                timestamp: jiff::Timestamp::now().to_string(),
                protocol: GatewayProtocol::from_path(self.path),
                method: "POST".into(),
                path: self.path.into(),
                status,
                requested_model: self.requested_model.take(),
                resolved_model: self.resolved_model.take(),
                latency_ms,
                ttft_ms: self.ttft_ms,
                prompt_tokens: self.prompt_tokens,
                completion_tokens: self.completion_tokens,
                tokens_per_sec: compute_tokens_per_sec(self.completion_tokens, latency_ms),
                stream: true,
                error: self.error.take().or_else(|| (status == CLIENT_CLOSED).then(|| error_category(status).to_string())),
                headers: std::mem::take(&mut self.headers),
                request_body: self.request_body.take(),
                response_body,
                truncated,
            },
        );
    }
}

impl Drop for StreamTracker {
    fn drop(&mut self) {
        self.record();
    }
}

pub fn is_gateway_path(path: &str) -> bool {
    path.starts_with("/v1/")
}

fn is_logged_header(name: &str) -> bool {
    LOGGED_HEADERS.iter().any(|h| name.eq_ignore_ascii_case(h))
}

/// Copies the harmless request headers into a sorted map.
pub fn sanitize_headers(headers: &HeaderMap) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for (name, value) in headers {
        let key = name.as_str();
        if !is_logged_header(key) {
            continue;
        }
        if let Ok(v) = value.to_str() {
            out.insert(key.to_string(), v.to_string());
        }
    }
    out
}

/// What an error is called while capture is off: nothing that comes from the request or from a runtime.
fn error_category(status: u16) -> &'static str {
    match status {
        401 => "token mancante o non valido",
        403 => "richiesta non consentita",
        404 => "risorsa non trovata",
        409 => "conflitto con lo stato attuale",
        413 => "richiesta troppo grande",
        429 => "troppe richieste",
        CLIENT_CLOSED => "client disconnesso prima della fine della risposta",
        502 => "errore del motore durante la risposta",
        503 => "nessun modello pronto per questa richiesta",
        400..=498 => "richiesta non valida",
        _ => "errore del motore o del server",
    }
}

/// Removes everything that exists only because capture was on.
fn drop_captured(entry: &mut GatewayLogEntry) {
    entry.request_body = None;
    entry.response_body = None;
    entry.truncated = false;
    if entry.error.is_some() {
        entry.error = Some(error_category(entry.status).into());
    }
}

/// Cuts a client-supplied text to [`MAX_TEXT_BYTES`]; the ellipsis shows the cut.
fn cap_text(s: &mut String) {
    let (mut cut, truncated) = truncate_preview(s, MAX_TEXT_BYTES);
    if truncated {
        cut.push('…');
        *s = cut;
    }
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

/// Helper to capture a preview string only when payload capture is active. It keeps a few bytes more than
/// `MAX_PAYLOAD_BYTES`, so that [`GatewayLogStore::push`] makes the cut and marks the entry as truncated.
pub fn capture_if_enabled(store: &GatewayLogStore, value: &serde_json::Value) -> Option<String> {
    store.capture_payloads().then(|| {
        let s = value.to_string();
        truncate_preview(&s, MAX_PAYLOAD_BYTES + 4).0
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
            store.push(Instant::now(), sample_entry(i));
        }
        let snap = store.snapshot();
        assert_eq!(snap.entries.len(), MAX_LOG_ENTRIES);
        assert_eq!(snap.entries.first().map(|e| e.id.as_str()), Some("gwlog_25"));
        assert_eq!(snap.entries.last().map(|e| e.id.as_str()), Some("gwlog_524"));
    }

    #[test]
    fn keeps_only_harmless_headers() {
        let mut h = HeaderMap::new();
        h.insert(HeaderName::from_static("authorization"), HeaderValue::from_static("Bearer secret-token"));
        h.insert(HeaderName::from_static("x-api-key"), HeaderValue::from_static("sk-secret"));
        h.insert(HeaderName::from_static("cookie"), HeaderValue::from_static("session=abc"));
        h.insert(HeaderName::from_static("api-key"), HeaderValue::from_static("sk-secret"));
        h.insert(HeaderName::from_static("x-goog-api-key"), HeaderValue::from_static("sk-secret"));
        h.insert(HeaderName::from_static("x-some-new-token"), HeaderValue::from_static("sk-secret"));
        h.insert(HeaderName::from_static("origin"), HeaderValue::from_static("http://evil.example"));
        h.insert(HeaderName::from_static("content-type"), HeaderValue::from_static("application/json"));

        let clean = sanitize_headers(&h);
        assert_eq!(clean.keys().collect::<Vec<_>>(), ["content-type", "origin"]);
        assert_eq!(clean.get("origin").map(String::as_str), Some("http://evil.example"));
        assert_eq!(clean.get("content-type").map(String::as_str), Some("application/json"));
    }

    #[test]
    fn payload_capture_is_off_by_default_and_truncates_at_64_kib() {
        let store = GatewayLogStore::new();
        assert!(!store.capture_payloads());
        store.push(Instant::now(), sample_entry(1));
        let snap = store.snapshot();
        assert!(snap.entries[0].request_body.is_none());
        assert!(snap.entries[0].response_body.is_none());

        store.set_capture_payloads(true);
        let mut big = sample_entry(2);
        big.request_body = Some("a".repeat(MAX_PAYLOAD_BYTES + 1024));
        big.response_body = Some("€".repeat(MAX_PAYLOAD_BYTES)); // multi-byte UTF-8
        store.push(Instant::now(), big);
        let snap = store.snapshot();
        let last = snap.entries.last().unwrap();
        assert!(last.truncated);
        assert_eq!(last.request_body.as_ref().unwrap().len(), MAX_PAYLOAD_BYTES);
        assert!(last.response_body.as_ref().unwrap().len() <= MAX_PAYLOAD_BYTES);
    }

    #[test]
    fn a_body_cut_by_the_capture_helper_is_marked_as_truncated() {
        let store = GatewayLogStore::new();
        store.set_capture_payloads(true);
        for filler in ["a", "€"] {
            let mut entry = sample_entry(1);
            entry.request_body = capture_if_enabled(&store, &serde_json::json!({ "text": filler.repeat(MAX_PAYLOAD_BYTES) }));
            store.push(Instant::now(), entry);
            let last = store.snapshot().entries.pop().unwrap();
            assert!(last.truncated, "{filler}");
            assert!(last.request_body.unwrap().len() <= MAX_PAYLOAD_BYTES);
        }
    }

    #[test]
    fn every_client_supplied_text_is_capped() {
        let store = GatewayLogStore::new();
        store.set_capture_payloads(true);
        let long = "è".repeat(MAX_TEXT_BYTES);
        let mut entry = sample_entry(1);
        entry.requested_model = Some(long.clone());
        entry.error = Some(long.clone());
        entry.path = long.clone();
        entry.headers = BTreeMap::from([("user-agent".to_string(), long)]);
        store.push(Instant::now(), entry);
        let last = store.snapshot().entries.pop().unwrap();
        for text in [last.requested_model.unwrap(), last.error.unwrap(), last.path, last.headers["user-agent"].clone()] {
            assert!(text.len() <= MAX_TEXT_BYTES + '…'.len_utf8() && text.ends_with('…'), "{} bytes", text.len());
        }
    }

    #[test]
    fn turning_capture_off_deletes_what_was_captured() {
        let store = GatewayLogStore::new();
        store.set_capture_payloads(true);
        let mut slow_reader = store.subscribe();
        let mut failed = sample_entry(1);
        failed.status = 400;
        failed.error = Some("invalid type: string \"my prompt\"".into());
        store.push(Instant::now(), failed.clone());
        // No body to recognize it by: only the text of its error.
        store.push(Instant::now(), GatewayLogEntry { request_body: None, response_body: None, ..failed });
        store.record_rejection("POST", "/v1/messages", &HeaderMap::new(), 401, "il token è scaduto", 1);

        store.set_capture_payloads(false);
        let kept = store.snapshot().entries;
        // What a slow subscriber has not read yet loses it too, even if it reads once capture is on again.
        store.set_capture_payloads(true);
        let sent: Vec<_> = std::iter::from_fn(|| slow_reader.try_recv().ok()).filter_map(|s| store.live_entry(s)).collect();
        for entries in [kept, sent] {
            assert_eq!(entries.len(), 3);
            assert!(entries.iter().all(|e| e.request_body.is_none() && e.response_body.is_none()));
            let errors: Vec<_> = entries.iter().map(|e| e.error.as_deref().unwrap()).collect();
            assert_eq!(errors, ["richiesta non valida", "richiesta non valida", "il token è scaduto"], "our own sentences stay");
        }

        // What is captured now reaches it whole, also if capture is turned on twice.
        store.push(Instant::now(), sample_entry(2));
        store.set_capture_payloads(true);
        assert!(store.live_entry(slow_reader.try_recv().unwrap()).unwrap().request_body.is_some());
    }

    #[test]
    fn emptying_the_log_also_drops_what_waits_for_a_live_reader() {
        let store = GatewayLogStore::new();
        store.set_capture_payloads(true);
        let mut slow_reader = store.subscribe();
        store.push(Instant::now(), sample_entry(1));
        assert_eq!(store.clear(), 1);
        store.push(Instant::now(), sample_entry(2));
        let sent: Vec<_> = std::iter::from_fn(|| slow_reader.try_recv().ok()).filter_map(|s| store.live_entry(s)).collect();
        assert_eq!(sent.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), [sample_entry(2).id]);
        assert!(sent[0].request_body.is_some(), "what comes after is whole");
    }

    #[test]
    fn a_request_running_while_capture_changes_keeps_nothing() {
        let store = GatewayLogStore::new();
        let started = Instant::now();
        store.set_capture_payloads(true);
        store.push(started, sample_entry(1));
        assert!(store.snapshot().entries[0].request_body.is_none(), "it started with capture off");

        let started = Instant::now();
        let body = capture_if_enabled(&store, &serde_json::json!("my prompt"));
        assert!(body.is_some());
        let mut stream = StreamTracker::new(&store, "/v1/messages", started, BTreeMap::new(), None, None, body.clone());
        stream.text("before");
        store.set_capture_payloads(false);
        stream.text("while off");
        assert!(stream.request_body.is_none() && stream.response_preview.is_none(), "nothing is held until the end either");
        store.set_capture_payloads(true);
        stream.text("after");
        stream.error = Some("my prompt again".into());
        drop(stream);
        store.push(started, GatewayLogEntry { request_body: body, ..sample_entry(2) });
        for entry in &store.snapshot().entries[1..] {
            assert!(entry.request_body.is_none() && entry.response_body.is_none(), "{entry:?}");
            assert!(!entry.error.as_deref().unwrap_or_default().contains("prompt"), "{entry:?}");
        }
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
