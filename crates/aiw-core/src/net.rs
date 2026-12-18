//! Dependency-free network helpers shared across workspace security boundaries.
//!
//! Centralizes loopback host classification, origin matching, and SSRF IP vetting
//! so every crate enforces identical rules for `localhost`, optional `*.localhost`
//! subdomains, trailing dots, IPv4/IPv6 loopback literals, IPv4-mapped IPv6 addresses,
//! blocked non-public IP ranges, and fail-closed origin checks.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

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
    bare.parse::<IpAddr>().is_ok_and(|ip| is_loopback_ip(&ip))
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

/// Addresses an outbound fetch must never reach: loopback, private ranges, link-local (cloud
/// metadata at 169.254.169.254 included), CGNAT, unique-local IPv6, multicast, reserved and
/// documentation ranges, and the IPv6 forms that embed an IPv4 address.
pub fn is_blocked_ip(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => blocked_v4(*v),
        IpAddr::V6(v) => blocked_v6(v),
    }
}

/// True when `ip` is a loopback address (`127.0.0.0/8`, `::1`, or IPv4-mapped loopback).
pub fn is_loopback_ip(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => v.is_loopback(),
        IpAddr::V6(v) => v.is_loopback() || v.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback()),
    }
}

/// True when `host` is `localhost` or a subdomain of `.localhost` (ignoring brackets and trailing dot).
pub fn is_localhost_name(host: &str) -> bool {
    let name = host.trim_start_matches('[').trim_end_matches(']').trim_end_matches('.');
    name.eq_ignore_ascii_case("localhost")
        || (name.len() > ".localhost".len() && name[name.len() - ".localhost".len()..].eq_ignore_ascii_case(".localhost"))
}

fn blocked_v4(v: Ipv4Addr) -> bool {
    let o = v.octets();
    v.is_loopback() // 127.0.0.0/8
        || v.is_private() // 10/8, 172.16/12, 192.168/16
        || v.is_link_local() // 169.254/16
        || v.is_multicast() // 224/4
        || o[0] == 0 // 0.0.0.0/8 ("this network"; 0.0.0.0 reaches localhost on many systems)
        || (o[0] == 100 && (o[1] & 0xc0) == 64) // 100.64/10 CGNAT
        || (o[0] == 192 && o[1] == 0 && o[2] == 0) // 192.0.0.0/24 IETF protocol assignments
        || (o[0] == 192 && o[1] == 0 && o[2] == 2) // TEST-NET-1
        || (o[0] == 198 && (o[1] & 0xfe) == 18) // 198.18/15 benchmarking
        || (o[0] == 198 && o[1] == 51 && o[2] == 100) // TEST-NET-2
        || (o[0] == 203 && o[1] == 0 && o[2] == 113) // TEST-NET-3
        || o[0] >= 240 // 240/4 reserved and the broadcast address
}

fn blocked_v6(v: &Ipv6Addr) -> bool {
    let s = v.segments();
    let embedded = |hi: u16, lo: u16| Ipv4Addr::new((hi >> 8) as u8, hi as u8, (lo >> 8) as u8, lo as u8);
    // ::/96 (unspecified, loopback, IPv4-compatible) and ::ffff:0:0/96 (IPv4-mapped): an IPv4
    // address in disguise, never a legitimate public target.
    if s[..5] == [0; 5] && (s[5] == 0 || s[5] == 0xffff) {
        return true;
    }
    match s[0] {
        // NAT64: the well-known prefix embeds an IPv4 address, the local-use one is internal.
        0x0064 if s[1] == 0xff9b => s[2] == 1 || blocked_v4(embedded(s[6], s[7])),
        // 100::/64 discard-only.
        0x0100 => s[1] == 0 && s[2] == 0 && s[3] == 0,
        // 6to4 embeds the IPv4 address in bits 16..48.
        0x2002 => blocked_v4(embedded(s[1], s[2])),
        // Teredo (2001::/32) and documentation (2001:db8::/32).
        0x2001 => s[1] == 0 || s[1] == 0x0db8,
        a if (a & 0xfe00) == 0xfc00 => true,                           // fc00::/7 unique local
        a if (a & 0xffc0) == 0xfe80 || (a & 0xffc0) == 0xfec0 => true, // link-local and deprecated site-local
        a if (a & 0xff00) == 0xff00 => true,                           // multicast
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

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

    #[test]
    fn blocks_loopback_private_link_local_cgnat_multicast_and_mapped_v6() {
        for addr in [
            "127.0.0.1",
            "127.255.255.254",
            "0.0.0.0",
            "10.0.0.1",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "224.0.0.1",
            "240.0.0.1",
            "::1",
            "::",
            "::ffff:127.0.0.1",
            "::ffff:169.254.169.254",
            "::ffff:10.0.0.1",
            "fe80::1",
            "fc00::1",
            "fd12::1",
            "ff02::1",
            "64:ff9b::127.0.0.1",
            "2002:7f00:0001::1",
        ] {
            assert!(is_blocked_ip(&ip(addr)), "{addr} must be blocked");
        }
        for addr in ["93.184.216.34", "8.8.8.8", "1.1.1.1", "2606:2800:220:1:248:1893:25c8:1946"] {
            assert!(!is_blocked_ip(&ip(addr)), "{addr} must be allowed");
        }
    }

    #[test]
    fn identifies_loopback_and_localhost() {
        assert!(is_loopback_ip(&ip("127.0.0.1")));
        assert!(is_loopback_ip(&ip("::1")));
        assert!(is_loopback_ip(&ip("::ffff:127.0.0.1")));
        assert!(!is_loopback_ip(&ip("169.254.169.254")));
        assert!(!is_loopback_ip(&ip("10.0.0.1")));

        assert!(is_localhost_name("localhost"));
        assert!(is_localhost_name("LOCALHOST."));
        assert!(is_localhost_name("sub.localhost"));
        assert!(!is_localhost_name("notlocalhost"));
        assert!(!is_localhost_name("example.com"));
    }
}
