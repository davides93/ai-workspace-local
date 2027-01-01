//! OpenAI Responses API gateway (`POST /v1/responses`, `GET /v1/responses/{id}`,
//! `DELETE /v1/responses/{id}`).
//!
//! Translates Responses API payloads (`input`, `instructions`, `tools`, `text.format`,
//! `reasoning.effort`, `previous_response_id`, `store`) onto the workspace's [`ChatRequest`]
//! / [`ChatDelta`] pipeline, streams ordered `response.*` SSE events, and persists completed
//! responses in local SQLite storage unless `store: false`.

use crate::extract::{ApiRejection, Json, Path, RequestStarted};
use crate::gateway_logs::{
    capture_if_enabled, compute_tokens_per_sec, sanitize_headers, GatewayLogEntry, GatewayLogStore, GatewayProtocol, StreamTracker,
};
use crate::{ApiError, AppState, AuthContext};
use aiw_core::Error;
use aiw_engine::oai_responses::StoredResponse;
use aiw_engine::tokens::{TokenKind, OWNER_ID};
use aiw_engine::Engine;
use aiw_runtimes::{
    ChatDelta, ChatRequest, ContentPart, ImageUrl, JsonSchemaFormat, Msg, MsgContent, OaiFunctionCall, OaiToolCall, ResponseFormat,
    ThinkingRequest, ToolSpec,
};
use axum::extract::State;
use axum::http::{HeaderMap, Uri};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::Extension;
use futures::StreamExt;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::time::Instant;
use tokio_util::sync::CancellationToken;

/// Parsed fields of a `POST /v1/responses` request.
#[derive(Debug, Clone)]
pub struct ParsedRequest {
    pub chat: ChatRequest,
    /// Conversation messages excluding ephemeral `instructions` (prior turns + current input).
    pub history_messages: Vec<Msg>,
    pub instructions: Option<String>,
    pub previous_response_id: Option<String>,
    pub store: bool,
    pub stream: bool,
    pub reasoning_effort: Option<String>,
    pub text_format: Value,
    /// `tools` and `tool_choice` as the response repeats them.
    pub tools_echo: Vec<Value>,
    pub tool_choice: &'static str,
    pub metadata: Value,
}

fn invalid(msg: impl Into<String>) -> Error {
    Error::Invalid(msg.into())
}

/// An optional boolean: absent or `null` is `default`, anything else that is not a boolean is refused (`"store": "false"`
/// must not store).
fn parse_bool(body: &Value, key: &str, default: bool) -> Result<bool, Error> {
    match body.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(invalid(format!("`{key}` deve essere true o false"))),
    }
}

fn parse_max_output_tokens(body: &Value) -> Result<Option<u32>, Error> {
    match body.get("max_output_tokens") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => match v.as_u64().and_then(|n| u32::try_from(n).ok()).filter(|n| *n > 0) {
            Some(n) => Ok(Some(n)),
            None => Err(invalid(format!("`max_output_tokens` deve essere un intero tra 1 e {}", u32::MAX))),
        },
    }
}

/// The runtimes take no `tool_choice`: the model decides (`auto`), or gets no tool at all (`none`).
fn parse_tool_choice(body: &Value) -> Result<&'static str, Error> {
    match body.get("tool_choice") {
        None | Some(Value::Null) => Ok("auto"),
        Some(Value::String(s)) if s == "auto" => Ok("auto"),
        Some(Value::String(s)) if s == "none" => Ok("none"),
        Some(Value::String(_)) => Err(invalid("`tool_choice` non supportato su /v1/responses (valori supportati: auto, none)")),
        Some(_) => Err(invalid("`tool_choice` non può imporre un tool su /v1/responses (valori supportati: auto, none)")),
    }
}

fn parse_reasoning_effort(body: &Value) -> Result<(Option<ThinkingRequest>, Option<String>), Error> {
    let Some(reasoning) = body.get("reasoning") else {
        return Ok((None, None));
    };
    if reasoning.is_null() {
        return Ok((None, None));
    }
    let obj = reasoning.as_object().ok_or_else(|| invalid("`reasoning` deve essere un oggetto"))?;
    let Some(effort_val) = obj.get("effort") else {
        return Ok((None, None));
    };
    if effort_val.is_null() {
        return Ok((None, None));
    }
    let effort = effort_val.as_str().ok_or_else(|| invalid("`reasoning.effort` deve essere una stringa"))?;
    let thinking = match effort {
        "none" => ThinkingRequest { enabled: false, deep: false, budget: None },
        "low" => ThinkingRequest { enabled: true, deep: false, budget: Some(1024) },
        "medium" => ThinkingRequest { enabled: true, deep: false, budget: Some(2048) },
        "high" => ThinkingRequest { enabled: true, deep: true, budget: Some(8192) },
        other => {
            return Err(invalid(format!("`reasoning.effort` non valido: '{other}' (valori supportati: none, low, medium, high)")));
        }
    };
    Ok((Some(thinking), Some(effort.to_string())))
}

fn parse_text_format(body: &Value) -> Result<(Option<ResponseFormat>, Value), Error> {
    let default_fmt = json!({"type": "text"});
    let Some(text) = body.get("text") else {
        return Ok((None, default_fmt));
    };
    if text.is_null() {
        return Ok((None, default_fmt));
    }
    let text_obj = text.as_object().ok_or_else(|| invalid("`text` deve essere un oggetto"))?;
    let Some(fmt) = text_obj.get("format") else {
        return Ok((None, default_fmt));
    };
    if fmt.is_null() {
        return Ok((None, default_fmt));
    }
    let obj = fmt.as_object().ok_or_else(|| invalid("`text.format` deve essere un oggetto"))?;
    let kind = obj.get("type").and_then(Value::as_str).ok_or_else(|| invalid("`text.format.type` mancante"))?;
    let rf = match kind {
        "text" => ResponseFormat::Text,
        "json_object" => ResponseFormat::JsonObject,
        "json_schema" => {
            // Responses API places name/schema/description/strict directly on `text.format`,
            // while Chat Completions nests them under `json_schema`. Accept flat format and
            // fall back to nested if present.
            let src = obj.get("json_schema").and_then(Value::as_object).unwrap_or(obj);
            let name = src
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| invalid("`text.format.name` è obbligatorio per json_schema"))?
                .to_string();
            let schema = src.get("schema").cloned().ok_or_else(|| invalid("`text.format.schema` è obbligatorio per json_schema"))?;
            let description = src.get("description").and_then(Value::as_str).map(String::from);
            let strict = src.get("strict").and_then(Value::as_bool);
            ResponseFormat::JsonSchema { json_schema: JsonSchemaFormat { name, description, schema, strict } }
        }
        other => {
            return Err(invalid(format!("`text.format.type` non supportato: '{other}' (supportati: text, json_object, json_schema)")));
        }
    };
    rf.validate().map_err(invalid)?;
    Ok((Some(rf), fmt.clone()))
}

/// The tools for the model, and the same ones as the response repeats them (always in the flat form).
fn parse_tools(body: &Value) -> Result<(Vec<ToolSpec>, Vec<Value>), Error> {
    let Some(tools_val) = body.get("tools") else {
        return Ok(Default::default());
    };
    if tools_val.is_null() {
        return Ok(Default::default());
    }
    let arr = tools_val.as_array().ok_or_else(|| invalid("`tools` deve essere un array"))?;
    let mut out = Vec::with_capacity(arr.len());
    let mut echo = Vec::with_capacity(arr.len());
    for tool in arr {
        let obj = tool.as_object().ok_or_else(|| invalid("ogni elemento di `tools` deve essere un oggetto"))?;
        let kind = obj.get("type").and_then(Value::as_str).unwrap_or_default();
        if kind != "function" {
            return Err(invalid(format!("tipo di tool non supportato su /v1/responses: '{kind}' (è supportato solo type='function')")));
        }
        // Responses API uses flat `{type: "function", name, description, parameters}`;
        // fall back to nested `{type: "function", function: {...}}` if supplied.
        let src = obj.get("function").and_then(Value::as_object).unwrap_or(obj);
        let name = src
            .get("name")
            .and_then(Value::as_str)
            .filter(|n| !n.trim().is_empty())
            .ok_or_else(|| invalid("tool di tipo `function` richiede `name` non vuoto"))?;
        let description = src.get("description").and_then(Value::as_str).unwrap_or_default();
        let parameters = src.get("parameters").cloned().unwrap_or_else(|| json!({"type": "object", "properties": {}}));
        echo.push(json!({
            "type": "function",
            "name": name,
            "description": description,
            "parameters": parameters,
            "strict": src.get("strict").and_then(Value::as_bool),
        }));
        out.push(ToolSpec::function(name, description, parameters));
    }
    Ok((out, echo))
}

fn extract_image_url(item: &Value) -> Result<String, Error> {
    let url = match item.get("image_url") {
        Some(Value::String(s)) if !s.trim().is_empty() => s.clone(),
        Some(Value::Object(o)) => o
            .get("url")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| invalid("`input_image.image_url.url` mancante"))?
            .to_string(),
        _ => return Err(invalid("`input_image` richiede `image_url`")),
    };
    Ok(url)
}

fn parse_content_parts(content: &Value) -> Result<Option<MsgContent>, Error> {
    match content {
        Value::Null => Ok(None),
        Value::String(s) => Ok(Some(MsgContent::Text(s.clone()))),
        Value::Array(arr) => {
            let mut parts = Vec::new();
            for p in arr {
                match p.get("type").and_then(Value::as_str) {
                    Some("input_text") | Some("output_text") | Some("text") => {
                        let text = p.get("text").and_then(Value::as_str).unwrap_or_default().to_string();
                        parts.push(ContentPart::Text { text });
                    }
                    Some("input_image") => {
                        let url = extract_image_url(p)?;
                        parts.push(ContentPart::ImageUrl { image_url: ImageUrl { url } });
                    }
                    Some("refusal") => {
                        if let Some(r) = p.get("refusal").and_then(Value::as_str) {
                            parts.push(ContentPart::Text { text: r.to_string() });
                        }
                    }
                    Some(other) => {
                        return Err(invalid(format!("tipo di contenuto non supportato in `message.content`: '{other}'")));
                    }
                    None => {
                        return Err(invalid("elemento in `message.content` privo di `type`"));
                    }
                }
            }
            if parts.is_empty() {
                return Ok(None);
            }
            let only_text = parts.iter().all(|p| matches!(p, ContentPart::Text { .. }));
            if only_text {
                let joined = parts
                    .into_iter()
                    .filter_map(|p| if let ContentPart::Text { text } = p { Some(text) } else { None })
                    .collect::<Vec<_>>()
                    .join("\n");
                Ok(Some(MsgContent::Text(joined)))
            } else {
                Ok(Some(MsgContent::Parts(parts)))
            }
        }
        _ => Err(invalid("`message.content` deve essere una stringa o un array")),
    }
}

fn push_function_call(messages: &mut Vec<Msg>, tool_names: &mut HashMap<String, String>, item: &Value) -> Result<(), Error> {
    let call_id = item
        .get("call_id")
        .or_else(|| item.get("id"))
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| invalid("`function_call` richiede `call_id`"))?
        .to_string();
    let name = item
        .get("name")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| invalid("`function_call` richiede `name`"))?
        .to_string();
    let arguments = match item.get("arguments") {
        Some(Value::String(s)) => s.clone(),
        Some(v) if !v.is_null() => v.to_string(),
        _ => "{}".to_string(),
    };
    tool_names.insert(call_id.clone(), name.clone());
    let tc = OaiToolCall { id: call_id, kind: "function".into(), function: OaiFunctionCall { name, arguments } };
    if let Some(last) = messages.last_mut().filter(|m| m.role == "assistant") {
        last.tool_calls.get_or_insert_with(Vec::new).push(tc);
    } else {
        messages.push(Msg { role: "assistant".into(), content: None, tool_calls: Some(vec![tc]), ..Default::default() });
    }
    Ok(())
}

fn parse_input_items(input: &Value, tool_names: &mut HashMap<String, String>) -> Result<Vec<Msg>, Error> {
    match input {
        Value::String(s) => Ok(vec![Msg::user(s.clone())]),
        Value::Array(items) => {
            if items.is_empty() {
                return Err(invalid("`input` non può essere vuoto"));
            }
            let mut messages = Vec::new();
            for item in items {
                let obj = item.as_object().ok_or_else(|| invalid("ogni elemento di `input` deve essere un oggetto"))?;
                let item_type = obj.get("type").and_then(Value::as_str);
                match item_type {
                    Some("message") | None if obj.contains_key("role") => {
                        let role = match obj.get("role").and_then(Value::as_str).unwrap_or("user") {
                            "developer" => "system",
                            "system" => "system",
                            "assistant" => "assistant",
                            "user" => "user",
                            other => return Err(invalid(format!("ruolo messaggio non valido: '{other}'"))),
                        };
                        let content = parse_content_parts(obj.get("content").unwrap_or(&Value::Null))?;
                        messages.push(Msg { role: role.into(), content, ..Default::default() });
                    }
                    Some("input_text") => {
                        let text = obj.get("text").and_then(Value::as_str).ok_or_else(|| invalid("`input_text` richiede `text`"))?;
                        messages.push(Msg::user(text));
                    }
                    Some("input_image") => {
                        let url = extract_image_url(item)?;
                        messages.push(Msg {
                            role: "user".into(),
                            content: Some(MsgContent::Parts(vec![ContentPart::ImageUrl { image_url: ImageUrl { url } }])),
                            ..Default::default()
                        });
                    }
                    Some("function_call") => {
                        push_function_call(&mut messages, tool_names, item)?;
                    }
                    Some("function_call_output") => {
                        let call_id = obj
                            .get("call_id")
                            .and_then(Value::as_str)
                            .filter(|s| !s.trim().is_empty())
                            .ok_or_else(|| invalid("`function_call_output` richiede `call_id`"))?;
                        let output_str = match obj.get("output") {
                            Some(Value::String(s)) => s.clone(),
                            Some(v) if !v.is_null() => v.to_string(),
                            _ => String::new(),
                        };
                        let name = tool_names.get(call_id).cloned().unwrap_or_default();
                        messages.push(Msg::tool(call_id, name, output_str));
                    }
                    Some("reasoning") => {
                        // Reasoning output items replayed by a client are ignored for prompt reconstruction.
                    }
                    Some(other) => {
                        return Err(invalid(format!("tipo di elemento non supportato in `input`: '{other}'")));
                    }
                    None => {
                        return Err(invalid("elemento di `input` privo di `type` o `role`"));
                    }
                }
            }
            Ok(messages)
        }
        _ => Err(invalid("`input` è obbligatorio e deve essere una stringa o un array")),
    }
}

/// Translates an OpenAI Responses API request into a [`ParsedRequest`] containing a [`ChatRequest`].
pub fn to_chat_request(body: &Value, model: &str, prior_messages: Vec<Msg>) -> Result<ParsedRequest, Error> {
    if parse_bool(body, "background", false)? {
        return Err(invalid("la modalità `background: true` non è supportata"));
    }

    let (thinking, reasoning_effort) = parse_reasoning_effort(body)?;
    let (response_format, text_format) = parse_text_format(body)?;
    let (mut tools, tools_echo) = parse_tools(body)?;
    let tool_choice = parse_tool_choice(body)?;
    if tool_choice == "none" {
        tools.clear();
    }

    let mut tool_names = HashMap::new();
    for m in &prior_messages {
        if let Some(calls) = &m.tool_calls {
            for c in calls {
                tool_names.insert(c.id.clone(), c.function.name.clone());
            }
        }
    }

    let input = body.get("input").ok_or_else(|| invalid("`input` mancante"))?;
    let new_messages = parse_input_items(input, &mut tool_names)?;

    let mut history_messages = prior_messages;
    history_messages.extend(new_messages);

    let instructions = body.get("instructions").and_then(Value::as_str).filter(|s| !s.is_empty()).map(String::from);

    let mut chat_messages = Vec::with_capacity(history_messages.len() + usize::from(instructions.is_some()));
    if let Some(inst) = &instructions {
        chat_messages.push(Msg::system(inst.clone()));
    }
    chat_messages.extend(history_messages.iter().cloned());

    let previous_response_id = body.get("previous_response_id").and_then(Value::as_str).filter(|s| !s.trim().is_empty()).map(String::from);

    let store = parse_bool(body, "store", true)?;
    let stream = parse_bool(body, "stream", false)?;
    let metadata = body.get("metadata").filter(|v| v.is_object()).cloned().unwrap_or_else(|| json!({}));

    let chat = ChatRequest {
        model: model.to_string(),
        messages: chat_messages,
        tools,
        temperature: body.get("temperature").and_then(Value::as_f64),
        top_p: body.get("top_p").and_then(Value::as_f64),
        max_tokens: parse_max_output_tokens(body)?,
        stop: Vec::new(),
        thinking,
        response_format,
    };

    Ok(ParsedRequest {
        chat,
        history_messages,
        instructions,
        previous_response_id,
        store,
        stream,
        reasoning_effort,
        text_format,
        tools_echo,
        tool_choice,
        metadata,
    })
}

#[derive(Debug, Clone)]
struct ResponseMeta {
    id: String,
    /// Id of the token that asked (see [`caller_id`]).
    owner: String,
    model: String,
    created_at: i64,
    instructions: Option<String>,
    previous_response_id: Option<String>,
    max_output_tokens: Option<u32>,
    temperature: Option<f64>,
    top_p: Option<f64>,
    store: bool,
    reasoning_effort: Option<String>,
    text_format: Value,
    tools: Vec<Value>,
    tool_choice: &'static str,
    metadata: Value,
}

impl ResponseMeta {
    fn build_object(&self, status: &str, output: &[Value], output_text: &str, usage: Option<(u64, u64)>, error: Option<&str>) -> Value {
        let usage_val = usage.map(|(inp, out)| {
            json!({
                "input_tokens": inp,
                "input_tokens_details": {"cached_tokens": 0},
                "output_tokens": out,
                "output_tokens_details": {"reasoning_tokens": 0},
                "total_tokens": inp + out,
            })
        });
        let incomplete_details = if status == "incomplete" { json!({"reason": "max_output_tokens"}) } else { Value::Null };
        let error_val = error.map(|msg| json!({"code": "server_error", "message": msg}));
        json!({
            "id": self.id,
            "object": "response",
            "created_at": self.created_at,
            "status": status,
            "error": error_val,
            "incomplete_details": incomplete_details,
            "instructions": self.instructions,
            "max_output_tokens": self.max_output_tokens,
            "model": self.model,
            "output": output,
            "output_text": output_text,
            "parallel_tool_calls": true,
            "previous_response_id": self.previous_response_id,
            "reasoning": {
                "effort": self.reasoning_effort,
                "summary": Value::Null,
            },
            "store": self.store,
            "temperature": self.temperature,
            "text": {
                "format": self.text_format,
            },
            "tool_choice": self.tool_choice,
            "tools": self.tools,
            "top_p": self.top_p,
            "usage": usage_val,
            "metadata": self.metadata,
        })
    }
}

fn assistant_msg_from_output(text: &str, calls: &[(String, String, String)]) -> Option<Msg> {
    let tool_calls: Vec<OaiToolCall> = calls
        .iter()
        .map(|(call_id, name, args)| OaiToolCall {
            id: call_id.clone(),
            kind: "function".into(),
            function: OaiFunctionCall { name: name.clone(), arguments: args.clone() },
        })
        .collect();
    if text.is_empty() && tool_calls.is_empty() {
        return None;
    }
    Some(Msg {
        role: "assistant".into(),
        content: (!text.is_empty()).then(|| MsgContent::Text(text.to_string())),
        tool_calls: (!tool_calls.is_empty()).then_some(tool_calls),
        ..Default::default()
    })
}

fn response_status(finish_reason: Option<&str>) -> &'static str {
    match finish_reason {
        Some("length") => "incomplete",
        _ => "completed",
    }
}

#[derive(Debug, Clone)]
struct OpenToolCall {
    output_index: usize,
    item_id: String,
    call_id: String,
    name: String,
    arguments: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ActiveItem {
    Reasoning { output_index: usize, item_id: String },
    Message { output_index: usize, item_id: String },
}

/// Output of [`StreamEncoder::finish`]: the SSE events of the last items and the assembled response record fields.
pub struct StreamFinished {
    pub events: Vec<(String, Value)>,
    pub response: Value,
    pub output: Vec<Value>,
    pub assistant_msg: Option<Msg>,
}

/// Incremental encoder from [`ChatDelta`] to OpenAI Responses API SSE events (`(event_name, data)` pairs).
pub struct StreamEncoder {
    meta: ResponseMeta,
    seq: u64,
    next_output_index: usize,
    active: Option<ActiveItem>,
    /// Text of the open reasoning or message item.
    item_buf: String,
    /// Text of all the messages.
    text_buf: String,
    tool_calls: BTreeMap<usize, OpenToolCall>,
    /// Finished items with their `output_index`.
    completed_output: Vec<(usize, Value)>,
    input_tokens: u64,
    output_tokens: u64,
    finish_reason: Option<String>,
}

impl StreamEncoder {
    fn new(meta: ResponseMeta, estimated_input_tokens: u64) -> Self {
        Self {
            meta,
            seq: 0,
            next_output_index: 0,
            active: None,
            item_buf: String::new(),
            text_buf: String::new(),
            tool_calls: BTreeMap::new(),
            completed_output: Vec::new(),
            input_tokens: estimated_input_tokens,
            output_tokens: 0,
            finish_reason: None,
        }
    }

    fn emit(&mut self, event: &str, mut payload: Value) -> (String, Value) {
        let seq = self.seq;
        self.seq += 1;
        payload["type"] = json!(event);
        payload["sequence_number"] = json!(seq);
        (event.to_string(), payload)
    }

    pub fn start(&mut self) -> Vec<(String, Value)> {
        let initial = self.meta.build_object("in_progress", &[], "", None, None);
        vec![self.emit("response.created", json!({"response": initial})), self.emit("response.in_progress", json!({"response": initial}))]
    }

    fn close_active(&mut self, out: &mut Vec<(String, Value)>) {
        match self.active.take() {
            Some(ActiveItem::Reasoning { output_index, item_id }) => {
                let text = std::mem::take(&mut self.item_buf);
                let part = json!({"type": "reasoning_text", "text": text});
                let item = json!({
                    "id": item_id,
                    "type": "reasoning",
                    "status": "completed",
                    "summary": [],
                    "content": [part.clone()],
                });
                out.push(self.emit(
                    "response.reasoning_text.done",
                    json!({"item_id": item_id, "output_index": output_index, "content_index": 0, "text": text}),
                ));
                out.push(self.emit(
                    "response.content_part.done",
                    json!({"item_id": item_id, "output_index": output_index, "content_index": 0, "part": part}),
                ));
                out.push(self.emit("response.output_item.done", json!({"output_index": output_index, "item": item})));
                self.completed_output.push((output_index, item));
            }
            Some(ActiveItem::Message { output_index, item_id }) => {
                let text = std::mem::take(&mut self.item_buf);
                let part = json!({"type": "output_text", "text": text, "annotations": []});
                let item = json!({
                    "id": item_id,
                    "type": "message",
                    "status": "completed",
                    "role": "assistant",
                    "content": [part.clone()],
                });
                out.push(self.emit(
                    "response.output_text.done",
                    json!({"item_id": item_id, "output_index": output_index, "content_index": 0, "text": text}),
                ));
                out.push(self.emit(
                    "response.content_part.done",
                    json!({"item_id": item_id, "output_index": output_index, "content_index": 0, "part": part}),
                ));
                out.push(self.emit("response.output_item.done", json!({"output_index": output_index, "item": item})));
                self.completed_output.push((output_index, item));
            }
            None => {}
        }
    }

    pub fn push(&mut self, delta: ChatDelta) -> Vec<(String, Value)> {
        let mut out = Vec::new();
        match delta {
            ChatDelta::Reasoning(r) => {
                if !matches!(self.active, Some(ActiveItem::Reasoning { .. })) {
                    self.close_active(&mut out);
                    let output_index = self.next_output_index;
                    self.next_output_index += 1;
                    let item_id = aiw_core::ids::new_id("rs");
                    out.push(self.emit(
                        "response.output_item.added",
                        json!({
                            "output_index": output_index,
                            "item": {"id": item_id, "type": "reasoning", "status": "in_progress", "summary": [], "content": []},
                        }),
                    ));
                    out.push(self.emit(
                        "response.content_part.added",
                        json!({
                            "item_id": item_id,
                            "output_index": output_index,
                            "content_index": 0,
                            "part": {"type": "reasoning_text", "text": ""},
                        }),
                    ));
                    self.active = Some(ActiveItem::Reasoning { output_index, item_id });
                }
                if let Some(ActiveItem::Reasoning { output_index, item_id }) = &self.active {
                    let (oi, iid) = (*output_index, item_id.clone());
                    self.item_buf.push_str(&r);
                    out.push(self.emit(
                        "response.reasoning_text.delta",
                        json!({"item_id": iid, "output_index": oi, "content_index": 0, "delta": r}),
                    ));
                }
            }
            ChatDelta::Text(t) => {
                if !matches!(self.active, Some(ActiveItem::Message { .. })) {
                    self.close_active(&mut out);
                    let output_index = self.next_output_index;
                    self.next_output_index += 1;
                    let item_id = aiw_core::ids::new_id("msg");
                    out.push(self.emit(
                        "response.output_item.added",
                        json!({
                            "output_index": output_index,
                            "item": {"id": item_id, "type": "message", "status": "in_progress", "role": "assistant", "content": []},
                        }),
                    ));
                    out.push(self.emit(
                        "response.content_part.added",
                        json!({
                            "item_id": item_id,
                            "output_index": output_index,
                            "content_index": 0,
                            "part": {"type": "output_text", "text": "", "annotations": []},
                        }),
                    ));
                    self.active = Some(ActiveItem::Message { output_index, item_id });
                }
                if let Some(ActiveItem::Message { output_index, item_id }) = &self.active {
                    let (oi, iid) = (*output_index, item_id.clone());
                    self.item_buf.push_str(&t);
                    self.text_buf.push_str(&t);
                    out.push(
                        self.emit(
                            "response.output_text.delta",
                            json!({"item_id": iid, "output_index": oi, "content_index": 0, "delta": t}),
                        ),
                    );
                }
            }
            ChatDelta::ToolCall { index, id, name, arguments } => {
                self.close_active(&mut out);
                if !self.tool_calls.contains_key(&index) {
                    let output_index = self.next_output_index;
                    self.next_output_index += 1;
                    let item_id = aiw_core::ids::new_id("fc");
                    let call_id = id.filter(|s| !s.is_empty()).unwrap_or_else(|| aiw_core::ids::new_id("call"));
                    let fn_name = name.unwrap_or_default();
                    out.push(self.emit(
                        "response.output_item.added",
                        json!({
                            "output_index": output_index,
                            "item": {
                                "id": item_id,
                                "type": "function_call",
                                "status": "in_progress",
                                "call_id": call_id,
                                "name": fn_name,
                                "arguments": "",
                            },
                        }),
                    ));
                    self.tool_calls.insert(index, OpenToolCall { output_index, item_id, call_id, name: fn_name, arguments: String::new() });
                } else if let Some(n) = name {
                    if let Some(tc) = self.tool_calls.get_mut(&index) {
                        tc.name.push_str(&n);
                    }
                }
                if !arguments.is_empty() {
                    if let Some(tc) = self.tool_calls.get_mut(&index) {
                        tc.arguments.push_str(&arguments);
                        let (oi, iid) = (tc.output_index, tc.item_id.clone());
                        out.push(self.emit(
                            "response.function_call_arguments.delta",
                            json!({"item_id": iid, "output_index": oi, "delta": arguments}),
                        ));
                    }
                }
            }
            ChatDelta::Usage(u) => {
                if u.prompt_tokens > 0 {
                    self.input_tokens = u.prompt_tokens;
                }
                self.output_tokens = u.completion_tokens;
            }
            ChatDelta::Done { finish_reason } => {
                self.finish_reason = finish_reason;
            }
        }
        out
    }

    /// Finalizes open items, returning their last SSE events and the assembled response payload; the caller stores it and
    /// then sends [`StreamEncoder::terminal`].
    pub fn finish(&mut self) -> StreamFinished {
        let mut out = Vec::new();
        self.close_active(&mut out);

        let tool_calls: Vec<OpenToolCall> = std::mem::take(&mut self.tool_calls).into_values().collect();
        let mut saved_calls = Vec::with_capacity(tool_calls.len());
        for tc in tool_calls {
            let item = json!({
                "id": tc.item_id,
                "type": "function_call",
                "status": "completed",
                "call_id": tc.call_id,
                "name": tc.name,
                "arguments": tc.arguments,
            });
            out.push(self.emit(
                "response.function_call_arguments.done",
                json!({"item_id": tc.item_id, "output_index": tc.output_index, "arguments": tc.arguments}),
            ));
            out.push(self.emit("response.output_item.done", json!({"output_index": tc.output_index, "item": item})));
            self.completed_output.push((tc.output_index, item));
            saved_calls.push((tc.call_id, tc.name, tc.arguments));
        }

        let status = response_status(self.finish_reason.as_deref());
        let output = self.ordered_output();
        let response = self.meta.build_object(status, &output, &self.text_buf, Some((self.input_tokens, self.output_tokens)), None);
        let assistant_msg = assistant_msg_from_output(&self.text_buf, &saved_calls);
        StreamFinished { events: out, response, output, assistant_msg }
    }

    /// The terminal event: `response.completed`, or `response.incomplete` for an answer that was cut.
    fn terminal(&mut self, response: &Value) -> (String, Value) {
        let event = if response["status"] == "incomplete" { "response.incomplete" } else { "response.completed" };
        self.emit(event, json!({"response": response}))
    }

    fn ordered_output(&self) -> Vec<Value> {
        let mut items = self.completed_output.clone();
        items.sort_by_key(|(i, _)| *i);
        items.into_iter().map(|(_, item)| item).collect()
    }

    pub fn fail(&mut self, msg: &str) -> Vec<(String, Value)> {
        let response = self.meta.build_object("failed", &self.ordered_output(), &self.text_buf, None, Some(msg));
        vec![self.emit("response.failed", json!({"response": response}))]
    }
}

fn estimate_input_tokens(messages: &[Msg]) -> u64 {
    let chars: usize = messages.iter().map(|m| m.text().len()).sum();
    (chars as u64 / 4).max(1)
}

/// Stores the response unless `store` is false. One that is too large is not stored, and then `response` says `store: false`.
fn persist_if_enabled(
    engine: &Engine,
    meta: &ResponseMeta,
    mut history_messages: Vec<Msg>,
    assistant_msg: Option<Msg>,
    output: Vec<Value>,
    response: &mut Value,
) {
    if !meta.store {
        return;
    }
    if let Some(msg) = assistant_msg {
        history_messages.push(msg);
    }
    let record = StoredResponse {
        id: meta.id.clone(),
        owner: meta.owner.clone(),
        model: meta.model.clone(),
        created_at: meta.created_at,
        previous_response_id: meta.previous_response_id.clone(),
        instructions: meta.instructions.clone(),
        messages: history_messages,
        output,
        response: response.clone(),
    };
    match engine.save_oai_response(&record) {
        Ok(true) => return,
        Ok(false) => tracing::warn!(response_id = %meta.id, "/v1/responses record too large: not stored"),
        Err(e) => tracing::warn!(response_id = %meta.id, "failed to persist /v1/responses record: {e}"),
    }
    response["store"] = json!(false);
}

fn async_stream_events(
    first: Vec<(String, Value)>,
    stream: aiw_runtimes::DeltaStream,
    enc: StreamEncoder,
    engine: Engine,
    history_messages: Vec<Msg>,
    tracker: StreamTracker,
) -> impl futures::Stream<Item = Result<Event, std::convert::Infallible>> + Send {
    let to_ev = |(name, data): (String, Value)| Ok(Event::default().event(name).data(data.to_string()));
    let head = futures::stream::iter(first.into_iter().map(to_ev));
    let body = futures::stream::unfold(
        (stream, enc, Some(history_messages), tracker, false),
        move |(mut stream, mut enc, mut history, mut tracker, done)| {
            let engine = engine.clone();
            async move {
                if done {
                    return None;
                }
                match stream.next().await {
                    Some(Ok(d)) => {
                        match &d {
                            ChatDelta::Text(t) | ChatDelta::Reasoning(t) => tracker.text(t),
                            ChatDelta::ToolCall { .. } => tracker.mark_first_token(),
                            ChatDelta::Usage(u) => {
                                tracker.prompt_tokens = Some(u.prompt_tokens);
                                tracker.completion_tokens = Some(u.completion_tokens);
                            }
                            ChatDelta::Done { .. } => {}
                        }
                        Some((enc.push(d), (stream, enc, history, tracker, false)))
                    }
                    Some(Err(e)) => {
                        tracker.error = Some(e.to_string());
                        tracker.finish();
                        let evs = enc.fail(&e.to_string());
                        Some((evs, (stream, enc, history, tracker, true)))
                    }
                    None => {
                        let mut fin = enc.finish();
                        if let Some(hist) = history.take() {
                            persist_if_enabled(&engine, &enc.meta, hist, fin.assistant_msg, fin.output, &mut fin.response);
                        }
                        fin.events.push(enc.terminal(&fin.response));
                        tracker.finish();
                        Some((fin.events, (stream, enc, history, tracker, true)))
                    }
                }
            }
        },
    )
    .flat_map(move |v| futures::stream::iter(v.into_iter().map(to_ev)));
    head.chain(body)
}

/// The owner of what is stored through the owner token over plain HTTP from the network: whoever sends it is not
/// trusted as the person at this computer, so it does not share their id. Random ids never look like this one.
const REMOTE_OWNER_ID: &str = "tok_owner_remote";

/// Who owns what this request stores: its token, or the person at this computer.
fn caller_id(ctx: &AuthContext) -> &str {
    match &ctx.token {
        Some(t) if t.kind == TokenKind::Owner && !ctx.full => REMOTE_OWNER_ID,
        Some(t) => &t.id,
        None => OWNER_ID,
    }
}

/// Whose stored responses this request may use: its own. The person at this computer, who can already read every
/// session, is not limited (`None`).
fn visible_owner(ctx: &AuthContext) -> Option<&str> {
    (!ctx.full).then(|| caller_id(ctx))
}

/// The live log entry of a request, still without its outcome.
fn log_entry(method: &str, path: &str, headers: &HeaderMap) -> GatewayLogEntry {
    GatewayLogEntry {
        id: aiw_core::ids::new_id("gwlog"),
        timestamp: jiff::Timestamp::now().to_string(),
        protocol: GatewayProtocol::Openai,
        method: method.into(),
        path: path.into(),
        status: 200,
        requested_model: None,
        resolved_model: None,
        latency_ms: 0,
        ttft_ms: None,
        prompt_tokens: None,
        completion_tokens: None,
        tokens_per_sec: None,
        stream: false,
        error: None,
        headers: sanitize_headers(headers),
        request_body: None,
        response_body: None,
        truncated: false,
    }
}

/// Logs a request that has been answered in one piece and turns its result into the response.
fn log_and_answer(logs: &GatewayLogStore, mut entry: GatewayLogEntry, started: Instant, result: Result<Value, ApiError>) -> Response {
    entry.latency_ms = started.elapsed().as_millis() as u64;
    entry.tokens_per_sec = compute_tokens_per_sec(entry.completion_tokens, entry.latency_ms);
    match &result {
        Ok(body) => entry.response_body = capture_if_enabled(logs, body),
        Err(e) => {
            entry.status = e.error.status();
            entry.error = Some(e.error.to_string());
        }
    }
    logs.push(started, entry);
    result.map(Json).into_response()
}

fn log_and_refuse(logs: &GatewayLogStore, mut entry: GatewayLogEntry, started: Instant, rejection: ApiRejection) -> Response {
    entry.latency_ms = started.elapsed().as_millis() as u64;
    entry.status = rejection.status().as_u16();
    entry.error = Some(rejection.message().to_string());
    logs.push(started, entry);
    rejection.into_response()
}

enum Answer {
    Whole(Value),
    /// Its [`StreamTracker`] logs it.
    Stream(Response),
}

/// `POST /v1/responses`
pub(crate) async fn create(
    State(s): State<AppState>,
    Extension(ctx): Extension<AuthContext>,
    RequestStarted(started): RequestStarted,
    headers: HeaderMap,
    body: Result<Json<Value>, ApiRejection>,
) -> Response {
    let mut entry = log_entry("POST", "/v1/responses", &headers);
    let body = match body {
        Ok(Json(body)) => body,
        Err(e) => return log_and_refuse(&s.gateway_logs, entry, started, e),
    };
    entry.request_body = capture_if_enabled(&s.gateway_logs, &body);
    entry.requested_model = body["model"].as_str().filter(|m| !m.is_empty()).map(String::from);
    entry.stream = body["stream"].as_bool().unwrap_or(false);
    match answer(&s, &ctx, &body, started, &mut entry).await {
        Ok(Answer::Stream(response)) => response,
        Ok(Answer::Whole(body)) => log_and_answer(&s.gateway_logs, entry, started, Ok(body)),
        Err(e) => log_and_answer(&s.gateway_logs, entry, started, Err(e)),
    }
}

/// Runs the request; `entry` gets what the live log shows of it.
async fn answer(s: &AppState, ctx: &AuthContext, body: &Value, started: Instant, entry: &mut GatewayLogEntry) -> Result<Answer, ApiError> {
    let prior_messages = if let Some(prev_id) = body.get("previous_response_id").and_then(Value::as_str).filter(|id| !id.trim().is_empty())
    {
        let prev = s
            .engine
            .get_oai_response(prev_id, visible_owner(ctx))?
            .ok_or_else(|| Error::NotFound(format!("risposta precedente '{prev_id}' non trovata")))?;
        prev.messages
    } else {
        Vec::new()
    };

    let requested = body.get("model").and_then(Value::as_str).unwrap_or_default().to_string();
    let (backend, resolved_model) = s.engine.gateway_backend(&requested).await?;
    entry.resolved_model = Some(resolved_model.clone()).filter(|m| !m.is_empty());
    let parsed = to_chat_request(body, &resolved_model, prior_messages)?;
    let shown_model = if requested.is_empty() { resolved_model } else { requested };
    let estimated_in = estimate_input_tokens(&parsed.chat.messages);

    let meta = ResponseMeta {
        id: aiw_core::ids::new_id("resp"),
        owner: caller_id(ctx).to_string(),
        model: shown_model,
        created_at: aiw_core::datetime::unix_seconds(jiff::Timestamp::now()),
        instructions: parsed.instructions,
        previous_response_id: parsed.previous_response_id,
        max_output_tokens: parsed.chat.max_tokens,
        temperature: parsed.chat.temperature,
        top_p: parsed.chat.top_p,
        store: parsed.store,
        reasoning_effort: parsed.reasoning_effort,
        text_format: parsed.text_format,
        tools: parsed.tools_echo,
        tool_choice: parsed.tool_choice,
        metadata: parsed.metadata,
    };

    let mut stream = backend.chat(parsed.chat, CancellationToken::new()).await?;

    if parsed.stream {
        let mut enc = StreamEncoder::new(meta, estimated_in);
        let first = enc.start();
        let tracker = StreamTracker::new(
            &s.gateway_logs,
            "/v1/responses",
            started,
            std::mem::take(&mut entry.headers),
            entry.requested_model.take(),
            entry.resolved_model.take(),
            entry.request_body.take(),
        );
        let events = async_stream_events(first, stream, enc, s.engine.clone(), parsed.history_messages, tracker);
        return Ok(Answer::Stream(Sse::new(events).keep_alive(KeepAlive::default()).into_response()));
    }

    // Non-streaming: accumulate deltas.
    let mut text = String::new();
    let mut reasoning = String::new();
    let mut calls: BTreeMap<usize, (String, String, String)> = BTreeMap::new();
    let mut usage_in = estimated_in;
    let mut usage_out = 0u64;
    let mut finish_reason: Option<String> = None;

    while let Some(delta) = stream.next().await {
        let delta = delta?;
        if entry.ttft_ms.is_none() && !matches!(delta, ChatDelta::Usage(_) | ChatDelta::Done { .. }) {
            entry.ttft_ms = Some(started.elapsed().as_millis() as u64);
        }
        match delta {
            ChatDelta::Text(t) => text.push_str(&t),
            ChatDelta::Reasoning(r) => reasoning.push_str(&r),
            ChatDelta::ToolCall { index, id, name, arguments } => {
                let entry = calls.entry(index).or_default();
                if let Some(i) = id {
                    entry.0 = i;
                }
                if let Some(n) = name {
                    entry.1.push_str(&n);
                }
                entry.2.push_str(&arguments);
            }
            ChatDelta::Usage(u) => {
                if u.prompt_tokens > 0 {
                    usage_in = u.prompt_tokens;
                }
                usage_out = u.completion_tokens;
                entry.prompt_tokens = Some(u.prompt_tokens);
                entry.completion_tokens = Some(u.completion_tokens);
            }
            ChatDelta::Done { finish_reason: fr } => finish_reason = fr,
        }
    }

    let mut output = Vec::new();
    if !reasoning.is_empty() {
        output.push(json!({
            "id": aiw_core::ids::new_id("rs"),
            "type": "reasoning",
            "status": "completed",
            "summary": [],
            "content": [{"type": "reasoning_text", "text": reasoning}],
        }));
    }
    if !text.is_empty() || (reasoning.is_empty() && calls.is_empty()) {
        output.push(json!({
            "id": aiw_core::ids::new_id("msg"),
            "type": "message",
            "status": "completed",
            "role": "assistant",
            "content": [{"type": "output_text", "text": text, "annotations": []}],
        }));
    }
    let mut saved_calls = Vec::with_capacity(calls.len());
    for (cid, name, args) in calls.into_values() {
        let call_id = if cid.is_empty() { aiw_core::ids::new_id("call") } else { cid };
        output.push(json!({
            "id": aiw_core::ids::new_id("fc"),
            "type": "function_call",
            "status": "completed",
            "call_id": call_id,
            "name": name,
            "arguments": args,
        }));
        saved_calls.push((call_id, name, args));
    }

    let status = response_status(finish_reason.as_deref());
    let mut response = meta.build_object(status, &output, &text, Some((usage_in, usage_out)), None);
    let assistant_msg = assistant_msg_from_output(&text, &saved_calls);
    persist_if_enabled(&s.engine, &meta, parsed.history_messages, assistant_msg, output, &mut response);

    Ok(Answer::Whole(response))
}

/// `GET /v1/responses/{id}`
pub(crate) async fn get(
    State(s): State<AppState>,
    Extension(ctx): Extension<AuthContext>,
    RequestStarted(started): RequestStarted,
    uri: Uri,
    headers: HeaderMap,
    id: Result<Path<String>, ApiRejection>,
) -> Response {
    let entry = log_entry("GET", uri.path(), &headers);
    let id = match id {
        Ok(Path(id)) => id,
        Err(e) => return log_and_refuse(&s.gateway_logs, entry, started, e),
    };
    let found = s.engine.get_oai_response(&id, visible_owner(&ctx)).and_then(|rec| rec.ok_or_else(|| not_found(&id)));
    log_and_answer(&s.gateway_logs, entry, started, found.map(|rec| rec.response).map_err(ApiError::from))
}

/// `DELETE /v1/responses/{id}`
pub(crate) async fn delete(
    State(s): State<AppState>,
    Extension(ctx): Extension<AuthContext>,
    RequestStarted(started): RequestStarted,
    uri: Uri,
    headers: HeaderMap,
    id: Result<Path<String>, ApiRejection>,
) -> Response {
    let entry = log_entry("DELETE", uri.path(), &headers);
    let id = match id {
        Ok(Path(id)) => id,
        Err(e) => return log_and_refuse(&s.gateway_logs, entry, started, e),
    };
    let deleted = match s.engine.delete_oai_response(&id, visible_owner(&ctx)) {
        Ok(true) => Ok(json!({"id": id, "object": "response", "deleted": true})),
        Ok(false) => Err(not_found(&id).into()),
        Err(e) => Err(e.into()),
    };
    log_and_answer(&s.gateway_logs, entry, started, deleted)
}

fn not_found(id: &str) -> Error {
    Error::NotFound(format!("risposta '{id}' non trovata"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use aiw_runtimes::TokenUsage;

    #[test]
    fn translates_string_and_structured_inputs_with_instructions_and_tools() {
        let body = json!({
            "model": "balanced",
            "instructions": "Be helpful",
            "temperature": 0.4,
            "top_p": 0.9,
            "max_output_tokens": 512,
            "reasoning": {"effort": "high"},
            "tools": [
                {
                    "type": "function",
                    "name": "get_weather",
                    "description": "Fetch weather",
                    "parameters": {"type": "object", "properties": {"city": {"type": "string"}}}
                }
            ],
            "input": [
                {"type": "message", "role": "user", "content": [
                    {"type": "input_text", "text": "What is in this image?"},
                    {"type": "input_image", "image_url": "data:image/png;base64,AAAA"}
                ]},
                {"type": "function_call", "call_id": "call_1", "name": "get_weather", "arguments": "{\"city\":\"Rome\"}"},
                {"type": "function_call_output", "call_id": "call_1", "output": "Sunny 24C"}
            ]
        });

        let parsed = to_chat_request(&body, "local-model", vec![]).unwrap();
        assert_eq!(parsed.chat.model, "local-model");
        assert_eq!(parsed.chat.temperature, Some(0.4));
        assert_eq!(parsed.chat.top_p, Some(0.9));
        assert_eq!(parsed.chat.max_tokens, Some(512));
        assert_eq!(parsed.chat.thinking, Some(ThinkingRequest { enabled: true, deep: true, budget: Some(8192) }));
        assert_eq!(parsed.chat.tools.len(), 1);
        assert_eq!(parsed.chat.tools[0].function.name, "get_weather");

        let roles: Vec<&str> = parsed.chat.messages.iter().map(|m| m.role.as_str()).collect();
        assert_eq!(roles, vec!["system", "user", "assistant", "tool"]);
        assert!(matches!(parsed.chat.messages[1].content, Some(MsgContent::Parts(ref p)) if p.len() == 2));
        assert_eq!(parsed.chat.messages[2].tool_calls.as_ref().unwrap()[0].id, "call_1");
        assert_eq!(parsed.chat.messages[3].name.as_deref(), Some("get_weather"));
        assert_eq!(parsed.chat.messages[3].text(), "Sunny 24C");
    }

    #[test]
    fn maps_all_reasoning_effort_levels_and_rejects_unknown() {
        for (effort, expected) in [
            ("none", ThinkingRequest { enabled: false, deep: false, budget: None }),
            ("low", ThinkingRequest { enabled: true, deep: false, budget: Some(1024) }),
            ("medium", ThinkingRequest { enabled: true, deep: false, budget: Some(2048) }),
            ("high", ThinkingRequest { enabled: true, deep: true, budget: Some(8192) }),
        ] {
            let parsed = to_chat_request(&json!({"input": "hi", "reasoning": {"effort": effort}}), "m", vec![]).unwrap();
            assert_eq!(parsed.chat.thinking, Some(expected), "effort={effort}");
        }
        assert!(to_chat_request(&json!({"input": "hi", "reasoning": {"effort": "ultra"}}), "m", vec![]).is_err());
    }

    #[test]
    fn validates_text_format_and_rejects_invalid_schemas() {
        let valid = json!({
            "input": "hi",
            "text": {
                "format": {
                    "type": "json_schema",
                    "name": "answer",
                    "schema": {"type": "object", "properties": {"ok": {"type": "boolean"}}},
                    "strict": true
                }
            }
        });
        let parsed = to_chat_request(&valid, "m", vec![]).unwrap();
        assert!(matches!(parsed.chat.response_format, Some(ResponseFormat::JsonSchema { .. })));

        for bad in [
            json!({"input": "hi", "text": {"format": {"type": "json_schema", "name": "   ", "schema": {"type": "object"}}}}),
            json!({"input": "hi", "text": {"format": {"type": "json_schema", "name": "x", "schema": {"type": "banana"}}}}),
            json!({"input": "hi", "text": {"format": {"type": "xml"}}}),
        ] {
            assert!(to_chat_request(&bad, "m", vec![]).is_err(), "should reject {bad}");
        }
    }

    #[test]
    fn rejects_unsupported_hosted_tools_and_background_mode() {
        for tool_type in ["web_search_preview", "file_search", "code_interpreter", "mcp"] {
            let body = json!({"input": "hi", "tools": [{"type": tool_type}]});
            assert!(to_chat_request(&body, "m", vec![]).is_err(), "should reject {tool_type}");
        }
        assert!(to_chat_request(&json!({"input": "hi", "background": true}), "m", vec![]).is_err());
    }

    fn test_meta() -> ResponseMeta {
        ResponseMeta {
            id: "resp_test".into(),
            owner: OWNER_ID.into(),
            model: "default".into(),
            created_at: 1_700_000_000,
            instructions: None,
            previous_response_id: None,
            max_output_tokens: None,
            temperature: None,
            top_p: None,
            store: true,
            reasoning_effort: Some("medium".into()),
            text_format: json!({"type": "text"}),
            tools: vec![],
            tool_choice: "auto",
            metadata: json!({}),
        }
    }

    #[test]
    fn refuses_values_it_would_otherwise_misread() {
        for bad in [
            json!({"store": "false"}),
            json!({"store": 0}),
            json!({"stream": "true"}),
            json!({"background": "true"}),
            json!({"max_output_tokens": 4_294_967_297u64}),
            json!({"max_output_tokens": -1}),
            json!({"max_output_tokens": "100"}),
            json!({"tool_choice": "required"}),
            json!({"tool_choice": {"type": "function", "name": "ping"}}),
        ] {
            let mut body = bad.clone();
            body["input"] = json!("hi");
            assert!(matches!(to_chat_request(&body, "m", vec![]), Err(Error::Invalid(_))), "should reject {bad}");
        }
        let nulls = json!({"input": "hi", "store": null, "stream": null, "max_output_tokens": null, "tool_choice": null});
        let parsed = to_chat_request(&nulls, "m", vec![]).unwrap();
        assert!(parsed.store && !parsed.stream && parsed.chat.max_tokens.is_none() && parsed.tool_choice == "auto");
    }

    #[test]
    fn tool_choice_none_hides_the_tools_from_the_model_and_keeps_them_in_the_response() {
        let tools = json!([{"type": "function", "function": {"name": "ping", "parameters": {"type": "object"}}}]);
        let parsed = to_chat_request(&json!({"input": "hi", "tools": tools, "tool_choice": "none"}), "m", vec![]).unwrap();
        assert!(parsed.chat.tools.is_empty());
        assert_eq!(parsed.tool_choice, "none");
        assert_eq!(parsed.tools_echo[0]["name"], "ping");
    }

    #[test]
    fn each_item_has_its_own_text_and_the_output_follows_the_indexes() {
        let mut enc = StreamEncoder::new(test_meta(), 500);
        let mut events = enc.push(ChatDelta::Text("first".into()));
        let call = ChatDelta::ToolCall { index: 0, id: Some("call_1".into()), name: Some("ping".into()), arguments: "{}".into() };
        events.extend(enc.push(call));
        events.extend(enc.push(ChatDelta::Text("second".into())));
        events.extend(enc.push(ChatDelta::Usage(TokenUsage { prompt_tokens: 10, completion_tokens: 2, ..Default::default() })));
        events.extend(enc.push(ChatDelta::Done { finish_reason: Some("length".into()) }));
        let fin = enc.finish();
        events.extend(fin.events);
        events.push(enc.terminal(&fin.response));

        let done: Vec<&Value> = events.iter().filter(|(n, _)| n == "response.output_text.done").map(|(_, d)| &d["text"]).collect();
        assert_eq!(done, ["first", "second"]);
        let kinds: Vec<&Value> = fin.output.iter().map(|o| &o["type"]).collect();
        assert_eq!(kinds, ["message", "function_call", "message"]);
        assert_eq!(fin.output[2]["content"][0]["text"], "second");
        assert_eq!(fin.response["output_text"], "firstsecond");
        assert_eq!(fin.response["usage"]["input_tokens"], 10, "the real number wins over a larger estimate");
        let (last, data) = events.last().unwrap();
        assert_eq!(last, "response.incomplete");
        assert_eq!(data["response"]["incomplete_details"]["reason"], "max_output_tokens");
    }

    #[test]
    fn stream_encoder_emits_ordered_lifecycle_events_for_reasoning_text_and_tools() {
        let mut enc = StreamEncoder::new(test_meta(), 5);
        let mut events = enc.start();
        events.extend(enc.push(ChatDelta::Reasoning("thinking...".into())));
        events.extend(enc.push(ChatDelta::Text("Hello ".into())));
        events.extend(enc.push(ChatDelta::Text("world".into())));
        events.extend(enc.push(ChatDelta::ToolCall {
            index: 0,
            id: Some("call_1".into()),
            name: Some("list_dir".into()),
            arguments: "{\"path\":\".\"}".into(),
        }));
        events.extend(enc.push(ChatDelta::Usage(TokenUsage { prompt_tokens: 10, completion_tokens: 20, ..Default::default() })));
        events.extend(enc.push(ChatDelta::Done { finish_reason: Some("tool_calls".into()) }));
        let fin = enc.finish();
        events.extend(fin.events);
        events.push(enc.terminal(&fin.response));
        let final_resp = fin.response;

        let names: Vec<&str> = events.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "response.created",
                "response.in_progress",
                "response.output_item.added",
                "response.content_part.added",
                "response.reasoning_text.delta",
                "response.reasoning_text.done",
                "response.content_part.done",
                "response.output_item.done",
                "response.output_item.added",
                "response.content_part.added",
                "response.output_text.delta",
                "response.output_text.delta",
                "response.output_text.done",
                "response.content_part.done",
                "response.output_item.done",
                "response.output_item.added",
                "response.function_call_arguments.delta",
                "response.function_call_arguments.done",
                "response.output_item.done",
                "response.completed",
            ]
        );
        // Sequence numbers must be strictly 0..len.
        for (i, (_, data)) in events.iter().enumerate() {
            assert_eq!(data["sequence_number"].as_u64(), Some(i as u64));
        }
        assert_eq!(final_resp["output_text"], "Hello world");
        assert_eq!(final_resp["output"].as_array().unwrap().len(), 3);
        assert_eq!(final_resp["usage"]["total_tokens"], 30);
    }
}
