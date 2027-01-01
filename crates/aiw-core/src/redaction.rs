//! Canonical compiled regexes for credential detection and URL scrubbing.
//!
//! Shared by `aiw-runtimes` (privacy masking) and `aiw-engine` (trace redaction, diagnostic
//! log scrubbing, MCP/A2A URL scrubbing, and admin secret checks) so every redaction path
//! detects the same credential and URL secret formats while keeping its own replacement format.

use regex::Regex;
use std::sync::LazyLock;

/// Lazily compiled canonical credential and URL scrubbing regex catalog.
///
/// Patterns that preserve a surrounding prefix (`auth_header`, `key_value`, `url_userinfo`,
/// `url_query`) expose two capture groups:
/// - capture group 1: the non-secret prefix to keep (e.g. `Bearer `, `https://`, `?api_key=`);
/// - capture group 2: the secret value span itself.
pub struct CredentialPatterns {
    /// PEM private key blocks, including numeric key types (e.g. `PKCS8`, `ED25519`).
    pub pem_key: Regex,
    /// Known provider API key, token, and JWT formats.
    pub credentials: Vec<Regex>,
    /// `Bearer` and `Basic` authorization header tokens (group 1: prefix, group 2: token).
    pub auth_header: Regex,
    /// Key-value secret assignments such as `api_key=...`, `password: ...`, `token=...`
    /// (group 1: key/delimiter/optional scheme, group 2: value).
    pub key_value: Regex,
    /// URL userinfo credentials (`scheme://user:pass@` or `scheme://token@`;
    /// group 1: `scheme://`, group 2: userinfo).
    pub url_userinfo: Regex,
    /// Secret URL query parameters (`?api_key=...`, `&credential=...`, etc.;
    /// group 1: `[?&]param=`, group 2: non-empty value).
    pub url_query: Regex,
}

/// Returns the process-wide compiled [`CredentialPatterns`] catalog.
pub fn patterns() -> &'static CredentialPatterns {
    static PATTERNS: LazyLock<CredentialPatterns> = LazyLock::new(|| {
        CredentialPatterns {
        pem_key: Regex::new(r"(?s)-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----.*?(?:-----END [A-Z0-9 ]*PRIVATE KEY-----|$)")
            .expect("static pem regex"),
        // ASCII word boundaries, and none where a token can be glued to other text or end with `-`: what the message box of
        // the UI warns about (`secretPattern.ts`) has to be masked here. Samples of both: `secret-samples.contract.json`.
        // A Hugging Face token is `hf_` and random letters, often without a digit: a long name glued to `hf_` without `_` or
        // `-` (`hf_AutoModelForTokenClassification`) looks the same, and is masked too rather than let a token through.
        credentials: [
            r"(?:(?-u:\b)|_)sk-[A-Za-z0-9_\-]{16,}",
            r"(?-u:\b)hf_[A-Za-z0-9]{20,}",
            r"gh[pousr]_[A-Za-z0-9]{20,}",
            r"github_pat_[A-Za-z0-9_]{20,}",
            r"(?-u:\b)AKIA[0-9A-Z]{16}(?-u:\b)",
            r"xox[baprs]-[A-Za-z0-9\-]{10,}",
            r"(?-u:\b)AIza[0-9A-Za-z\-_]{35,}",
            r"(?-u:\b)eyJ[A-Za-z0-9_\-]{10,}\.eyJ[A-Za-z0-9_\-]{10,}\.[A-Za-z0-9_\-]{10,}",
        ]
        .into_iter()
        .map(|re| Regex::new(re).expect("static credential regex"))
        .collect(),
        auth_header: Regex::new(r"(?i)((?-u:\b)(?:Bearer|Basic)\s+)([A-Za-z0-9._~+/=\-]{6,})").expect("static auth header regex"),
        key_value: Regex::new(
            r#"(?i)((?:api[_-]?key|token|secret|passw(?:or)?d|authorization|cookie|signature)["']?\s*[:=]\s*["']?(?:(?:bearer|basic)\s+)?)([^\s"',;&]+)"#,
        )
        .expect("static key-value regex"),
        url_userinfo: Regex::new(r"(?i)(\b[a-z][a-z0-9+.\-]*://)([^/\s?#@]+)@").expect("static url userinfo regex"),
        url_query: Regex::new(
            r#"(?i)([?&](?:[a-z0-9_.\-]*(?:key|token|secret|passw(?:or)?d|auth|sig|signature|credential)[a-z0-9_.\-]*)=)([^\s&#"']+)"#,
        )
        .expect("static url query regex"),
    }
    });
    &PATTERNS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pem_matches_numeric_and_truncated_headers() {
        let p = patterns();
        assert!(p.pem_key.is_match("-----BEGIN RSA PRIVATE KEY-----\nMIIE\n-----END RSA PRIVATE KEY-----"));
        assert!(p.pem_key.is_match("-----BEGIN ED25519 PRIVATE KEY-----\nMC4C\n-----END ED25519 PRIVATE KEY-----"));
        assert!(p.pem_key.is_match("-----BEGIN PKCS8 PRIVATE KEY-----"));
    }

    #[test]
    fn credentials_cover_all_canonical_token_formats_without_false_positives() {
        let p = patterns();
        let samples = [
            "sk-ant-api03-abcdefghijklmnopqrstuv",
            concat!("hf", "_abcdefghijklmnopqrstuvwxyz01234567"),
            "ghp_abcdefghijklmnopqrstuvwxyz0123456789",
            "github_pat_11ABCDEFG0abcdefghijklmnop_qrstuvwxyz",
            "AKIAIOSFODNN7EXAMPLE",
            "xoxb-123456789012-abcdefghij",
            "xoxa-123456789012-abcdefghij",
            "xoxp-123456789012-abcdefghij",
            "xoxr-123456789012-abcdefghij",
            "xoxs-123456789012-abcdefghij",
            "AIzaSyD1234567890abcdef1234567890abcdef",
            "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U",
        ];
        for s in samples {
            assert!(p.credentials.iter().any(|re| re.is_match(s)), "expected credential match for {s}");
        }
        // Known limit: nothing tells this name from a token.
        assert!(p.credentials.iter().any(|re| re.is_match("hf_AutoModelForTokenClassification")));
        for ordinary in [
            "@scope/task-runner-mcp-server",
            "--disk-usage-monitor-tool-name",
            "risk-assessment-and-planning-server",
            "sk-short",
            "hf_short",
            "hf_hub_download_to_local_dir",
            "github_pat",
        ] {
            assert!(!p.credentials.iter().any(|re| re.is_match(ordinary)), "unexpected credential match for {ordinary}");
        }
    }

    #[test]
    fn auth_header_and_url_patterns_expose_prefix_and_secret_groups() {
        let p = patterns();

        let cap = p.auth_header.captures("Authorization: Basic dXNlcjpwYXNz").expect("basic auth");
        assert_eq!(&cap[1], "Basic ");
        assert_eq!(&cap[2], "dXNlcjpwYXNz");

        let cap = p.auth_header.captures("Bearer tok_123456").expect("bearer auth");
        assert_eq!(&cap[1], "Bearer ");
        assert_eq!(&cap[2], "tok_123456");

        let cap = p.url_userinfo.captures("https://single-token@host.example/mcp").expect("single-token userinfo");
        assert_eq!(&cap[1], "https://");
        assert_eq!(&cap[2], "single-token");

        let cap = p.url_userinfo.captures("https://user:pass@host.example/mcp").expect("user:pass userinfo");
        assert_eq!(&cap[1], "https://");
        assert_eq!(&cap[2], "user:pass");

        // Emails in query strings or fragments must not be treated as URL userinfo.
        assert!(!p.url_userinfo.is_match("https://host.example/mcp?email=alice@example.com"));
        assert!(!p.url_userinfo.is_match("https://host.example/mcp#alice@example.com"));

        let cap = p.url_query.captures("https://host.example/mcp?my_credential=sec123&ok=1").expect("broad query");
        assert_eq!(&cap[1], "?my_credential=");
        assert_eq!(&cap[2], "sec123");

        // Empty query values do not match.
        assert!(!p.url_query.is_match("https://host.example/mcp?api_key=&token="));
    }
}
