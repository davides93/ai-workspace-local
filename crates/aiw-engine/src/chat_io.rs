//! Portable chat export (JSON, Markdown, plain text) and multi-format JSON import
//! (portable workspace JSON, Open WebUI standard & legacy JSON, ChatGPT JSON).
//!
//! Exports never include credentials, secrets, or binary attachment bytes (attachment metadata only).
//! Imports enforce an explicit size limit, validate JSON structure before writing, assign fresh
//! session and message IDs, and persist each session in one SQLite transaction so FTS5 indexes
//! imported messages automatically.

use crate::traces::Redactor;
use aiw_core::{
    api::{
        Attachment, ChatExportFile, ChatImportFailure, ChatImportReport, ChatMessage, Session, ToolCall, CLOUD_BUDGET_NOTICE_MESSAGE,
        CLOUD_NOTICE_MESSAGE, PRIVACY_NOTICE_MESSAGE, RUN_ERROR_MESSAGE,
    },
    datetime::{format_rfc3339_utc, parse_rfc3339, SecondsFormat},
    error::{Error, Result},
    ids::new_id,
};
use jiff::{Timestamp, Zoned};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

/// Schema identifier written to portable workspace JSON chat exports.
pub const PORTABLE_EXPORT_SCHEMA: &str = "aiw.chat_export.v1";

/// Maximum raw JSON payload accepted by chat import (25 MiB).
pub const CHAT_IMPORT_MAX_BYTES: usize = 25 * 1024 * 1024;

/// Maximum title length for imported sessions (matches `MAX_TITLE_CHARS` in engine).
const MAX_IMPORT_TITLE_CHARS: usize = 120;

/// Supported single-chat export formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatExportFormat {
    Json,
    Markdown,
    Text,
}

impl ChatExportFormat {
    pub fn parse(raw: Option<&str>) -> Result<Self> {
        match raw.map(str::trim).filter(|s| !s.is_empty()).unwrap_or("json").to_ascii_lowercase().as_str() {
            "json" => Ok(Self::Json),
            "md" | "markdown" => Ok(Self::Markdown),
            "txt" | "text" => Ok(Self::Text),
            other => Err(Error::Invalid(format!("formato di esportazione non supportato `{other}` (usa json, md o txt)"))),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Json => "json",
            Self::Markdown => "md",
            Self::Text => "txt",
        }
    }

    pub fn extension(self) -> &'static str {
        self.as_str()
    }

    pub fn mime_type(self) -> &'static str {
        match self {
            Self::Json => "application/json",
            Self::Markdown => "text/markdown",
            Self::Text => "text/plain",
        }
    }
}

/// Top-level portable workspace chat export document (`aiw.chat_export.v1`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PortableChatExport {
    pub schema: String,
    pub version: u32,
    pub exported_at: String,
    pub sessions: Vec<PortableChatSession>,
}

/// One exported session with its core metadata and ordered messages (no secrets or binary bytes).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PortableChatSession {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_status: Option<String>,
    #[serde(default = "default_user_kind")]
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fork_message_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topic: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archived_at: Option<String>,
    #[serde(default)]
    pub messages: Vec<ChatMessage>,
}

fn default_user_kind() -> String {
    "user".into()
}

fn portable_session(session: &Session, messages: &[ChatMessage]) -> PortableChatSession {
    PortableChatSession {
        id: session.id.clone(),
        title: session.title.clone(),
        agent_id: Some(session.agent_id.clone()),
        created_at: session.created_at.clone(),
        updated_at: session.updated_at.clone(),
        last_status: session.last_status.clone(),
        kind: if session.kind.trim().is_empty() { "user".into() } else { session.kind.clone() },
        parent_id: session.parent_id.clone(),
        fork_message_id: session.fork_message_id.clone(),
        topic: session.topic.clone(),
        pinned_at: session.pinned_at.clone(),
        archived_at: session.archived_at.clone(),
        messages: messages.to_vec(),
    }
}

fn slugify_filename(title: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in title.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
        if out.len() >= 60 {
            break;
        }
    }
    let trimmed = out.trim_matches('-');
    if trimmed.is_empty() {
        "chat".into()
    } else {
        trimmed.into()
    }
}

/// Stored system messages that hold UI notices as JSON: not part of the readable exports.
fn is_internal_message(m: &ChatMessage) -> bool {
    m.role == "system"
        && matches!(
            m.name.as_deref(),
            Some(RUN_ERROR_MESSAGE | CLOUD_NOTICE_MESSAGE | PRIVACY_NOTICE_MESSAGE | CLOUD_BUDGET_NOTICE_MESSAGE)
        )
}

fn role_label(role: &str) -> &str {
    match role {
        "user" => "User",
        "assistant" => "Assistant",
        "tool" => "Tool",
        "system" => "System",
        other => other,
    }
}

fn render_markdown(session: &Session, messages: &[ChatMessage]) -> String {
    let mut out = String::new();
    out.push_str(&format!("# {}\n\n", session.title));
    out.push_str(&format!("- Created: {}\n", session.created_at));
    out.push_str(&format!("- Updated: {}\n", session.updated_at));
    if let Some(topic) = session.topic.as_deref().filter(|s| !s.trim().is_empty()) {
        out.push_str(&format!("- Topic: {topic}\n"));
    }
    out.push('\n');

    for m in messages.iter().filter(|m| !is_internal_message(m)) {
        out.push_str(&format!("## {}", role_label(&m.role)));
        if let Some(name) = m.name.as_deref().filter(|s| !s.trim().is_empty()) {
            out.push_str(&format!(" ({name})"));
        }
        if !m.created_at.trim().is_empty() {
            out.push_str(&format!(" · {}", m.created_at));
        }
        out.push_str("\n\n");

        if let Some(reasoning) = m.reasoning.as_deref().filter(|s| !s.trim().is_empty()) {
            out.push_str("<details>\n<summary>Reasoning</summary>\n\n");
            out.push_str(reasoning.trim());
            out.push_str("\n\n</details>\n\n");
        }

        if !m.content.trim().is_empty() {
            out.push_str(m.content.trim());
            out.push_str("\n\n");
        }

        if let Some(calls) = m.tool_calls.as_deref().filter(|c| !c.is_empty()) {
            for c in calls {
                out.push_str(&format!("```json\n// tool_call: {}\n{}\n```\n\n", c.name, c.arguments));
            }
        }

        if let Some(atts) = m.attachments.as_deref().filter(|a| !a.is_empty()) {
            out.push_str("Attachments:\n");
            for a in atts {
                out.push_str(&format!("- {} ({}, {} bytes)\n", a.name, a.mime, a.size));
            }
            out.push('\n');
        }
    }

    out.trim_end().to_string() + "\n"
}

fn render_plain_text(session: &Session, messages: &[ChatMessage]) -> String {
    let mut out = String::new();
    out.push_str(&format!("{}\n", session.title));
    out.push_str(&format!("Created: {}\nUpdated: {}\n", session.created_at, session.updated_at));
    if let Some(topic) = session.topic.as_deref().filter(|s| !s.trim().is_empty()) {
        out.push_str(&format!("Topic: {topic}\n"));
    }
    out.push_str(&format!("{}\n\n", "=".repeat(48)));

    for m in messages.iter().filter(|m| !is_internal_message(m)) {
        out.push_str(&format!("[{}]", role_label(&m.role)));
        if let Some(name) = m.name.as_deref().filter(|s| !s.trim().is_empty()) {
            out.push_str(&format!(" ({name})"));
        }
        if !m.created_at.trim().is_empty() {
            out.push_str(&format!(" {}", m.created_at));
        }
        out.push('\n');

        if let Some(reasoning) = m.reasoning.as_deref().filter(|s| !s.trim().is_empty()) {
            out.push_str(&format!("Reasoning:\n{}\n\n", reasoning.trim()));
        }

        if !m.content.trim().is_empty() {
            out.push_str(m.content.trim());
            out.push('\n');
        }

        if let Some(calls) = m.tool_calls.as_deref().filter(|c| !c.is_empty()) {
            for c in calls {
                out.push_str(&format!("Tool call {}: {}\n", c.name, c.arguments));
            }
        }

        if let Some(atts) = m.attachments.as_deref().filter(|a| !a.is_empty()) {
            let names: Vec<String> = atts.iter().map(|a| format!("{} ({})", a.name, a.mime)).collect();
            out.push_str(&format!("Attachments: {}\n", names.join(", ")));
        }

        out.push('\n');
    }

    out.trim_end().to_string() + "\n"
}

/// Exports one session in portable JSON, Markdown, or plain text format.
pub fn export_single(session: &Session, messages: &[ChatMessage], format: ChatExportFormat) -> Result<ChatExportFile> {
    let content = match format {
        ChatExportFormat::Json => {
            let doc = PortableChatExport {
                schema: PORTABLE_EXPORT_SCHEMA.into(),
                version: 1,
                exported_at: now_rfc3339(),
                sessions: vec![portable_session(session, messages)],
            };
            serde_json::to_string_pretty(&doc)?
        }
        ChatExportFormat::Markdown => render_markdown(session, messages),
        ChatExportFormat::Text => render_plain_text(session, messages),
    };
    let slug = slugify_filename(&session.title);
    Ok(ChatExportFile {
        file_name: format!("{slug}.{}", format.extension()),
        mime_type: format.mime_type().into(),
        format: format.as_str().into(),
        content,
        session_count: 1,
    })
}

/// Exports multiple sessions and their ordered messages into one portable JSON document.
pub fn export_bulk(items: Vec<(Session, Vec<ChatMessage>)>) -> Result<ChatExportFile> {
    let count = items.len();
    let sessions = items.iter().map(|(s, msgs)| portable_session(s, msgs)).collect();
    let doc = PortableChatExport { schema: PORTABLE_EXPORT_SCHEMA.into(), version: 1, exported_at: now_rfc3339(), sessions };
    let stamp = Zoned::now().strftime("%Y%m%d-%H%M%S");
    Ok(ChatExportFile {
        file_name: format!("aiw-chats-{stamp}.json"),
        mime_type: "application/json".into(),
        format: "json".into(),
        content: serde_json::to_string_pretty(&doc)?,
        session_count: count,
    })
}

/// Masks, with the existing [`Redactor`], the secrets that a conversation may contain: message text, reasoning,
/// tool-call arguments and tool output. An export leaves this computer, so it never carries a stored secret.
pub fn redact_messages(redactor: &Redactor, messages: Vec<ChatMessage>) -> Vec<ChatMessage> {
    messages
        .into_iter()
        .map(|mut m| {
            m.content = redactor.apply(&m.content);
            m.reasoning = m.reasoning.map(|r| redactor.apply(&r));
            if let Some(calls) = m.tool_calls.as_mut() {
                for c in calls.iter_mut() {
                    c.arguments = redactor.apply(&c.arguments);
                }
            }
            m
        })
        .collect()
}

/// An imported file is untrusted: system/developer messages and the reserved internal message names (`aiw.*`:
/// run errors, blocked prompts, handoffs) are dropped, so a file cannot forge an internal message or inject
/// instructions into the history of a chat.
fn sanitize_imported(batch: &mut ParsedImportBatch) {
    for ps in &mut batch.sessions {
        ps.messages.retain(|m| m.role != "system" && m.role != "developer");
        for m in &mut ps.messages {
            if m.name.as_deref().is_some_and(|n| n.trim().to_ascii_lowercase().starts_with("aiw.")) {
                m.name = None;
            }
        }
    }
}

// ------------------------------------------------------------------ multi-format import

/// Parsed session ready to be assigned fresh IDs and persisted in SQLite.
#[derive(Debug, Clone)]
pub struct ParsedImportSession {
    pub original_id: Option<String>,
    pub title: String,
    pub created_at: String,
    pub updated_at: String,
    pub last_status: Option<String>,
    pub parent_id: Option<String>,
    pub fork_message_id: Option<String>,
    pub topic: Option<String>,
    pub pinned_at: Option<String>,
    pub archived_at: Option<String>,
    pub messages: Vec<ParsedImportMessage>,
}

#[derive(Debug, Clone)]
pub struct ParsedImportMessage {
    pub original_id: Option<String>,
    pub role: String,
    pub content: String,
    pub reasoning: Option<String>,
    pub tool_calls: Option<Vec<ToolCall>>,
    pub tool_call_id: Option<String>,
    pub name: Option<String>,
    pub attachments: Option<Vec<Attachment>>,
    pub created_at: String,
}

#[derive(Debug)]
pub struct ParsedImportBatch {
    pub format: &'static str,
    pub sessions: Vec<ParsedImportSession>,
    pub failures: Vec<ChatImportFailure>,
}

fn now_rfc3339() -> String {
    format_rfc3339_utc(Timestamp::now(), SecondsFormat::Auto, true)
}

fn unix_to_rfc3339(ts: f64) -> Option<String> {
    if !ts.is_finite() || ts <= 0.0 {
        return None;
    }
    // Heuristic: values above 1e12 are Unix milliseconds (Open WebUI sometimes stores ms).
    let ms = if ts > 1_000_000_000_000.0 { ts.round() as i64 } else { (ts * 1000.0).round() as i64 };
    let instant = Timestamp::from_millisecond(ms).ok()?;
    Some(format_rfc3339_utc(instant, SecondsFormat::Auto, true))
}

fn parse_timestamp(val: Option<&Value>) -> Option<String> {
    let v = val?;
    if let Some(s) = v.as_str() {
        let trimmed = s.trim();
        if trimmed.is_empty() {
            return None;
        }
        if parse_rfc3339(trimmed).is_ok() {
            return Some(trimmed.to_string());
        }
        if let Ok(n) = trimmed.parse::<f64>() {
            return unix_to_rfc3339(n);
        }
        return None;
    }
    if let Some(n) = v.as_f64() {
        return unix_to_rfc3339(n);
    }
    None
}

fn clean_title(raw: Option<&str>, messages: &[ParsedImportMessage]) -> String {
    let candidate = raw
        .map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|s| !s.is_empty())
        .or_else(|| {
            messages
                .iter()
                .find(|m| m.role == "user" && !m.content.trim().is_empty())
                .map(|m| m.content.split_whitespace().collect::<Vec<_>>().join(" "))
        })
        .unwrap_or_else(|| "Imported chat".into());
    candidate.chars().take(MAX_IMPORT_TITLE_CHARS).collect()
}

fn normalize_role(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "user" | "human" => "user".into(),
        "assistant" | "model" | "ai" => "assistant".into(),
        "tool" | "function" => "tool".into(),
        "system" | "developer" => "system".into(),
        _ => "assistant".into(),
    }
}

fn extract_text_content(val: Option<&Value>) -> String {
    let Some(v) = val else { return String::new() };
    if let Some(s) = v.as_str() {
        return s.to_string();
    }
    if let Some(arr) = v.as_array() {
        let mut parts = Vec::new();
        for item in arr {
            if let Some(s) = item.as_str() {
                if !s.is_empty() {
                    parts.push(s.to_string());
                }
            } else if let Some(obj) = item.as_object() {
                if let Some(text) = obj.get("text").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                    parts.push(text.to_string());
                } else if let Some(content) = obj.get("content").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                    parts.push(content.to_string());
                }
            }
        }
        return parts.join("\n");
    }
    if let Some(obj) = v.as_object() {
        if let Some(parts) = obj.get("parts") {
            let s = extract_text_content(Some(parts));
            if !s.is_empty() {
                return s;
            }
        }
        if let Some(text) = obj.get("text").and_then(Value::as_str) {
            return text.to_string();
        }
        if let Some(result) = obj.get("result").and_then(Value::as_str) {
            return result.to_string();
        }
    }
    String::new()
}

fn extract_chatgpt_thoughts(content_obj: &serde_json::Map<String, Value>) -> Option<String> {
    let thoughts = content_obj.get("thoughts")?.as_array()?;
    let mut lines = Vec::new();
    for item in thoughts {
        if let Some(obj) = item.as_object() {
            let summary = obj.get("summary").and_then(Value::as_str).unwrap_or("").trim();
            let body = obj.get("content").and_then(Value::as_str).unwrap_or("").trim();
            if !summary.is_empty() && !body.is_empty() {
                lines.push(format!("{summary}\n{body}"));
            } else if !body.is_empty() {
                lines.push(body.to_string());
            } else if !summary.is_empty() {
                lines.push(summary.to_string());
            }
        }
    }
    if lines.is_empty() {
        None
    } else {
        Some(lines.join("\n\n"))
    }
}

fn is_chatgpt_entry(v: &Value) -> bool {
    v.as_object().is_some_and(|o| o.get("mapping").is_some_and(Value::is_object))
}

fn is_openwebui_entry(v: &Value) -> bool {
    let Some(o) = v.as_object() else { return false };
    if let Some(chat) = o.get("chat").and_then(Value::as_object) {
        return chat.contains_key("history") || chat.contains_key("messages");
    }
    if o.get("history").and_then(Value::as_object).is_some_and(|h| h.contains_key("messages")) {
        return true;
    }
    o.get("messages").is_some_and(Value::is_array) && (o.contains_key("title") || o.contains_key("timestamp") || o.contains_key("id"))
}

fn is_aiw_portable(v: &Value) -> bool {
    let Some(o) = v.as_object() else { return false };
    if o.get("schema").and_then(Value::as_str) == Some(PORTABLE_EXPORT_SCHEMA) {
        return true;
    }
    o.get("sessions")
        .and_then(Value::as_array)
        .is_some_and(|arr| arr.iter().all(|s| s.as_object().is_some_and(|so| so.contains_key("title") && so.contains_key("messages"))))
}

/// Parses and validates a raw JSON string, auto-detecting the source format (`aiw`, `chatgpt`, or `openwebui`).
pub fn parse_import_payload(raw: &str) -> Result<ParsedImportBatch> {
    if raw.len() > CHAT_IMPORT_MAX_BYTES {
        return Err(Error::Invalid(format!(
            "il file supera il limite massimo di {} MB per l'importazione delle chat",
            CHAT_IMPORT_MAX_BYTES >> 20
        )));
    }
    if raw.trim().is_empty() {
        return Err(Error::Invalid("il file JSON è vuoto".into()));
    }
    let root: Value = serde_json::from_str(raw).map_err(|e| Error::Invalid(format!("JSON non valido: {e}")))?;

    if is_aiw_portable(&root) {
        return parse_aiw_batch(&root);
    }

    if let Some(arr) = root.as_array() {
        if arr.is_empty() {
            return Err(Error::Invalid("il file JSON non contiene alcuna conversazione".into()));
        }
        if arr.iter().any(is_chatgpt_entry) {
            return Ok(parse_chatgpt_list(arr));
        }
        if arr.iter().any(is_openwebui_entry) {
            return Ok(parse_openwebui_list(arr));
        }
        return Err(Error::Invalid(
            "schema JSON non riconosciuto: supportati export portabili AI Workspace, ChatGPT (conversations.json) e Open WebUI".into(),
        ));
    }

    if is_chatgpt_entry(&root) {
        return Ok(parse_chatgpt_list(std::slice::from_ref(&root)));
    }
    if is_openwebui_entry(&root) {
        return Ok(parse_openwebui_list(std::slice::from_ref(&root)));
    }

    Err(Error::Invalid(
        "schema JSON non riconosciuto: supportati export portabili AI Workspace, ChatGPT (conversations.json) e Open WebUI".into(),
    ))
}

fn parse_aiw_batch(root: &Value) -> Result<ParsedImportBatch> {
    let arr = root
        .get("sessions")
        .and_then(Value::as_array)
        .ok_or_else(|| Error::Invalid("export portabile non valido: manca l'array `sessions`".into()))?;

    let mut sessions = Vec::new();
    let mut failures = Vec::new();
    let now = now_rfc3339();

    for (index, item) in arr.iter().enumerate() {
        let title_hint = item.get("title").and_then(Value::as_str).map(String::from);
        match serde_json::from_value::<PortableChatSession>(item.clone()) {
            Ok(ps) => {
                let mut msgs = Vec::with_capacity(ps.messages.len());
                for m in ps.messages {
                    let created_at = if parse_rfc3339(&m.created_at).is_ok() { m.created_at } else { now.clone() };
                    msgs.push(ParsedImportMessage {
                        original_id: Some(m.id),
                        role: normalize_role(&m.role),
                        content: m.content,
                        reasoning: m.reasoning,
                        tool_calls: m.tool_calls,
                        tool_call_id: m.tool_call_id,
                        name: m.name,
                        attachments: m.attachments,
                        created_at,
                    });
                }
                let created_at = if parse_rfc3339(&ps.created_at).is_ok() {
                    ps.created_at
                } else {
                    msgs.first().map(|m| m.created_at.clone()).unwrap_or_else(|| now.clone())
                };
                let updated_at = if parse_rfc3339(&ps.updated_at).is_ok() {
                    ps.updated_at
                } else {
                    msgs.last().map(|m| m.created_at.clone()).unwrap_or_else(|| created_at.clone())
                };
                let title = clean_title(Some(&ps.title), &msgs);
                sessions.push(ParsedImportSession {
                    original_id: Some(ps.id),
                    title,
                    created_at,
                    updated_at,
                    last_status: ps.last_status,
                    parent_id: ps.parent_id,
                    fork_message_id: ps.fork_message_id,
                    topic: ps.topic,
                    pinned_at: ps.pinned_at.filter(|s| parse_rfc3339(s).is_ok()),
                    archived_at: ps.archived_at.filter(|s| parse_rfc3339(s).is_ok()),
                    messages: msgs,
                });
            }
            Err(e) => failures.push(ChatImportFailure { index, title: title_hint, reason: format!("sessione portabile non valida: {e}") }),
        }
    }

    Ok(ParsedImportBatch { format: "aiw", sessions, failures })
}

fn parse_chatgpt_list(items: &[Value]) -> ParsedImportBatch {
    let mut sessions = Vec::new();
    let mut failures = Vec::new();
    let now = now_rfc3339();

    for (index, item) in items.iter().enumerate() {
        let title_hint = item.get("title").and_then(Value::as_str).map(String::from);
        match parse_chatgpt_one(item, &now) {
            Ok(s) => sessions.push(s),
            Err(reason) => failures.push(ChatImportFailure { index, title: title_hint, reason }),
        }
    }

    ParsedImportBatch { format: "chatgpt", sessions, failures }
}

fn parse_chatgpt_one(item: &Value, now: &str) -> std::result::Result<ParsedImportSession, String> {
    let obj = item.as_object().ok_or_else(|| "voce conversazione ChatGPT non è un oggetto JSON".to_string())?;
    let mapping =
        obj.get("mapping").and_then(Value::as_object).ok_or_else(|| "manca il campo `mapping` nella conversazione ChatGPT".to_string())?;

    // Flatten the active branch: walk backwards from `current_node`, else walk forward from root taking the latest child.
    let mut node_ids: Vec<String> = Vec::new();
    if let Some(current) = obj.get("current_node").and_then(Value::as_str).filter(|id| mapping.contains_key(*id)) {
        let mut cur = Some(current.to_string());
        let mut seen = HashSet::new();
        while let Some(id) = cur {
            if !seen.insert(id.clone()) {
                break;
            }
            node_ids.push(id.clone());
            cur = mapping
                .get(&id)
                .and_then(|n| n.get("parent"))
                .and_then(Value::as_str)
                .filter(|p| mapping.contains_key(*p))
                .map(String::from);
        }
        node_ids.reverse();
    } else {
        let root_id = mapping
            .iter()
            .find(|(_, node)| {
                let p = node.get("parent").and_then(Value::as_str);
                p.is_none() || p.is_some_and(|pid| !mapping.contains_key(pid))
            })
            .map(|(id, _)| id.clone());
        let mut cur = root_id;
        let mut seen = HashSet::new();
        while let Some(id) = cur {
            if !seen.insert(id.clone()) {
                break;
            }
            node_ids.push(id.clone());
            cur = mapping
                .get(&id)
                .and_then(|n| n.get("children"))
                .and_then(Value::as_array)
                .and_then(|children| children.iter().rev().find_map(Value::as_str))
                .filter(|c| mapping.contains_key(*c))
                .map(String::from);
        }
    }

    let mut messages = Vec::new();
    for node_id in node_ids {
        let Some(msg) = mapping.get(&node_id).and_then(|n| n.get("message")).and_then(Value::as_object) else {
            continue;
        };
        if msg
            .get("metadata")
            .and_then(Value::as_object)
            .and_then(|m| m.get("is_visually_hidden_from_conversation"))
            .and_then(Value::as_bool)
            == Some(true)
        {
            continue;
        }
        let raw_role =
            msg.get("author").and_then(Value::as_object).and_then(|a| a.get("role")).and_then(Value::as_str).unwrap_or("assistant");
        let role = normalize_role(raw_role);
        let content_val = msg.get("content");
        let content = extract_text_content(content_val);
        let reasoning = content_val.and_then(Value::as_object).and_then(extract_chatgpt_thoughts);

        // Skip empty system root nodes (ChatGPT always emits a hidden root system message with empty content).
        if role == "system" && content.trim().is_empty() && reasoning.is_none() {
            continue;
        }
        if content.trim().is_empty() && reasoning.is_none() {
            continue;
        }

        let created_at = parse_timestamp(msg.get("create_time")).unwrap_or_else(|| now.to_string());
        let name = msg
            .get("author")
            .and_then(Value::as_object)
            .and_then(|a| a.get("name"))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(String::from);

        messages.push(ParsedImportMessage {
            original_id: msg.get("id").and_then(Value::as_str).map(String::from),
            role,
            content,
            reasoning,
            tool_calls: None,
            tool_call_id: None,
            name,
            attachments: None,
            created_at,
        });
    }

    let created_at = parse_timestamp(obj.get("create_time"))
        .or_else(|| messages.first().map(|m| m.created_at.clone()))
        .unwrap_or_else(|| now.to_string());
    let updated_at = parse_timestamp(obj.get("update_time"))
        .or_else(|| messages.last().map(|m| m.created_at.clone()))
        .unwrap_or_else(|| created_at.clone());
    let archived_at = (obj.get("is_archived").and_then(Value::as_bool) == Some(true)).then(|| updated_at.clone());
    let title = clean_title(obj.get("title").and_then(Value::as_str), &messages);

    Ok(ParsedImportSession {
        original_id: obj.get("id").or_else(|| obj.get("conversation_id")).and_then(Value::as_str).map(String::from),
        title,
        created_at,
        updated_at,
        last_status: None,
        parent_id: None,
        fork_message_id: None,
        topic: None,
        pinned_at: None,
        archived_at,
        messages,
    })
}

fn parse_openwebui_list(items: &[Value]) -> ParsedImportBatch {
    let mut sessions = Vec::new();
    let mut failures = Vec::new();
    let now = now_rfc3339();

    for (index, item) in items.iter().enumerate() {
        let title_hint =
            item.get("title").or_else(|| item.get("chat").and_then(|c| c.get("title"))).and_then(Value::as_str).map(String::from);
        match parse_openwebui_one(item, &now) {
            Ok(s) => sessions.push(s),
            Err(reason) => failures.push(ChatImportFailure { index, title: title_hint, reason }),
        }
    }

    ParsedImportBatch { format: "openwebui", sessions, failures }
}

fn parse_openwebui_one(item: &Value, now: &str) -> std::result::Result<ParsedImportSession, String> {
    let obj = item.as_object().ok_or_else(|| "voce conversazione Open WebUI non è un oggetto JSON".to_string())?;
    let chat_obj = obj.get("chat").and_then(Value::as_object).unwrap_or(obj);

    let mut raw_messages: Vec<&serde_json::Map<String, Value>> = Vec::new();

    // Standard/legacy tree format: `history.messages` map + `history.currentId`.
    if let Some(history) = chat_obj.get("history").and_then(Value::as_object) {
        if let Some(msg_map) = history.get("messages").and_then(Value::as_object) {
            if !msg_map.is_empty() {
                if let Some(current_id) = history.get("currentId").and_then(Value::as_str).filter(|id| msg_map.contains_key(*id)) {
                    let mut cur = Some(current_id.to_string());
                    let mut seen = HashSet::new();
                    while let Some(id) = cur {
                        if !seen.insert(id.clone()) {
                            break;
                        }
                        if let Some(m) = msg_map.get(&id).and_then(Value::as_object) {
                            raw_messages.push(m);
                            cur = m.get("parentId").and_then(Value::as_str).filter(|p| msg_map.contains_key(*p)).map(String::from);
                        } else {
                            break;
                        }
                    }
                    raw_messages.reverse();
                } else {
                    let root_id = msg_map
                        .iter()
                        .find(|(_, node)| {
                            let p = node.get("parentId").and_then(Value::as_str);
                            p.is_none() || p.is_some_and(|pid| !msg_map.contains_key(pid))
                        })
                        .map(|(id, _)| id.clone());
                    let mut cur = root_id;
                    let mut seen = HashSet::new();
                    while let Some(id) = cur {
                        if !seen.insert(id.clone()) {
                            break;
                        }
                        if let Some(m) = msg_map.get(&id).and_then(Value::as_object) {
                            raw_messages.push(m);
                            cur = m
                                .get("childrenIds")
                                .and_then(Value::as_array)
                                .and_then(|children| children.iter().rev().find_map(Value::as_str))
                                .filter(|c| msg_map.contains_key(*c))
                                .map(String::from);
                        } else {
                            break;
                        }
                    }
                }
            }
        }
    }

    // Fallback: flat `messages` array (legacy Open WebUI or exports without history tree).
    if raw_messages.is_empty() {
        if let Some(arr) = chat_obj.get("messages").and_then(Value::as_array) {
            for entry in arr {
                if let Some(m) = entry.as_object() {
                    raw_messages.push(m);
                }
            }
        } else if !chat_obj.contains_key("history") {
            return Err("mancano i campi `history` o `messages` nella conversazione Open WebUI".into());
        }
    }

    let mut messages = Vec::with_capacity(raw_messages.len());
    for m in raw_messages {
        let role = normalize_role(m.get("role").and_then(Value::as_str).unwrap_or("assistant"));
        let content = extract_text_content(m.get("content"));
        let reasoning = m
            .get("reasoning")
            .or_else(|| m.get("reasoning_content"))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(String::from);
        if content.trim().is_empty() && reasoning.is_none() {
            continue;
        }
        let created_at = parse_timestamp(m.get("timestamp").or_else(|| m.get("created_at"))).unwrap_or_else(|| now.to_string());
        messages.push(ParsedImportMessage {
            original_id: m.get("id").and_then(Value::as_str).map(String::from),
            role,
            content,
            reasoning,
            tool_calls: None,
            tool_call_id: None,
            name: m.get("modelName").or_else(|| m.get("model")).and_then(Value::as_str).filter(|s| !s.is_empty()).map(String::from),
            attachments: None,
            created_at,
        });
    }

    let created_at = parse_timestamp(obj.get("created_at").or_else(|| chat_obj.get("timestamp")))
        .or_else(|| messages.first().map(|m| m.created_at.clone()))
        .unwrap_or_else(|| now.to_string());
    let updated_at = parse_timestamp(obj.get("updated_at"))
        .or_else(|| messages.last().map(|m| m.created_at.clone()))
        .unwrap_or_else(|| created_at.clone());
    let pinned_at = (obj.get("pinned").and_then(Value::as_bool) == Some(true)).then(|| updated_at.clone());
    let archived_at = (obj.get("archived").and_then(Value::as_bool) == Some(true)).then(|| updated_at.clone());
    let topic = obj
        .get("meta")
        .and_then(Value::as_object)
        .and_then(|m| m.get("tags"))
        .or_else(|| obj.get("tags"))
        .or_else(|| chat_obj.get("tags"))
        .and_then(Value::as_array)
        .and_then(|tags| tags.iter().find_map(Value::as_str))
        .map(|s| s.trim().chars().take(80).collect::<String>())
        .filter(|s| !s.is_empty());

    let raw_title = obj.get("title").or_else(|| chat_obj.get("title")).and_then(Value::as_str);
    let title = clean_title(raw_title, &messages);

    Ok(ParsedImportSession {
        original_id: obj.get("id").and_then(Value::as_str).map(String::from),
        title,
        created_at,
        updated_at,
        last_status: None,
        parent_id: None,
        fork_message_id: None,
        topic,
        pinned_at,
        archived_at,
        messages,
    })
}

struct MaterializedImportBatch {
    format: &'static str,
    items: Vec<(Session, Vec<ChatMessage>)>,
    failures: Vec<ChatImportFailure>,
}

fn materialize_batch(mut batch: ParsedImportBatch, target_agent_id: &str) -> MaterializedImportBatch {
    sanitize_imported(&mut batch);
    // Pre-assign fresh IDs so parent_id / fork_message_id within the same batch can be remapped cleanly.
    let mut session_id_map: HashMap<String, String> = HashMap::new();
    let mut message_id_map: HashMap<String, String> = HashMap::new();
    let mut fresh_session_ids: Vec<String> = Vec::with_capacity(batch.sessions.len());
    let mut fresh_message_ids: Vec<Vec<String>> = Vec::with_capacity(batch.sessions.len());

    for ps in &batch.sessions {
        let new_sid = new_id("ses");
        if let Some(old_sid) = &ps.original_id {
            session_id_map.insert(old_sid.clone(), new_sid.clone());
        }
        fresh_session_ids.push(new_sid);

        let mut mids = Vec::with_capacity(ps.messages.len());
        for pm in &ps.messages {
            let new_mid = new_id("msg");
            if let Some(old_mid) = &pm.original_id {
                message_id_map.insert(old_mid.clone(), new_mid.clone());
            }
            mids.push(new_mid);
        }
        fresh_message_ids.push(mids);
    }

    let mut items = Vec::with_capacity(batch.sessions.len());
    for (idx, ps) in batch.sessions.into_iter().enumerate() {
        let sid = fresh_session_ids[idx].clone();
        let remapped_parent = ps.parent_id.as_ref().and_then(|old| session_id_map.get(old)).cloned();
        let remapped_fork =
            if remapped_parent.is_some() { ps.fork_message_id.as_ref().and_then(|old| message_id_map.get(old)).cloned() } else { None };

        let session = Session {
            id: sid,
            title: ps.title,
            agent_id: target_agent_id.to_string(),
            created_at: ps.created_at,
            updated_at: ps.updated_at,
            last_status: ps.last_status,
            kind: "user".into(),
            parent_id: remapped_parent,
            fork_message_id: remapped_fork,
            topic: ps.topic,
            pinned_at: ps.pinned_at,
            archived_at: ps.archived_at,
            topic_suggestion: None,
            worktree: None,
            channel: None,
            profile: None,
            mode: None,
            routing_mode: None,
            inference_overrides: None,
            system_prompt: None,
            ephemeral: false,
        };

        let msgs: Vec<ChatMessage> = ps
            .messages
            .into_iter()
            .zip(fresh_message_ids[idx].iter())
            .map(|(pm, mid)| ChatMessage {
                id: mid.clone(),
                role: pm.role,
                content: pm.content,
                reasoning: pm.reasoning,
                tool_calls: pm.tool_calls,
                tool_call_id: pm.tool_call_id,
                name: pm.name,
                attachments: pm.attachments,
                created_at: pm.created_at,
                error_code: None,
                error_params: None,
            })
            .collect();

        items.push((session, msgs));
    }

    MaterializedImportBatch { format: batch.format, items, failures: batch.failures }
}

/// Assigns fresh session and message IDs to a parsed batch, remapping intra-batch parent/fork references,
/// and persists each session with its messages via `persist`.
pub fn materialize_and_persist<F>(batch: ParsedImportBatch, target_agent_id: &str, mut persist: F) -> ChatImportReport
where
    F: FnMut(&Session, &[ChatMessage]) -> Result<()>,
{
    let MaterializedImportBatch { format, items, mut failures } = materialize_batch(batch, target_agent_id);
    let mut sessions = Vec::with_capacity(items.len());
    for (idx, (session, msgs)) in items.into_iter().enumerate() {
        match persist(&session, &msgs) {
            Ok(()) => sessions.push(session),
            Err(e) => failures.push(ChatImportFailure { index: idx, title: Some(session.title), reason: e.to_string() }),
        }
    }
    let imported = sessions.len();
    let failed = failures.len();
    ChatImportReport { format: format.into(), imported, failed, sessions, failures }
}

/// Assigns fresh session and message IDs to a parsed batch, remapping intra-batch parent/fork references,
/// and persists the entire batch in a single call to `persist_batch`.
pub fn materialize_and_persist_batch<F>(batch: ParsedImportBatch, target_agent_id: &str, persist_batch: F) -> Result<ChatImportReport>
where
    F: FnOnce(&[(Session, Vec<ChatMessage>)]) -> Result<Vec<Result<()>>>,
{
    let MaterializedImportBatch { format, items, mut failures } = materialize_batch(batch, target_agent_id);
    let outcomes = persist_batch(&items)?;
    let mut sessions = Vec::with_capacity(items.len());
    for (idx, ((session, _), outcome)) in items.into_iter().zip(outcomes).enumerate() {
        match outcome {
            Ok(()) => sessions.push(session),
            Err(e) => failures.push(ChatImportFailure { index: idx, title: Some(session.title), reason: e.to_string() }),
        }
    }
    let imported = sessions.len();
    let failed = failures.len();
    Ok(ChatImportReport { format: format.into(), imported, failed, sessions, failures })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;
    use aiw_core::api::AttachmentKind;

    fn sample_session(id: &str, title: &str) -> Session {
        Session {
            id: id.into(),
            title: title.into(),
            agent_id: "operator".into(),
            created_at: "2026-06-01T10:00:00Z".into(),
            updated_at: "2026-06-01T10:05:00Z".into(),
            last_status: Some("succeeded".into()),
            kind: "user".into(),
            parent_id: None,
            fork_message_id: None,
            topic: Some("release".into()),
            pinned_at: Some("2026-06-01T10:06:00Z".into()),
            archived_at: None,
            topic_suggestion: None,
            worktree: None,
            channel: None,
            profile: None,
            mode: None,
            routing_mode: None,
            inference_overrides: None,
            system_prompt: None,
            ephemeral: false,
        }
    }

    fn sample_messages() -> Vec<ChatMessage> {
        vec![
            ChatMessage {
                id: "msg_1".into(),
                role: "user".into(),
                content: "Summarize the deployment checklist".into(),
                reasoning: None,
                tool_calls: None,
                tool_call_id: None,
                name: None,
                attachments: Some(vec![Attachment {
                    id: "att_1".into(),
                    name: "deploy.pdf".into(),
                    mime: "application/pdf".into(),
                    size: 1234,
                    kind: AttachmentKind::Document,
                }]),
                created_at: "2026-06-01T10:00:00Z".into(),
                error_code: None,
                error_params: None,
            },
            ChatMessage {
                id: "msg_2".into(),
                role: "assistant".into(),
                content: "Here are the 3 release steps.".into(),
                reasoning: Some("Check migrations first.".into()),
                tool_calls: Some(vec![ToolCall {
                    id: "tc_1".into(),
                    name: "read_file".into(),
                    arguments: "{\"path\":\"README.md\"}".into(),
                }]),
                tool_call_id: None,
                name: None,
                attachments: None,
                created_at: "2026-06-01T10:01:00Z".into(),
                error_code: None,
                error_params: None,
            },
            ChatMessage {
                id: "msg_err".into(),
                role: "system".into(),
                content: "internal transient error".into(),
                reasoning: None,
                tool_calls: None,
                tool_call_id: None,
                name: Some(RUN_ERROR_MESSAGE.into()),
                attachments: None,
                created_at: "2026-06-01T10:02:00Z".into(),
                error_code: None,
                error_params: None,
            },
        ]
    }

    #[test]
    fn single_export_formats_and_omits_run_error_in_readable_text() {
        let s = sample_session("ses_orig", "Release Plan 2026");
        let msgs = sample_messages();

        let md = export_single(&s, &msgs, ChatExportFormat::Markdown).unwrap();
        assert_eq!(md.file_name, "release-plan-2026.md");
        assert_eq!(md.mime_type, "text/markdown");
        assert!(md.content.contains("# Release Plan 2026"));
        assert!(md.content.contains("Summarize the deployment checklist"));
        assert!(md.content.contains("Check migrations first."));
        assert!(md.content.contains("deploy.pdf"));
        assert!(!md.content.contains("internal transient error"));

        // The stored cloud, cloud budget, and privacy notices are internal JSON: not part of the readable text.
        let mut with_notices = msgs.clone();
        for name in [aiw_core::api::CLOUD_NOTICE_MESSAGE, aiw_core::api::PRIVACY_NOTICE_MESSAGE, aiw_core::api::CLOUD_BUDGET_NOTICE_MESSAGE]
        {
            with_notices.push(ChatMessage { role: "system".into(), name: Some(name.into()), ..msgs[0].clone() });
            with_notices.last_mut().unwrap().content = format!("{{\"notice\":\"{name}\"}}");
        }
        for format in [ChatExportFormat::Markdown, ChatExportFormat::Text] {
            let out = export_single(&s, &with_notices, format).unwrap().content;
            assert!(!out.contains("notice"), "{out}");
        }

        let txt = export_single(&s, &msgs, ChatExportFormat::Text).unwrap();
        assert_eq!(txt.file_name, "release-plan-2026.txt");
        assert_eq!(txt.mime_type, "text/plain");
        assert!(txt.content.contains("Release Plan 2026"));
        assert!(txt.content.contains("Here are the 3 release steps."));
        assert!(!txt.content.contains("internal transient error"));
    }

    #[test]
    fn portable_export_round_trips_and_remaps_ids_and_branches_with_fts() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("aiw.db")).unwrap();

        let parent = sample_session("ses_parent", "Parent Chat");
        let parent_msgs = sample_messages();
        let mut child = sample_session("ses_child", "Branched Chat");
        child.parent_id = Some("ses_parent".into());
        child.fork_message_id = Some("msg_1".into());
        child.archived_at = Some("2026-06-02T00:00:00Z".into());
        let child_msgs = vec![ChatMessage {
            id: "msg_c1".into(),
            role: "user".into(),
            content: "UniqueQuantumPhrase for FTS".into(),
            reasoning: None,
            tool_calls: None,
            tool_call_id: None,
            name: None,
            attachments: None,
            created_at: "2026-06-01T11:00:00Z".into(),
            error_code: None,
            error_params: None,
        }];

        let bulk = export_bulk(vec![(parent.clone(), parent_msgs.clone()), (child.clone(), child_msgs.clone())]).unwrap();
        assert_eq!(bulk.session_count, 2);

        let parsed = parse_import_payload(&bulk.content).unwrap();
        assert_eq!(parsed.format, "aiw");
        let report = materialize_and_persist(parsed, "coder", |s, msgs| store.import_session_with_messages(s, msgs));
        assert_eq!(report.imported, 2);
        assert_eq!(report.failed, 0);

        let new_parent = &report.sessions[0];
        let new_child = &report.sessions[1];
        assert_ne!(new_parent.id, "ses_parent");
        assert_ne!(new_child.id, "ses_child");
        assert_eq!(new_parent.agent_id, "coder");
        assert_eq!(new_parent.title, "Parent Chat");
        assert_eq!(new_parent.topic.as_deref(), Some("release"));
        assert_eq!(new_parent.pinned_at.as_deref(), Some("2026-06-01T10:06:00Z"));
        assert_eq!(new_child.parent_id.as_deref(), Some(new_parent.id.as_str()));
        assert_eq!(new_child.archived_at.as_deref(), Some("2026-06-02T00:00:00Z"));

        let stored_parent_msgs = store.messages(&new_parent.id).unwrap();
        // The stored RUN_ERROR system message is not re-importable: an imported file cannot forge internal messages.
        assert_eq!(stored_parent_msgs.len(), 2);
        assert!(stored_parent_msgs.iter().all(|m| m.role != "system"));
        assert_ne!(stored_parent_msgs[0].id, "msg_1");
        assert_eq!(new_child.fork_message_id.as_deref(), Some(stored_parent_msgs[0].id.as_str()));
        assert_eq!(stored_parent_msgs[1].reasoning.as_deref(), Some("Check migrations first."));
        assert_eq!(stored_parent_msgs[1].tool_calls.as_ref().unwrap()[0].name, "read_file");

        // FTS5 indexed the imported messages automatically.
        let hits = store.sessions_query(Some("UniqueQuantumPhrase"), true, false).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, new_child.id);
    }

    #[test]
    fn imports_chatgpt_branched_tree_along_active_path() {
        let fixture = r#"[
          {
            "id": "conv-1",
            "title": "Rust Lifetimes",
            "create_time": 1710000000.0,
            "update_time": 1710000300.0,
            "current_node": "n4",
            "mapping": {
              "root": { "id": "root", "parent": null, "children": ["n1"], "message": null },
              "n1": {
                "id": "n1", "parent": "root", "children": ["n2", "n3"],
                "message": { "id": "m1", "author": { "role": "user" }, "create_time": 1710000010.0, "content": { "content_type": "text", "parts": ["Explain lifetimes"] } }
              },
              "n2": {
                "id": "n2", "parent": "n1", "children": [],
                "message": { "id": "m2", "author": { "role": "assistant" }, "create_time": 1710000020.0, "content": { "content_type": "text", "parts": ["Old abandoned branch"] } }
              },
              "n3": {
                "id": "n3", "parent": "n1", "children": ["n4"],
                "message": { "id": "m3", "author": { "role": "assistant" }, "create_time": 1710000030.0, "content": { "content_type": "text", "parts": ["Lifetimes track borrow scope."] } }
              },
              "n4": {
                "id": "n4", "parent": "n3", "children": [],
                "message": { "id": "m4", "author": { "role": "user" }, "create_time": 1710000040.0, "content": { "content_type": "text", "parts": ["Thanks!"] } }
              }
            }
          }
        ]"#;

        let batch = parse_import_payload(fixture).unwrap();
        assert_eq!(batch.format, "chatgpt");
        assert_eq!(batch.failures.len(), 0);
        assert_eq!(batch.sessions.len(), 1);
        let s = &batch.sessions[0];
        assert_eq!(s.title, "Rust Lifetimes");
        let contents: Vec<&str> = s.messages.iter().map(|m| m.content.as_str()).collect();
        assert_eq!(contents, vec!["Explain lifetimes", "Lifetimes track borrow scope.", "Thanks!"]);
    }

    #[test]
    fn imports_openwebui_standard_and_legacy_formats() {
        let standard = r#"[
          {
            "id": "ow-1",
            "title": "Open WebUI Standard",
            "created_at": 1710000000,
            "updated_at": 1710000500,
            "pinned": true,
            "archived": false,
            "meta": { "tags": ["migration"] },
            "chat": {
              "history": {
                "currentId": "b2",
                "messages": {
                  "a1": { "id": "a1", "parentId": null, "childrenIds": ["b1", "b2"], "role": "user", "content": "Hello OWUI", "timestamp": 1710000010 },
                  "b1": { "id": "b1", "parentId": "a1", "childrenIds": [], "role": "assistant", "content": "Inactive reply", "timestamp": 1710000020 },
                  "b2": { "id": "b2", "parentId": "a1", "childrenIds": [], "role": "assistant", "content": "Active reply", "timestamp": 1710000030 }
                }
              }
            }
          }
        ]"#;
        let batch = parse_import_payload(standard).unwrap();
        assert_eq!(batch.format, "openwebui");
        assert_eq!(batch.sessions.len(), 1);
        assert_eq!(batch.sessions[0].topic.as_deref(), Some("migration"));
        assert!(batch.sessions[0].pinned_at.is_some());
        let contents: Vec<&str> = batch.sessions[0].messages.iter().map(|m| m.content.as_str()).collect();
        assert_eq!(contents, vec!["Hello OWUI", "Active reply"]);

        let legacy = r#"{
          "id": "ow-legacy",
          "title": "Legacy Chat",
          "timestamp": 1710000000000,
          "messages": [
            { "role": "user", "content": "Legacy Q" },
            { "role": "assistant", "content": "Legacy A" }
          ]
        }"#;
        let legacy_batch = parse_import_payload(legacy).unwrap();
        assert_eq!(legacy_batch.format, "openwebui");
        assert_eq!(legacy_batch.sessions.len(), 1);
        assert_eq!(legacy_batch.sessions[0].messages.len(), 2);
        assert_eq!(legacy_batch.sessions[0].messages[1].content, "Legacy A");
    }

    #[test]
    fn rejects_malformed_unsupported_and_oversized_payloads() {
        assert!(parse_import_payload("{not valid json").is_err());
        assert!(parse_import_payload("{\"foo\": \"bar\"}").is_err());
        assert!(parse_import_payload("[]").is_err());
        let huge = "a".repeat(CHAT_IMPORT_MAX_BYTES + 1);
        assert!(parse_import_payload(&huge).is_err());
    }

    #[tokio::test]
    async fn export_all_sessions_uses_constant_query_count_and_preserves_order_and_redaction() {
        use std::sync::{Arc, Mutex};

        let (e, _d, _w) = crate::tests::engine(vec![]).await;
        let store = &e.0.store;
        // Warm the redactor secret cache so query counts measure only the export SQLite queries.
        let _ = e.redactor();

        // Seed excluded sessions: internal, proactive prefix, and archived.
        let mut internal = sample_session("ses_internal", "Internal Thread");
        internal.kind = "internal".into();
        store.upsert_session(&internal).unwrap();
        let mut proactive = sample_session("ses_proactive", "Proactive Thread");
        proactive.agent_id = format!("{}operator", crate::proactive::PROACTIVE_PREFIX);
        proactive.kind = "user".into(); // even if kind were 'user', agent_id LIKE 'proactive:%' must exclude it
        store.upsert_session(&proactive).unwrap();
        let mut archived = sample_session("ses_archived", "Archived Thread");
        archived.archived_at = Some("2026-06-05T00:00:00Z".into());
        archived.updated_at = "2026-06-05T00:00:00Z".into();
        store.upsert_session(&archived).unwrap();

        // When no active user sessions are eligible, export executes only 1 query (sessions) and skips messages.
        store.reset_query_count();
        let empty = e.export_all_sessions(false).unwrap();
        assert_eq!(empty.session_count, 0);
        assert_eq!(store.query_count(), 1, "empty export must execute only 1 SQLite query");

        // Seed 2 eligible sessions with distinct updated_at timestamps and a secret in title & messages.
        let secret = "sk-abcdefghijklmnopqrstuvwxyz0123456789";
        let seed_session = |idx: usize, title: &str, updated_at: &str, msg_count: usize| {
            let mut s = sample_session(&format!("ses_u_{idx:03}"), title);
            s.updated_at = updated_at.into();
            store.upsert_session(&s).unwrap();
            let msgs: Vec<ChatMessage> = (0..msg_count)
                .map(|m| ChatMessage {
                    id: format!("msg_u_{idx:03}_{m:03}"),
                    role: if m % 2 == 0 { "user" } else { "assistant" }.into(),
                    content: if m == 0 { format!("session {idx} msg {m} key={secret}") } else { format!("session {idx} msg {m}") },
                    reasoning: None,
                    tool_calls: None,
                    tool_call_id: None,
                    name: None,
                    attachments: None,
                    created_at: updated_at.into(),
                    error_code: None,
                    error_params: None,
                })
                .collect();
            store.append_messages(&s.id, &msgs).unwrap();
        };

        seed_session(1, &format!("Older secret {secret}"), "2026-06-01T10:00:00Z", 3);
        seed_session(2, "Newer Chat", "2026-06-02T10:00:00Z", 3);

        let sql_log = Arc::new(Mutex::new(Vec::<String>::new()));
        store.trace_sql(Some(sql_log.clone()));
        store.reset_query_count();
        let small = e.export_all_sessions(false).unwrap();
        let queries_small = store.query_count();
        store.trace_sql(None);

        assert_eq!(small.session_count, 2);
        assert_eq!(queries_small, 2, "export_all_sessions must run at most 2 SQLite queries");
        assert_eq!(sql_log.lock().unwrap().len(), 2, "SQLite trace must show exactly 2 statements");
        assert!(!small.content.contains(secret), "exported JSON must redact secrets in titles and messages");

        let parsed_small: PortableChatExport = serde_json::from_str(&small.content).unwrap();
        assert_eq!(parsed_small.schema, PORTABLE_EXPORT_SCHEMA);
        assert_eq!(parsed_small.sessions.len(), 2);
        // Preserves updated_at DESC session ordering.
        assert_eq!(parsed_small.sessions[0].id, "ses_u_002");
        assert_eq!(parsed_small.sessions[1].id, "ses_u_001");
        // Preserves seq ASC message ordering.
        let m_ids: Vec<&str> = parsed_small.sessions[0].messages.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(m_ids, vec!["msg_u_002_000", "msg_u_002_001", "msg_u_002_002"]);

        // Grow to 30 eligible sessions and verify query count remains constant (2).
        for idx in 3..=30 {
            seed_session(idx, &format!("Session {idx}"), &format!("2026-06-03T10:{idx:02}:00Z"), 5);
        }

        store.reset_query_count();
        let large = e.export_all_sessions(false).unwrap();
        let queries_large = store.query_count();
        assert_eq!(large.session_count, 30);
        assert_eq!(
            queries_large, queries_small,
            "export_all_sessions must execute a constant number of SQLite queries regardless of session count"
        );

        // include_archived=true includes the archived session, still excludes internal & proactive, and runs 2 queries.
        store.reset_query_count();
        let with_archived = e.export_all_sessions(true).unwrap();
        assert_eq!(store.query_count(), 2);
        assert_eq!(with_archived.session_count, 31);
        let parsed_arch: PortableChatExport = serde_json::from_str(&with_archived.content).unwrap();
        assert!(parsed_arch.sessions.iter().any(|s| s.id == "ses_archived"));
        assert!(parsed_arch.sessions.iter().all(|s| s.id != "ses_internal" && s.id != "ses_proactive"));
    }

    #[tokio::test]
    async fn import_sessions_commits_batch_in_one_transaction_and_isolates_failures_via_savepoint() {
        use aiw_core::api::ChatImportRequest;
        use std::sync::{Arc, Mutex};

        // Part 1: Store-level batch import with mid-session duplicate message ID failure.
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("batch.db")).unwrap();

        let mk_msg = |id: &str, content: &str| ChatMessage {
            id: id.into(),
            role: "user".into(),
            content: content.into(),
            reasoning: None,
            tool_calls: None,
            tool_call_id: None,
            name: None,
            attachments: None,
            created_at: "2026-06-01T10:00:00Z".into(),
            error_code: None,
            error_params: None,
        };

        let s1 = sample_session("ses_batch_1", "Batch One");
        let m1 = vec![mk_msg("msg_shared", "AlphaCommittedToken")];
        let s2 = sample_session("ses_batch_2", "Batch Two Failing");
        // First message inserts cleanly, second collides with `msg_shared` from session 1.
        let m2 = vec![mk_msg("msg_s2_first", "RolledBackSession2Token"), mk_msg("msg_shared", "DuplicateCollision")];
        let s3 = sample_session("ses_batch_3", "Batch Three");
        let m3 = vec![mk_msg("msg_s3_1", "GammaCommittedToken")];

        let sql_log = Arc::new(Mutex::new(Vec::<String>::new()));
        store.trace_sql(Some(sql_log.clone()));
        let outcomes = store.import_sessions_with_messages(&[(s1, m1), (s2, m2), (s3, m3)]).unwrap();
        store.trace_sql(None);

        assert_eq!(outcomes.len(), 3);
        assert!(outcomes[0].is_ok());
        assert!(outcomes[1].is_err(), "duplicate message ID must fail session 2");
        assert!(outcomes[2].is_ok());

        {
            let traced = sql_log.lock().unwrap();
            let begins = traced.iter().filter(|s| s.to_uppercase().starts_with("BEGIN")).count();
            let commits = traced.iter().filter(|s| s.to_uppercase().starts_with("COMMIT")).count();
            let savepoints = traced.iter().filter(|s| s.to_uppercase().starts_with("SAVEPOINT")).count();
            assert_eq!(begins, 1, "batch import must open a single outer transaction");
            assert_eq!(commits, 1, "batch import must commit once for the entire batch");
            assert_eq!(savepoints, 3, "each session in the batch must be wrapped in a SAVEPOINT");
        }

        // Session 1 and 3 are committed and FTS-searchable; session 2 and its first message are rolled back completely.
        assert!(store.session("ses_batch_1").is_ok());
        assert!(store.session("ses_batch_2").is_err(), "failed session must be rolled back");
        assert!(store.session("ses_batch_3").is_ok());
        assert!(store.messages("ses_batch_2").unwrap().is_empty());
        assert_eq!(store.sessions_query(Some("AlphaCommittedToken"), true, true).unwrap().len(), 1);
        assert_eq!(store.sessions_query(Some("GammaCommittedToken"), true, true).unwrap().len(), 1);
        assert_eq!(
            store.sessions_query(Some("RolledBackSession2Token"), true, true).unwrap().len(),
            0,
            "FTS5 entry from rolled-back savepoint must not persist"
        );

        // Part 2: Engine::import_sessions end-to-end with a failing session isolated into ChatImportReport.failures.
        let (e, _d, _w) = crate::tests::engine(vec![]).await;
        e.0.store.exec_test_sql(
            "CREATE TRIGGER test_reject_broken_session
             BEFORE INSERT ON sessions
             WHEN NEW.title = 'Broken Session'
             BEGIN
                 SELECT RAISE(ABORT, 'injected session failure');
             END;",
        );

        let payload = export_bulk(vec![
            (sample_session("orig_1", "Good Alpha"), vec![mk_msg("om_1", "EngineAlphaFtsToken")]),
            (sample_session("orig_2", "Broken Session"), vec![mk_msg("om_2", "EngineBrokenFtsToken")]),
            (sample_session("orig_3", "Good Gamma"), vec![mk_msg("om_3", "EngineGammaFtsToken")]),
        ])
        .unwrap();

        let eng_log = Arc::new(Mutex::new(Vec::<String>::new()));
        e.0.store.trace_sql(Some(eng_log.clone()));
        let report = e.import_sessions(&ChatImportRequest { content: payload.content, agent_id: Some("operator".into()) }).unwrap();
        e.0.store.trace_sql(None);

        assert_eq!(report.imported, 2);
        assert_eq!(report.failed, 1);
        assert_eq!(report.sessions.len(), 2);
        assert_eq!(report.failures.len(), 1);
        assert_eq!(report.failures[0].index, 1);
        assert_eq!(report.failures[0].title.as_deref(), Some("Broken Session"));
        assert!(report.failures[0].reason.contains("injected session failure"));

        let eng_traced = eng_log.lock().unwrap();
        assert_eq!(eng_traced.iter().filter(|s| s.to_uppercase().starts_with("BEGIN")).count(), 1);
        assert_eq!(eng_traced.iter().filter(|s| s.to_uppercase().starts_with("COMMIT")).count(), 1);
        assert_eq!(eng_traced.iter().filter(|s| s.to_uppercase().starts_with("SAVEPOINT")).count(), 3);

        // Committed sessions are immediately searchable via FTS5; rolled-back session is not.
        assert_eq!(e.0.store.sessions_query(Some("EngineAlphaFtsToken"), true, false).unwrap().len(), 1);
        assert_eq!(e.0.store.sessions_query(Some("EngineGammaFtsToken"), true, false).unwrap().len(), 1);
        assert_eq!(e.0.store.sessions_query(Some("EngineBrokenFtsToken"), true, false).unwrap().len(), 0);
    }
}
