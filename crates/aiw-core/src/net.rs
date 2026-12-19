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

#[cfg(feature = "net-http")]
mod http {
    use super::{is_blocked_ip, is_localhost_name, is_loopback_ip};
    use std::future::Future;
    use std::net::{IpAddr, SocketAddr};
    use std::time::{Duration, Instant};

    /// Maximum redirect hops followed by [`follow_redirects_with`]; every hop is vetted again.
    pub const MAX_REDIRECTS: usize = 5;

    /// A URL that passed SSRF vetting, with the resolved socket addresses to pin the connection
    /// to (empty for IP literals and when the policy skips address resolution).
    #[derive(Debug, Clone)]
    pub struct VettedUrl {
        pub url: reqwest::Url,
        pub addrs: Vec<SocketAddr>,
    }

    /// Policy parameters for [`vet_url_with`].
    #[derive(Debug, Clone, Copy, Default)]
    pub struct VetPolicy<'a> {
        pub allow_loopback: bool,
        pub allow_private_network: bool,
        pub allow_domains: &'a [String],
        pub via_proxy: bool,
    }

    /// Typed vetting failure mapped to crate-specific user-facing [`crate::Error`] variants at
    /// each caller boundary.
    #[derive(Debug, thiserror::Error)]
    pub enum VetError {
        #[error("invalid URL scheme")]
        InvalidScheme,
        #[error("URL has no host")]
        MissingHost,
        #[error("domain not allowed: {host}")]
        DomainNotAllowed { host: String },
        #[error("blocked address: {host}")]
        BlockedAddress { host: String },
        #[error("host unverifiable behind HTTP(S) proxy: {host}")]
        UnverifiableBehindProxy { host: String },
        #[error("DNS lookup returned no addresses for {host}")]
        DnsEmpty { host: String },
        #[error("DNS lookup failed for {host}: {source}")]
        DnsFailed { host: String, source: std::io::Error },
    }

    /// Options controlling [`follow_redirects_with`].
    #[derive(Debug, Clone)]
    pub struct RedirectOptions<'a> {
        pub method: reqwest::Method,
        pub user_agent: &'a str,
        pub timeout: Duration,
        pub connect_timeout: Option<Duration>,
        pub max_redirects: usize,
        /// Optional pre-built client reused when a hop needs neither DNS pinning nor per-hop
        /// `no_proxy` (e.g. IP literals). Must be configured with `reqwest::redirect::Policy::none()`.
        pub client: Option<&'a reqwest::Client>,
    }

    /// Typed redirect execution failure mapped to crate-specific [`crate::Error`] variants by callers.
    #[derive(Debug, thiserror::Error)]
    pub enum RedirectError<E = crate::Error> {
        #[error("{0}")]
        Caller(E),
        #[error("request timed out contacting {host}")]
        Timeout { host: String },
        #[error("invalid header name")]
        InvalidHeaderName,
        #[error("invalid header value")]
        InvalidHeaderValue,
        #[error("failed to build HTTP client: {0}")]
        ClientBuild(reqwest::Error),
        #[error("request to {host} failed: {source}")]
        Request { host: String, source: reqwest::Error },
        #[error("invalid redirect target: {0}")]
        InvalidRedirect(String),
        #[error("too many redirects (more than {max}) from {start_host}")]
        TooManyRedirects { max: usize, start_host: String },
    }

    /// Resolve `host:port` with the system resolver under an 8-second timeout.
    pub async fn system_resolve(host: String, port: u16) -> std::io::Result<Vec<IpAddr>> {
        let found = tokio::time::timeout(Duration::from_secs(8), tokio::net::lookup_host((host.as_str(), port)))
            .await
            .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "timeout DNS"))??;
        Ok(found.map(|s| s.ip()).collect())
    }

    /// Is the host of `u` the local machine: `localhost`, `*.localhost` or a loopback address.
    pub fn is_loopback_url(u: &reqwest::Url) -> bool {
        u.host_str().is_some_and(|host| super::is_loopback_host(host, true))
    }

    /// Will an HTTP(S) proxy from the environment carry the request to `u`? Then the proxy resolves
    /// the host name itself and the connection cannot be pinned to the addresses checked here.
    pub fn proxy_applies(u: &reqwest::Url) -> bool {
        proxy_applies_with(u, |k| std::env::var(k).ok())
    }

    /// [`proxy_applies`] with the environment injected: `HTTPS_PROXY` for https, `HTTP_PROXY` for http,
    /// `ALL_PROXY` for both, minus the hosts listed in `NO_PROXY` (`*`, names and their subdomains,
    /// IP addresses, CIDR ranges; an optional `:port` is ignored).
    pub fn proxy_applies_with(u: &reqwest::Url, env: impl Fn(&str) -> Option<String>) -> bool {
        let get = |names: &[&str]| names.iter().find_map(|k| env(k).filter(|v| !v.trim().is_empty()));
        let configured = match u.scheme() {
            "https" => get(&["HTTPS_PROXY", "https_proxy", "ALL_PROXY", "all_proxy"]),
            _ => get(&["HTTP_PROXY", "http_proxy", "ALL_PROXY", "all_proxy"]),
        };
        if configured.is_none() {
            return false;
        }
        let Some(host) = u.host_str() else { return true };
        let host = host.to_lowercase();
        let host = host.trim_start_matches('[').trim_end_matches(']').trim_end_matches('.');
        let host_ip = host.parse::<IpAddr>().ok();
        let no_proxy = get(&["NO_PROXY", "no_proxy"]).unwrap_or_default();
        !no_proxy.split(',').map(|e| e.trim().to_lowercase()).filter(|e| !e.is_empty()).any(|e| no_proxy_entry_matches(&e, host, host_ip))
    }

    fn no_proxy_entry_matches(entry: &str, host: &str, host_ip: Option<IpAddr>) -> bool {
        if entry == "*" {
            return true;
        }
        if let Some((base, bits)) = entry.split_once('/') {
            let (Ok(base), Ok(bits), Some(ip)) = (base.trim_matches(['[', ']']).parse::<IpAddr>(), bits.parse::<u32>(), host_ip) else {
                return false;
            };
            let (a, b, width) = match (base, ip) {
                (IpAddr::V4(a), IpAddr::V4(b)) => (u32::from(a) as u128, u32::from(b) as u128, 32),
                (IpAddr::V6(a), IpAddr::V6(b)) => (u128::from(a), u128::from(b), 128),
                _ => return false,
            };
            if bits > width {
                return false;
            }
            let mask = if bits == 0 { 0 } else { (!0u128 << (128 - bits)) >> (128 - width) };
            return (a & mask) == (b & mask);
        }
        // Drop a trailing `:port` (but not the colons of an IPv6 literal).
        let entry = match entry.rsplit_once(':') {
            Some((h, p)) if !h.contains(':') && p.chars().all(|c| c.is_ascii_digit()) => h,
            _ => entry,
        };
        let entry = entry.trim_matches(['[', ']']);
        if let (Ok(e), Some(ip)) = (entry.parse::<IpAddr>(), host_ip) {
            return e == ip;
        }
        let entry = entry.trim_start_matches("*.").trim_start_matches('.');
        !entry.is_empty() && (host == entry || host.ends_with(&format!(".{entry}")))
    }

    /// Vet `url` against `policy` using `resolve` for DNS lookups, returning the URL together with
    /// the resolved socket addresses to pin the connection to.
    pub async fn vet_url_with<R, F>(url: reqwest::Url, policy: VetPolicy<'_>, resolve: R) -> std::result::Result<VettedUrl, VetError>
    where
        R: Fn(String, u16) -> F,
        F: Future<Output = std::io::Result<Vec<IpAddr>>>,
    {
        if !matches!(url.scheme(), "http" | "https") {
            return Err(VetError::InvalidScheme);
        }
        let host = url.host_str().ok_or(VetError::MissingHost)?.to_ascii_lowercase();
        if !policy.allow_domains.is_empty() && !policy.allow_domains.iter().any(|d| host == *d || host.ends_with(&format!(".{d}"))) {
            return Err(VetError::DomainNotAllowed { host });
        }
        if policy.allow_private_network {
            return Ok(VettedUrl { url, addrs: vec![] });
        }
        let blocked = |ip: &IpAddr| is_blocked_ip(ip) && !(policy.allow_loopback && is_loopback_ip(ip));
        // `host_str` keeps the brackets of an IPv6 literal (`[::1]`), which do not parse as an address.
        let bare = host.trim_start_matches('[').trim_end_matches(']');
        if let Ok(ip) = bare.parse::<IpAddr>() {
            return if blocked(&ip) { Err(VetError::BlockedAddress { host }) } else { Ok(VettedUrl { url, addrs: vec![] }) };
        }
        let name = bare.trim_end_matches('.');
        if is_localhost_name(name) && !policy.allow_loopback {
            return Err(VetError::BlockedAddress { host });
        }
        let port = url.port_or_known_default().unwrap_or(80);
        let ips = match resolve(name.to_string(), port).await {
            Ok(ips) if !ips.is_empty() => ips,
            // Behind a proxy a name we cannot resolve is not verifiable: only an explicit allowlist
            // (checked above: the host matches it) lets it through.
            _ if policy.via_proxy => {
                return if policy.allow_domains.is_empty() {
                    Err(VetError::UnverifiableBehindProxy { host })
                } else {
                    Ok(VettedUrl { url, addrs: vec![] })
                };
            }
            Ok(_) => return Err(VetError::DnsEmpty { host }),
            Err(source) => return Err(VetError::DnsFailed { host, source }),
        };
        // Every resolved address counts: a hostname returning both public and private records is rejected.
        if ips.iter().any(blocked) {
            return Err(VetError::BlockedAddress { host });
        }
        Ok(VettedUrl { url, addrs: ips.into_iter().map(|ip| SocketAddr::new(ip, port)).collect() })
    }

    fn build_hop_client<E>(
        opts: &RedirectOptions<'_>,
        left: Duration,
        pin: Option<(&str, &[SocketAddr])>,
        no_proxy: bool,
    ) -> std::result::Result<reqwest::Client, RedirectError<E>> {
        let mut builder = reqwest::Client::builder().user_agent(opts.user_agent).timeout(left).redirect(reqwest::redirect::Policy::none());
        if let Some(ct) = opts.connect_timeout {
            builder = builder.connect_timeout(ct.min(left));
        }
        if let Some((host, addrs)) = pin {
            builder = builder.resolve_to_addrs(host, addrs);
        }
        if no_proxy {
            builder = builder.no_proxy();
        }
        builder.build().map_err(RedirectError::ClientBuild)
    }

    /// Execute an HTTP request following up to `opts.max_redirects` redirects by hand: every hop
    /// is vetted via `vet`, pinned via `resolve_to_addrs` when DNS-resolved, bounded by the shared
    /// `opts.timeout` deadline, and optionally augmented with a per-hop sensitive header via
    /// `extra_header` (which bypasses environment proxies on loopback hosts).
    pub async fn follow_redirects_with<V, F, H, E>(
        start: &reqwest::Url,
        opts: &RedirectOptions<'_>,
        vet: V,
        extra_header: H,
    ) -> std::result::Result<(reqwest::Response, reqwest::Url), RedirectError<E>>
    where
        V: Fn(reqwest::Url) -> F,
        F: Future<Output = std::result::Result<VettedUrl, E>>,
        H: Fn(&reqwest::Url) -> std::result::Result<Option<(String, String)>, E>,
    {
        let deadline = Instant::now() + opts.timeout;
        let mut current = start.clone();
        for _ in 0..=opts.max_redirects {
            let VettedUrl { url, addrs } = vet(current).await.map_err(RedirectError::Caller)?;
            let hop_host = url.host_str().unwrap_or_default().to_string();
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(RedirectError::Timeout { host: hop_host });
            }
            let header = extra_header(&url).map_err(RedirectError::Caller)?;
            let request_header = if let Some((name, value)) = header {
                let name = reqwest::header::HeaderName::from_bytes(name.as_bytes()).map_err(|_| RedirectError::InvalidHeaderName)?;
                let mut value = reqwest::header::HeaderValue::from_str(&value).map_err(|_| RedirectError::InvalidHeaderValue)?;
                value.set_sensitive(true);
                Some((name, value))
            } else {
                None
            };
            let needs_no_proxy = request_header.is_some() && is_loopback_url(&url);
            let pin = match (url.host_str(), addrs.is_empty()) {
                (Some(host), false) => Some((host, addrs.as_slice())),
                _ => None,
            };
            let mut req = if pin.is_none() && !needs_no_proxy {
                if let Some(client) = opts.client {
                    client.request(opts.method.clone(), url.clone()).timeout(left)
                } else {
                    build_hop_client(opts, left, None, false)?.request(opts.method.clone(), url.clone())
                }
            } else {
                build_hop_client(opts, left, pin, needs_no_proxy)?.request(opts.method.clone(), url.clone())
            };
            if let Some((name, value)) = request_header {
                req = req.header(name, value);
            }
            let res = req.send().await.map_err(|source| RedirectError::Request { host: hop_host, source })?;
            if !res.status().is_redirection() {
                return Ok((res, url));
            }
            let Some(location) = res.headers().get(reqwest::header::LOCATION).and_then(|v| v.to_str().ok()) else {
                // A 3xx without a target (304, 300…) is a final answer.
                return Ok((res, url));
            };
            current = url.join(location).map_err(|e| RedirectError::InvalidRedirect(e.to_string()))?;
        }
        let start_host = start.host_str().unwrap_or_default().to_string();
        Err(RedirectError::TooManyRedirects { max: opts.max_redirects, start_host })
    }
}

#[cfg(feature = "net-http")]
pub use http::{
    follow_redirects_with, is_loopback_url, proxy_applies, proxy_applies_with, system_resolve, vet_url_with, RedirectError,
    RedirectOptions, VetError, VetPolicy, VettedUrl, MAX_REDIRECTS,
};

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

    #[cfg(feature = "net-http")]
    #[test]
    fn proxy_detection_and_loopback_host() {
        let env =
            |pairs: &'static [(&'static str, &'static str)]| move |k: &str| pairs.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string());
        let u = |s: &str| reqwest::Url::parse(s).unwrap();

        assert!(is_loopback_url(&u("http://localhost:8080/")));
        assert!(is_loopback_url(&u("http://sub.localhost/")));
        assert!(is_loopback_url(&u("http://127.0.0.1:7777/")));
        assert!(is_loopback_url(&u("http://[::1]:7777/")));
        assert!(!is_loopback_url(&u("https://example.com/")));
        assert!(!is_loopback_url(&u("http://10.0.0.1/")));

        assert!(!proxy_applies_with(&u("https://a.example/"), env(&[])));
        assert!(proxy_applies_with(&u("https://a.example/"), env(&[("HTTPS_PROXY", "http://p:3128")])));
        assert!(!proxy_applies_with(&u("http://a.example/"), env(&[("HTTPS_PROXY", "http://p:3128")])));
        assert!(proxy_applies_with(&u("http://a.example/"), env(&[("ALL_PROXY", "socks5://p:1080")])));
        assert!(!proxy_applies_with(&u("https://10.1.2.3/"), env(&[("HTTPS_PROXY", "http://p:3128"), ("NO_PROXY", "10.0.0.0/8")])));
        assert!(!proxy_applies_with(&u("https://[fd00::1]/"), env(&[("HTTPS_PROXY", "http://p:3128"), ("NO_PROXY", "fd00::/8")])));
        assert!(!proxy_applies_with(
            &u("https://api.corp.example/"),
            env(&[("HTTPS_PROXY", "http://p:3128"), ("NO_PROXY", "*.corp.example")])
        ));
    }

    #[cfg(feature = "net-http")]
    #[tokio::test]
    async fn vet_url_with_enforces_policy_and_pins_dns() {
        let answer = |ips: Vec<&'static str>| {
            move |_: String, _: u16| {
                let parsed: Vec<IpAddr> = ips.iter().map(|s| s.parse().unwrap()).collect();
                async move { Ok(parsed) }
            }
        };
        let fail = |_: String, _: u16| async { Err::<Vec<IpAddr>, _>(std::io::Error::other("nxdomain")) };
        let u = |s: &str| reqwest::Url::parse(s).unwrap();

        assert!(matches!(vet_url_with(u("file:///etc/passwd"), VetPolicy::default(), fail).await, Err(VetError::InvalidScheme)));
        assert!(matches!(vet_url_with(u("http://127.0.0.1/"), VetPolicy::default(), fail).await, Err(VetError::BlockedAddress { .. })));
        assert!(vet_url_with(u("http://127.0.0.1/"), VetPolicy { allow_loopback: true, ..Default::default() }, fail).await.is_ok());
        assert!(matches!(
            vet_url_with(u("http://10.0.0.1/"), VetPolicy { allow_loopback: true, ..Default::default() }, fail).await,
            Err(VetError::BlockedAddress { .. })
        ));
        assert!(vet_url_with(u("http://10.0.0.1/"), VetPolicy { allow_private_network: true, ..Default::default() }, fail).await.is_ok());
        assert!(matches!(vet_url_with(u("http://sub.localhost/"), VetPolicy::default(), fail).await, Err(VetError::BlockedAddress { .. })));

        let domains = vec!["example.org".to_string()];
        assert!(matches!(
            vet_url_with(u("https://evil.com/"), VetPolicy { allow_domains: &domains, ..Default::default() }, fail).await,
            Err(VetError::DomainNotAllowed { .. })
        ));
        assert!(matches!(
            vet_url_with(u("https://nx.example/"), VetPolicy { via_proxy: true, ..Default::default() }, fail).await,
            Err(VetError::UnverifiableBehindProxy { .. })
        ));
        assert!(vet_url_with(
            u("https://nx.example.org/"),
            VetPolicy { allow_domains: &domains, via_proxy: true, ..Default::default() },
            fail,
        )
        .await
        .unwrap()
        .addrs
        .is_empty());

        let vetted = vet_url_with(u("https://public.example:8443/x"), VetPolicy::default(), answer(vec!["93.184.216.34"])).await.unwrap();
        assert_eq!(vetted.addrs, vec![std::net::SocketAddr::new(ip("93.184.216.34"), 8443)]);
        assert!(matches!(
            vet_url_with(u("https://rebind.example/"), VetPolicy::default(), answer(vec!["93.184.216.34", "10.0.0.1"])).await,
            Err(VetError::BlockedAddress { .. })
        ));
    }
}
