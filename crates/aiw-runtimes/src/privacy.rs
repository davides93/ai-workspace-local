//! Reversible privacy decorator for remote [`ChatBackend`] instances.
//!
//! Wraps non-loopback `kind == "remote"` backends so raw vault secrets, pasted credentials,
//! structured PII, images, and remote embeddings are masked or blocked before leaving the device.
//! Placeholders (e.g. `«PII:EMAIL_1»`) are backed by an ephemeral in-memory vault scoped strictly
//! to one request and restored via a bounded-lookahead streaming unmasker on `ChatDelta::Text`,
//! `ChatDelta::Reasoning`, and `ChatDelta::ToolCall` arguments.

use crate::types::{ChatBackend, ChatDelta, ChatRequest, ContentPart, DeltaStream, Msg, MsgContent};
use aiw_core::{Error, Result};
use async_trait::async_trait;
use futures::future::BoxFuture;
use futures::StreamExt;
use regex::{Regex, RegexSet};
use serde::Serialize;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::hash::{Hash, Hasher};
#[cfg(test)]
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use tokio_util::sync::CancellationToken;

/// Irreversible replacement for known vault secrets (and detected credentials in `strict` mode).
pub const REDACTED_SECRET: &str = "[REDACTED:SECRET]";

/// Replacement text inserted when `ImagePolicy::Strip` removes a `ContentPart::ImageUrl`.
pub const IMAGE_STRIPPED_NOTICE: &str = "[Image stripped by cloud privacy policy]";

/// Callback that dynamically supplies exact known secret values (e.g. `Engine::known_secrets`).
pub type SecretsProvider = Arc<dyn Fn() -> Vec<String> + Send + Sync>;

/// Workspace/global privacy defaults applied to non-loopback runtimes unless overridden per runtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PrivacyDefaults {
    pub mode: PrivacyMode,
    pub image_policy: ImagePolicy,
}

impl Default for PrivacyDefaults {
    fn default() -> Self {
        Self { mode: PrivacyMode::Mask, image_policy: ImagePolicy::Ask }
    }
}

/// Callback supplying layered workspace privacy defaults (`privacy.cloud_masking_mode`, `privacy.cloud_image_policy`).
pub type PrivacyDefaultsProvider = Arc<dyn Fn() -> PrivacyDefaults + Send + Sync>;

/// Structured count-only telemetry event emitted per cloud request (`aiw.privacy`).
/// Never carries raw secret strings, PII values, or image bytes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PrivacyEvent {
    pub mode: &'static str,
    pub image_policy: &'static str,
    pub redacted_secrets: usize,
    pub masked_pii: usize,
    pub stripped_images: usize,
    pub sent_images: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runtime: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

/// Optional callback sink notified after masking each outbound request.
pub type PrivacyEventSink = Arc<dyn Fn(PrivacyEvent) + Send + Sync>;

/// Context passed to an [`ImageConsentHandler`] when `ImagePolicy::Ask` holds images before cloud send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageConsentRequest {
    pub runtime_id: String,
    pub model: String,
    pub image_count: usize,
    /// Unique deterministic fingerprints of the `ContentPart::ImageUrl` payloads in this request,
    /// in order of first appearance.
    pub image_fingerprints: Vec<String>,
}

/// Async confirmation callback for `ImagePolicy::Ask`.
/// Returns a map from image fingerprint to `true` (allow sending) or `false` (strip and continue with text only).
/// Any fingerprint omitted from the returned map is treated as stripped (`false`).
pub type ImageConsentHandler = Arc<dyn Fn(ImageConsentRequest) -> BoxFuture<'static, Result<HashMap<String, bool>>> + Send + Sync>;

/// Optional per-run privacy callbacks attached when constructing a backend.
#[derive(Clone, Default)]
pub struct PrivacyHooks {
    pub event_sink: Option<PrivacyEventSink>,
    pub image_consent: Option<ImageConsentHandler>,
}

/// Privacy enforcement mode for a remote runtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrivacyMode {
    /// Reversible placeholders for PII & detected credentials; irreversible redaction for known
    /// vault secrets; configurable image/embed policies (strip images, mask embeddings by default).
    Mask,
    /// Irreversible redaction for known vault secrets AND detected credentials; reversible
    /// placeholders for structured PII; blocks remote embeddings and images by default (an explicit
    /// per-runtime `image_policy` override can relax image handling).
    Strict,
    /// Decorator disabled (e.g. trusted paired LAN peer).
    Off,
}

impl PrivacyMode {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "mask" => Some(Self::Mask),
            "strict" => Some(Self::Strict),
            "off" => Some(Self::Off),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Mask => "mask",
            Self::Strict => "strict",
            Self::Off => "off",
        }
    }
}

/// Policy for `ContentPart::ImageUrl` payloads sent to a remote backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImagePolicy {
    /// Hold images and ask the user for one-time consent (`Allow image once` vs `Keep stripped`).
    Ask,
    /// Replace each `ImageUrl` part with a text notice.
    Strip,
    /// Reject the chat request with `Error::Denied`.
    Block,
    /// Pass `ImageUrl` parts through unchanged.
    Allow,
}

impl ImagePolicy {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "ask" => Some(Self::Ask),
            "strip" => Some(Self::Strip),
            "block" => Some(Self::Block),
            "allow" => Some(Self::Allow),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ask => "ask",
            Self::Strip => "strip",
            Self::Block => "block",
            Self::Allow => "allow",
        }
    }
}

/// Policy for `ChatBackend::embed` calls sent to a remote backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmbedPolicy {
    /// Mask secrets and PII in every input text before posting.
    Mask,
    /// Reject remote embedding calls with `Error::Denied`.
    Block,
    /// Pass embedding texts through unchanged.
    Allow,
}

impl EmbedPolicy {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "mask" => Some(Self::Mask),
            "block" => Some(Self::Block),
            "allow" => Some(Self::Allow),
            _ => None,
        }
    }
}

/// Resolved privacy configuration for a remote runtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PrivacyConfig {
    pub mode: PrivacyMode,
    pub image_policy: ImagePolicy,
    pub embed_policy: EmbedPolicy,
}

impl Default for PrivacyConfig {
    fn default() -> Self {
        Self { mode: PrivacyMode::Mask, image_policy: ImagePolicy::Strip, embed_policy: EmbedPolicy::Mask }
    }
}

impl PrivacyConfig {
    pub fn strict() -> Self {
        Self { mode: PrivacyMode::Strict, image_policy: ImagePolicy::Block, embed_policy: EmbedPolicy::Block }
    }

    pub fn off() -> Self {
        Self { mode: PrivacyMode::Off, image_policy: ImagePolicy::Allow, embed_policy: EmbedPolicy::Allow }
    }

    /// Returns `true` only when text masking, image handling, and remote embeddings are all passthrough.
    pub fn is_passthrough(self) -> bool {
        self.mode == PrivacyMode::Off && self.image_policy == ImagePolicy::Allow && self.embed_policy == EmbedPolicy::Allow
    }

    /// Resolves privacy settings from a runtime manifest's effective settings map.
    ///
    /// Paired LAN peers (`aiw-peer`) default to passthrough (`Off`, `Allow`, `Allow`) unless
    /// configured otherwise; all other remote runtimes resolve `mode`, `image_policy`, and
    /// `embed_policy` independently.
    pub fn from_settings(manifest_id: &str, settings: &Map<String, Value>) -> Self {
        let is_peer = manifest_id == "aiw-peer";
        let mode = settings.get("privacy_mode").and_then(Value::as_str).and_then(PrivacyMode::parse).unwrap_or(if is_peer {
            PrivacyMode::Off
        } else {
            PrivacyMode::Mask
        });
        let image_policy = settings.get("image_policy").and_then(Value::as_str).and_then(ImagePolicy::parse).unwrap_or(
            if is_peer && mode != PrivacyMode::Strict {
                ImagePolicy::Allow
            } else {
                match mode {
                    PrivacyMode::Strict => ImagePolicy::Block,
                    PrivacyMode::Mask => ImagePolicy::Strip,
                    PrivacyMode::Off => ImagePolicy::Allow,
                }
            },
        );
        let embed_policy = settings.get("embed_policy").and_then(Value::as_str).and_then(EmbedPolicy::parse).unwrap_or(
            if is_peer && mode == PrivacyMode::Off {
                EmbedPolicy::Allow
            } else {
                match mode {
                    PrivacyMode::Strict => EmbedPolicy::Block,
                    PrivacyMode::Mask => EmbedPolicy::Mask,
                    PrivacyMode::Off => EmbedPolicy::Allow,
                }
            },
        );
        Self { mode, image_policy, embed_policy }
    }

    /// Resolves privacy settings for a non-loopback runtime using layered precedence:
    /// per-runtime `overrides` > workspace/global `defaults` > built-in manifest fallbacks.
    ///
    /// `mode`, `image_policy`, and `embed_policy` are resolved independently so `PrivacyMode::Off`
    /// never bypasses `image_policy` or explicit `embed_policy`. The most restrictive privacy wins:
    /// `PrivacyMode::Strict` forces `ImagePolicy::Block` over a looser workspace `defaults.image_policy`
    /// (only an explicit per-runtime `image_policy` override can relax it). Trusted `aiw-peer` runtimes default to
    /// passthrough (`Off`, `Allow`, `Allow`) unless explicitly overridden per runtime.
    pub fn resolve(
        manifest_id: &str,
        overrides: Option<&Map<String, Value>>,
        settings: &Map<String, Value>,
        defaults: PrivacyDefaults,
    ) -> Self {
        let is_peer = manifest_id == "aiw-peer";
        let mode = overrides
            .and_then(|o| o.get("privacy_mode"))
            .and_then(Value::as_str)
            .and_then(PrivacyMode::parse)
            .unwrap_or(if is_peer { PrivacyMode::Off } else { defaults.mode });
        let image_policy = overrides.and_then(|o| o.get("image_policy")).and_then(Value::as_str).and_then(ImagePolicy::parse).unwrap_or(
            if mode == PrivacyMode::Strict {
                ImagePolicy::Block
            } else if is_peer {
                ImagePolicy::Allow
            } else {
                defaults.image_policy
            },
        );
        let embed_policy =
            overrides.and_then(|o| o.get("embed_policy")).and_then(Value::as_str).and_then(EmbedPolicy::parse).unwrap_or_else(
                || match mode {
                    PrivacyMode::Strict => EmbedPolicy::Block,
                    PrivacyMode::Mask => {
                        settings.get("embed_policy").and_then(Value::as_str).and_then(EmbedPolicy::parse).unwrap_or(EmbedPolicy::Mask)
                    }
                    PrivacyMode::Off => EmbedPolicy::Allow,
                },
            );
        Self { mode, image_policy, embed_policy }
    }
}

/// Returns `true` when `endpoint` targets a loopback host (`localhost`, `*.localhost`,
/// `127.0.0.0/8`, `::1`). Unparseable URLs return `false` (fail-closed).
pub fn is_loopback_endpoint(endpoint: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(endpoint.trim()) else {
        return false;
    };
    url.host_str().is_some_and(|host| aiw_core::net::is_loopback_host(host, true))
}

// ---------------------------------------------------------------------------
// Detector & ephemeral in-memory vault
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum SpanKind {
    KnownSecret = 0,
    Credential = 1,
    Email = 2,
    Iban = 3,
    CreditCard = 4,
    TaxId = 5,
    Ip = 6,
    Path = 7,
    Phone = 8,
}

impl SpanKind {
    fn tag(self) -> &'static str {
        match self {
            SpanKind::KnownSecret => "SECRET",
            SpanKind::Credential => "SECRET",
            SpanKind::Email => "EMAIL",
            SpanKind::Iban => "IBAN",
            SpanKind::CreditCard => "CARD",
            SpanKind::TaxId => "TAX_ID",
            SpanKind::Ip => "IP",
            SpanKind::Path => "PATH",
            SpanKind::Phone => "PHONE",
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Span {
    start: usize,
    end: usize,
    kind: SpanKind,
}

const PAT_EMAIL: usize = 0;
const PAT_CARD: usize = 1;
const PAT_IBAN: usize = 2;
const PAT_SSN: usize = 3;
const PAT_CODICE_FISCALE: usize = 4;
const PAT_EU_VAT: usize = 5;
const PAT_IPV4: usize = 6;
const PAT_IPV6: usize = 7;
const PAT_UNIX_HOME: usize = 8;
const PAT_WINDOWS_HOME: usize = 9;
const PAT_PHONE: usize = 10;
const PAT_PEM_KEY: usize = 11;
const PAT_AUTH_HEADER: usize = 12;
const PAT_URL_USERINFO: usize = 13;
const PAT_URL_QUERY: usize = 14;
const PAT_CRED_START: usize = 15;

const PII_PATTERN_STRINGS: [&str; 11] = [
    r"\b[A-Za-z0-9._%+\-]+@[A-Za-z0-9.\-]+\.[A-Za-z]{2,}\b",
    r"\b\d(?:[ \-]?\d){12,18}\b",
    r"\b[A-Z]{2}\d{2}(?:[ \-]?[A-Z0-9]{4}){2,7}(?:[ \-]?[A-Z0-9]{1,4})?\b",
    r"\b\d{3}-\d{2}-\d{4}\b",
    r"\b[A-Z]{6}\d{2}[ABCDEHLMPRST]\d{2}[A-Z]\d{3}[A-Z]\b",
    r"\b(?:IT\d{11}|DE\d{9}|ES[A-Z0-9]\d{7}[A-Z0-9]|FR[A-Z0-9]{2}\d{9}|NL\d{9}B\d{2})\b",
    r"\b(?:(?:25[0-5]|2[0-4]\d|1?\d?\d)\.){3}(?:25[0-5]|2[0-4]\d|1?\d?\d)\b",
    r"(?:[0-9A-Fa-f]{0,4}:){2,7}[0-9A-Fa-f]{0,4}",
    r"(?:/Users/|/home/)[A-Za-z0-9._\-]+",
    r"[A-Za-z]:\\Users\\[A-Za-z0-9._\-]+",
    r"(?:\+\d{1,3}[\s.\-]?)?(?:\(\d{2,4}\)[\s.\-]?|\b\d{2,4}[\s.\-])\d{3,4}[\s.\-]\d{3,4}\b",
];

struct CompiledPatterns {
    prefilter: RegexSet,
    email: Regex,
    card: Regex,
    iban: Regex,
    ssn: Regex,
    codice_fiscale: Regex,
    eu_vat: Regex,
    ipv4: Regex,
    ipv6_candidate: Regex,
    unix_home: Regex,
    windows_home: Regex,
    phone: Regex,
}

fn patterns() -> &'static CompiledPatterns {
    static PATTERNS: LazyLock<CompiledPatterns> = LazyLock::new(|| {
        let creds = aiw_core::redaction::patterns();
        let mut all_patterns: Vec<&str> = Vec::with_capacity(PAT_CRED_START + creds.credentials.len());
        all_patterns.extend_from_slice(&PII_PATTERN_STRINGS);
        all_patterns.push(creds.pem_key.as_str());
        all_patterns.push(creds.auth_header.as_str());
        all_patterns.push(creds.url_userinfo.as_str());
        all_patterns.push(creds.url_query.as_str());
        all_patterns.extend(creds.credentials.iter().map(Regex::as_str));

        CompiledPatterns {
            prefilter: RegexSet::new(all_patterns).expect("prefilter regex set"),
            email: Regex::new(PII_PATTERN_STRINGS[PAT_EMAIL]).expect("email regex"),
            card: Regex::new(PII_PATTERN_STRINGS[PAT_CARD]).expect("card regex"),
            iban: Regex::new(PII_PATTERN_STRINGS[PAT_IBAN]).expect("iban regex"),
            ssn: Regex::new(PII_PATTERN_STRINGS[PAT_SSN]).expect("ssn regex"),
            codice_fiscale: Regex::new(PII_PATTERN_STRINGS[PAT_CODICE_FISCALE]).expect("cf regex"),
            eu_vat: Regex::new(PII_PATTERN_STRINGS[PAT_EU_VAT]).expect("eu vat regex"),
            ipv4: Regex::new(PII_PATTERN_STRINGS[PAT_IPV4]).expect("ipv4 regex"),
            ipv6_candidate: Regex::new(PII_PATTERN_STRINGS[PAT_IPV6]).expect("ipv6 regex"),
            unix_home: Regex::new(PII_PATTERN_STRINGS[PAT_UNIX_HOME]).expect("unix home regex"),
            windows_home: Regex::new(PII_PATTERN_STRINGS[PAT_WINDOWS_HOME]).expect("windows home regex"),
            phone: Regex::new(PII_PATTERN_STRINGS[PAT_PHONE]).expect("phone regex"),
        }
    });
    &PATTERNS
}

fn luhn_valid(candidate: &str) -> bool {
    let digits: Vec<u32> = candidate.chars().filter_map(|c| c.to_digit(10)).collect();
    if !(13..=19).contains(&digits.len()) {
        return false;
    }
    let mut sum = 0u32;
    let mut double = false;
    for &d in digits.iter().rev() {
        let mut v = d;
        if double {
            v *= 2;
            if v > 9 {
                v -= 9;
            }
        }
        sum += v;
        double = !double;
    }
    sum % 10 == 0
}

fn iban_valid(candidate: &str) -> bool {
    let clean: String = candidate.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    if !(15..=34).contains(&clean.len()) {
        return false;
    }
    let bytes = clean.as_bytes();
    if !bytes[0].is_ascii_uppercase() || !bytes[1].is_ascii_uppercase() || !bytes[2].is_ascii_digit() || !bytes[3].is_ascii_digit() {
        return false;
    }
    let mut rem = 0u32;
    for b in bytes[4..].iter().chain(&bytes[..4]) {
        if b.is_ascii_digit() {
            rem = (rem * 10 + (b - b'0') as u32) % 97;
        } else if b.is_ascii_uppercase() {
            let val = (b - b'A') as u32 + 10;
            rem = (rem * 10 + val / 10) % 97;
            rem = (rem * 10 + val % 10) % 97;
        } else {
            return false;
        }
    }
    rem == 1
}

fn ssn_valid(candidate: &str) -> bool {
    let parts: Vec<&str> = candidate.split('-').collect();
    if parts.len() != 3 {
        return false;
    }
    let Ok(area) = parts[0].parse::<u16>() else { return false };
    let Ok(group) = parts[1].parse::<u16>() else { return false };
    let Ok(serial) = parts[2].parse::<u16>() else { return false };
    area != 0 && area != 666 && area < 900 && group != 0 && serial != 0
}

fn looks_like_iso_date(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return false;
    }
    let Ok(year) = s[0..4].parse::<u16>() else { return false };
    let Ok(month) = s[5..7].parse::<u8>() else { return false };
    let Ok(day) = s[8..10].parse::<u8>() else { return false };
    (1900..=2199).contains(&year) && (1..=12).contains(&month) && (1..=31).contains(&day)
}

fn phone_valid(text: &str, start: usize, end: usize) -> bool {
    let s = &text[start..end];
    if looks_like_iso_date(s) {
        return false;
    }
    let digits = s.bytes().filter(|b| b.is_ascii_digit()).count();
    if !(8..=15).contains(&digits) {
        return false;
    }
    // Avoid matching inside words, version numbers, or longer hyphenated digit sequences.
    if start > 0 {
        let prev = text[..start].chars().next_back().unwrap_or(' ');
        if prev.is_ascii_alphanumeric() || prev == '.' || prev == '_' || prev == '-' {
            return false;
        }
    }
    if end < text.len() {
        let next = text[end..].chars().next().unwrap_or(' ');
        if next.is_ascii_alphanumeric() || next == '.' || next == '_' || next == '-' {
            return false;
        }
    }
    // Require either international `+`, parentheses, or at least 9 digits to avoid short numeric codes.
    s.starts_with('+') || s.contains('(') || digits >= 9
}

/// Ephemeral in-memory mapping between original sensitive strings and typed placeholders.
///
/// Never persisted to disk, SQLite, traces, or logs; dropped as soon as the response stream ends.
#[derive(Default)]
pub struct PrivacyVault {
    forward: HashMap<String, String>,
    reverse: HashMap<String, String>,
    counters: HashMap<&'static str, usize>,
    max_placeholder_len: usize,
}

impl PrivacyVault {
    pub fn is_empty(&self) -> bool {
        self.reverse.is_empty()
    }

    pub fn max_placeholder_len(&self) -> usize {
        self.max_placeholder_len
    }

    fn placeholder_for(&mut self, tag: &'static str, original: &str) -> String {
        if let Some(existing) = self.forward.get(original) {
            return existing.clone();
        }
        let n = self.counters.entry(tag).or_insert(0);
        *n += 1;
        let token = format!("«PII:{tag}_{}»", *n);
        self.max_placeholder_len = self.max_placeholder_len.max(token.len());
        self.forward.insert(original.to_string(), token.clone());
        self.reverse.insert(token.clone(), original.to_string());
        token
    }

    pub fn resolve(&self, placeholder: &str) -> Option<&str> {
        self.reverse.get(placeholder).map(String::as_str)
    }

    fn has_placeholder_with_prefix(&self, prefix: &str) -> bool {
        self.reverse.keys().any(|k| k.starts_with(prefix))
    }
}

/// Bounded capacity for metadata-only span cache entries per [`PrivacyMaskingBackend`].
const SPAN_CACHE_CAPACITY: usize = 512;

/// Pre-indexed known secrets snapshot with a compiled [`RegexSet`] prefilter and SHA-256 fingerprint.
struct KnownSecretsIndex {
    values: Vec<String>,
    regex_set: Option<RegexSet>,
    fingerprint: [u8; 32],
}

impl KnownSecretsIndex {
    fn normalize(known_secrets: Vec<String>) -> Vec<String> {
        let mut known: Vec<String> = known_secrets.into_iter().filter(|v| v.chars().count() >= 6).collect();
        known.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
        known.dedup();
        known
    }

    fn compute_fingerprint(home_dir: Option<&str>, normalized: &[String]) -> [u8; 32] {
        let mut hasher = Sha256::new();
        match home_dir {
            Some(h) => {
                hasher.update([1u8]);
                hasher.update((h.len() as u64).to_le_bytes());
                hasher.update(h.as_bytes());
            }
            None => hasher.update([0u8]),
        }
        hasher.update((normalized.len() as u64).to_le_bytes());
        for s in normalized {
            hasher.update((s.len() as u64).to_le_bytes());
            hasher.update(s.as_bytes());
        }
        hasher.finalize().into()
    }

    fn from_normalized(values: Vec<String>, fingerprint: [u8; 32]) -> Self {
        let regex_set = if values.is_empty() { None } else { RegexSet::new(values.iter().map(|s| regex::escape(s))).ok() };
        Self { values, regex_set, fingerprint }
    }

    fn new(known_secrets: Vec<String>, home_dir: Option<&str>) -> Self {
        let values = Self::normalize(known_secrets);
        let fingerprint = Self::compute_fingerprint(home_dir, &values);
        Self::from_normalized(values, fingerprint)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct SpanCacheKey {
    text_sha256: [u8; 32],
    byte_len: usize,
    secrets_fingerprint: [u8; 32],
    json_args: bool,
}

impl SpanCacheKey {
    fn new(text: &str, secrets_fingerprint: [u8; 32], json_args: bool) -> Self {
        let text_sha256: [u8; 32] = Sha256::digest(text.as_bytes()).into();
        Self { text_sha256, byte_len: text.len(), secrets_fingerprint, json_args }
    }
}

struct SpanCacheInner {
    entries: HashMap<SpanCacheKey, Arc<[Span]>>,
    order: VecDeque<SpanCacheKey>,
    capacity: usize,
}

/// Bounded in-memory cache mapping `(Sha256(text), byte_len, secrets_fingerprint, json_args)` to
/// metadata-only `Arc<[Span]>` (byte offsets and `SpanKind` tags only; never raw text, PII, or secrets).
struct SpanCache {
    inner: Mutex<SpanCacheInner>,
    #[cfg(test)]
    hits: AtomicUsize,
    #[cfg(test)]
    misses: AtomicUsize,
}

impl SpanCache {
    fn new(capacity: usize) -> Self {
        Self {
            inner: Mutex::new(SpanCacheInner {
                entries: HashMap::with_capacity(capacity.min(64)),
                order: VecDeque::with_capacity(capacity.min(64)),
                capacity,
            }),
            #[cfg(test)]
            hits: AtomicUsize::new(0),
            #[cfg(test)]
            misses: AtomicUsize::new(0),
        }
    }

    fn get(&self, key: &SpanCacheKey) -> Option<Arc<[Span]>> {
        let hit = self.inner.lock().unwrap().entries.get(key).cloned();
        #[cfg(test)]
        if hit.is_some() {
            self.hits.fetch_add(1, Ordering::Relaxed);
        } else {
            self.misses.fetch_add(1, Ordering::Relaxed);
        }
        hit
    }

    fn insert(&self, key: SpanCacheKey, spans: Arc<[Span]>) {
        let mut inner = self.inner.lock().unwrap();
        if inner.capacity == 0 {
            return;
        }
        if let std::collections::hash_map::Entry::Occupied(mut e) = inner.entries.entry(key) {
            e.insert(spans);
            return;
        }
        while inner.entries.len() >= inner.capacity {
            if let Some(evicted) = inner.order.pop_front() {
                inner.entries.remove(&evicted);
            } else {
                break;
            }
        }
        inner.entries.insert(key, spans);
        inner.order.push_back(key);
    }

    #[cfg(test)]
    fn stats(&self) -> (usize, usize) {
        (self.hits.load(Ordering::Relaxed), self.misses.load(Ordering::Relaxed))
    }
}

/// Shared cache handle held by [`PrivacyMaskingBackend`] and cloned across `with_context` / `with_gpu_layers`.
struct BackendPrivacyCache {
    secrets_index: Mutex<Option<Arc<KnownSecretsIndex>>>,
    span_cache: Arc<SpanCache>,
}

impl BackendPrivacyCache {
    fn new() -> Self {
        Self { secrets_index: Mutex::new(None), span_cache: Arc::new(SpanCache::new(SPAN_CACHE_CAPACITY)) }
    }

    fn secrets_index_for(&self, raw_secrets: Vec<String>, home_dir: Option<&str>) -> Arc<KnownSecretsIndex> {
        let normalized = KnownSecretsIndex::normalize(raw_secrets);
        let fingerprint = KnownSecretsIndex::compute_fingerprint(home_dir, &normalized);
        {
            let guard = self.secrets_index.lock().unwrap();
            if let Some(existing) = guard.as_ref() {
                if existing.fingerprint == fingerprint {
                    return Arc::clone(existing);
                }
            }
        }
        let built = Arc::new(KnownSecretsIndex::from_normalized(normalized, fingerprint));
        *self.secrets_index.lock().unwrap() = Some(Arc::clone(&built));
        built
    }
}

/// Deterministic detector and masker backed by an ephemeral [`PrivacyVault`].
pub struct PrivacyMasker {
    secrets: Arc<KnownSecretsIndex>,
    home_dir: Option<String>,
    strict: bool,
    vault: PrivacyVault,
    secret_hashes: HashSet<u64>,
    pii_hashes: HashSet<u64>,
    span_cache: Option<Arc<SpanCache>>,
}

fn hash_span(val: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    val.hash(&mut hasher);
    hasher.finish()
}

fn default_home_dir() -> Option<String> {
    dirs::home_dir().map(|p| p.display().to_string()).filter(|h| h.len() > 3)
}

/// Computes a deterministic fingerprint (64-bit hash + byte length) for an image URL or data URI.
pub fn image_fingerprint(url: &str) -> String {
    format!("{:016x}:{}", hash_span(url), url.len())
}

impl PrivacyMasker {
    pub fn new(known_secrets: Vec<String>, strict: bool) -> Self {
        Self::with_home_dir(known_secrets, default_home_dir(), strict)
    }

    pub fn with_home_dir(known_secrets: Vec<String>, home_dir: Option<String>, strict: bool) -> Self {
        let home_dir = home_dir.filter(|h| h.len() > 3);
        let secrets = Arc::new(KnownSecretsIndex::new(known_secrets, home_dir.as_deref()));
        Self {
            secrets,
            home_dir,
            strict,
            vault: PrivacyVault::default(),
            secret_hashes: HashSet::new(),
            pii_hashes: HashSet::new(),
            span_cache: None,
        }
    }

    fn with_cached(secrets: Arc<KnownSecretsIndex>, home_dir: Option<String>, strict: bool, span_cache: Arc<SpanCache>) -> Self {
        Self {
            secrets,
            home_dir,
            strict,
            vault: PrivacyVault::default(),
            secret_hashes: HashSet::new(),
            pii_hashes: HashSet::new(),
            span_cache: Some(span_cache),
        }
    }

    pub fn redacted_secrets(&self) -> usize {
        self.secret_hashes.len()
    }

    pub fn masked_pii(&self) -> usize {
        self.pii_hashes.len()
    }

    pub fn into_vault(self) -> PrivacyVault {
        self.vault
    }

    fn spans_for_text(&self, text: &str) -> Arc<[Span]> {
        if let Some(cache) = &self.span_cache {
            let key = SpanCacheKey::new(text, self.secrets.fingerprint, false);
            if let Some(cached) = cache.get(&key) {
                return cached;
            }
            let spans: Arc<[Span]> = self.detect_spans(text).into();
            cache.insert(key, Arc::clone(&spans));
            spans
        } else {
            self.detect_spans(text).into()
        }
    }

    fn apply_spans(&mut self, text: &str, spans: &[Span]) -> String {
        if spans.is_empty() {
            return text.to_string();
        }
        let mut out = String::with_capacity(text.len());
        let mut cursor = 0usize;
        for &span in spans {
            if span.start < cursor {
                continue;
            }
            out.push_str(&text[cursor..span.start]);
            let original = &text[span.start..span.end];
            if matches!(span.kind, SpanKind::KnownSecret | SpanKind::Credential) {
                self.secret_hashes.insert(hash_span(original));
            } else {
                self.pii_hashes.insert(hash_span(original));
            }
            if span.kind == SpanKind::KnownSecret || (self.strict && span.kind == SpanKind::Credential) {
                out.push_str(REDACTED_SECRET);
            } else {
                let placeholder = self.vault.placeholder_for(span.kind.tag(), original);
                out.push_str(&placeholder);
            }
            cursor = span.end;
        }
        out.push_str(&text[cursor..]);
        out
    }

    /// Masks all known secrets, credentials, and structured PII in `text`.
    pub fn mask_text(&mut self, text: &str) -> String {
        if text.is_empty() {
            return String::new();
        }
        let spans = self.spans_for_text(text);
        self.apply_spans(text, &spans)
    }

    fn mask_text_tracked(&mut self, text: &str) -> (String, bool) {
        if text.is_empty() {
            return (String::new(), false);
        }
        let spans = self.spans_for_text(text);
        if spans.is_empty() {
            return (text.to_string(), false);
        }
        (self.apply_spans(text, &spans), true)
    }

    /// Masks `OaiToolCall.arguments`, preserving valid JSON escaping when `args` is JSON.
    pub fn mask_tool_arguments(&mut self, args: &str) -> String {
        if args.is_empty() {
            return String::new();
        }
        let cache_key = self.span_cache.as_ref().map(|_| SpanCacheKey::new(args, self.secrets.fingerprint, true));
        if let (Some(cache), Some(key)) = (&self.span_cache, cache_key) {
            if let Some(cached) = cache.get(&key) {
                if cached.is_empty() {
                    return args.to_string();
                }
            }
        }
        if let Ok(mut v) = serde_json::from_str::<Value>(args) {
            let changed = self.mask_json_value(&mut v);
            if !changed {
                if let (Some(cache), Some(key)) = (&self.span_cache, cache_key) {
                    cache.insert(key, Arc::from([]));
                }
                return args.to_string();
            }
            if let Ok(s) = serde_json::to_string(&v) {
                return s;
            }
        }
        self.mask_text(args)
    }

    fn mask_json_value(&mut self, v: &mut Value) -> bool {
        match v {
            Value::String(s) => {
                let (masked, changed) = self.mask_text_tracked(s);
                if changed {
                    *s = masked;
                }
                changed
            }
            Value::Array(arr) => {
                let mut any = false;
                for item in arr {
                    any |= self.mask_json_value(item);
                }
                any
            }
            Value::Object(map) => {
                let mut any = false;
                let entries = std::mem::take(map);
                for (key, mut val) in entries {
                    let (masked_key, key_changed) = self.mask_text_tracked(&key);
                    let val_changed = self.mask_json_value(&mut val);
                    any |= key_changed || val_changed;
                    map.insert(masked_key, val);
                }
                any
            }
            _ => false,
        }
    }

    fn detect_spans(&self, text: &str) -> Vec<Span> {
        let p = patterns();
        let mut candidates = Vec::new();

        // 0. Exact known vault secrets (prefiltered via cached RegexSet).
        if let Some(ref set) = self.secrets.regex_set {
            let matches = set.matches(text);
            if matches.matched_any() {
                for idx in matches.into_iter() {
                    let secret = &self.secrets.values[idx];
                    for (pos, _) in text.match_indices(secret.as_str()) {
                        candidates.push(Span { start: pos, end: pos + secret.len(), kind: SpanKind::KnownSecret });
                    }
                }
            }
        } else {
            for secret in &self.secrets.values {
                for (pos, _) in text.match_indices(secret.as_str()) {
                    candidates.push(Span { start: pos, end: pos + secret.len(), kind: SpanKind::KnownSecret });
                }
            }
        }

        // 1..8. Static credential & PII regex patterns prefiltered in a single RegexSet pass.
        let matched = p.prefilter.matches(text);
        if matched.matched_any() {
            let creds = aiw_core::redaction::patterns();
            let mut url_userinfo_spans = Vec::new();
            for idx in matched.into_iter() {
                match idx {
                    PAT_PEM_KEY => {
                        for m in creds.pem_key.find_iter(text) {
                            candidates.push(Span { start: m.start(), end: m.end(), kind: SpanKind::Credential });
                        }
                    }
                    i if i >= PAT_CRED_START => {
                        for m in creds.credentials[i - PAT_CRED_START].find_iter(text) {
                            candidates.push(Span { start: m.start(), end: m.end(), kind: SpanKind::Credential });
                        }
                    }
                    PAT_AUTH_HEADER => {
                        for cap in creds.auth_header.captures_iter(text) {
                            if let Some(m) = cap.get(2) {
                                candidates.push(Span { start: m.start(), end: m.end(), kind: SpanKind::Credential });
                            }
                        }
                    }
                    PAT_URL_USERINFO => {
                        for cap in creds.url_userinfo.captures_iter(text) {
                            if let Some(m) = cap.get(2) {
                                url_userinfo_spans.push((m.start(), m.end()));
                                candidates.push(Span { start: m.start(), end: m.end(), kind: SpanKind::Credential });
                            }
                        }
                    }
                    PAT_URL_QUERY => {
                        for cap in creds.url_query.captures_iter(text) {
                            if let Some(m) = cap.get(2) {
                                candidates.push(Span { start: m.start(), end: m.end(), kind: SpanKind::Credential });
                            }
                        }
                    }
                    PAT_EMAIL => {
                        for m in p.email.find_iter(text) {
                            candidates.push(Span { start: m.start(), end: m.end(), kind: SpanKind::Email });
                        }
                    }
                    PAT_IBAN => {
                        for m in p.iban.find_iter(text) {
                            if iban_valid(m.as_str()) {
                                candidates.push(Span { start: m.start(), end: m.end(), kind: SpanKind::Iban });
                            }
                        }
                    }
                    PAT_CARD => {
                        for m in p.card.find_iter(text) {
                            if luhn_valid(m.as_str()) {
                                candidates.push(Span { start: m.start(), end: m.end(), kind: SpanKind::CreditCard });
                            }
                        }
                    }
                    PAT_SSN => {
                        for m in p.ssn.find_iter(text) {
                            if ssn_valid(m.as_str()) {
                                candidates.push(Span { start: m.start(), end: m.end(), kind: SpanKind::TaxId });
                            }
                        }
                    }
                    PAT_CODICE_FISCALE => {
                        for m in p.codice_fiscale.find_iter(text) {
                            candidates.push(Span { start: m.start(), end: m.end(), kind: SpanKind::TaxId });
                        }
                    }
                    PAT_EU_VAT => {
                        for m in p.eu_vat.find_iter(text) {
                            candidates.push(Span { start: m.start(), end: m.end(), kind: SpanKind::TaxId });
                        }
                    }
                    PAT_IPV4 => {
                        for m in p.ipv4.find_iter(text) {
                            candidates.push(Span { start: m.start(), end: m.end(), kind: SpanKind::Ip });
                        }
                    }
                    PAT_IPV6 => {
                        for m in p.ipv6_candidate.find_iter(text) {
                            let s = m.as_str();
                            if s.len() >= 3
                                && (s.contains("::") || s.bytes().filter(|&b| b == b':').count() == 7)
                                && s.bytes().any(|b| b.is_ascii_hexdigit())
                            {
                                // Ensure not embedded inside a larger hex token before invoking Ipv6Addr::parse.
                                let before_ok =
                                    m.start() == 0 || !text[..m.start()].chars().next_back().is_some_and(|c| c.is_ascii_alphanumeric());
                                let after_ok =
                                    m.end() == text.len() || !text[m.end()..].chars().next().is_some_and(|c| c.is_ascii_alphanumeric());
                                if before_ok && after_ok && s.parse::<std::net::Ipv6Addr>().is_ok() {
                                    candidates.push(Span { start: m.start(), end: m.end(), kind: SpanKind::Ip });
                                }
                            }
                        }
                    }
                    PAT_UNIX_HOME => {
                        for m in p.unix_home.find_iter(text) {
                            candidates.push(Span { start: m.start(), end: m.end(), kind: SpanKind::Path });
                        }
                    }
                    PAT_WINDOWS_HOME => {
                        for m in p.windows_home.find_iter(text) {
                            candidates.push(Span { start: m.start(), end: m.end(), kind: SpanKind::Path });
                        }
                    }
                    PAT_PHONE => {
                        for m in p.phone.find_iter(text) {
                            if phone_valid(text, m.start(), m.end()) {
                                candidates.push(Span { start: m.start(), end: m.end(), kind: SpanKind::Phone });
                            }
                        }
                    }
                    _ => {}
                }
            }
            // Skip false-positive email spans where `@` is the URL userinfo delimiter `scheme://userinfo@host`.
            if !url_userinfo_spans.is_empty() {
                candidates.retain(|c| c.kind != SpanKind::Email || !url_userinfo_spans.iter().any(|&(s, e)| c.start >= s && c.start < e));
            }
        }

        // Local home directory exact match.
        if let Some(home) = &self.home_dir {
            for (idx, _) in text.match_indices(home.as_str()) {
                candidates.push(Span { start: idx, end: idx + home.len(), kind: SpanKind::Path });
            }
        }

        // Resolve overlaps: earliest start, highest priority (lowest SpanKind), longest span.
        candidates.sort_by(|a, b| a.start.cmp(&b.start).then_with(|| a.kind.cmp(&b.kind)).then_with(|| b.end.cmp(&a.end)));

        let mut selected: Vec<Span> = Vec::with_capacity(candidates.len());
        for cand in candidates {
            if let Some(last) = selected.last_mut() {
                if cand.start < last.end {
                    // Overlap: union the byte ranges and keep the highest priority (lowest SpanKind).
                    last.end = last.end.max(cand.end);
                    last.kind = last.kind.min(cand.kind);
                    continue;
                }
            }
            selected.push(cand);
        }
        selected
    }
}

// ---------------------------------------------------------------------------
// Bounded-lookahead streaming unmasker
// ---------------------------------------------------------------------------

fn json_escape_inner(s: &str) -> String {
    let quoted = serde_json::to_string(s).unwrap_or_else(|_| format!("\"{s}\""));
    quoted[1..quoted.len() - 1].to_string()
}

/// Bounded-lookahead streaming unmasker for `«PII:...»` placeholders.
///
/// Its internal lookahead buffer never exceeds `vault.max_placeholder_len()` bytes.
/// Normal text without `'«'` is emitted immediately with zero buffering, and altered or
/// unknown placeholders pass through verbatim without stalling.
pub struct StreamUnmasker {
    vault: Arc<PrivacyVault>,
    buf: String,
    json_escape: bool,
}

impl StreamUnmasker {
    pub fn new(vault: Arc<PrivacyVault>, json_escape: bool) -> Self {
        Self { vault, buf: String::new(), json_escape }
    }

    pub fn push(&mut self, chunk: &str) -> String {
        if chunk.is_empty() {
            return String::new();
        }
        if self.vault.is_empty() {
            return chunk.to_string();
        }
        self.buf.push_str(chunk);
        let max_len = self.vault.max_placeholder_len();
        let mut out = String::with_capacity(self.buf.len());

        loop {
            let Some(open_pos) = self.buf.find('«') else {
                out.push_str(&self.buf);
                self.buf.clear();
                break;
            };
            if open_pos > 0 {
                out.push_str(&self.buf[..open_pos]);
                self.buf.drain(..open_pos);
            }
            // `self.buf` now starts with `'«'`.
            let open_len = '«'.len_utf8();
            let search_end = floor_char_boundary(&self.buf, self.buf.len().min(max_len));
            let window = &self.buf[open_len..search_end];

            // If another `'«'` appears before any `'»'`, the first `'«'` cannot be a placeholder.
            let next_open = window.find('«').map(|i| open_len + i);
            let close_pos = window.find('»').map(|i| open_len + i);

            match (next_open, close_pos) {
                (Some(no), Some(cp)) if no < cp => {
                    out.push_str(&self.buf[..no]);
                    self.buf.drain(..no);
                }
                (_, Some(cp)) => {
                    let close_end = cp + '»'.len_utf8();
                    let token = &self.buf[..close_end];
                    if let Some(original) = self.vault.resolve(token) {
                        if self.json_escape {
                            out.push_str(&json_escape_inner(original));
                        } else {
                            out.push_str(original);
                        }
                    } else {
                        out.push_str(token);
                    }
                    self.buf.drain(..close_end);
                }
                (Some(no), None) => {
                    out.push_str(&self.buf[..no]);
                    self.buf.drain(..no);
                }
                (None, None) => {
                    if self.buf.len() < max_len && self.vault.has_placeholder_with_prefix(&self.buf) {
                        // Valid prefix of a known placeholder: wait for more chunks.
                        break;
                    }
                    // Cannot match any known placeholder: emit `'«'` and continue scanning.
                    out.push('«');
                    self.buf.drain(..open_len);
                }
            }
        }
        out
    }

    /// Flushes any remaining buffered bytes at stream termination.
    pub fn finish(&mut self) -> String {
        std::mem::take(&mut self.buf)
    }

    #[cfg(test)]
    fn buffered_len(&self) -> usize {
        self.buf.len()
    }
}

fn floor_char_boundary(s: &str, mut idx: usize) -> usize {
    if idx >= s.len() {
        return s.len();
    }
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

// ---------------------------------------------------------------------------
// ChatBackend decorator
// ---------------------------------------------------------------------------

/// `ChatBackend` decorator that masks outbound requests and unmasks streamed deltas.
pub struct PrivacyMaskingBackend {
    inner: Arc<dyn ChatBackend>,
    config: PrivacyConfig,
    secrets_provider: Option<SecretsProvider>,
    runtime_id: Option<String>,
    hooks: PrivacyHooks,
    cache: Arc<BackendPrivacyCache>,
}

impl PrivacyMaskingBackend {
    pub fn new(inner: Arc<dyn ChatBackend>, config: PrivacyConfig, secrets_provider: Option<SecretsProvider>) -> Self {
        Self {
            inner,
            config,
            secrets_provider,
            runtime_id: None,
            hooks: PrivacyHooks::default(),
            cache: Arc::new(BackendPrivacyCache::new()),
        }
    }

    fn with_shared_cache(
        inner: Arc<dyn ChatBackend>,
        config: PrivacyConfig,
        secrets_provider: Option<SecretsProvider>,
        runtime_id: Option<String>,
        hooks: PrivacyHooks,
        cache: Arc<BackendPrivacyCache>,
    ) -> Self {
        Self { inner, config, secrets_provider, runtime_id, hooks, cache }
    }

    pub fn with_known_secrets(inner: Arc<dyn ChatBackend>, config: PrivacyConfig, known_secrets: Vec<String>) -> Self {
        let provider: SecretsProvider = Arc::new(move || known_secrets.clone());
        Self::new(inner, config, Some(provider))
    }

    pub fn with_runtime_id(mut self, runtime_id: impl Into<String>) -> Self {
        self.runtime_id = Some(runtime_id.into());
        self
    }

    pub fn with_event_sink(mut self, sink: PrivacyEventSink) -> Self {
        self.hooks.event_sink = Some(sink);
        self
    }

    pub fn with_image_consent(mut self, handler: ImageConsentHandler) -> Self {
        self.hooks.image_consent = Some(handler);
        self
    }

    pub fn with_hooks(mut self, hooks: PrivacyHooks) -> Self {
        self.hooks = hooks;
        self
    }

    fn load_secrets(&self) -> Vec<String> {
        self.secrets_provider.as_ref().map(|f| f()).unwrap_or_default()
    }

    fn new_masker(&self, strict: bool) -> PrivacyMasker {
        let home_dir = default_home_dir();
        let secrets = self.cache.secrets_index_for(self.load_secrets(), home_dir.as_deref());
        PrivacyMasker::with_cached(secrets, home_dir, strict, Arc::clone(&self.cache.span_cache))
    }

    fn collect_image_fingerprints(req: &ChatRequest) -> (usize, Vec<String>) {
        let mut count = 0usize;
        let mut seen = HashSet::new();
        let mut fingerprints = Vec::new();
        for msg in &req.messages {
            if let Some(MsgContent::Parts(parts)) = &msg.content {
                for part in parts {
                    if let ContentPart::ImageUrl { image_url } = part {
                        count += 1;
                        let fp = image_fingerprint(&image_url.url);
                        if seen.insert(fp.clone()) {
                            fingerprints.push(fp);
                        }
                    }
                }
            }
        }
        (count, fingerprints)
    }

    fn mask_request(
        &self,
        mut req: ChatRequest,
        resolved_image_policy: ResolvedImagePolicy<'_>,
    ) -> Result<(ChatRequest, PrivacyVault, PrivacyEvent)> {
        let mask_text = self.config.mode != PrivacyMode::Off;
        let strict = self.config.mode == PrivacyMode::Strict;
        let mut masker = mask_text.then(|| self.new_masker(strict));
        let mut stripped_images = 0usize;
        let mut sent_images = 0usize;
        for msg in &mut req.messages {
            self.mask_message(msg, masker.as_mut(), resolved_image_policy, &mut stripped_images, &mut sent_images)?;
        }
        if let Some(m) = masker.as_mut() {
            for tool in &mut req.tools {
                tool.function.description = m.mask_text(&tool.function.description);
                m.mask_json_value(&mut tool.function.parameters);
            }
        }
        let (redacted_secrets, masked_pii, vault) = match masker {
            Some(m) => (m.redacted_secrets(), m.masked_pii(), m.into_vault()),
            None => (0, 0, PrivacyVault::default()),
        };
        let event = PrivacyEvent {
            mode: self.config.mode.as_str(),
            image_policy: self.config.image_policy.as_str(),
            redacted_secrets,
            masked_pii,
            stripped_images,
            sent_images,
            runtime: self.runtime_id.clone(),
            model: (!req.model.is_empty()).then(|| req.model.clone()),
        };
        Ok((req, vault, event))
    }

    fn mask_message(
        &self,
        msg: &mut Msg,
        mut masker: Option<&mut PrivacyMasker>,
        resolved_image_policy: ResolvedImagePolicy<'_>,
        stripped_images: &mut usize,
        sent_images: &mut usize,
    ) -> Result<()> {
        if let Some(content) = &mut msg.content {
            match content {
                MsgContent::Text(t) => {
                    if let Some(m) = masker.as_deref_mut() {
                        *t = m.mask_text(t);
                    }
                }
                MsgContent::Parts(parts) => {
                    for part in parts.iter_mut() {
                        match part {
                            ContentPart::Text { text } => {
                                if let Some(m) = masker.as_deref_mut() {
                                    *text = m.mask_text(text);
                                }
                            }
                            ContentPart::ImageUrl { image_url } => {
                                let effective_policy = match resolved_image_policy {
                                    ResolvedImagePolicy::Uniform(policy) => policy,
                                    ResolvedImagePolicy::PerImage(decisions) => {
                                        let fp = image_fingerprint(&image_url.url);
                                        if decisions.get(&fp).copied().unwrap_or(false) {
                                            ImagePolicy::Allow
                                        } else {
                                            ImagePolicy::Strip
                                        }
                                    }
                                };
                                match effective_policy {
                                    ImagePolicy::Strip | ImagePolicy::Ask => {
                                        *part = ContentPart::Text { text: IMAGE_STRIPPED_NOTICE.to_string() };
                                        *stripped_images += 1;
                                    }
                                    ImagePolicy::Block => {
                                        return Err(Error::Denied(
                                            "le immagini verso endpoint remoti sono bloccate dalla policy privacy".into(),
                                        ));
                                    }
                                    ImagePolicy::Allow => {
                                        *sent_images += 1;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        if let Some(calls) = &mut msg.tool_calls {
            if let Some(m) = masker {
                for call in calls {
                    call.function.arguments = m.mask_tool_arguments(&call.function.arguments);
                }
            }
        }
        Ok(())
    }

    fn emit_event(&self, event: PrivacyEvent) {
        if let Some(sink) = &self.hooks.event_sink {
            sink(event);
        }
    }

    fn rewrap(&self, inner: Arc<dyn ChatBackend>) -> Arc<dyn ChatBackend> {
        Arc::new(Self::with_shared_cache(
            inner,
            self.config,
            self.secrets_provider.clone(),
            self.runtime_id.clone(),
            self.hooks.clone(),
            Arc::clone(&self.cache),
        ))
    }
}

#[derive(Clone, Copy)]
enum ResolvedImagePolicy<'a> {
    Uniform(ImagePolicy),
    PerImage(&'a HashMap<String, bool>),
}

struct UnmaskStreamState {
    inner: DeltaStream,
    vault: Arc<PrivacyVault>,
    text: StreamUnmasker,
    reasoning: StreamUnmasker,
    tools: BTreeMap<usize, StreamUnmasker>,
    pending: VecDeque<Result<ChatDelta>>,
    done: bool,
}

impl UnmaskStreamState {
    fn new(inner: DeltaStream, vault: PrivacyVault) -> Self {
        let vault = Arc::new(vault);
        Self {
            inner,
            text: StreamUnmasker::new(vault.clone(), false),
            reasoning: StreamUnmasker::new(vault.clone(), false),
            tools: BTreeMap::new(),
            vault,
            pending: VecDeque::new(),
            done: false,
        }
    }

    fn flush_all(&mut self) {
        let r = self.reasoning.finish();
        if !r.is_empty() {
            self.pending.push_back(Ok(ChatDelta::Reasoning(r)));
        }
        let t = self.text.finish();
        if !t.is_empty() {
            self.pending.push_back(Ok(ChatDelta::Text(t)));
        }
        for (&index, unmasker) in &mut self.tools {
            let args = unmasker.finish();
            if !args.is_empty() {
                self.pending.push_back(Ok(ChatDelta::ToolCall { index, id: None, name: None, arguments: args }));
            }
        }
    }
}

fn wrap_delta_stream(inner: DeltaStream, vault: PrivacyVault) -> DeltaStream {
    if vault.is_empty() {
        return inner;
    }
    let state = UnmaskStreamState::new(inner, vault);
    futures::stream::unfold(state, |mut st| async move {
        loop {
            if let Some(item) = st.pending.pop_front() {
                return Some((item, st));
            }
            if st.done {
                return None;
            }
            match st.inner.next().await {
                None => {
                    st.flush_all();
                    st.done = true;
                }
                Some(Err(e)) => {
                    st.flush_all();
                    st.pending.push_back(Err(e));
                    st.done = true;
                }
                Some(Ok(delta)) => match delta {
                    ChatDelta::Text(t) => {
                        let out = st.text.push(&t);
                        if !out.is_empty() {
                            st.pending.push_back(Ok(ChatDelta::Text(out)));
                        }
                    }
                    ChatDelta::Reasoning(r) => {
                        let out = st.reasoning.push(&r);
                        if !out.is_empty() {
                            st.pending.push_back(Ok(ChatDelta::Reasoning(out)));
                        }
                    }
                    ChatDelta::ToolCall { index, id, name, arguments } => {
                        let vault = st.vault.clone();
                        let out = st.tools.entry(index).or_insert_with(|| StreamUnmasker::new(vault, true)).push(&arguments);
                        if id.is_some() || name.is_some() || !out.is_empty() {
                            st.pending.push_back(Ok(ChatDelta::ToolCall { index, id, name, arguments: out }));
                        }
                    }
                    ChatDelta::Usage(u) => {
                        st.pending.push_back(Ok(ChatDelta::Usage(u)));
                    }
                    ChatDelta::Done { finish_reason } => {
                        st.flush_all();
                        st.pending.push_back(Ok(ChatDelta::Done { finish_reason }));
                    }
                },
            }
        }
    })
    .boxed()
}

#[async_trait]
impl ChatBackend for PrivacyMaskingBackend {
    async fn list_models(&self) -> Result<Vec<String>> {
        self.inner.list_models().await
    }

    async fn chat(&self, req: ChatRequest, cancel: CancellationToken) -> Result<DeltaStream> {
        if self.config.is_passthrough() {
            return self.inner.chat(req, cancel).await;
        }
        let (image_count, image_fingerprints) = Self::collect_image_fingerprints(&req);
        let per_image_decisions = if self.config.image_policy == ImagePolicy::Ask && image_count > 0 {
            match &self.hooks.image_consent {
                Some(handler) => Some(
                    handler(ImageConsentRequest {
                        runtime_id: self.runtime_id.clone().unwrap_or_else(|| "remote".into()),
                        model: req.model.clone(),
                        image_count,
                        image_fingerprints,
                    })
                    .await?,
                ),
                None => None,
            }
        } else {
            None
        };
        let resolved_image_policy = match &per_image_decisions {
            Some(decisions) => ResolvedImagePolicy::PerImage(decisions),
            None if self.config.image_policy == ImagePolicy::Ask => ResolvedImagePolicy::Uniform(ImagePolicy::Strip),
            None => ResolvedImagePolicy::Uniform(self.config.image_policy),
        };
        let (masked_req, vault, event) = self.mask_request(req, resolved_image_policy)?;
        self.emit_event(event);
        let stream = self.inner.chat(masked_req, cancel).await?;
        Ok(wrap_delta_stream(stream, vault))
    }

    async fn embed(&self, model: &str, texts: &[String]) -> Result<Vec<Vec<f32>>> {
        if self.config.is_passthrough() {
            return self.inner.embed(model, texts).await;
        }
        match self.config.embed_policy {
            EmbedPolicy::Block => Err(Error::Denied("gli embedding verso endpoint remoti sono bloccati dalla policy privacy".into())),
            EmbedPolicy::Allow => {
                self.emit_event(PrivacyEvent {
                    mode: self.config.mode.as_str(),
                    image_policy: self.config.image_policy.as_str(),
                    redacted_secrets: 0,
                    masked_pii: 0,
                    stripped_images: 0,
                    sent_images: 0,
                    runtime: self.runtime_id.clone(),
                    model: (!model.is_empty()).then(|| model.to_string()),
                });
                self.inner.embed(model, texts).await
            }
            EmbedPolicy::Mask => {
                let strict = self.config.mode == PrivacyMode::Strict;
                let mut masker = self.new_masker(strict);
                let masked: Vec<String> = texts.iter().map(|t| masker.mask_text(t)).collect();
                self.emit_event(PrivacyEvent {
                    mode: self.config.mode.as_str(),
                    image_policy: self.config.image_policy.as_str(),
                    redacted_secrets: masker.redacted_secrets(),
                    masked_pii: masker.masked_pii(),
                    stripped_images: 0,
                    sent_images: 0,
                    runtime: self.runtime_id.clone(),
                    model: (!model.is_empty()).then(|| model.to_string()),
                });
                self.inner.embed(model, &masked).await
            }
        }
    }

    fn availability(&self) -> std::result::Result<(), String> {
        self.inner.availability()
    }

    fn served_context(&self) -> Option<u32> {
        self.inner.served_context()
    }

    fn with_context(&self, ctx: u32) -> Option<Arc<dyn ChatBackend>> {
        self.inner.with_context(ctx).map(|b| self.rewrap(b))
    }

    fn with_gpu_layers(&self, gpu_layers: i32) -> Option<Arc<dyn ChatBackend>> {
        self.inner.with_gpu_layers(gpu_layers).map(|b| self.rewrap(b))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::openai::OpenAiBackend;
    use crate::types::{ImageUrl, OaiFunctionCall, OaiToolCall};
    use axum::body::Body;
    use axum::extract::State;
    use axum::http::header;
    use axum::response::Response;
    use axum::routing::post;
    use axum::{Json, Router};
    use serde_json::json;
    use std::sync::Mutex;
    use std::time::Duration;

    #[test]
    fn loopback_endpoint_classification() {
        assert!(is_loopback_endpoint("http://127.0.0.1:8080/v1"));
        assert!(is_loopback_endpoint("http://127.0.1.1:8000/v1"));
        assert!(is_loopback_endpoint("http://localhost:11434/v1"));
        assert!(is_loopback_endpoint("http://sub.localhost:8000/v1"));
        assert!(is_loopback_endpoint("http://[::1]:8080/v1"));
        assert!(!is_loopback_endpoint("https://api.openai.com/v1"));
        assert!(!is_loopback_endpoint("http://192.168.1.20:7777/v1"));
        assert!(!is_loopback_endpoint("http://10.0.0.5:8000/v1"));
        assert!(!is_loopback_endpoint("not-a-valid-url"));
    }

    #[test]
    fn privacy_config_from_settings_defaults_and_modes() {
        let empty = Map::new();
        let remote = PrivacyConfig::from_settings("remote-openai", &empty);
        assert_eq!(remote, PrivacyConfig { mode: PrivacyMode::Mask, image_policy: ImagePolicy::Strip, embed_policy: EmbedPolicy::Mask });

        let peer = PrivacyConfig::from_settings("aiw-peer", &empty);
        assert_eq!(peer.mode, PrivacyMode::Off);

        let peer_mask = PrivacyConfig::from_settings(
            "aiw-peer",
            json!({"privacy_mode": "mask", "image_policy": "block", "embed_policy": "block"}).as_object().unwrap(),
        );
        assert_eq!(
            peer_mask,
            PrivacyConfig { mode: PrivacyMode::Mask, image_policy: ImagePolicy::Block, embed_policy: EmbedPolicy::Block }
        );

        let strict = PrivacyConfig::from_settings("remote-openai", json!({"privacy_mode": "strict"}).as_object().unwrap());
        assert_eq!(strict, PrivacyConfig { mode: PrivacyMode::Strict, image_policy: ImagePolicy::Block, embed_policy: EmbedPolicy::Block });
    }

    #[test]
    fn masks_vault_secrets_irreversibly_and_credentials_and_pii_reversibly() {
        let vault_secret = "my-super-secret-vault-value-99";
        let mut masker = PrivacyMasker::with_home_dir(vec![vault_secret.into()], Some("/Users/alice".into()), false);
        let input = concat!(
            "Vault: my-super-secret-vault-value-99\n",
            "OpenAI: sk-proj-1234567890abcdef123456\n",
            "GitHub: ghp_1234567890abcdefghij1234\n",
            "AWS: AKIAIOSFODNN7EXAMPLE\n",
            "Bearer: Bearer tok_abcdefgh123456\n",
            "Email: alice@example.com and alice@example.com again\n",
            "Phone: +39 02 1234 5678\n",
            "IPv4: 192.168.10.42 and IPv6: 2001:db8::1\n",
            "Card: 4532-0151-1283-0366\n",
            "FakeCard: 4532-0151-1283-0367\n",
            "IBAN: DE89 3704 0044 0532 0130 00\n",
            "SSN: 123-45-6789\n",
            "CF: RSSMRA85M01H501Z\n",
            "Home: /Users/alice/projects/secret.txt\n",
            "Date: 2026-12-11\n",
        );
        let masked = masker.mask_text(input);
        let vault = masker.into_vault();

        // Vault secret is irreversibly redacted and never stored in the vault.
        assert!(masked.contains("Vault: [REDACTED:SECRET]"), "{masked}");
        assert!(!masked.contains(vault_secret));
        assert!(vault.resolve(REDACTED_SECRET).is_none());

        // Credentials & structured PII are replaced with typed placeholders.
        assert!(!masked.contains("sk-proj-1234567890abcdef123456"));
        assert!(!masked.contains("ghp_1234567890abcdefghij1234"));
        assert!(!masked.contains("AKIAIOSFODNN7EXAMPLE"));
        assert!(!masked.contains("tok_abcdefgh123456"));
        assert!(masked.contains("Bearer «PII:SECRET_"), "{masked}");
        assert!(!masked.contains("alice@example.com"));
        assert!(masked.contains("Email: «PII:EMAIL_1» and «PII:EMAIL_1» again"), "{masked}");
        assert!(!masked.contains("+39 02 1234 5678"));
        assert!(!masked.contains("192.168.10.42"));
        assert!(!masked.contains("2001:db8::1"));
        assert!(!masked.contains("4532-0151-1283-0366"));
        // Invalid Luhn card must NOT be masked as a credit card.
        assert!(masked.contains("FakeCard: 4532-0151-1283-0367"), "{masked}");
        assert!(!masked.contains("DE89 3704 0044 0532 0130 00"));
        assert!(!masked.contains("123-45-6789"));
        assert!(!masked.contains("RSSMRA85M01H501Z"));
        assert!(!masked.contains("/Users/alice"));
        assert!(masked.contains("«PII:PATH_1»/projects/secret.txt"), "{masked}");
        // ISO date must NOT be misclassified as a phone number.
        assert!(masked.contains("Date: 2026-12-11"), "{masked}");

        // Round-trip unmasking restores everything except the irreversible vault secret.
        let mut unmasker = StreamUnmasker::new(Arc::new(vault), false);
        let mut restored = unmasker.push(&masked);
        restored.push_str(&unmasker.finish());
        assert_eq!(restored, input.replace(vault_secret, REDACTED_SECRET));
    }

    #[test]
    fn strict_mode_redacts_detected_credentials_irreversibly() {
        let mut masker = PrivacyMasker::with_home_dir(vec![], None, true);
        let masked = masker.mask_text("key sk-proj-1234567890abcdef123456 and alice@example.com");
        assert!(masked.contains("[REDACTED:SECRET]"), "{masked}");
        assert!(masked.contains("«PII:EMAIL_1»"), "{masked}");
        assert!(!masked.contains("sk-proj-1234567890abcdef123456"));
    }

    #[test]
    fn masks_unified_credential_and_url_patterns_preserving_prefixes() {
        let input = concat!(
            "PEM: -----BEGIN ED25519 PRIVATE KEY-----\nMC4C\n-----END ED25519 PRIVATE KEY-----\n",
            "Slack: xoxa-123456789012-abcdefghij\n",
            "Google: AIzaSyD1234567890abcdef1234567890abcdef\n",
            "JWT: eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U\n",
            "Basic: Authorization: Basic dXNlcjpwYXNz\n",
            "SingleUserinfo: https://single-tok@host.example/mcp\n",
            "Query: https://host.example/mcp?version=2&my_credential=cred_val_1&auth=auth_val_2\n",
            "Ordinary: @scope/task-runner-mcp-server\n",
        );

        let mut masker = PrivacyMasker::with_home_dir(vec![], None, false);
        let masked = masker.mask_text(input);
        assert!(!masked.contains("MC4C"), "{masked}");
        assert!(!masked.contains("xoxa-123456789012-abcdefghij"), "{masked}");
        assert!(!masked.contains("AIzaSyD1234567890abcdef1234567890abcdef"), "{masked}");
        assert!(!masked.contains("eyJhbGciOiJIUzI1NiJ9"), "{masked}");
        assert!(masked.contains("Authorization: Basic «PII:SECRET_"), "{masked}");
        assert!(!masked.contains("dXNlcjpwYXNz"), "{masked}");
        assert!(masked.contains("https://«PII:SECRET_"), "{masked}");
        assert!(!masked.contains("single-tok"), "{masked}");
        assert!(masked.contains("?version=2&my_credential=«PII:SECRET_"), "{masked}");
        assert!(!masked.contains("cred_val_1") && !masked.contains("auth_val_2"), "{masked}");
        assert!(masked.contains("@scope/task-runner-mcp-server"), "{masked}");

        let vault = masker.into_vault();
        let mut unmasker = StreamUnmasker::new(Arc::new(vault), false);
        let mut restored = unmasker.push(&masked);
        restored.push_str(&unmasker.finish());
        assert_eq!(restored, input);

        // Strict mode irreversibly redacts all unified credential and URL secret spans.
        let mut strict = PrivacyMasker::with_home_dir(vec![], None, true);
        let strict_masked = strict.mask_text("Basic dXNlcjpwYXNz https://tok@h.example/p?credential=abc");
        assert_eq!(strict_masked, format!("Basic {REDACTED_SECRET} https://{REDACTED_SECRET}@h.example/p?credential={REDACTED_SECRET}"));
    }

    #[test]
    fn stream_unmasker_handles_arbitrary_char_splits_and_bounded_buffer() {
        let mut masker = PrivacyMasker::with_home_dir(vec![], None, false);
        let masked = masker.mask_text("Contact alice@example.com or bob@example.org («ciao» and «PII:EMAIL_99»)");
        let vault = Arc::new(masker.into_vault());
        let max_len = vault.max_placeholder_len();

        let mut unmasker = StreamUnmasker::new(vault, false);
        let mut out = String::new();
        // Feed 1 char at a time to stress-test every possible split boundary.
        for ch in masked.chars() {
            let mut s = [0u8; 4];
            let piece = ch.encode_utf8(&mut s);
            out.push_str(&unmasker.push(piece));
            assert!(
                unmasker.buffered_len() < max_len,
                "lookahead buffer {} must stay strictly below max placeholder length {max_len}",
                unmasker.buffered_len()
            );
        }
        out.push_str(&unmasker.finish());
        assert_eq!(out, "Contact alice@example.com or bob@example.org («ciao» and «PII:EMAIL_99»)");
    }

    #[test]
    fn tool_call_arguments_json_escape_roundtrip_on_windows_paths() {
        let mut masker = PrivacyMasker::with_home_dir(vec![], Some(r"C:\Users\alice".into()), false);
        let raw_args = r#"{"path":"C:\\Users\\alice\\docs\\note.txt","email":"alice@example.com"}"#;
        let masked_args = masker.mask_tool_arguments(raw_args);
        assert!(!masked_args.contains("alice"));
        let parsed: Value = serde_json::from_str(&masked_args).expect("masked args remain valid JSON");
        assert_eq!(parsed["email"], "«PII:EMAIL_1»");
        assert_eq!(parsed["path"], r"«PII:PATH_1»\docs\note.txt");

        let vault = Arc::new(masker.into_vault());
        let mut unmasker = StreamUnmasker::new(vault, true);
        let mut restored = String::new();
        for ch in masked_args.chars() {
            let mut s = [0u8; 4];
            restored.push_str(&unmasker.push(ch.encode_utf8(&mut s)));
        }
        restored.push_str(&unmasker.finish());
        let restored_json: Value = serde_json::from_str(&restored).expect("restored tool args are valid JSON");
        assert_eq!(restored_json["path"], r"C:\Users\alice\docs\note.txt");
        assert_eq!(restored_json["email"], "alice@example.com");
    }

    #[tokio::test]
    async fn end_to_end_http_chat_and_embed_masking_and_byte_split_sse() {
        type Captured = Arc<Mutex<Option<Value>>>;
        let captured_chat: Captured = Arc::new(Mutex::new(None));
        let captured_embed: Captured = Arc::new(Mutex::new(None));

        let chat_store = captured_chat.clone();
        let embed_store = captured_embed.clone();

        let app = Router::new()
            .route(
                "/v1/chat/completions",
                post(|State((chat_store, _)): State<(Captured, Captured)>, Json(body): Json<Value>| async move {
                    *chat_store.lock().unwrap() = Some(body);
                    // Construct SSE frames containing placeholders in Reasoning, Text, and ToolCall,
                    // then split the raw UTF-8 byte stream into 3-byte chunks (splitting inside `«` and `»`!).
                    let sse = concat!(
                        "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"Checking «PII:EMAIL_1»\"}}]}\n\n",
                        "data: {\"choices\":[{\"delta\":{\"content\":\"Hello «PII:EMAIL_1» at «PII:PATH_1»/app\"}}]}\n\n",
                        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_1\",\"function\":{\"name\":\"send_mail\",\"arguments\":\"{\\\"to\\\":\\\"«PII:EMAIL_1»\\\"}\"}}]}}]}\n\n",
                        "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\n",
                        "data: [DONE]\n\n"
                    );
                    let chunks: Vec<std::result::Result<bytes::Bytes, std::io::Error>> =
                        sse.as_bytes().chunks(3).map(|c| Ok(bytes::Bytes::copy_from_slice(c))).collect();
                    Response::builder()
                        .header(header::CONTENT_TYPE, "text/event-stream")
                        .body(Body::from_stream(futures::stream::iter(chunks)))
                        .unwrap()
                }),
            )
            .route(
                "/v1/embeddings",
                post(|State((_, embed_store)): State<(Captured, Captured)>, Json(body): Json<Value>| async move {
                    *embed_store.lock().unwrap() = Some(body);
                    Json(json!({"data": [{"index": 0, "embedding": [0.1, 0.2, 0.3]}]}))
                }),
            )
            .with_state((chat_store, embed_store));

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let base = format!("http://127.0.0.1:{port}/v1");

        let inner = Arc::new(OpenAiBackend::new(base.clone(), None, Duration::from_secs(10)));
        let backend =
            PrivacyMaskingBackend::with_known_secrets(inner.clone(), PrivacyConfig::default(), vec!["vault-secret-token-xyz".into()]);

        let req = ChatRequest {
            model: "cloud-model".into(),
            messages: vec![
                Msg::system("Personal memory: user email is alice@example.com, secret is vault-secret-token-xyz"),
                Msg {
                    role: "user".into(),
                    content: Some(MsgContent::Parts(vec![
                        ContentPart::Text { text: "Check /Users/alice/app and secret sk-proj-abcdef1234567890".into() },
                        ContentPart::ImageUrl { image_url: ImageUrl { url: "data:image/png;base64,AAAA".into() } },
                    ])),
                    ..Default::default()
                },
                Msg {
                    role: "assistant".into(),
                    tool_calls: Some(vec![OaiToolCall {
                        id: "c0".into(),
                        kind: "function".into(),
                        function: OaiFunctionCall { name: "read".into(), arguments: r#"{"email":"alice@example.com"}"#.into() },
                    }]),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };

        let mut stream = backend.chat(req.clone(), CancellationToken::new()).await.unwrap();
        let (mut reasoning, mut text, mut tool_args) = (String::new(), String::new(), String::new());
        let mut saw_done = false;
        while let Some(ev) = stream.next().await {
            match ev.unwrap() {
                ChatDelta::Reasoning(r) => reasoning.push_str(&r),
                ChatDelta::Text(t) => text.push_str(&t),
                ChatDelta::ToolCall { arguments, .. } => tool_args.push_str(&arguments),
                ChatDelta::Done { .. } => saw_done = true,
                ChatDelta::Usage(_) => {}
            }
        }
        assert!(saw_done);
        assert_eq!(reasoning, "Checking alice@example.com");
        assert_eq!(text, "Hello alice@example.com at /Users/alice/app");
        assert_eq!(tool_args, r#"{"to":"alice@example.com"}"#);

        // Verify raw outbound JSON contained zero raw secrets, zero raw PII, and stripped the image.
        let sent = captured_chat.lock().unwrap().clone().expect("chat body captured");
        let sent_str = serde_json::to_string(&sent).unwrap();
        assert!(!sent_str.contains("vault-secret-token-xyz"));
        assert!(!sent_str.contains("sk-proj-abcdef1234567890"));
        assert!(!sent_str.contains("alice@example.com"));
        assert!(!sent_str.contains("/Users/alice"));
        assert!(!sent_str.contains("data:image/png;base64,AAAA"));
        assert!(sent_str.contains(REDACTED_SECRET));
        assert!(sent_str.contains(IMAGE_STRIPPED_NOTICE));

        // Verify ImagePolicy::Block rejects image payloads before posting.
        let strict_backend =
            PrivacyMaskingBackend::with_known_secrets(inner.clone(), PrivacyConfig::strict(), vec!["vault-secret-token-xyz".into()]);
        let err = strict_backend.chat(req, CancellationToken::new()).await.err().expect("strict blocks images");
        assert!(matches!(err, Error::Denied(_)), "expected Denied, got {err:?}");

        // Verify EmbedPolicy::Mask masks texts before posting to /v1/embeddings.
        let vecs = backend.embed("emb", &["Contact alice@example.com with vault-secret-token-xyz".into()]).await.unwrap();
        assert_eq!(vecs.len(), 1);
        let sent_embed = serde_json::to_string(&captured_embed.lock().unwrap().clone().unwrap()).unwrap();
        assert!(!sent_embed.contains("alice@example.com"));
        assert!(!sent_embed.contains("vault-secret-token-xyz"));
        assert!(sent_embed.contains(REDACTED_SECRET));

        // Verify EmbedPolicy::Block rejects remote embeddings.
        let err = strict_backend.embed("emb", &["hello".into()]).await.unwrap_err();
        assert!(matches!(err, Error::Denied(_)), "expected Denied, got {err:?}");
    }

    #[tokio::test]
    async fn privacy_event_sink_reports_counts_without_raw_values_and_image_ask_consent() {
        use crate::scripted::ScriptedBackend;
        let inner = Arc::new(ScriptedBackend::new(vec![
            vec![ChatDelta::Text("ok 1".into()), ChatDelta::Done { finish_reason: Some("stop".into()) }],
            vec![ChatDelta::Text("ok 2".into()), ChatDelta::Done { finish_reason: Some("stop".into()) }],
        ]));
        let events: Arc<Mutex<Vec<PrivacyEvent>>> = Arc::new(Mutex::new(Vec::new()));
        let events_sink = events.clone();
        let allow_flag = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let allow_handler = allow_flag.clone();

        let cfg = PrivacyConfig { mode: PrivacyMode::Mask, image_policy: ImagePolicy::Ask, embed_policy: EmbedPolicy::Mask };
        let backend = PrivacyMaskingBackend::with_known_secrets(inner.clone(), cfg, vec!["vault-secret-token-xyz".into()])
            .with_runtime_id("remote-openai")
            .with_event_sink(Arc::new(move |ev| events_sink.lock().unwrap().push(ev)))
            .with_image_consent(Arc::new(move |req| {
                assert_eq!(req.runtime_id, "remote-openai");
                assert_eq!(req.image_count, 1);
                assert_eq!(req.image_fingerprints, vec![image_fingerprint("data:image/png;base64,AAAA")]);
                let allow = allow_handler.load(std::sync::atomic::Ordering::SeqCst);
                Box::pin(async move { Ok(req.image_fingerprints.into_iter().map(|fp| (fp, allow)).collect()) })
            }));

        let req = ChatRequest {
            model: "gpt-4o".into(),
            messages: vec![Msg {
                role: "user".into(),
                content: Some(MsgContent::Parts(vec![
                    ContentPart::Text { text: "Secret vault-secret-token-xyz, mail alice@example.com and bob@example.org".into() },
                    ContentPart::ImageUrl { image_url: ImageUrl { url: "data:image/png;base64,AAAA".into() } },
                ])),
                ..Default::default()
            }],
            ..Default::default()
        };

        // 1. Consent allowed -> image sent once, event carries counts only (never raw values).
        let mut s1 = backend.chat(req.clone(), CancellationToken::new()).await.unwrap();
        while s1.next().await.is_some() {}
        // 2. Consent denied -> image stripped, continues with text only.
        allow_flag.store(false, std::sync::atomic::Ordering::SeqCst);
        let mut s2 = backend.chat(req, CancellationToken::new()).await.unwrap();
        while s2.next().await.is_some() {}

        let recorded = events.lock().unwrap().clone();
        assert_eq!(recorded.len(), 2);
        assert_eq!(recorded[0].mode, "mask");
        assert_eq!(recorded[0].image_policy, "ask");
        assert_eq!(recorded[0].redacted_secrets, 1);
        assert_eq!(recorded[0].masked_pii, 2);
        assert_eq!(recorded[0].sent_images, 1);
        assert_eq!(recorded[0].stripped_images, 0);

        assert_eq!(recorded[1].sent_images, 0);
        assert_eq!(recorded[1].stripped_images, 1);

        let serialized = serde_json::to_string(&recorded).unwrap();
        assert!(!serialized.contains("vault-secret-token-xyz"));
        assert!(!serialized.contains("alice@example.com"));
        assert!(!serialized.contains("bob@example.org"));
        assert!(!serialized.contains("data:image/png"));
    }

    #[test]
    fn privacy_config_resolves_mode_image_and_embed_independently() {
        let empty = Map::new();
        let remote_settings = json!({"privacy_mode": "mask", "image_policy": "ask", "embed_policy": "mask"}).as_object().unwrap().clone();
        let peer_settings = json!({"privacy_mode": "off", "image_policy": "strip", "embed_policy": "mask"}).as_object().unwrap().clone();

        // is_passthrough is true only when all three policies are passthrough.
        assert!(PrivacyConfig::off().is_passthrough());
        assert!(
            !PrivacyConfig { mode: PrivacyMode::Off, image_policy: ImagePolicy::Block, embed_policy: EmbedPolicy::Allow }.is_passthrough()
        );
        assert!(
            !PrivacyConfig { mode: PrivacyMode::Off, image_policy: ImagePolicy::Allow, embed_policy: EmbedPolicy::Block }.is_passthrough()
        );
        assert!(
            !PrivacyConfig { mode: PrivacyMode::Mask, image_policy: ImagePolicy::Allow, embed_policy: EmbedPolicy::Allow }.is_passthrough()
        );

        // from_settings resolves image_policy and embed_policy even when privacy_mode = off.
        let off_block_img =
            PrivacyConfig::from_settings("remote-openai", json!({"privacy_mode": "off", "image_policy": "block"}).as_object().unwrap());
        assert_eq!(
            off_block_img,
            PrivacyConfig { mode: PrivacyMode::Off, image_policy: ImagePolicy::Block, embed_policy: EmbedPolicy::Allow }
        );
        let off_block_embed =
            PrivacyConfig::from_settings("remote-openai", json!({"privacy_mode": "off", "embed_policy": "block"}).as_object().unwrap());
        assert_eq!(
            off_block_embed,
            PrivacyConfig { mode: PrivacyMode::Off, image_policy: ImagePolicy::Allow, embed_policy: EmbedPolicy::Block }
        );
        let peer_override = PrivacyConfig::from_settings("aiw-peer", json!({"image_policy": "block"}).as_object().unwrap());
        assert_eq!(
            peer_override,
            PrivacyConfig { mode: PrivacyMode::Off, image_policy: ImagePolicy::Block, embed_policy: EmbedPolicy::Allow }
        );

        // resolve: off mode preserves workspace image_policy (e.g. repo-tightened block).
        let cfg = PrivacyConfig::resolve(
            "remote-openai",
            None,
            &remote_settings,
            PrivacyDefaults { mode: PrivacyMode::Off, image_policy: ImagePolicy::Block },
        );
        assert_eq!(cfg, PrivacyConfig { mode: PrivacyMode::Off, image_policy: ImagePolicy::Block, embed_policy: EmbedPolicy::Allow });
        assert!(!cfg.is_passthrough());

        // resolve: off + allow without embed override is passthrough.
        let passthrough = PrivacyConfig::resolve(
            "remote-openai",
            None,
            &remote_settings,
            PrivacyDefaults { mode: PrivacyMode::Off, image_policy: ImagePolicy::Allow },
        );
        assert!(passthrough.is_passthrough());

        // resolve: off + per-runtime embed_policy = block enforces embed blocking.
        let off_embed_block = PrivacyConfig::resolve(
            "remote-openai",
            Some(json!({"embed_policy": "block"}).as_object().unwrap()),
            &remote_settings,
            PrivacyDefaults { mode: PrivacyMode::Off, image_policy: ImagePolicy::Allow },
        );
        assert_eq!(
            off_embed_block,
            PrivacyConfig { mode: PrivacyMode::Off, image_policy: ImagePolicy::Allow, embed_policy: EmbedPolicy::Block }
        );
        assert!(!off_embed_block.is_passthrough());

        // resolve: strict mode wins over a looser workspace image_policy (strip or ask): images are blocked.
        let strict_strip = PrivacyConfig::resolve(
            "remote-openai",
            None,
            &remote_settings,
            PrivacyDefaults { mode: PrivacyMode::Strict, image_policy: ImagePolicy::Strip },
        );
        assert_eq!(
            strict_strip,
            PrivacyConfig { mode: PrivacyMode::Strict, image_policy: ImagePolicy::Block, embed_policy: EmbedPolicy::Block }
        );

        // resolve: an explicit per-runtime image_policy still overrides strict.
        let strict_override = PrivacyConfig::resolve(
            "remote-openai",
            Some(json!({"image_policy": "strip"}).as_object().unwrap()),
            &remote_settings,
            PrivacyDefaults { mode: PrivacyMode::Strict, image_policy: ImagePolicy::Block },
        );
        assert_eq!(strict_override.image_policy, ImagePolicy::Strip);

        // resolve: unconfigured aiw-peer stays passthrough even under strict/block workspace defaults.
        let peer_default = PrivacyConfig::resolve(
            "aiw-peer",
            None,
            &peer_settings,
            PrivacyDefaults { mode: PrivacyMode::Strict, image_policy: ImagePolicy::Block },
        );
        assert!(peer_default.is_passthrough());

        // resolve: aiw-peer applies explicit per-runtime image_policy or embed_policy overrides.
        let peer_img_block = PrivacyConfig::resolve(
            "aiw-peer",
            Some(json!({"image_policy": "block"}).as_object().unwrap()),
            &empty,
            PrivacyDefaults { mode: PrivacyMode::Mask, image_policy: ImagePolicy::Ask },
        );
        assert_eq!(
            peer_img_block,
            PrivacyConfig { mode: PrivacyMode::Off, image_policy: ImagePolicy::Block, embed_policy: EmbedPolicy::Allow }
        );

        // Explicit strict on a peer blocks images (and embeds) in both resolvers; a per-runtime image override still wins.
        let strict_peer = json!({"privacy_mode": "strict"});
        let from = PrivacyConfig::from_settings("aiw-peer", strict_peer.as_object().unwrap());
        assert_eq!(from, PrivacyConfig { mode: PrivacyMode::Strict, image_policy: ImagePolicy::Block, embed_policy: EmbedPolicy::Block });
        let res = PrivacyConfig::resolve(
            "aiw-peer",
            Some(strict_peer.as_object().unwrap()),
            &empty,
            PrivacyDefaults { mode: PrivacyMode::Mask, image_policy: ImagePolicy::Allow },
        );
        assert_eq!(res, from);
        let relaxed = PrivacyConfig::resolve(
            "aiw-peer",
            Some(json!({"privacy_mode": "strict", "image_policy": "allow"}).as_object().unwrap()),
            &empty,
            PrivacyDefaults { mode: PrivacyMode::Mask, image_policy: ImagePolicy::Allow },
        );
        assert_eq!(relaxed.image_policy, ImagePolicy::Allow);
    }

    #[tokio::test]
    async fn decoupled_off_and_strict_modes_enforce_image_and_embed_policies() {
        type Captured = Arc<Mutex<Option<Value>>>;
        let captured_chat: Captured = Arc::new(Mutex::new(None));
        let captured_embed: Captured = Arc::new(Mutex::new(None));

        let chat_store = captured_chat.clone();
        let embed_store = captured_embed.clone();
        let app = Router::new()
            .route(
                "/v1/chat/completions",
                post(|State((chat_store, _)): State<(Captured, Captured)>, Json(body): Json<Value>| async move {
                    *chat_store.lock().unwrap() = Some(body);
                    let sse = "data: {\"choices\":[{\"delta\":{\"content\":\"ok\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
                    Response::builder().header(header::CONTENT_TYPE, "text/event-stream").body(Body::from(sse)).unwrap()
                }),
            )
            .route(
                "/v1/embeddings",
                post(|State((_, embed_store)): State<(Captured, Captured)>, Json(body): Json<Value>| async move {
                    *embed_store.lock().unwrap() = Some(body);
                    Json(json!({"data": [{"index": 0, "embedding": [0.5]}]}))
                }),
            )
            .with_state((chat_store, embed_store));

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let inner = Arc::new(OpenAiBackend::new(format!("http://127.0.0.1:{port}/v1"), None, Duration::from_secs(10)));

        let text_and_tool_req = ChatRequest {
            model: "cloud-model".into(),
            messages: vec![
                Msg::user("Email alice@example.com secret vault-secret-token-xyz"),
                Msg {
                    role: "assistant".into(),
                    tool_calls: Some(vec![OaiToolCall {
                        id: "c1".into(),
                        kind: "function".into(),
                        function: OaiFunctionCall { name: "send".into(), arguments: r#"{"email":"alice@example.com"}"#.into() },
                    }]),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let img_req = ChatRequest {
            model: "cloud-model".into(),
            messages: vec![Msg {
                role: "user".into(),
                content: Some(MsgContent::Parts(vec![
                    ContentPart::Text { text: "Key sk-proj-abcdef1234567890 email alice@example.com".into() },
                    ContentPart::ImageUrl { image_url: ImageUrl { url: "data:image/png;base64,AAAA".into() } },
                ])),
                ..Default::default()
            }],
            ..Default::default()
        };

        // 1. mode = Off + image_policy = Block: rejects images with Error::Denied, sends text & tool args unmasked.
        let off_block = PrivacyMaskingBackend::with_known_secrets(
            inner.clone(),
            PrivacyConfig { mode: PrivacyMode::Off, image_policy: ImagePolicy::Block, embed_policy: EmbedPolicy::Allow },
            vec!["vault-secret-token-xyz".into()],
        );
        let err = off_block.chat(img_req.clone(), CancellationToken::new()).await.err().expect("off + block denies images");
        assert!(matches!(err, Error::Denied(_)), "expected Denied, got {err:?}");

        let mut s = off_block.chat(text_and_tool_req, CancellationToken::new()).await.unwrap();
        while s.next().await.is_some() {}
        let sent_str = serde_json::to_string(&captured_chat.lock().unwrap().clone().unwrap()).unwrap();
        assert!(sent_str.contains("alice@example.com"));
        assert!(sent_str.contains("vault-secret-token-xyz"));

        // 2. mode = Off + image_policy = Ask: invokes consent handler, strips when declined, keeps text unmasked, emits telemetry.
        let consent_called = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let consent_flag = consent_called.clone();
        let events: Arc<Mutex<Vec<PrivacyEvent>>> = Arc::new(Mutex::new(Vec::new()));
        let events_sink = events.clone();
        let off_ask = PrivacyMaskingBackend::with_known_secrets(
            inner.clone(),
            PrivacyConfig { mode: PrivacyMode::Off, image_policy: ImagePolicy::Ask, embed_policy: EmbedPolicy::Allow },
            vec!["vault-secret-token-xyz".into()],
        )
        .with_runtime_id("remote-openai")
        .with_event_sink(Arc::new(move |ev| events_sink.lock().unwrap().push(ev)))
        .with_image_consent(Arc::new(move |req| {
            assert_eq!(req.image_count, 1);
            consent_flag.store(true, std::sync::atomic::Ordering::SeqCst);
            Box::pin(async { Ok(HashMap::new()) })
        }));
        let mut s = off_ask.chat(img_req.clone(), CancellationToken::new()).await.unwrap();
        while s.next().await.is_some() {}
        assert!(consent_called.load(std::sync::atomic::Ordering::SeqCst));
        let sent_str = serde_json::to_string(&captured_chat.lock().unwrap().clone().unwrap()).unwrap();
        assert!(sent_str.contains("sk-proj-abcdef1234567890"));
        assert!(sent_str.contains("alice@example.com"));
        assert!(sent_str.contains(IMAGE_STRIPPED_NOTICE));
        assert!(!sent_str.contains("data:image/png;base64,AAAA"));
        let recorded = events.lock().unwrap().clone();
        assert_eq!(recorded.len(), 1);
        assert_eq!(recorded[0].mode, "off");
        assert_eq!(recorded[0].image_policy, "ask");
        assert_eq!(recorded[0].redacted_secrets, 0);
        assert_eq!(recorded[0].masked_pii, 0);
        assert_eq!(recorded[0].stripped_images, 1);

        // 3. mode = Off + embed_policy = Block / Mask: enforces embed_policy even when text mode is Off.
        let off_embed_block = PrivacyMaskingBackend::new(
            inner.clone(),
            PrivacyConfig { mode: PrivacyMode::Off, image_policy: ImagePolicy::Allow, embed_policy: EmbedPolicy::Block },
            None,
        );
        assert!(matches!(off_embed_block.embed("emb", &["hello".into()]).await, Err(Error::Denied(_))));

        let off_embed_mask = PrivacyMaskingBackend::with_known_secrets(
            inner.clone(),
            PrivacyConfig { mode: PrivacyMode::Off, image_policy: ImagePolicy::Allow, embed_policy: EmbedPolicy::Mask },
            vec!["vault-secret-token-xyz".into()],
        );
        off_embed_mask.embed("emb", &["Contact alice@example.com vault-secret-token-xyz".into()]).await.unwrap();
        let sent_embed = serde_json::to_string(&captured_embed.lock().unwrap().clone().unwrap()).unwrap();
        assert!(!sent_embed.contains("alice@example.com"));
        assert!(!sent_embed.contains("vault-secret-token-xyz"));
        assert!(sent_embed.contains(REDACTED_SECRET));

        // 4. mode = Strict + image_policy = Strip: redacts secrets irreversibly and strips images instead of returning Error::Denied.
        let strict_strip = PrivacyMaskingBackend::with_known_secrets(
            inner,
            PrivacyConfig { mode: PrivacyMode::Strict, image_policy: ImagePolicy::Strip, embed_policy: EmbedPolicy::Block },
            vec![],
        );
        let mut s = strict_strip.chat(img_req, CancellationToken::new()).await.unwrap();
        while s.next().await.is_some() {}
        let sent_str = serde_json::to_string(&captured_chat.lock().unwrap().clone().unwrap()).unwrap();
        assert!(sent_str.contains(REDACTED_SECRET));
        assert!(!sent_str.contains("sk-proj-abcdef1234567890"));
        assert!(!sent_str.contains("alice@example.com"));
        assert!(sent_str.contains(IMAGE_STRIPPED_NOTICE));
        assert!(!sent_str.contains("data:image/png;base64,AAAA"));
    }

    #[test]
    fn image_fingerprint_is_deterministic_and_sensitive_to_content_and_length() {
        let a1 = image_fingerprint("data:image/png;base64,AAAA");
        let a2 = image_fingerprint("data:image/png;base64,AAAA");
        let b = image_fingerprint("data:image/png;base64,BBBB");
        let longer = image_fingerprint("data:image/png;base64,AAAAA");
        assert_eq!(a1, a2);
        assert_ne!(a1, b);
        assert_ne!(a1, longer);
        assert!(a1.ends_with(&format!(":{}", "data:image/png;base64,AAAA".len())));
    }

    #[tokio::test]
    async fn per_image_consent_applies_allow_and_strip_decisions_individually() {
        struct CapturingBackend(Arc<Mutex<Vec<ChatRequest>>>);
        #[async_trait]
        impl ChatBackend for CapturingBackend {
            async fn list_models(&self) -> Result<Vec<String>> {
                Ok(vec!["gpt-4o".into()])
            }
            async fn chat(&self, req: ChatRequest, _: CancellationToken) -> Result<DeltaStream> {
                self.0.lock().unwrap().push(req);
                Ok(futures::stream::iter(vec![
                    Ok(ChatDelta::Text("ok".into())),
                    Ok(ChatDelta::Done { finish_reason: Some("stop".into()) }),
                ])
                .boxed())
            }
        }

        let captured = Arc::new(Mutex::new(Vec::new()));
        let events: Arc<Mutex<Vec<PrivacyEvent>>> = Arc::new(Mutex::new(Vec::new()));
        let events_sink = events.clone();

        let img_a = "data:image/png;base64,AAAA";
        let img_b = "data:image/png;base64,BBBB";
        let fp_a = image_fingerprint(img_a);
        let fp_b = image_fingerprint(img_b);
        let fp_a_handler = fp_a.clone();
        let fp_b_handler = fp_b.clone();

        let cfg = PrivacyConfig { mode: PrivacyMode::Mask, image_policy: ImagePolicy::Ask, embed_policy: EmbedPolicy::Mask };
        let backend = PrivacyMaskingBackend::new(Arc::new(CapturingBackend(captured.clone())), cfg, None)
            .with_runtime_id("remote-openai")
            .with_event_sink(Arc::new(move |ev| events_sink.lock().unwrap().push(ev)))
            .with_image_consent(Arc::new(move |req| {
                assert_eq!(req.image_count, 3);
                assert_eq!(req.image_fingerprints, vec![fp_a_handler.clone(), fp_b_handler.clone()]);
                let mut decisions = HashMap::new();
                decisions.insert(fp_a_handler.clone(), true);
                decisions.insert(fp_b_handler.clone(), false);
                Box::pin(async move { Ok(decisions) })
            }));

        let req = ChatRequest {
            model: "gpt-4o".into(),
            messages: vec![
                Msg {
                    role: "user".into(),
                    content: Some(MsgContent::Parts(vec![
                        ContentPart::ImageUrl { image_url: ImageUrl { url: img_a.into() } },
                        ContentPart::ImageUrl { image_url: ImageUrl { url: img_b.into() } },
                    ])),
                    ..Default::default()
                },
                Msg {
                    role: "user".into(),
                    content: Some(MsgContent::Parts(vec![ContentPart::ImageUrl { image_url: ImageUrl { url: img_a.into() } }])),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };

        let mut stream = backend.chat(req, CancellationToken::new()).await.unwrap();
        while stream.next().await.is_some() {}

        let sent = captured.lock().unwrap().pop().expect("captured request");
        let serialized = serde_json::to_string(&sent).unwrap();
        assert!(serialized.contains(img_a), "allowed image A should be preserved");
        assert!(!serialized.contains(img_b), "denied image B should be stripped");
        assert!(serialized.contains(IMAGE_STRIPPED_NOTICE));

        let recorded = events.lock().unwrap();
        assert_eq!(recorded.len(), 1);
        assert_eq!(recorded[0].sent_images, 2);
        assert_eq!(recorded[0].stripped_images, 1);
    }

    #[test]
    fn overlapping_higher_priority_span_unions_enclosing_pii_span() {
        let secret = "mysecret123";
        let mut masker = PrivacyMasker::with_home_dir(vec![secret.into()], None, false);
        let masked_email = masker.mask_text("Contact alice+mysecret123@corp.com or mysecret123_bob@corp.com now");
        assert_eq!(masked_email, format!("Contact {REDACTED_SECRET} or {REDACTED_SECRET} now"));
        assert!(!masked_email.contains("alice") && !masked_email.contains("bob") && !masked_email.contains("corp.com"));

        let masked_path = masker.mask_text("Open /Users/alice-mysecret123/docs/report.txt");
        assert_eq!(masked_path, format!("Open {REDACTED_SECRET}/docs/report.txt"));
        assert!(!masked_path.contains("alice") && !masked_path.contains(secret));

        // Credential inside an email: unioned with Credential priority (reversible in Mask, redacted in Strict).
        let cred_email = "alice+sk-proj-1234567890abcdef123456@corp.com";
        let mut mask_mode = PrivacyMasker::with_home_dir(vec![], None, false);
        let masked_cred_email = mask_mode.mask_text(cred_email);
        assert_eq!(masked_cred_email, "«PII:SECRET_1»");
        assert!(!masked_cred_email.contains("alice") && !masked_cred_email.contains("corp.com"));
        let mut unmasker = StreamUnmasker::new(Arc::new(mask_mode.into_vault()), false);
        let mut restored = unmasker.push(&masked_cred_email);
        restored.push_str(&unmasker.finish());
        assert_eq!(restored, cred_email);

        let mut strict_mode = PrivacyMasker::with_home_dir(vec![], None, true);
        assert_eq!(strict_mode.mask_text(cred_email), REDACTED_SECRET);
    }

    #[test]
    fn mask_tool_arguments_masks_json_object_keys_and_unmasks_streaming() {
        let secret = "vault-key-secret-99";
        let mut masker = PrivacyMasker::with_home_dir(vec![secret.into()], Some(r"C:\Users\alice".into()), false);
        let raw_args = r#"{"alice@example.com":{"192.168.1.50":"ok"},"C:\\Users\\alice\\note":"v","vault-key-secret-99":"hidden"}"#;
        let masked_args = masker.mask_tool_arguments(raw_args);
        assert!(!masked_args.contains("alice"));
        assert!(!masked_args.contains("192.168.1.50"));
        assert!(!masked_args.contains(secret));

        let parsed: Value = serde_json::from_str(&masked_args).expect("masked args remain valid JSON");
        assert_eq!(parsed[REDACTED_SECRET], "hidden");
        assert_eq!(parsed["«PII:EMAIL_1»"]["«PII:IP_1»"], "ok");
        assert_eq!(parsed[r"«PII:PATH_1»\note"], "v");

        let vault = Arc::new(masker.into_vault());
        let mut unmasker = StreamUnmasker::new(vault, true);
        let mut restored = String::new();
        for ch in masked_args.chars() {
            let mut s = [0u8; 4];
            restored.push_str(&unmasker.push(ch.encode_utf8(&mut s)));
        }
        restored.push_str(&unmasker.finish());
        let restored_json: Value = serde_json::from_str(&restored).expect("restored tool args are valid JSON");
        assert_eq!(restored_json["alice@example.com"]["192.168.1.50"], "ok");
        assert_eq!(restored_json[r"C:\Users\alice\note"], "v");
        assert_eq!(restored_json[REDACTED_SECRET], "hidden");
    }

    #[tokio::test]
    async fn mask_request_masks_tool_descriptions_and_parameters_and_reports_telemetry() {
        use crate::types::ToolSpec;

        struct CapturingBackend(Arc<Mutex<Vec<ChatRequest>>>);
        #[async_trait]
        impl ChatBackend for CapturingBackend {
            async fn list_models(&self) -> Result<Vec<String>> {
                Ok(vec!["gpt-4o".into()])
            }
            async fn chat(&self, req: ChatRequest, _: CancellationToken) -> Result<DeltaStream> {
                self.0.lock().unwrap().push(req);
                Ok(futures::stream::iter(vec![
                    Ok(ChatDelta::Text("Using «PII:EMAIL_1»".into())),
                    Ok(ChatDelta::Done { finish_reason: Some("stop".into()) }),
                ])
                .boxed())
            }
        }

        let captured = Arc::new(Mutex::new(Vec::new()));
        let events: Arc<Mutex<Vec<PrivacyEvent>>> = Arc::new(Mutex::new(Vec::new()));
        let events_sink = events.clone();

        let backend = PrivacyMaskingBackend::with_known_secrets(
            Arc::new(CapturingBackend(captured.clone())),
            PrivacyConfig::default(),
            vec!["vault-secret-token-xyz".into()],
        )
        .with_runtime_id("remote-openai")
        .with_event_sink(Arc::new(move |ev| events_sink.lock().unwrap().push(ev)));

        let req = ChatRequest {
            model: "gpt-4o".into(),
            messages: vec![Msg::user("Run the mail tool")],
            tools: vec![ToolSpec::function(
                "mcp_send_mail",
                "Send mail as alice@example.com using vault-secret-token-xyz",
                json!({
                    "type": "object",
                    "properties": {
                        "alice@example.com": {
                            "type": "string",
                            "description": "Folder under /Users/alice/mail",
                            "default": "sk-proj-1234567890abcdef123456"
                        }
                    }
                }),
            )],
            ..Default::default()
        };

        let mut stream = backend.chat(req, CancellationToken::new()).await.unwrap();
        let mut out = String::new();
        while let Some(ev) = stream.next().await {
            if let ChatDelta::Text(t) = ev.unwrap() {
                out.push_str(&t);
            }
        }
        assert_eq!(out, "Using alice@example.com");

        let sent = captured.lock().unwrap().pop().expect("captured request");
        assert_eq!(sent.tools.len(), 1);
        assert_eq!(sent.tools[0].function.name, "mcp_send_mail");
        let serialized_tools = serde_json::to_string(&sent.tools).unwrap();
        assert!(!serialized_tools.contains("vault-secret-token-xyz"), "{serialized_tools}");
        assert!(!serialized_tools.contains("sk-proj-1234567890abcdef123456"), "{serialized_tools}");
        assert!(!serialized_tools.contains("alice@example.com"), "{serialized_tools}");
        assert!(!serialized_tools.contains("/Users/alice"), "{serialized_tools}");
        assert!(serialized_tools.contains(REDACTED_SECRET), "{serialized_tools}");
        assert!(sent.tools[0].function.parameters["properties"].get("«PII:EMAIL_1»").is_some());

        let recorded = events.lock().unwrap();
        assert_eq!(recorded.len(), 1);
        assert_eq!(recorded[0].redacted_secrets, 2);
        assert_eq!(recorded[0].masked_pii, 2);
    }

    #[tokio::test]
    async fn with_gpu_layers_preserves_hooks_and_runtime_id() {
        struct ReconfigurableBackend {
            gpu_layers: Arc<Mutex<Option<i32>>>,
        }
        #[async_trait]
        impl ChatBackend for ReconfigurableBackend {
            async fn list_models(&self) -> Result<Vec<String>> {
                Ok(vec!["gpt-4o".into()])
            }
            async fn chat(&self, _req: ChatRequest, _: CancellationToken) -> Result<DeltaStream> {
                Ok(futures::stream::iter(vec![
                    Ok(ChatDelta::Text("ok".into())),
                    Ok(ChatDelta::Done { finish_reason: Some("stop".into()) }),
                ])
                .boxed())
            }
            fn with_gpu_layers(&self, gpu_layers: i32) -> Option<Arc<dyn ChatBackend>> {
                *self.gpu_layers.lock().unwrap() = Some(gpu_layers);
                Some(Arc::new(Self { gpu_layers: self.gpu_layers.clone() }))
            }
        }

        let gpu_layers_seen = Arc::new(Mutex::new(None));
        let events: Arc<Mutex<Vec<PrivacyEvent>>> = Arc::new(Mutex::new(Vec::new()));
        let events_sink = events.clone();
        let consent_runtime: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let consent_runtime_cb = consent_runtime.clone();

        let cfg = PrivacyConfig { mode: PrivacyMode::Mask, image_policy: ImagePolicy::Ask, embed_policy: EmbedPolicy::Mask };
        let backend = PrivacyMaskingBackend::with_known_secrets(
            Arc::new(ReconfigurableBackend { gpu_layers: gpu_layers_seen.clone() }),
            cfg,
            vec!["vault-secret-token-xyz".into()],
        )
        .with_runtime_id("remote-openai")
        .with_event_sink(Arc::new(move |ev| events_sink.lock().unwrap().push(ev)))
        .with_image_consent(Arc::new(move |req| {
            *consent_runtime_cb.lock().unwrap() = Some(req.runtime_id.clone());
            Box::pin(async move { Ok(req.image_fingerprints.into_iter().map(|fp| (fp, true)).collect()) })
        }));

        let rewrapped = backend.with_gpu_layers(32).expect("reconfigured backend");
        assert_eq!(*gpu_layers_seen.lock().unwrap(), Some(32));

        let req = ChatRequest {
            model: "gpt-4o".into(),
            messages: vec![Msg {
                role: "user".into(),
                content: Some(MsgContent::Parts(vec![
                    ContentPart::Text { text: "Secret vault-secret-token-xyz and alice@example.com".into() },
                    ContentPart::ImageUrl { image_url: ImageUrl { url: "data:image/png;base64,AAAA".into() } },
                ])),
                ..Default::default()
            }],
            ..Default::default()
        };

        let mut stream = rewrapped.chat(req, CancellationToken::new()).await.unwrap();
        while stream.next().await.is_some() {}

        assert_eq!(consent_runtime.lock().unwrap().as_deref(), Some("remote-openai"));
        let recorded = events.lock().unwrap();
        assert_eq!(recorded.len(), 1);
        assert_eq!(recorded[0].runtime.as_deref(), Some("remote-openai"));
        assert_eq!(recorded[0].redacted_secrets, 1);
        assert_eq!(recorded[0].masked_pii, 1);
        assert_eq!(recorded[0].sent_images, 1);
    }

    #[test]
    fn ipv6_guard_avoids_false_positives_on_timestamps_and_rust_paths_while_masking_real_ipv6() {
        let mut masker = PrivacyMasker::with_home_dir(vec![], None, false);
        let input = concat!(
            "Timestamps: 10:25:30, 23:59:59, 00:00:00, 12:34:56.789\n",
            "Rust paths: std::fmt::Display, crate::foo::bar, tokio::sync::Mutex, mycafe::babe1\n",
            "Real IPv6: 2001:db8::1 and fe80::1 and 2001:0db8:85a3:0000:0000:8a2e:0370:7334\n",
        );
        let masked = masker.mask_text(input);

        // Timestamps and Rust paths must remain untouched.
        assert!(masked.contains("10:25:30"), "{masked}");
        assert!(masked.contains("23:59:59"), "{masked}");
        assert!(masked.contains("00:00:00"), "{masked}");
        assert!(masked.contains("12:34:56.789"), "{masked}");
        assert!(masked.contains("std::fmt::Display"), "{masked}");
        assert!(masked.contains("crate::foo::bar"), "{masked}");
        assert!(masked.contains("tokio::sync::Mutex"), "{masked}");
        assert!(masked.contains("mycafe::babe1"), "{masked}");

        // Real IPv6 addresses must be masked.
        assert!(!masked.contains("2001:db8::1"), "{masked}");
        assert!(!masked.contains("fe80::1"), "{masked}");
        assert!(!masked.contains("2001:0db8:85a3:0000:0000:8a2e:0370:7334"), "{masked}");
        assert_eq!(masker.masked_pii(), 3);
    }

    struct CloningMockBackend {
        captured: Arc<Mutex<Vec<ChatRequest>>>,
    }

    #[async_trait]
    impl ChatBackend for CloningMockBackend {
        async fn list_models(&self) -> Result<Vec<String>> {
            Ok(vec!["mock".into()])
        }

        async fn chat(&self, req: ChatRequest, _cancel: CancellationToken) -> Result<DeltaStream> {
            self.captured.lock().unwrap().push(req);
            let deltas: Vec<Result<ChatDelta>> =
                vec![Ok(ChatDelta::Text("Reply to «PII:EMAIL_1»".into())), Ok(ChatDelta::Done { finish_reason: Some("stop".into()) })];
            Ok(futures::stream::iter(deltas).boxed())
        }

        fn with_context(&self, _ctx: u32) -> Option<Arc<dyn ChatBackend>> {
            Some(Arc::new(Self { captured: Arc::clone(&self.captured) }))
        }

        fn with_gpu_layers(&self, _gpu_layers: i32) -> Option<Arc<dyn ChatBackend>> {
            Some(Arc::new(Self { captured: Arc::clone(&self.captured) }))
        }
    }

    #[tokio::test]
    async fn span_cache_preserves_equivalence_shares_across_clones_and_invalidates_on_secret_rotation() {
        let captured = Arc::new(Mutex::new(Vec::new()));
        let inner = Arc::new(CloningMockBackend { captured: Arc::clone(&captured) });
        let secrets = Arc::new(Mutex::new(vec!["vault-secret-alpha-111".to_string()]));
        let secrets_for_provider = Arc::clone(&secrets);
        let provider: SecretsProvider = Arc::new(move || secrets_for_provider.lock().unwrap().clone());

        let events = Arc::new(Mutex::new(Vec::new()));
        let events_sink = Arc::clone(&events);
        let backend = PrivacyMaskingBackend::new(inner, PrivacyConfig::default(), Some(provider))
            .with_runtime_id("remote-test")
            .with_event_sink(Arc::new(move |ev| events_sink.lock().unwrap().push(ev)));

        let base_req = ChatRequest {
            model: "test-model".into(),
            messages: vec![
                Msg::system("Contact alice@example.com with vault-secret-alpha-111 at 10:25:30 in std::fmt::Display"),
                Msg {
                    role: "assistant".into(),
                    tool_calls: Some(vec![
                        OaiToolCall {
                            id: "call_clean".into(),
                            kind: "function".into(),
                            function: OaiFunctionCall {
                                name: "search".into(),
                                // Intentionally pretty-formatted clean JSON to verify parse/re-serialization skip.
                                arguments: r#"{ "query": "rust std::fmt", "limit": 5 }"#.into(),
                            },
                        },
                        OaiToolCall {
                            id: "call_pii".into(),
                            kind: "function".into(),
                            function: OaiFunctionCall {
                                name: "read".into(),
                                arguments: r#"{"path":"C:\\Users\\alice\\docs\\note.txt","email":"alice@example.com"}"#.into(),
                            },
                        },
                    ]),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };

        // Turn 1 (cold): populates span cache.
        let mut s1 = backend.chat(base_req.clone(), CancellationToken::new()).await.unwrap();
        let mut reply1 = String::new();
        while let Some(ev) = s1.next().await {
            if let ChatDelta::Text(t) = ev.unwrap() {
                reply1.push_str(&t);
            }
        }
        assert_eq!(reply1, "Reply to alice@example.com");

        // Turn 2 (warm, via `with_context` clone): must hit shared span cache and produce byte-for-byte identical output.
        let ctx_backend = backend.with_context(16384).expect("with_context returns clone");
        let mut s2 = ctx_backend.chat(base_req.clone(), CancellationToken::new()).await.unwrap();
        let mut reply2 = String::new();
        while let Some(ev) = s2.next().await {
            if let ChatDelta::Text(t) = ev.unwrap() {
                reply2.push_str(&t);
            }
        }
        assert_eq!(reply2, "Reply to alice@example.com");

        // Turn 3 (warm, via `with_gpu_layers` clone): must also hit shared span cache.
        let gpu_backend = backend.with_gpu_layers(32).expect("with_gpu_layers returns clone");
        let mut s3 = gpu_backend.chat(base_req.clone(), CancellationToken::new()).await.unwrap();
        while s3.next().await.is_some() {}

        let (hits, _misses) = backend.cache.span_cache.stats();
        assert!(hits >= 6, "expected span cache hits across warm turns and clones, got {hits}");

        // Compare Turn 1, Turn 2, Turn 3 outbound requests byte-for-byte.
        {
            let sent = captured.lock().unwrap();
            assert_eq!(serde_json::to_string(&sent[0]).unwrap(), serde_json::to_string(&sent[1]).unwrap());
            assert_eq!(serde_json::to_string(&sent[0]).unwrap(), serde_json::to_string(&sent[2]).unwrap());
            // Clean JSON args remained untouched (no re-serialization), while Windows path + email were masked.
            let calls = sent[0].messages[1].tool_calls.as_ref().unwrap();
            assert_eq!(calls[0].function.arguments, r#"{ "query": "rust std::fmt", "limit": 5 }"#);
            assert!(!calls[1].function.arguments.contains("alice"));
        }

        // Compare PrivacyEvent counts across all 3 turns.
        {
            let evs = events.lock().unwrap();
            assert_eq!(evs.len(), 3);
            assert_eq!(evs[0], evs[1]);
            assert_eq!(evs[0], evs[2]);
            assert_eq!(evs[0].redacted_secrets, 1);
            assert_eq!(evs[0].masked_pii, 2); // email + Windows path
        }

        // Rotate secrets mid-session: add a new secret that already appears in a cached message.
        secrets.lock().unwrap().push("rust std::fmt".to_string());
        let mut s4 = backend.chat(base_req, CancellationToken::new()).await.unwrap();
        while s4.next().await.is_some() {}

        let sent = captured.lock().unwrap();
        let sent4_str = serde_json::to_string(&sent[3]).unwrap();
        assert!(!sent4_str.contains("rust std::fmt"), "newly rotated secret must invalidate span cache immediately: {sent4_str}");
        assert!(sent4_str.contains(REDACTED_SECRET));
    }

    #[test]
    fn benchmark_30_turn_growing_history_cached_vs_uncached() {
        let known_secrets: Vec<String> = (0..25).map(|i| format!("vault-secret-token-{i:02}-abcdefgh")).collect();
        let home_dir = Some("/Users/benchmark".to_string());

        // Build a 30-turn growing conversation history with realistic mix of prose, timestamps,
        // Rust paths, clean JSON tool calls, and occasional PII/secrets.
        let mut history: Vec<Msg> =
            vec![Msg::system("You are a local workspace assistant. User home is /Users/benchmark and contact is alice@example.com.")];
        let mut turns: Vec<Vec<Msg>> = Vec::with_capacity(30);
        for turn in 0..30 {
            history.push(Msg::user(format!(
                "Turn {turn} at 10:{:02}:30: inspect crate::module_{turn}::Handler and check std::fmt::Display logs. {}",
                turn % 60,
                if turn % 5 == 0 {
                    format!("Also contact bob{turn}@example.org with vault-secret-token-03-abcdefgh")
                } else {
                    "No sensitive tokens in this message, just regular engineering discussion and code review notes.".into()
                }
            )));
            history.push(Msg {
                role: "assistant".into(),
                content: Some(MsgContent::Text(format!(
                    "Checked turn {turn} at 11:{:02}:45 in tokio::sync::RwLock and confirmed status OK.",
                    turn % 60
                ))),
                tool_calls: Some(vec![OaiToolCall {
                    id: format!("call_{turn}"),
                    kind: "function".into(),
                    function: OaiFunctionCall {
                        name: "grep".into(),
                        arguments: format!(r#"{{"pattern":"fn handle_{turn}","path":"src/handler_{turn}.rs","max_results":20}}"#),
                    },
                }]),
                ..Default::default()
            });
            turns.push(history.clone());
        }

        // Baseline: uncached fresh PrivacyMasker on every turn.
        let t_uncached = std::time::Instant::now();
        let mut uncached_outputs: Vec<(String, usize, usize)> = Vec::with_capacity(30);
        for turn_msgs in &turns {
            let mut masker = PrivacyMasker::with_home_dir(known_secrets.clone(), home_dir.clone(), false);
            let mut masked_msgs = turn_msgs.clone();
            for msg in &mut masked_msgs {
                if let Some(MsgContent::Text(t)) = &mut msg.content {
                    *t = masker.mask_text(t);
                }
                if let Some(calls) = &mut msg.tool_calls {
                    for call in calls {
                        call.function.arguments = masker.mask_tool_arguments(&call.function.arguments);
                    }
                }
            }
            uncached_outputs.push((serde_json::to_string(&masked_msgs).unwrap(), masker.redacted_secrets(), masker.masked_pii()));
        }
        let uncached_elapsed = t_uncached.elapsed();

        // Optimized: shared BackendPrivacyCache (secrets index + metadata-only span cache) across all 30 turns.
        let cache = Arc::new(BackendPrivacyCache::new());
        let t_cached = std::time::Instant::now();
        let mut cached_outputs: Vec<(String, usize, usize)> = Vec::with_capacity(30);
        for turn_msgs in &turns {
            let secrets_idx = cache.secrets_index_for(known_secrets.clone(), home_dir.as_deref());
            let mut masker = PrivacyMasker::with_cached(secrets_idx, home_dir.clone(), false, Arc::clone(&cache.span_cache));
            let mut masked_msgs = turn_msgs.clone();
            for msg in &mut masked_msgs {
                if let Some(MsgContent::Text(t)) = &mut msg.content {
                    *t = masker.mask_text(t);
                }
                if let Some(calls) = &mut msg.tool_calls {
                    for call in calls {
                        call.function.arguments = masker.mask_tool_arguments(&call.function.arguments);
                    }
                }
            }
            cached_outputs.push((serde_json::to_string(&masked_msgs).unwrap(), masker.redacted_secrets(), masker.masked_pii()));
        }
        let cached_elapsed = t_cached.elapsed();

        // Exact byte-for-byte and count equivalence on every turn.
        assert_eq!(cached_outputs, uncached_outputs, "cached masking must match uncached output byte-for-byte on all 30 turns");

        let (hits, misses) = cache.span_cache.stats();
        assert!(hits > misses * 8, "expected >8x cache hits vs misses across 30 growing turns (hits={hits}, misses={misses})");
        eprintln!(
            "30-turn privacy masking benchmark: uncached={uncached_elapsed:?}, cached={cached_elapsed:?}, span_cache_hits={hits}, misses={misses}"
        );
    }
}
