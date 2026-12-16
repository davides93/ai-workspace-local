//! Dependency-free network helpers shared across workspace security boundaries.
//!
//! Centralizes loopback host classification and origin matching so every crate enforces
//! identical rules for `localhost`, optional `*.localhost` subdomains, trailing dots,
//! IPv4/IPv6 loopback literals, IPv4-mapped IPv6 addresses, and fail-closed origin checks.

use std::net::IpAddr;

/// Returns `true` when `host` identifies the local machine (`localhost`, optional `*.localhost`,
/// `127.0.0.0/8`, `::1`, or an IPv4-mapped IPv6 loopback such as `[::ffff:127.0.0.1]`).
///
/// Trims ASCII whitespace, strips matching outer `[` and `]` brackets, trims trailing dots,
/// and compares hostnames case-insensitively (ASCII).
pub fn is_loopback_host(host: &str, allow_localhost_subdomains: bool) -> bool {
    let trimmed = host.trim_ascii();
    let unbracketed = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')).unwrap_or(trimmed);
    let bare = unbracketed.trim_end_matches('.').to_ascii_lowercase();
    if bare.is_empty() {
        return false;
    }
    if bare == "localhost" {
        return true;
    }
    if allow_localhost_subdomains && bare.strip_suffix(".localhost").is_some_and(|sub| !sub.is_empty() && !sub.ends_with('.')) {
        return true;
    }
    bare.parse::<IpAddr>().is_ok_and(|ip| match ip {
        IpAddr::V4(v4) => v4.is_loopback(),
        IpAddr::V6(v6) => v6.is_loopback() || v6.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback()),
    })
}

/// Returns `true` when two `(scheme, host, port)` tuples represent the same origin.
///
/// Fails closed (`false`) when either side lacks a non-empty scheme, a non-empty host, or a port.
/// Compares schemes and hosts ASCII case-insensitively and compares port numbers exactly.
pub fn same_origin_parts(a: (&str, Option<&str>, Option<u16>), b: (&str, Option<&str>, Option<u16>)) -> bool {
    let (a_scheme, Some(a_host), Some(a_port)) = a else {
        return false;
    };
    let (b_scheme, Some(b_host), Some(b_port)) = b else {
        return false;
    };
    if a_scheme.is_empty() || b_scheme.is_empty() || a_host.is_empty() || b_host.is_empty() {
        return false;
    }
    a_scheme.eq_ignore_ascii_case(b_scheme) && a_host.eq_ignore_ascii_case(b_host) && a_port == b_port
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loopback_host_names_and_policy_flag() {
        assert!(is_loopback_host("localhost", false));
        assert!(is_loopback_host("localhost", true));
        assert!(is_loopback_host("LOCALHOST", false));
        assert!(is_loopback_host("  localhost  ", false));
        assert!(is_loopback_host("localhost.", false));
        assert!(is_loopback_host("localhost...", true));

        assert!(!is_loopback_host("sub.localhost", false));
        assert!(is_loopback_host("sub.localhost", true));
        assert!(is_loopback_host("a.b.localhost", true));
        assert!(is_loopback_host("SUB.LOCALHOST.", true));
        assert!(!is_loopback_host("SUB.LOCALHOST.", false));

        assert!(!is_loopback_host(".localhost", true));
        assert!(!is_loopback_host(".localhost", false));
        assert!(!is_loopback_host("..localhost", true));
    }

    #[test]
    fn loopback_host_ip_literals() {
        assert!(is_loopback_host("127.0.0.1", false));
        assert!(is_loopback_host("127.0.1.1", false));
        assert!(is_loopback_host("127.255.255.254", true));
        assert!(is_loopback_host("::1", false));
        assert!(is_loopback_host("[::1]", false));
        assert!(is_loopback_host(" [::1] ", true));
        assert!(is_loopback_host("[::ffff:127.0.0.1]", false));
        assert!(is_loopback_host("[::ffff:127.0.0.1]", true));
        assert!(is_loopback_host("::ffff:127.0.0.1", false));
        assert!(is_loopback_host("[::FFFF:7F00:1]", false));
    }

    #[test]
    fn loopback_host_rejects_non_loopback_and_malformed() {
        for allow_sub in [false, true] {
            assert!(!is_loopback_host("", allow_sub));
            assert!(!is_loopback_host("   ", allow_sub));
            assert!(!is_loopback_host(".", allow_sub));
            assert!(!is_loopback_host("example.com", allow_sub));
            assert!(!is_loopback_host("evil-localhost", allow_sub));
            assert!(!is_loopback_host("localhost.evil.com", allow_sub));
            assert!(!is_loopback_host("192.168.1.1", allow_sub));
            assert!(!is_loopback_host("10.0.0.1", allow_sub));
            assert!(!is_loopback_host("0.0.0.0", allow_sub));
            assert!(!is_loopback_host("[::]", allow_sub));
            assert!(!is_loopback_host("[::ffff:192.168.1.1]", allow_sub));
            assert!(!is_loopback_host("[::1", allow_sub));
            assert!(!is_loopback_host("::1]", allow_sub));
        }
    }

    #[test]
    fn same_origin_parts_matching_and_fail_closed() {
        assert!(same_origin_parts(("https", Some("example.com"), Some(443)), ("HTTPS", Some("EXAMPLE.COM"), Some(443))));
        assert!(same_origin_parts(("http", Some("127.0.0.1"), Some(8080)), ("http", Some("127.0.0.1"), Some(8080))));

        assert!(!same_origin_parts(("http", Some("example.com"), Some(80)), ("https", Some("example.com"), Some(80))));
        assert!(!same_origin_parts(("https", Some("a.example.com"), Some(443)), ("https", Some("b.example.com"), Some(443))));
        assert!(!same_origin_parts(("http", Some("127.0.0.1"), Some(8080)), ("http", Some("127.0.0.1"), Some(8081))));

        // Fail closed on missing or empty host, missing port, or empty scheme.
        assert!(!same_origin_parts(("file", None, None), ("file", None, None)));
        assert!(!same_origin_parts(("https", None, Some(443)), ("https", None, Some(443))));
        assert!(!same_origin_parts(("https", Some(""), Some(443)), ("https", Some(""), Some(443))));
        assert!(!same_origin_parts(("custom", Some("example.com"), None), ("custom", Some("example.com"), None)));
        assert!(!same_origin_parts(("https", Some("example.com"), Some(443)), ("https", Some("example.com"), None)));
        assert!(!same_origin_parts(("", Some("example.com"), Some(443)), ("", Some("example.com"), Some(443))));
    }
}
