//! Core types shared by every layer of AI Workspace Local.
//!
//! * [`api`] — DTOs exposed over IPC/HTTP (mirrored in `apps/ui/src/shared/api/types.ts`).
//! * [`events`] — AG-UI 1.0 run events (ADR 0004).
//! * [`schema`] — settings schemas used to generate configuration forms (ADR 0003).
//! * [`config`] — layered configuration: defaults → global → device → workspace.
//! * [`paths`] — data directories per platform.
//! * [`net`] — loopback host classification and origin matching helpers.
//! * [`confined`] — files the engine reads for itself (`AGENTS.md`, `SKILL.md` of a workspace): never one a link leads out of the workspace.
//! * [`redaction`] — canonical compiled credential and URL scrubbing regexes (behind the `redaction` feature).
//! * [`sealed`] — secrets at rest: the shape of a sealed value and the hook that seals and opens it.
#![recursion_limit = "256"]

pub mod api;
pub mod config;
pub mod confined;
pub mod datetime;
pub mod error;
pub mod events;
pub mod folders;
pub mod ids;
pub mod locale;
pub mod net;
pub mod paths;
#[cfg(feature = "redaction")]
pub mod redaction;
pub mod schema;
pub mod sealed;
pub mod tlspin;

pub use error::{Error, Result};
pub use locale::Locale;

/// Log directives that apply whatever `RUST_LOG` says (add them to the filter after reading it). The WebSocket library logs
/// the frames it sends at `trace`, and the frames to the controlled browser carry what the person types in the live view
/// (a password, a one-time code): they are never logged.
pub const QUIET_LOG_TARGETS: &[&str] = &["tungstenite=warn", "tokio_tungstenite=warn"];

/// Crate version reported by `/api/system`.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Current UTC time as RFC 3339 string (the wire format for timestamps).
pub fn now_rfc3339() -> String {
    crate::datetime::format_rfc3339_utc(jiff::Timestamp::now(), crate::datetime::SecondsFormat::Millis, true)
}

/// Encodes `bytes` as lowercase hexadecimal (`2 * bytes.len()` ASCII characters).
pub fn hex_encode(bytes: &[u8]) -> String {
    const LUT: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(LUT[(b >> 4) as usize] as char);
        out.push(LUT[(b & 0x0f) as usize] as char);
    }
    out
}

/// Lowercase hex-encoded SHA-256 digest of `bytes` (64 ASCII characters).
pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    hex_encode(&Sha256::digest(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_encode_formats_lowercase_bytes() {
        assert_eq!(hex_encode(b""), "");
        assert_eq!(hex_encode(&[0x00, 0x0a, 0x7f, 0xff]), "000a7fff");
        assert_eq!(hex_encode(b"hi"), "6869");
    }

    #[test]
    fn sha256_hex_matches_known_vectors() {
        assert_eq!(sha256_hex(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }
}
