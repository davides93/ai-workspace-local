//! `aiw logs stream` — stream live `/v1/*` gateway request logs from a running daemon over SSE.

use aiw_server::gateway_logs::GatewayLogEntry;
use anyhow::{bail, Context, Result};
use clap::{Args, Subcommand};
use futures::StreamExt;
use std::io::Write;

#[derive(Subcommand, Debug, Clone)]
pub enum LogsCmd {
    /// Stream live `/v1/*` gateway request logs over SSE from a running `aiw serve` daemon
    Stream(StreamArgs),
}

#[derive(Args, Debug, Clone)]
pub struct StreamArgs {
    /// Include captured payload previews when available: `input`, `output`, or `input,output`
    #[arg(long)]
    pub filter: Option<String>,
    /// Print timing and token throughput metrics (TTFT, prompt/completion tokens, tok/s)
    #[arg(long)]
    pub stats: bool,
    /// Emit one JSON object per line (NDJSON) for piping to `jq` or scripts
    #[arg(long)]
    pub json: bool,
    /// Filter entries whose requested or resolved model contains this substring (case-insensitive)
    #[arg(long)]
    pub model: Option<String>,
    /// Filter entries by HTTP status code (`200`, `401`), class (`4xx`, `5xx`), or `errors` (`>= 400`)
    #[arg(long)]
    pub status: Option<String>,
    /// Base URL of the running AI Workspace Local daemon (default: $AIW_URL or http://127.0.0.1:7777)
    #[arg(long)]
    pub url: Option<String>,
    /// Optional owner Bearer token (default: $AIW_TOKEN; required when connecting over LAN)
    #[arg(long)]
    pub token: Option<String>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct PayloadFilter {
    pub input: bool,
    pub output: bool,
}

impl PayloadFilter {
    pub fn parse(raw: Option<&str>) -> Result<Self> {
        let Some(raw) = raw else {
            return Ok(Self::default());
        };
        let mut out = Self::default();
        for part in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            match part.to_ascii_lowercase().as_str() {
                "input" => out.input = true,
                "output" => out.output = true,
                other => bail!("invalid --filter value `{other}`: expected `input`, `output`, or `input,output`"),
            }
        }
        if !out.input && !out.output {
            bail!("--filter requires `input`, `output`, or `input,output`");
        }
        Ok(out)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StatusFilter {
    Exact(u16),
    Class(u16), // e.g. 4 for 4xx
    Errors,     // >= 400
}

impl StatusFilter {
    pub fn parse(raw: &str) -> Result<Self> {
        let s = raw.trim().to_ascii_lowercase();
        if s == "errors" || s == "error" {
            return Ok(Self::Errors);
        }
        if s.len() == 3 && s.ends_with("xx") {
            if let Some(digit) = s.chars().next().and_then(|c| c.to_digit(10)) {
                if (1..=5).contains(&digit) {
                    return Ok(Self::Class(digit as u16));
                }
            }
        }
        if let Ok(code) = s.parse::<u16>() {
            if (100..=599).contains(&code) {
                return Ok(Self::Exact(code));
            }
        }
        bail!("invalid --status value `{raw}`: expected an HTTP status code (e.g. `200`, `401`), class (`2xx`, `4xx`, `5xx`), or `errors`");
    }

    pub fn matches(&self, status: u16) -> bool {
        match self {
            Self::Exact(code) => status == *code,
            Self::Class(class) => status / 100 == *class,
            Self::Errors => status >= 400,
        }
    }
}

pub fn matches_filters(entry: &GatewayLogEntry, model: Option<&str>, status: Option<&StatusFilter>) -> bool {
    if let Some(sf) = status {
        if !sf.matches(entry.status) {
            return false;
        }
    }
    if let Some(needle) = model.filter(|m| !m.is_empty()) {
        let needle = needle.to_ascii_lowercase();
        let req_match = entry.requested_model.as_deref().is_some_and(|m| m.to_ascii_lowercase().contains(&needle));
        let res_match = entry.resolved_model.as_deref().is_some_and(|m| m.to_ascii_lowercase().contains(&needle));
        if !req_match && !res_match {
            return false;
        }
    }
    true
}

fn short_time(ts: &str) -> &str {
    // Extract HH:MM:SS from RFC3339 timestamps such as `2026-04-20T14:23:05.123Z`.
    if let Some(t_idx) = ts.find('T') {
        let rest = &ts[t_idx + 1..];
        if rest.len() >= 8 {
            return &rest[..8];
        }
    }
    ts
}

pub fn format_entry_human(entry: &GatewayLogEntry, stats: bool, payload_filter: PayloadFilter) -> String {
    let time = short_time(&entry.timestamp);
    let proto = format!("{:?}", entry.protocol).to_ascii_lowercase();
    let model = match (&entry.requested_model, &entry.resolved_model) {
        (Some(req), Some(res)) if req != res => format!("{req} -> {res}"),
        (Some(req), _) => req.clone(),
        (None, Some(res)) => res.clone(),
        (None, None) => "-".to_string(),
    };
    let stream_tag = if entry.stream { " [stream]" } else { "" };
    let mut line = format!(
        "{time} [{proto}] {status} {method} {path} model={model} {latency}ms{stream_tag}",
        status = entry.status,
        method = entry.method,
        path = entry.path,
        latency = entry.latency_ms,
    );

    if stats {
        let mut parts = Vec::new();
        if let Some(ttft) = entry.ttft_ms {
            parts.push(format!("ttft={ttft}ms"));
        }
        if entry.prompt_tokens.is_some() || entry.completion_tokens.is_some() {
            let p = entry.prompt_tokens.unwrap_or(0);
            let c = entry.completion_tokens.unwrap_or(0);
            parts.push(format!("tokens={p}/{c}"));
        }
        if let Some(tps) = entry.tokens_per_sec {
            parts.push(format!("{tps:.1} tok/s"));
        }
        if !parts.is_empty() {
            line.push_str(" | ");
            line.push_str(&parts.join(" "));
        }
    }

    if let Some(err) = &entry.error {
        line.push_str(&format!("\n  error: {err}"));
    }

    if payload_filter.input {
        if let Some(body) = &entry.request_body {
            line.push_str(&format!("\n  input: {body}"));
        }
    }
    if payload_filter.output {
        if let Some(body) = &entry.response_body {
            line.push_str(&format!("\n  output: {body}"));
        }
    }

    line
}

/// Incremental SSE frame parser that extracts `data:` payloads across arbitrary byte chunks.
#[derive(Default)]
pub struct SseParser {
    buf: String,
    data_lines: Vec<String>,
}

impl SseParser {
    pub fn push(&mut self, chunk: &str) -> Vec<String> {
        self.buf.push_str(chunk);
        let mut events = Vec::new();
        while let Some(pos) = self.buf.find('\n') {
            let mut line = self.buf[..pos].to_string();
            self.buf.drain(..=pos);
            if line.ends_with('\r') {
                line.pop();
            }
            if line.is_empty() {
                if !self.data_lines.is_empty() {
                    events.push(self.data_lines.join("\n"));
                    self.data_lines.clear();
                }
            } else if let Some(rest) = line.strip_prefix("data:") {
                self.data_lines.push(rest.strip_prefix(' ').unwrap_or(rest).to_string());
            }
        }
        events
    }
}

pub async fn run(cmd: LogsCmd) -> Result<()> {
    match cmd {
        LogsCmd::Stream(args) => stream(args).await,
    }
}

async fn stream(args: StreamArgs) -> Result<()> {
    let payload_filter = PayloadFilter::parse(args.filter.as_deref())?;
    let status_filter = args.status.as_deref().map(StatusFilter::parse).transpose()?;

    let raw_url =
        args.url.or_else(|| std::env::var("AIW_URL").ok().filter(|s| !s.is_empty())).unwrap_or_else(|| "http://127.0.0.1:7777".to_string());
    let base = raw_url.trim_end_matches('/');
    let endpoint = format!("{base}/api/gateway/logs/stream");
    let token = args.token.or_else(|| std::env::var("AIW_TOKEN").ok().filter(|s| !s.is_empty()));

    let client = reqwest::Client::builder().build().context("failed to build HTTP client")?;
    let mut req = client.get(&endpoint).header(reqwest::header::ACCEPT, "text/event-stream");
    if let Some(token) = token.as_deref().filter(|t| !t.is_empty()) {
        req = req.bearer_auth(token);
    }

    let res = req.send().await.with_context(|| format!("failed to connect to {endpoint} (is `aiw serve` running?)"))?;
    let status = res.status();
    if !status.is_success() {
        let body = res.text().await.unwrap_or_default();
        bail!("daemon rejected {endpoint} with HTTP {status}: {}", body.trim());
    }

    let mut byte_stream = res.bytes_stream();
    let mut parser = SseParser::default();
    let mut stdout = std::io::stdout().lock();

    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {
                break;
            }
            next = byte_stream.next() => {
                let Some(chunk) = next else {
                    break;
                };
                let bytes = chunk.context("error reading SSE stream")?;
                let text = String::from_utf8_lossy(&bytes);
                for payload in parser.push(&text) {
                    let Ok(entry) = serde_json::from_str::<GatewayLogEntry>(&payload) else {
                        continue;
                    };
                    if !matches_filters(&entry, args.model.as_deref(), status_filter.as_ref()) {
                        continue;
                    }
                    if args.json {
                        writeln!(stdout, "{}", serde_json::to_string(&entry)?)?;
                    } else {
                        writeln!(stdout, "{}", format_entry_human(&entry, args.stats, payload_filter))?;
                    }
                    stdout.flush()?;
                }
            }
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use aiw_server::gateway_logs::GatewayProtocol;
    use std::collections::BTreeMap;

    fn sample_entry(status: u16, model: &str) -> GatewayLogEntry {
        GatewayLogEntry {
            id: "gw_1".into(),
            timestamp: "2026-04-20T14:23:05.123Z".into(),
            protocol: GatewayProtocol::Openai,
            method: "POST".into(),
            path: "/v1/chat/completions".into(),
            status,
            requested_model: Some(model.into()),
            resolved_model: Some("mlx:qwen3-8b".into()),
            latency_ms: 842,
            ttft_ms: Some(120),
            prompt_tokens: Some(420),
            completion_tokens: Some(150),
            tokens_per_sec: Some(48.5),
            stream: true,
            error: if status >= 400 { Some("unauthorized".into()) } else { None },
            headers: BTreeMap::new(),
            request_body: Some("{\"model\":\"qwen3\"}".into()),
            response_body: Some("{\"choices\":[]}".into()),
            truncated: false,
        }
    }

    #[test]
    fn parses_payload_filter() {
        assert_eq!(PayloadFilter::parse(None).unwrap(), PayloadFilter { input: false, output: false });
        assert_eq!(PayloadFilter::parse(Some("input")).unwrap(), PayloadFilter { input: true, output: false });
        assert_eq!(PayloadFilter::parse(Some("output")).unwrap(), PayloadFilter { input: false, output: true });
        assert_eq!(PayloadFilter::parse(Some("input,output")).unwrap(), PayloadFilter { input: true, output: true });
        assert!(PayloadFilter::parse(Some("bogus")).is_err());
        assert!(PayloadFilter::parse(Some("")).is_err());
    }

    #[test]
    fn parses_and_matches_status_filter() {
        assert!(StatusFilter::parse("200").unwrap().matches(200));
        assert!(!StatusFilter::parse("200").unwrap().matches(401));
        assert!(StatusFilter::parse("4xx").unwrap().matches(403));
        assert!(!StatusFilter::parse("4xx").unwrap().matches(500));
        assert!(StatusFilter::parse("errors").unwrap().matches(401));
        assert!(StatusFilter::parse("errors").unwrap().matches(503));
        assert!(!StatusFilter::parse("errors").unwrap().matches(200));
        assert!(StatusFilter::parse("nope").is_err());
    }

    #[test]
    fn filters_by_model_and_status() {
        let e = sample_entry(200, "qwen3-8b");
        let sf = StatusFilter::parse("2xx").unwrap();
        assert!(matches_filters(&e, Some("QWEN"), Some(&sf)));
        assert!(matches_filters(&e, Some("mlx:"), Some(&sf)));
        assert!(!matches_filters(&e, Some("llama"), Some(&sf)));
        let err_f = StatusFilter::parse("errors").unwrap();
        assert!(!matches_filters(&e, None, Some(&err_f)));
    }

    #[test]
    fn formats_human_output_with_stats_and_payloads() {
        let e = sample_entry(200, "qwen3");
        let plain = format_entry_human(&e, false, PayloadFilter::default());
        assert!(plain.contains("14:23:05 [openai] 200 POST /v1/chat/completions"));
        assert!(plain.contains("qwen3 -> mlx:qwen3-8b"));
        assert!(!plain.contains("ttft="));
        assert!(!plain.contains("input:"));

        let full = format_entry_human(&e, true, PayloadFilter { input: true, output: true });
        assert!(full.contains("ttft=120ms"));
        assert!(full.contains("tokens=420/150"));
        assert!(full.contains("48.5 tok/s"));
        assert!(full.contains("input: {\"model\":\"qwen3\"}"));
        assert!(full.contains("output: {\"choices\":[]}"));
    }

    #[test]
    fn sse_parser_handles_split_chunks_and_keepalives() {
        let mut p = SseParser::default();
        assert!(p.push(": keep-alive\n\nevent: gateway_log\ndata: {\"id\":").is_empty());
        let evs = p.push("1}\n\ndata: {\"id\":2}\r\n\r\n");
        assert_eq!(evs, vec!["{\"id\":1}", "{\"id\":2}"]);
    }
}
