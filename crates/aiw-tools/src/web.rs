use crate::{arg_str, Risk, Tool, ToolContext, ToolOutput};
use aiw_core::{Error, Result};
use async_trait::async_trait;
use regex::Regex;
use serde_json::{json, Value};
use std::future::Future;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct WebFetchTool;

/// Redirects followed by `web_fetch`; each hop is vetted again.
const MAX_REDIRECTS: usize = 5;
/// Time budget of one fetch, redirects included.
const FETCH_TIMEOUT: Duration = Duration::from_secs(25);

/// A URL that passed the network policy, with the addresses its host resolved to. The caller
/// connects to exactly these addresses, so the DNS answer that was checked is the one used (no
/// second lookup for an attacker to rebind). Empty for IP literals and when the policy does not
/// look at addresses.
#[derive(Debug, Clone)]
pub struct Vetted {
    pub url: reqwest::Url,
    pub addrs: Vec<SocketAddr>,
}

/// Rejects non-HTTP schemes, private/loopback targets (unless allowed) and hosts outside the allowlist.
pub async fn check_url(url: &str, ctx: &ToolContext) -> Result<reqwest::Url> {
    Ok(vet_url(url, ctx).await?.url)
}

/// [`check_url`] plus the vetted addresses, resolving names with the system resolver.
pub async fn vet_url(url: &str, ctx: &ToolContext) -> Result<Vetted> {
    let via_proxy = reqwest::Url::parse(url).is_ok_and(|u| proxy_applies(&u));
    vet_url_with(url, ctx, system_resolve, via_proxy).await
}

pub(crate) async fn system_resolve(host: String, port: u16) -> std::io::Result<Vec<IpAddr>> {
    let found = tokio::time::timeout(Duration::from_secs(8), tokio::net::lookup_host((host.as_str(), port)))
        .await
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "timeout DNS"))??;
    Ok(found.map(|s| s.ip()).collect())
}

/// Will an HTTP(S) proxy from the environment carry the request to `u`? Then the proxy resolves
/// the host name itself and the connection cannot be pinned to the addresses checked here.
pub(crate) fn proxy_applies(u: &reqwest::Url) -> bool {
    proxy_applies_with(u, |k| std::env::var(k).ok())
}

/// [`proxy_applies`] with the environment injected: `HTTPS_PROXY` for https, `HTTP_PROXY` for http,
/// `ALL_PROXY` for both, minus the hosts listed in `NO_PROXY` (`*`, names and their subdomains,
/// IP addresses, CIDR ranges; an optional `:port` is ignored).
pub(crate) fn proxy_applies_with(u: &reqwest::Url, env: impl Fn(&str) -> Option<String>) -> bool {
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

/// `via_proxy`: a proxy will resolve the host name, so the connection cannot be pinned to the
/// addresses checked here. A name that does not resolve locally then only goes through when the
/// operator vouched for it with `network.allow_domains`.
pub(crate) async fn vet_url_with<R, F>(url: &str, ctx: &ToolContext, resolve: R, via_proxy: bool) -> Result<Vetted>
where
    R: Fn(String, u16) -> F,
    F: Future<Output = std::io::Result<Vec<IpAddr>>>,
{
    let u = reqwest::Url::parse(url).map_err(|e| Error::Invalid(format!("URL non valido: {e}")))?;
    if !matches!(u.scheme(), "http" | "https") {
        return Err(Error::Denied("solo URL http/https".into()));
    }
    let host = u.host_str().ok_or_else(|| Error::Invalid("URL senza host".into()))?.to_lowercase();
    if !ctx.allow_domains.is_empty() && !ctx.allow_domains.iter().any(|d| host == *d || host.ends_with(&format!(".{d}"))) {
        return Err(Error::Denied(format!("{host} non è tra i domini consentiti")));
    }
    if ctx.allow_private_network {
        return Ok(Vetted { url: u, addrs: vec![] });
    }
    let local = || Error::Denied(format!("{host} è un indirizzo locale o privato: abilita la rete locale per questo agente"));
    // `host_str` keeps the brackets of an IPv6 literal (`[::1]`), which do not parse as an address.
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = bare.parse::<IpAddr>() {
        return if is_blocked_ip(&ip) { Err(local()) } else { Ok(Vetted { url: u, addrs: vec![] }) };
    }
    let name = bare.trim_end_matches('.');
    if name == "localhost" || name.ends_with(".localhost") {
        return Err(local());
    }
    let port = u.port_or_known_default().unwrap_or(80);
    let ips = match resolve(name.to_string(), port).await {
        Ok(ips) if !ips.is_empty() => ips,
        // Behind a proxy a name we cannot resolve is not verifiable: only an explicit allowlist
        // (checked above: the host matches it) lets it through.
        _ if via_proxy => {
            return if ctx.allow_domains.is_empty() {
                Err(Error::Denied(format!(
                    "{host} non è verificabile: è attivo un proxy HTTP(S), che risolve i nomi da sé, e il nome non si risolve in locale. \
                     Per consentirlo aggiungi il dominio a network.allow_domains oppure escludilo dal proxy con NO_PROXY"
                )))
            } else {
                Ok(Vetted { url: u, addrs: vec![] })
            };
        }
        Ok(_) => return Err(Error::Runtime(format!("impossibile risolvere {host}"))),
        Err(e) => return Err(Error::Runtime(format!("impossibile risolvere {host}: {e}"))),
    };
    // Every address counts: a name with one public and one private record is refused.
    if ips.iter().any(is_blocked_ip) {
        return Err(local());
    }
    Ok(Vetted { url: u, addrs: ips.into_iter().map(|ip| SocketAddr::new(ip, port)).collect() })
}

/// Addresses a model-driven fetch must never reach: loopback, private ranges, link-local (cloud
/// metadata at 169.254.169.254 included), CGNAT, unique-local IPv6, multicast, reserved and
/// documentation ranges, and the IPv6 forms that embed an IPv4 address.
pub fn is_blocked_ip(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => blocked_v4(*v),
        IpAddr::V6(v) => blocked_v6(v),
    }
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

/// GET `start` following redirects by hand (at most [`MAX_REDIRECTS`]): every hop goes through
/// `vet` again, so a public page cannot bounce the request to `http://127.0.0.1:…` or to the cloud
/// metadata address, and the connection goes to the addresses `vet` checked. Returns the final
/// response and its URL.
async fn fetch_following<V, F>(start: &str, vet: V) -> Result<(reqwest::Response, reqwest::Url)>
where
    V: Fn(String) -> F,
    F: Future<Output = Result<Vetted>>,
{
    fetch_following_with(start, vet, |_| Ok(None)).await
}

/// [`fetch_following`] with a header chosen for each hop: `extra` is asked about every URL the request goes to, redirects
/// included, and an `Err` stops the fetch before that request is sent. A credential is asked again at every hop, so a redirect
/// to a host it is not meant for never carries it. A request that carries a header on a loopback address does not go through
/// a proxy from the environment.
async fn fetch_following_with<V, F, H>(start: &str, vet: V, extra: H) -> Result<(reqwest::Response, reqwest::Url)>
where
    V: Fn(String) -> F,
    F: Future<Output = Result<Vetted>>,
    H: Fn(&reqwest::Url) -> Result<Option<(String, String)>>,
{
    let deadline = Instant::now() + FETCH_TIMEOUT;
    let mut next = start.to_string();
    for _ in 0..=MAX_REDIRECTS {
        let Vetted { url, addrs } = vet(next).await?;
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(Error::Runtime("timeout della richiesta".into()));
        }
        let header = extra(&url)?;
        let mut builder = reqwest::Client::builder()
            .timeout(left)
            .redirect(reqwest::redirect::Policy::none())
            .user_agent("Mozilla/5.0 (compatible; AIWorkspaceLocal/0.1; +https://github.com/davides93/ai-workspace-local)");
        if let (Some(host), false) = (url.host_str(), addrs.is_empty()) {
            builder = builder.resolve_to_addrs(host, &addrs);
        }
        let mut request = None;
        if let Some((name, value)) = header {
            let name =
                reqwest::header::HeaderName::from_bytes(name.as_bytes()).map_err(|_| Error::Invalid("intestazione non valida".into()))?;
            let mut value =
                reqwest::header::HeaderValue::from_str(&value).map_err(|_| Error::Invalid("valore dell'intestazione non valido".into()))?;
            value.set_sensitive(true);
            if is_loopback_host(&url) {
                builder = builder.no_proxy();
            }
            request = Some((name, value));
        }
        let mut get = builder.build().map_err(Error::other)?.get(url.clone());
        if let Some((name, value)) = request {
            get = get.header(name, value);
        }
        let res = get.send().await.map_err(|e| Error::Runtime(e.to_string()))?;
        if !res.status().is_redirection() {
            return Ok((res, url));
        }
        let Some(location) = res.headers().get(reqwest::header::LOCATION).and_then(|v| v.to_str().ok()) else {
            // A 3xx without a target (304, 300…) is a final answer.
            return Ok((res, url));
        };
        next = url.join(location).map_err(|e| Error::Invalid(format!("reindirizzamento non valido: {e}")))?.to_string();
    }
    Err(Error::Runtime(format!("troppi reindirizzamenti (più di {MAX_REDIRECTS})")))
}

static HTML_TITLE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)<title[^>]*>(.*?)</title>").unwrap());
static HTML_STRIP_BLOCK_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)<(script|style|noscript|svg|head)[^>]*>.*?</(script|style|noscript|svg|head)>").unwrap());
static HTML_LINK_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?is)<a\s[^>]*href="(https?://[^"]+)"[^>]*>(.*?)</a>"#).unwrap());
static HTML_NEWLINE_TAG_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)<(br|/p|/div|/li|/h[1-6]|/tr|/section|/article|/header|/footer)[^>]*>").unwrap());
static HTML_LI_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<li[^>]*>").unwrap());
static HTML_TAG_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<[^>]+>").unwrap());

/// Very small HTML → text conversion: drops scripts/styles, keeps block structure and link targets.
pub fn html_to_text(html: &str) -> (Option<String>, String) {
    let title = HTML_TITLE_RE.captures(html).map(|c| decode(c[1].trim()));
    let mut s = HTML_STRIP_BLOCK_RE.replace_all(html, " ").to_string();
    s = HTML_LINK_RE.replace_all(&s, "$2 ($1)").to_string();
    s = HTML_NEWLINE_TAG_RE.replace_all(&s, "\n").to_string();
    s = HTML_LI_RE.replace_all(&s, "\n• ").to_string();
    s = HTML_TAG_RE.replace_all(&s, " ").to_string();
    s = decode(&s);
    let lines: Vec<String> = s.lines().map(|l| l.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|l| !l.is_empty()).collect();
    (title, lines.join("\n"))
}

fn decode(s: &str) -> String {
    s.replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
}

#[async_trait]
impl Tool for WebFetchTool {
    fn name(&self) -> &str {
        "web_fetch"
    }
    fn description(&self) -> &str {
        "Scarica una pagina web pubblica e la restituisce come testo (titolo, contenuto, link)."
    }
    fn parameters(&self) -> Value {
        json!({"type":"object","properties":{"url":{"type":"string"},"max_chars":{"type":"integer","description":"Default 20000"}},"required":["url"]})
    }
    fn risk(&self) -> Risk {
        Risk::Network
    }
    async fn call(&self, args: Value, ctx: &ToolContext) -> Result<ToolOutput> {
        let start = arg_str(&args, "url")?;
        let max = args.get("max_chars").and_then(|v| v.as_u64()).unwrap_or(20_000).clamp(500, 200_000) as usize;
        let (res, url) = tokio::select! {
            r = fetch_following(start, |u| async move { vet_url(&u, ctx).await }) => r?,
            _ = ctx.cancel.cancelled() => return Err(Error::Cancelled),
        };
        render_response(res, url, max, &[]).await
    }
}

/// The answer of a fetch as the tool shows it: URL, status, title, then the text of the page.
/// `secrets` are stripped from the whole answer **before** it is cut to `max` characters: the model chooses `max`, and a cut that fell
/// inside a value would otherwise show its first characters (and, call after call, all of them).
async fn render_response(res: reqwest::Response, url: reqwest::Url, max: usize, secrets: &[String]) -> Result<ToolOutput> {
    let status = res.status();
    let ctype = res.headers().get(reqwest::header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    let (body, cut) = read_capped(res, MAX_BODY_BYTES).await?;
    let body = redact_secrets(&body, secrets);
    let (title, text) = if ctype.contains("html") || body.trim_start().starts_with('<') { html_to_text(&body) } else { (None, body) };
    let (title, text) = (title.map(|t| redact_secrets(&t, secrets)), redact_secrets(&text, secrets));
    let mut out = format!("URL: {url}\nStato: {status}\n");
    if let Some(t) = title {
        out.push_str(&format!("Titolo: {t}\n"));
    }
    out.push('\n');
    let truncated = text.chars().count() > max;
    out.push_str(&text.chars().take(max).collect::<String>());
    // The body was read only up to a limit: a value cut in two by it leaves its beginning at the end of the text.
    out = strip_partial_tail(&out, secrets);
    if truncated {
        out.push_str("\n… [troncato]");
    }
    if cut {
        out.push_str(&format!("\n[risposta oltre {} MB: letta solo la parte iniziale]", MAX_BODY_BYTES >> 20));
    }
    Ok(if status.is_success() { ToolOutput::text(out) } else { ToolOutput::error(out) })
}

/// Is the host of `u` the local machine: `localhost`, `*.localhost` or a loopback address.
pub fn is_loopback_host(u: &reqwest::Url) -> bool {
    let Some(host) = u.host_str() else { return false };
    let host = host.to_ascii_lowercase();
    let bare = host.trim_start_matches('[').trim_end_matches(']').trim_end_matches('.');
    bare == "localhost" || bare.ends_with(".localhost") || bare.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// What replaces a credential in what a server sends back.
const REDACTED: &str = "[credenziale]";

/// The forms a server may give a value back in when it echoes a request: as it is, percent-encoded (upper and lower case), escaped
/// for JSON (`\/`, `\"`, `\\`) and for HTML. Not base64 or a value cut in pieces: that is for the person to weigh when giving a host a
/// credential. Longest first, so a form that contains another is replaced whole.
fn secret_forms(secret: &str) -> Vec<String> {
    let percent = |upper: bool| -> String {
        secret
            .bytes()
            .map(|b| {
                if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                    (b as char).to_string()
                } else if upper {
                    format!("%{b:02X}")
                } else {
                    format!("%{b:02x}")
                }
            })
            .collect()
    };
    let json = serde_json::to_string(secret).map(|q| q.trim_matches('"').to_string()).unwrap_or_default();
    let mut forms = vec![
        secret.to_string(),
        percent(true),
        percent(false),
        json.clone(),
        json.replace('/', "\\/"),
        secret.replace('/', "\\/"),
        secret.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;"),
    ];
    forms.retain(|f| f.len() >= 8);
    forms.sort_by_key(|f| std::cmp::Reverse(f.len()));
    forms.dedup();
    forms
}

/// `text` without the secrets, in each of the forms of [`secret_forms`].
fn redact_secrets(text: &str, secrets: &[String]) -> String {
    let mut out = text.to_string();
    for s in secrets.iter().filter(|s| s.len() >= 8) {
        for form in secret_forms(s) {
            out = out.replace(&form, REDACTED);
        }
    }
    out
}

/// `text` without a beginning of a secret left at its very end (at least four characters of it): what a cut in the middle of a
/// value leaves.
fn strip_partial_tail(text: &str, secrets: &[String]) -> String {
    let mut out = text.to_string();
    for s in secrets.iter().filter(|s| s.len() >= 8) {
        for form in secret_forms(s) {
            for k in (4..form.len()).rev() {
                if form.is_char_boundary(k) && out.ends_with(&form[..k]) {
                    out.truncate(out.len() - k);
                    break;
                }
            }
        }
    }
    out
}

/// `web_fetch_auth`: `web_fetch` with a credential of the agent. The model says which one by name; the engine, through the
/// [`crate::CredentialBroker`] of the run, adds the header and only to the hosts the credential was given for, over https.
/// The value never goes through the model: not in the arguments, and a server that echoes it back gets it stripped from the
/// answer. It needs an explicit grant (`*` does not cover it).
#[derive(Default)]
pub struct WebFetchAuthTool;

/// Name of [`WebFetchAuthTool`].
pub const WEB_FETCH_AUTH: &str = "web_fetch_auth";

#[async_trait]
impl Tool for WebFetchAuthTool {
    fn name(&self) -> &str {
        WEB_FETCH_AUTH
    }
    fn description(&self) -> &str {
        "Scarica una pagina o una risorsa web con una credenziale di questo agente (un token, una chiave) e la restituisce come testo. \
         Dici solo il nome della credenziale (`credential`, tra quelle elencate nell'ambiente): la aggiunge l'app, tu non ne vedi mai il valore, \
         e parte solo verso gli host per cui l'utente l'ha data, solo in https. Per una pagina pubblica usa web_fetch."
    }
    fn parameters(&self) -> Value {
        json!({"type":"object","properties":{
            "url":{"type":"string"},
            "credential":{"type":"string","description":"Nome della credenziale dell'agente"},
            "max_chars":{"type":"integer","description":"Default 20000"}
        },"required":["url","credential"]})
    }
    fn risk(&self) -> Risk {
        Risk::Network
    }
    fn explicit_grant(&self) -> bool {
        true
    }
    async fn call(&self, args: Value, ctx: &ToolContext) -> Result<ToolOutput> {
        let Some(broker) = ctx.credentials.clone() else {
            return Err(Error::Denied("questo agente non ha credenziali utilizzabili in questo run".into()));
        };
        let start = arg_str(&args, "url")?;
        let name = arg_str(&args, "credential")?.trim().to_string();
        let max = args.get("max_chars").and_then(|v| v.as_u64()).unwrap_or(20_000).clamp(500, 200_000) as usize;
        let secrets = std::sync::Mutex::new(Vec::<String>::new());
        let insecure_ok = ctx.allow_private_network;
        let header = |u: &reqwest::Url| -> Result<Option<(String, String)>> {
            let used = broker.authorize(&name, u, insecure_ok)?;
            secrets.lock().unwrap().push(used.secret.clone());
            Ok(Some((used.header.clone(), used.value.clone())))
        };
        let fetched = tokio::select! {
            r = fetch_following_with(start, |u| async move { vet_url(&u, ctx).await }, header) => r,
            _ = ctx.cancel.cancelled() => return Err(Error::Cancelled),
        };
        let (res, url) = fetched?;
        let secrets = secrets.lock().unwrap().clone();
        let mut out = render_response(res, url, max, &secrets).await?;
        // The same again on what was put together (the URL line), and the answer is never longer than it was.
        out.content = redact_secrets(&out.content, &secrets);
        Ok(out)
    }
}

/// Upper bound for a fetched body: a page that streams forever (or a multi-GB file behind an
/// innocent URL) must not exhaust the memory of the app.
const MAX_BODY_BYTES: usize = 5 << 20;

/// Reads at most `cap` bytes of the body; the flag says whether the rest was dropped.
pub(crate) async fn read_capped(mut res: reqwest::Response, cap: usize) -> Result<(String, bool)> {
    let mut buf: Vec<u8> = Vec::new();
    let mut cut = false;
    while let Some(chunk) = res.chunk().await.map_err(|e| Error::Runtime(e.to_string()))? {
        let room = cap - buf.len();
        if chunk.len() >= room {
            buf.extend_from_slice(&chunk[..room]);
            cut = chunk.len() > room || res.chunk().await.ok().flatten().is_some();
            break;
        }
        buf.extend_from_slice(&chunk);
    }
    Ok((String::from_utf8_lossy(&buf).into_owned(), cut))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    #[tokio::test]
    async fn bodies_are_capped() {
        let (port, _) = serve(|path| if path == "/big" { ok(&"a".repeat(3000)) } else { ok("piccolo") }).await;
        let get = |p: &str| reqwest::get(format!("http://127.0.0.1:{port}{p}"));
        let (body, cut) = read_capped(get("/big").await.unwrap(), 1000).await.unwrap();
        assert_eq!((body.len(), cut), (1000, true));
        let (body, cut) = read_capped(get("/small").await.unwrap(), 1000).await.unwrap();
        assert_eq!((body.as_str(), cut), ("piccolo", false));
    }

    #[test]
    fn converts_html_to_readable_text() {
        let (t, body) = html_to_text("<html><head><title>Orari &amp; servizi</title><style>x{}</style></head><body><h1>Anagrafe</h1><p>Lun-Ven 9-12</p><ul><li>Uno</li><li>Due</li></ul><a href=\"https://x.it/a\">Dettagli</a><script>alert(1)</script></body></html>");
        assert_eq!(t.as_deref(), Some("Orari & servizi"));
        assert!(body.contains("Anagrafe") && body.contains("Lun-Ven 9-12") && body.contains("• Uno"));
        assert!(body.contains("Dettagli (https://x.it/a)"));
        assert!(!body.contains("alert"));
    }

    #[tokio::test]
    async fn blocks_private_and_non_http_targets() {
        let ctx = ToolContext::new("r", std::env::temp_dir());
        assert!(check_url("http://127.0.0.1:7777/api", &ctx).await.is_err());
        assert!(check_url("http://192.168.1.10/", &ctx).await.is_err());
        assert!(check_url("file:///etc/passwd", &ctx).await.is_err());
        let mut lan = ctx.clone();
        lan.allow_private_network = true;
        assert!(check_url("http://192.168.1.10/", &lan).await.is_ok());
        let mut allow = ctx.clone();
        allow.allow_domains = vec!["example.org".into()];
        assert!(check_url("https://evil.com/", &allow).await.is_err());
    }

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn blocked_addresses() {
        for a in [
            // IPv4
            "0.0.0.0",
            "0.1.2.3",
            "127.0.0.1",
            "127.255.255.254",
            "10.0.0.1",
            "172.16.0.1",
            "172.31.255.255",
            "192.168.1.1",
            "169.254.169.254", // cloud metadata
            "169.254.0.1",
            "100.64.0.1", // CGNAT
            "100.100.100.200",
            "100.127.255.255",
            "192.0.0.192",
            "192.0.2.1",
            "198.18.0.1",
            "198.19.255.255",
            "198.51.100.7",
            "203.0.113.9",
            "224.0.0.251",
            "240.0.0.1",
            "255.255.255.255",
            // IPv6
            "::",
            "::1",
            "::ffff:127.0.0.1", // IPv4-mapped
            "::ffff:8.8.8.8",   // mapped even when the IPv4 side is public
            "::127.0.0.1",      // IPv4-compatible
            "::8.8.8.8",
            "fc00::1", // unique local
            "fd12:3456:789a::1",
            "fe80::1", // link-local
            "febf::1",
            "fec0::1",
            "ff02::1",            // multicast
            "64:ff9b::7f00:1",    // NAT64 of 127.0.0.1
            "64:ff9b::a9fe:a9fe", // NAT64 of 169.254.169.254
            "64:ff9b:1::1",
            "2002:7f00:1::1",   // 6to4 of 127.0.0.1
            "2002:c0a8:101::1", // 6to4 of 192.168.1.1
            "2001::1",          // Teredo
            "2001:db8::1",
            "100::1",
        ] {
            assert!(is_blocked_ip(&ip(a)), "{a} must be blocked");
        }
        for a in [
            "8.8.8.8",
            "1.1.1.1",
            "93.184.216.34",
            "172.15.255.255",
            "172.32.0.1",
            "100.63.255.255",
            "100.128.0.1",
            "198.17.0.1",
            "198.20.0.1",
            "223.255.255.255",
            "2606:4700:4700::1111",
            "2a00:1450:4001:81b::200e",
            "64:ff9b::808:808", // NAT64 of 8.8.8.8
            "2002:808:808::1",  // 6to4 of 8.8.8.8
        ] {
            assert!(!is_blocked_ip(&ip(a)), "{a} must be allowed");
        }
    }

    #[tokio::test]
    async fn parses_bracketed_ipv6_literals() {
        let ctx = ToolContext::new("r", std::env::temp_dir());
        for u in [
            "http://[::1]:7777/api/kill",
            "http://[::1]/",
            "http://[::ffff:127.0.0.1]:7777/",
            "http://[::ffff:7f00:1]/",
            "http://[fe80::1]/",
            "http://[fd00::1234]:8080/",
            "http://[64:ff9b::7f00:1]/",
            "http://[::]/",
            // Other spellings of the same loopback address are normalised by the URL parser.
            "http://2130706433/",
            "http://0x7f.0.0.1/",
            "http://0177.0.0.1/",
            "http://127.1/",
            "http://0.0.0.0:7777/",
            "http://169.254.169.254/latest/meta-data/",
            "http://100.64.0.1/",
        ] {
            let e = check_url(u, &ctx).await.expect_err(u);
            assert!(matches!(e, Error::Denied(_)), "{u}: {e}");
        }
        assert!(check_url("http://[2606:4700:4700::1111]/", &ctx).await.is_ok());
        assert!(check_url("http://8.8.8.8/", &ctx).await.is_ok());
        let mut lan = ctx.clone();
        lan.allow_private_network = true;
        assert!(check_url("http://[::1]:7777/", &lan).await.is_ok());
    }

    #[tokio::test]
    async fn localhost_names_are_blocked_without_a_lookup() {
        let ctx = ToolContext::new("r", std::env::temp_dir());
        let never = |_: String, _: u16| async {
            if true {
                panic!("no lookup for localhost names");
            }
            Ok::<Vec<IpAddr>, std::io::Error>(vec![])
        };
        for u in ["http://localhost/", "http://LOCALHOST:7777/", "http://localhost./", "http://api.localhost/", "http://a.b.localhost:1/"] {
            assert!(matches!(vet_url_with(u, &ctx, never, false).await, Err(Error::Denied(_))), "{u}");
        }
    }

    #[tokio::test]
    async fn every_resolved_address_is_checked_and_pinned() {
        let ctx = ToolContext::new("r", std::env::temp_dir());
        let answer = |ips: Vec<&'static str>| {
            move |_: String, _: u16| {
                let ips = ips.clone();
                async move { Ok(ips.into_iter().map(ip).collect::<Vec<_>>()) }
            }
        };
        // A name that resolves to a loopback or private address is refused...
        for ips in [vec!["127.0.0.1"], vec!["192.168.1.9"], vec!["::1"], vec!["169.254.169.254"], vec!["::ffff:10.0.0.1"]] {
            let r = vet_url_with("https://rebind.example/", &ctx, answer(ips.clone()), false).await;
            assert!(matches!(r, Err(Error::Denied(_))), "{ips:?}: {r:?}");
            // A proxy does not change that: the answer we did get is still checked.
            let r = vet_url_with("https://rebind.example/", &ctx, answer(ips.clone()), true).await;
            assert!(matches!(r, Err(Error::Denied(_))), "{ips:?} via proxy: {r:?}");
        }
        // ...also when only one of its records is (a public record next to a private one).
        let r = vet_url_with("https://rebind.example/", &ctx, answer(vec!["93.184.216.34", "10.0.0.5"]), false).await;
        assert!(matches!(r, Err(Error::Denied(_))), "{r:?}");
        let r = vet_url_with("https://rebind.example/", &ctx, answer(vec!["10.0.0.5", "93.184.216.34"]), false).await;
        assert!(matches!(r, Err(Error::Denied(_))), "{r:?}");
        // A public name comes back with the addresses to connect to, on the URL's port.
        let public = answer(vec!["93.184.216.34", "2606:2800:220:1::1"]);
        let ok = vet_url_with("https://public.example:8443/x", &ctx, public, false).await.unwrap();
        assert_eq!(ok.addrs, vec![SocketAddr::new(ip("93.184.216.34"), 8443), SocketAddr::new(ip("2606:2800:220:1::1"), 8443)]);
        let http = vet_url_with("http://public.example/", &ctx, answer(vec!["93.184.216.34"]), false).await.unwrap();
        assert_eq!(http.addrs[0].port(), 80);
        // Allowing the private network skips the lookup altogether.
        let mut lan = ctx.clone();
        lan.allow_private_network = true;
        assert!(vet_url_with("http://nas.example/", &lan, answer(vec!["10.0.0.5"]), false).await.unwrap().addrs.is_empty());
    }

    #[tokio::test]
    async fn dns_failure_is_not_a_pass() {
        let ctx = ToolContext::new("r", std::env::temp_dir());
        let fail = |_: String, _: u16| async { Err::<Vec<IpAddr>, _>(std::io::Error::other("nxdomain")) };
        let empty = |_: String, _: u16| async { Ok::<Vec<IpAddr>, std::io::Error>(vec![]) };
        // Without a proxy to resolve for us, a name we cannot resolve must not go through...
        assert!(matches!(vet_url_with("https://nxdomain.example/", &ctx, fail, false).await, Err(Error::Runtime(_))));
        assert!(matches!(vet_url_with("https://nxdomain.example/", &ctx, empty, false).await, Err(Error::Runtime(_))));
        // ...with one, a name we cannot resolve is not verifiable: refused with an explanation...
        let r = vet_url_with("https://nxdomain.example/", &ctx, fail, true).await;
        assert!(matches!(r, Err(Error::Denied(ref m)) if m.contains("proxy") && m.contains("allow_domains")), "{r:?}");
        assert!(matches!(vet_url_with("https://nxdomain.example/", &ctx, empty, true).await, Err(Error::Denied(_))));
        // ...unless the operator listed the domain: the proxy then resolves it, unpinned.
        let mut listed = ctx.clone();
        listed.allow_domains = vec!["example".into()];
        let via = vet_url_with("https://nxdomain.example/", &listed, fail, true).await.unwrap();
        assert!(via.addrs.is_empty());
        // The allowlist is not a way around the other checks.
        assert!(matches!(
            vet_url_with("https://nxdomain.example/", &listed, |_: String, _: u16| async { Ok(vec![ip("10.0.0.1")]) }, true).await,
            Err(Error::Denied(_))
        ));
        // Literal IPs and localhost names are refused behind a proxy too.
        for u in ["http://127.0.0.1/", "http://[::1]/", "http://169.254.169.254/", "http://localhost/", "http://x.localhost/"] {
            assert!(matches!(vet_url_with(u, &ctx, fail, true).await, Err(Error::Denied(_))), "{u}");
        }
    }

    #[test]
    fn proxy_detection_respects_scheme_and_no_proxy() {
        let env =
            |pairs: &'static [(&'static str, &'static str)]| move |k: &str| pairs.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string());
        let u = |s: &str| reqwest::Url::parse(s).unwrap();
        assert!(!proxy_applies_with(&u("https://a.example/"), env(&[])));
        assert!(!proxy_applies_with(&u("https://a.example/"), env(&[("HTTPS_PROXY", "  ")])));
        assert!(proxy_applies_with(&u("https://a.example/"), env(&[("HTTPS_PROXY", "http://p:3128")])));
        assert!(proxy_applies_with(&u("https://a.example/"), env(&[("https_proxy", "http://p:3128")])));
        // Scheme-specific variables.
        assert!(!proxy_applies_with(&u("http://a.example/"), env(&[("HTTPS_PROXY", "http://p:3128")])));
        assert!(!proxy_applies_with(&u("https://a.example/"), env(&[("HTTP_PROXY", "http://p:3128")])));
        assert!(proxy_applies_with(&u("http://a.example/"), env(&[("HTTP_PROXY", "http://p:3128")])));
        assert!(proxy_applies_with(&u("http://a.example/"), env(&[("ALL_PROXY", "socks5://p:1080")])));
        // NO_PROXY.
        let p = |np: &'static str| -> bool {
            let pairs: &'static [(&str, &str)] = Box::leak(Box::new([("HTTPS_PROXY", "http://p:3128"), ("NO_PROXY", np)]));
            proxy_applies_with(&u("https://api.corp.example/"), env(pairs))
        };
        assert!(!p("*"));
        assert!(!p("corp.example"));
        assert!(!p(".corp.example"));
        assert!(!p("localhost, *.corp.example"));
        assert!(!p("api.corp.example:443"));
        assert!(!p("example")); // suffix of the host: a domain-wide bypass
        assert!(p("xample"));
        assert!(p("orp.example"));
        assert!(p("other.example,10.0.0.0/8"));
        let ip_url = |np: &'static str, url: &str| {
            let pairs: &'static [(&str, &str)] = Box::leak(Box::new([("HTTPS_PROXY", "http://p:3128"), ("NO_PROXY", np)]));
            proxy_applies_with(&u(url), env(pairs))
        };
        assert!(!ip_url("10.0.0.0/8", "https://10.1.2.3/"));
        assert!(ip_url("10.0.0.0/8", "https://11.1.2.3/"));
        assert!(!ip_url("192.168.1.5", "https://192.168.1.5/"));
        assert!(!ip_url("fd00::/8", "https://[fd00::1]/"));
        assert!(ip_url("10.0.0.0/8", "https://a.example/"));
    }

    /// Minimal HTTP server: `handler(path)` returns the raw response for each request.
    async fn serve(handler: impl Fn(&str) -> String + Send + Sync + 'static) -> (u16, Arc<AtomicUsize>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let hits = Arc::new(AtomicUsize::new(0));
        let (h, handler) = (hits.clone(), Arc::new(handler));
        tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = listener.accept().await else { return };
                let (h, handler) = (h.clone(), handler.clone());
                tokio::spawn(async move {
                    use tokio::io::{AsyncReadExt, AsyncWriteExt};
                    let mut buf = [0u8; 4096];
                    let n = s.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]).to_string();
                    let path = req.split_whitespace().nth(1).unwrap_or("/").to_string();
                    h.fetch_add(1, Ordering::SeqCst);
                    let _ = s.write_all(handler(&path).as_bytes()).await;
                });
            }
        });
        (port, hits)
    }

    fn ok(body: &str) -> String {
        format!("HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
    }

    fn redirect(to: &str) -> String {
        format!("HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
    }

    /// The test server stands in for a public site: the real policy applies to everything else.
    fn stand_in(public_port: u16, ctx: ToolContext) -> impl Fn(String) -> std::pin::Pin<Box<dyn Future<Output = Result<Vetted>>>> {
        move |u: String| {
            let ctx = ctx.clone();
            Box::pin(async move {
                if u.starts_with(&format!("http://127.0.0.1:{public_port}/")) {
                    return Ok(Vetted { url: reqwest::Url::parse(&u).unwrap(), addrs: vec![] });
                }
                vet_url(&u, &ctx).await
            })
        }
    }

    #[tokio::test]
    async fn redirect_to_a_private_address_is_refused_at_the_hop() {
        let (secret_port, secret_hits) = serve(|_| ok("segreto interno")).await;
        let to_secret = format!("http://127.0.0.1:{secret_port}/api/secret");
        let (public_port, public_hits) = serve(move |p| match p {
            "/to-loopback" => redirect(&to_secret),
            "/to-metadata" => redirect("http://169.254.169.254/latest/meta-data/"),
            "/to-v6-loopback" => redirect("http://[::1]:9/"),
            "/to-mapped" => redirect("http://[::ffff:127.0.0.1]:9/"),
            "/relative" => redirect("/final"),
            "/final" => ok("pagina finale"),
            _ => ok("ciao"),
        })
        .await;
        let ctx = ToolContext::new("r", std::env::temp_dir());
        let base = format!("http://127.0.0.1:{public_port}");

        for path in ["/to-loopback", "/to-metadata", "/to-v6-loopback", "/to-mapped"] {
            let r = fetch_following(&format!("{base}{path}"), stand_in(public_port, ctx.clone())).await;
            assert!(matches!(r, Err(Error::Denied(_))), "{path}: {:?}", r.map(|(_, u)| u));
        }
        assert_eq!(secret_hits.load(Ordering::SeqCst), 0, "the private server was never contacted");
        assert_eq!(public_hits.load(Ordering::SeqCst), 4);

        // A redirect to an allowed place is followed (relative Location included).
        let (res, url) = fetch_following(&format!("{base}/relative"), stand_in(public_port, ctx.clone())).await.unwrap();
        assert_eq!(url.path(), "/final");
        assert_eq!(res.text().await.unwrap(), "pagina finale");
    }

    #[tokio::test]
    async fn redirect_chains_are_bounded_and_respect_the_allowlist() {
        let (public_port, hits) = serve(|p| {
            let n: usize = p.trim_start_matches("/hop/").parse().unwrap_or(0);
            redirect(&format!("/hop/{}", n + 1))
        })
        .await;
        let ctx = ToolContext::new("r", std::env::temp_dir());
        let r = fetch_following(&format!("http://127.0.0.1:{public_port}/hop/0"), stand_in(public_port, ctx.clone())).await;
        assert!(matches!(r, Err(Error::Runtime(ref m)) if m.contains("troppi reindirizzamenti")), "{:?}", r.map(|(_, u)| u));
        assert_eq!(hits.load(Ordering::SeqCst), MAX_REDIRECTS + 1);

        // With an allowlist, a redirect off it is refused even though the first URL was fine.
        let (p2, _) = serve(|_| redirect("http://elsewhere.example/")).await;
        let mut lan = ToolContext::new("r", std::env::temp_dir());
        lan.allow_private_network = true;
        lan.allow_domains = vec!["127.0.0.1".into()];
        let r = fetch_following(&format!("http://127.0.0.1:{p2}/"), |u| {
            let lan = lan.clone();
            async move { vet_url(&u, &lan).await }
        })
        .await;
        assert!(matches!(r, Err(Error::Denied(ref m)) if m.contains("domini consentiti")), "{:?}", r.map(|(_, u)| u));
    }

    #[tokio::test]
    async fn web_fetch_follows_redirects_through_the_tool() {
        let (port, _) = serve(|p| if p == "/" { redirect("/pagina") } else { ok("contenuto") }).await;
        let mut ctx = ToolContext::new("r", std::env::temp_dir());
        ctx.allow_private_network = true; // the stand-in server is on loopback
        let out = WebFetchTool.call(json!({"url": format!("http://127.0.0.1:{port}/")}), &ctx).await.unwrap();
        assert!(!out.is_error, "{}", out.content);
        assert!(
            out.content.contains(&format!("URL: http://127.0.0.1:{port}/pagina")) && out.content.contains("contenuto"),
            "{}",
            out.content
        );
        // Without that permission the same URL is refused before any request is made.
        let strict = ToolContext::new("r", std::env::temp_dir());
        assert!(WebFetchTool.call(json!({"url": format!("http://127.0.0.1:{port}/")}), &strict).await.is_err());
    }

    #[test]
    fn a_secret_is_stripped_in_the_forms_a_server_echoes_it_and_a_cut_value_leaves_nothing() {
        let secret = "ab/cd+ef=gh&ij\"k<l>mnop".to_string();
        let one = [secret.clone()];
        for echoed in [
            secret.clone(),
            "ab%2Fcd%2Bef%3Dgh%26ij%22k%3Cl%3Emnop".to_string(),
            "ab%2fcd%2bef%3dgh%26ij%22k%3cl%3emnop".to_string(),
            "ab\\/cd+ef=gh&ij\\\"k<l>mnop".to_string(),
            "ab/cd+ef=gh&amp;ij&quot;k&lt;l&gt;mnop".to_string(),
        ] {
            let out = redact_secrets(&format!("x {echoed} y"), &one);
            assert_eq!(out, format!("x {REDACTED} y"), "{echoed}");
        }
        // A text that ends in the first characters of the value (a body read only up to a limit, or a cut) loses them.
        for k in 4..secret.len() {
            let cut = format!("fine della pagina {}", &secret[..k]);
            assert_eq!(strip_partial_tail(&cut, &one), "fine della pagina ", "{k}");
        }
        assert_eq!(strip_partial_tail("niente da togliere ab/", &one), "niente da togliere ab/", "fewer than four characters stay");
        // Short values are not hunted for: they would also match ordinary words.
        assert_eq!(redact_secrets("breve breve", &["breve".to_string()]), "breve breve");
    }
}
