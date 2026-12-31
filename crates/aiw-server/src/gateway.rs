//! OpenAI-compatible gateway: lets any app (editors, Claude Code via a proxy, Codex `--oss`,
//! OpenCode, CopilotKit…) use the local runtimes through `http://<device>:7777/v1`.

use crate::extract::Json;
use crate::gateway_logs::{
    capture_if_enabled, compute_tokens_per_sec, push_stream_preview, sanitize_headers, GatewayLogEntry, GatewayLogStore, GatewayProtocol,
};
use crate::{ApiError, AppState};
use aiw_runtimes::{ChatDelta, ChatRequest, Msg, ResponseFormat, ToolSpec};
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use futures::StreamExt;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;
use tokio_util::sync::CancellationToken;

pub async fn models(State(s): State<AppState>, headers: HeaderMap) -> Json<Value> {
    let started = Instant::now();
    let data: Vec<Value> =
        s.engine.gateway_models().into_iter().map(|id| json!({"id": id, "object": "model", "owned_by": "ai-workspace-local"})).collect();
    let body = json!({"object": "list", "data": data});
    s.gateway_logs.push(GatewayLogEntry {
        id: aiw_core::ids::new_id("gwlog"),
        timestamp: jiff::Timestamp::now().to_string(),
        protocol: GatewayProtocol::Openai,
        method: "GET".into(),
        path: "/v1/models".into(),
        status: StatusCode::OK.as_u16(),
        requested_model: None,
        resolved_model: None,
        latency_ms: started.elapsed().as_millis() as u64,
        ttft_ms: None,
        prompt_tokens: None,
        completion_tokens: None,
        tokens_per_sec: None,
        stream: false,
        error: None,
        headers: sanitize_headers(&headers),
        request_body: None,
        response_body: capture_if_enabled(&s.gateway_logs, &body),
        truncated: false,
    });
    Json(body)
}

#[derive(Deserialize)]
pub struct CompletionBody {
    #[serde(default)]
    model: String,
    messages: Vec<Msg>,
    #[serde(default)]
    tools: Vec<ToolSpec>,
    #[serde(default)]
    stream: bool,
    temperature: Option<f64>,
    top_p: Option<f64>,
    max_tokens: Option<u32>,
    max_completion_tokens: Option<u32>,
    #[serde(default)]
    stop: Option<Value>,
    #[serde(default)]
    response_format: Option<ResponseFormat>,
}

fn chunk(id: &str, model: &str, delta: Value, finish: Option<&str>) -> Value {
    json!({"id": id, "object": "chat.completion.chunk", "created": aiw_core::datetime::unix_seconds(jiff::Timestamp::now()), "model": model, "choices": [{"index": 0, "delta": delta, "finish_reason": finish}]})
}

struct StreamTracker {
    store: GatewayLogStore,
    started: Instant,
    headers: BTreeMap<String, String>,
    requested_model: Option<String>,
    resolved_model: Option<String>,
    ttft_ms: Option<u64>,
    prompt_tokens: Option<u64>,
    completion_tokens: Option<u64>,
    error: Option<String>,
    request_body: Option<String>,
    response_preview: Option<(String, bool)>,
    recorded: bool,
}

impl StreamTracker {
    fn mark_first_token(&mut self) {
        if self.ttft_ms.is_none() {
            self.ttft_ms = Some(self.started.elapsed().as_millis() as u64);
        }
    }

    fn finish(&mut self) {
        if self.recorded {
            return;
        }
        self.recorded = true;
        let latency_ms = self.started.elapsed().as_millis() as u64;
        let (response_body, truncated) = match self.response_preview.take() {
            Some((s, t)) => (Some(s), t),
            None => (None, false),
        };
        let status = if self.error.is_some() { StatusCode::BAD_GATEWAY.as_u16() } else { StatusCode::OK.as_u16() };
        self.store.push(GatewayLogEntry {
            id: aiw_core::ids::new_id("gwlog"),
            timestamp: jiff::Timestamp::now().to_string(),
            protocol: GatewayProtocol::Openai,
            method: "POST".into(),
            path: "/v1/chat/completions".into(),
            status,
            requested_model: self.requested_model.clone(),
            resolved_model: self.resolved_model.clone(),
            latency_ms,
            ttft_ms: self.ttft_ms,
            prompt_tokens: self.prompt_tokens,
            completion_tokens: self.completion_tokens,
            tokens_per_sec: compute_tokens_per_sec(self.completion_tokens, latency_ms),
            stream: true,
            error: self.error.clone(),
            headers: self.headers.clone(),
            request_body: self.request_body.take(),
            response_body,
            truncated,
        });
    }
}

impl Drop for StreamTracker {
    fn drop(&mut self) {
        self.finish();
    }
}

fn non_empty(s: &str) -> Option<String> {
    (!s.is_empty()).then(|| s.to_string())
}

pub async fn chat_completions(
    State(s): State<AppState>,
    headers: HeaderMap,
    raw: Result<Json<Value>, crate::extract::ApiRejection>,
) -> Response {
    let started = Instant::now();
    let clean_headers = sanitize_headers(&headers);
    let raw_val = match raw {
        Ok(Json(v)) => v,
        Err(e) => {
            s.gateway_logs.push(GatewayLogEntry {
                id: aiw_core::ids::new_id("gwlog"),
                timestamp: jiff::Timestamp::now().to_string(),
                protocol: GatewayProtocol::Openai,
                method: "POST".into(),
                path: "/v1/chat/completions".into(),
                status: e.status().as_u16(),
                requested_model: None,
                resolved_model: None,
                latency_ms: started.elapsed().as_millis() as u64,
                ttft_ms: None,
                prompt_tokens: None,
                completion_tokens: None,
                tokens_per_sec: None,
                stream: false,
                error: Some(e.message().to_string()),
                headers: clean_headers,
                request_body: None,
                response_body: None,
                truncated: false,
            });
            return e.into_response();
        }
    };
    let req_preview = capture_if_enabled(&s.gateway_logs, &raw_val);
    let req_model_hint = raw_val["model"].as_str().and_then(non_empty);
    let stream_hint = raw_val["stream"].as_bool().unwrap_or(false);
    let b: CompletionBody = match serde_json::from_value(raw_val) {
        Ok(b) => b,
        Err(e) => {
            let err = invalid(&e.to_string());
            s.gateway_logs.push(GatewayLogEntry {
                id: aiw_core::ids::new_id("gwlog"),
                timestamp: jiff::Timestamp::now().to_string(),
                protocol: GatewayProtocol::Openai,
                method: "POST".into(),
                path: "/v1/chat/completions".into(),
                status: err.error.status(),
                requested_model: req_model_hint,
                resolved_model: None,
                latency_ms: started.elapsed().as_millis() as u64,
                ttft_ms: None,
                prompt_tokens: None,
                completion_tokens: None,
                tokens_per_sec: None,
                stream: stream_hint,
                error: Some(err.error.to_string()),
                headers: clean_headers,
                request_body: req_preview,
                response_body: None,
                truncated: false,
            });
            return err.into_response();
        }
    };
    let requested_model = non_empty(&b.model);
    if let Some(rf) = &b.response_format {
        if let Err(e) = rf.validate() {
            let err = invalid(&e);
            s.gateway_logs.push(GatewayLogEntry {
                id: aiw_core::ids::new_id("gwlog"),
                timestamp: jiff::Timestamp::now().to_string(),
                protocol: GatewayProtocol::Openai,
                method: "POST".into(),
                path: "/v1/chat/completions".into(),
                status: err.error.status(),
                requested_model,
                resolved_model: None,
                latency_ms: started.elapsed().as_millis() as u64,
                ttft_ms: None,
                prompt_tokens: None,
                completion_tokens: None,
                tokens_per_sec: None,
                stream: b.stream,
                error: Some(err.error.to_string()),
                headers: clean_headers,
                request_body: req_preview,
                response_body: None,
                truncated: false,
            });
            return err.into_response();
        }
    }
    let (backend, model) = match s.engine.gateway_backend(&b.model).await {
        Ok(v) => v,
        Err(e) => {
            let err = ApiError::from(e);
            s.gateway_logs.push(GatewayLogEntry {
                id: aiw_core::ids::new_id("gwlog"),
                timestamp: jiff::Timestamp::now().to_string(),
                protocol: GatewayProtocol::Openai,
                method: "POST".into(),
                path: "/v1/chat/completions".into(),
                status: err.error.status(),
                requested_model,
                resolved_model: None,
                latency_ms: started.elapsed().as_millis() as u64,
                ttft_ms: None,
                prompt_tokens: None,
                completion_tokens: None,
                tokens_per_sec: None,
                stream: b.stream,
                error: Some(err.error.to_string()),
                headers: clean_headers,
                request_body: req_preview,
                response_body: None,
                truncated: false,
            });
            return err.into_response();
        }
    };
    let resolved_model = non_empty(&model);
    let stop = match b.stop {
        Some(Value::String(x)) => vec![x],
        Some(Value::Array(a)) => a.into_iter().filter_map(|v| v.as_str().map(String::from)).collect(),
        _ => vec![],
    };
    let req = ChatRequest {
        model: model.clone(),
        messages: b.messages,
        tools: b.tools,
        temperature: b.temperature,
        top_p: b.top_p,
        max_tokens: b.max_tokens.or(b.max_completion_tokens),
        stop,
        thinking: None,
        response_format: b.response_format,
    };
    let mut stream = match backend.chat(req, CancellationToken::new()).await {
        Ok(st) => st,
        Err(e) => {
            let err = ApiError::from(e);
            s.gateway_logs.push(GatewayLogEntry {
                id: aiw_core::ids::new_id("gwlog"),
                timestamp: jiff::Timestamp::now().to_string(),
                protocol: GatewayProtocol::Openai,
                method: "POST".into(),
                path: "/v1/chat/completions".into(),
                status: err.error.status(),
                requested_model,
                resolved_model,
                latency_ms: started.elapsed().as_millis() as u64,
                ttft_ms: None,
                prompt_tokens: None,
                completion_tokens: None,
                tokens_per_sec: None,
                stream: b.stream,
                error: Some(err.error.to_string()),
                headers: clean_headers,
                request_body: req_preview,
                response_body: None,
                truncated: false,
            });
            return err.into_response();
        }
    };
    let id = format!("chatcmpl-{}", aiw_core::ids::new_id("gw"));
    let shown_model = if b.model.is_empty() { model } else { b.model };
    if b.stream {
        let tracker = StreamTracker {
            store: s.gateway_logs.clone(),
            started,
            headers: clean_headers,
            requested_model,
            resolved_model,
            ttft_ms: None,
            prompt_tokens: None,
            completion_tokens: None,
            error: None,
            request_body: req_preview,
            response_preview: s.gateway_logs.capture_payloads().then(|| (String::new(), false)),
            recorded: false,
        };
        let events = futures::stream::unfold(
            (stream, tracker, id, shown_model, false, false),
            move |(mut stream, mut tracker, id2, m2, mut started_sse, done)| async move {
                if done {
                    return None;
                }
                match stream.next().await {
                    Some(d) => {
                        let mut out = Vec::new();
                        if !started_sse {
                            started_sse = true;
                            out.push(chunk(&id2, &m2, json!({"role": "assistant", "content": ""}), None));
                        }
                        match d {
                            Ok(ChatDelta::Text(t)) => {
                                tracker.mark_first_token();
                                push_stream_preview(&mut tracker.response_preview, &t);
                                out.push(chunk(&id2, &m2, json!({"content": t}), None));
                            }
                            Ok(ChatDelta::Reasoning(r)) => {
                                tracker.mark_first_token();
                                push_stream_preview(&mut tracker.response_preview, &r);
                                out.push(chunk(&id2, &m2, json!({"reasoning_content": r}), None));
                            }
                            Ok(ChatDelta::ToolCall { index, id, name, arguments }) => {
                                tracker.mark_first_token();
                                let mut f = json!({"arguments": arguments});
                                if let Some(n) = name {
                                    f["name"] = json!(n);
                                }
                                let mut tc = json!({"index": index, "type": "function", "function": f});
                                if let Some(i) = id {
                                    tc["id"] = json!(i);
                                }
                                out.push(chunk(&id2, &m2, json!({"tool_calls": [tc]}), None));
                            }
                            Ok(ChatDelta::Usage(u)) => {
                                tracker.prompt_tokens = Some(u.prompt_tokens);
                                tracker.completion_tokens = Some(u.completion_tokens);
                                let mut c = chunk(&id2, &m2, json!({}), None);
                                c["choices"] = json!([]);
                                c["usage"] = json!({"prompt_tokens": u.prompt_tokens, "completion_tokens": u.completion_tokens, "total_tokens": u.prompt_tokens + u.completion_tokens});
                                out.push(c);
                            }
                            Ok(ChatDelta::Done { finish_reason }) => {
                                out.push(chunk(&id2, &m2, json!({}), Some(finish_reason.as_deref().unwrap_or("stop"))));
                            }
                            Err(e) => {
                                tracker.error = Some(e.to_string());
                                out.push(json!({"error": {"message": e.to_string()}}));
                            }
                        }
                        let frames: Vec<Result<Event, std::convert::Infallible>> =
                            out.into_iter().map(|v| Ok(Event::default().data(v.to_string()))).collect();
                        Some((frames, (stream, tracker, id2, m2, started_sse, false)))
                    }
                    None => {
                        tracker.finish();
                        let frames = vec![Ok::<_, std::convert::Infallible>(Event::default().data("[DONE]"))];
                        Some((frames, (stream, tracker, id2, m2, started_sse, true)))
                    }
                }
            },
        )
        .flat_map(futures::stream::iter);
        return Sse::new(events).keep_alive(KeepAlive::default()).into_response();
    }
    // Non-streaming: accumulate.
    let mut text = String::new();
    let mut reasoning = String::new();
    let mut calls: BTreeMap<usize, (String, String, String)> = BTreeMap::new();
    let mut usage = json!(null);
    let mut prompt_tokens = None;
    let mut completion_tokens = None;
    let mut ttft_ms = None;
    let mut finish = "stop".to_string();
    let mut _seen = BTreeSet::<usize>::new();
    while let Some(d) = stream.next().await {
        match d {
            Ok(ChatDelta::Text(t)) => {
                if ttft_ms.is_none() {
                    ttft_ms = Some(started.elapsed().as_millis() as u64);
                }
                text.push_str(&t);
            }
            Ok(ChatDelta::Reasoning(r)) => {
                if ttft_ms.is_none() {
                    ttft_ms = Some(started.elapsed().as_millis() as u64);
                }
                reasoning.push_str(&r);
            }
            Ok(ChatDelta::ToolCall { index, id, name, arguments }) => {
                if ttft_ms.is_none() {
                    ttft_ms = Some(started.elapsed().as_millis() as u64);
                }
                _seen.insert(index);
                let e = calls.entry(index).or_default();
                if let Some(i) = id {
                    e.0 = i;
                }
                if let Some(n) = name {
                    e.1.push_str(&n);
                }
                e.2.push_str(&arguments);
            }
            Ok(ChatDelta::Usage(u)) => {
                prompt_tokens = Some(u.prompt_tokens);
                completion_tokens = Some(u.completion_tokens);
                usage = json!({"prompt_tokens": u.prompt_tokens, "completion_tokens": u.completion_tokens, "total_tokens": u.prompt_tokens + u.completion_tokens})
            }
            Ok(ChatDelta::Done { finish_reason }) => finish = finish_reason.unwrap_or(finish),
            Err(e) => {
                let err = ApiError::from(e);
                let latency_ms = started.elapsed().as_millis() as u64;
                s.gateway_logs.push(GatewayLogEntry {
                    id: aiw_core::ids::new_id("gwlog"),
                    timestamp: jiff::Timestamp::now().to_string(),
                    protocol: GatewayProtocol::Openai,
                    method: "POST".into(),
                    path: "/v1/chat/completions".into(),
                    status: err.error.status(),
                    requested_model,
                    resolved_model,
                    latency_ms,
                    ttft_ms,
                    prompt_tokens,
                    completion_tokens,
                    tokens_per_sec: compute_tokens_per_sec(completion_tokens, latency_ms),
                    stream: false,
                    error: Some(err.error.to_string()),
                    headers: clean_headers,
                    request_body: req_preview,
                    response_body: None,
                    truncated: false,
                });
                return err.into_response();
            }
        }
    }
    let mut message = json!({"role": "assistant", "content": text});
    if !reasoning.is_empty() {
        message["reasoning_content"] = json!(reasoning);
    }
    if !calls.is_empty() {
        message["tool_calls"] = json!(calls.into_values().enumerate().map(|(i, (id, name, args))| json!({"id": if id.is_empty() { format!("call_{i}") } else { id }, "type": "function", "function": {"name": name, "arguments": args}})).collect::<Vec<_>>());
    }
    let resp_body = json!({"id": id, "object": "chat.completion", "created": aiw_core::datetime::unix_seconds(jiff::Timestamp::now()), "model": shown_model, "choices": [{"index": 0, "message": message, "finish_reason": finish}], "usage": usage});
    let latency_ms = started.elapsed().as_millis() as u64;
    s.gateway_logs.push(GatewayLogEntry {
        id: aiw_core::ids::new_id("gwlog"),
        timestamp: jiff::Timestamp::now().to_string(),
        protocol: GatewayProtocol::Openai,
        method: "POST".into(),
        path: "/v1/chat/completions".into(),
        status: StatusCode::OK.as_u16(),
        requested_model,
        resolved_model,
        latency_ms,
        ttft_ms,
        prompt_tokens,
        completion_tokens,
        tokens_per_sec: compute_tokens_per_sec(completion_tokens, latency_ms),
        stream: false,
        error: None,
        headers: clean_headers,
        request_body: req_preview,
        response_body: capture_if_enabled(&s.gateway_logs, &resp_body),
        truncated: false,
    });
    Json(resp_body).into_response()
}

/// Most texts in one embeddings request, and most characters across all of them.
const MAX_EMBED_INPUTS: usize = 256;
const MAX_EMBED_CHARS: usize = 1_000_000;

#[derive(Deserialize)]
pub struct EmbeddingsBody {
    #[serde(default)]
    model: String,
    input: Value,
    /// `float` (default) or `base64` (little-endian f32, what the OpenAI Python client asks for).
    #[serde(default)]
    encoding_format: Option<String>,
}

fn invalid(msg: &str) -> ApiError {
    ApiError::new(aiw_core::Error::Invalid(msg.into()))
}

/// The texts of an `input`: a string or a list of strings.
fn embedding_inputs(input: Value) -> Result<Vec<String>, ApiError> {
    let texts: Vec<String> = match input {
        Value::String(s) => vec![s],
        Value::Array(items) => items
            .into_iter()
            .map(|v| match v {
                Value::String(s) => Ok(s),
                _ => Err(invalid("`input` deve essere un testo o una lista di testi (i token già calcolati non sono supportati)")),
            })
            .collect::<Result<_, _>>()?,
        _ => return Err(invalid("`input` deve essere un testo o una lista di testi")),
    };
    if texts.is_empty() || texts.iter().any(|t| t.is_empty()) {
        return Err(invalid("`input` non può essere vuoto"));
    }
    if texts.len() > MAX_EMBED_INPUTS {
        return Err(invalid(&format!("al massimo {MAX_EMBED_INPUTS} testi per richiesta")));
    }
    if texts.iter().map(|t| t.chars().count()).sum::<usize>() > MAX_EMBED_CHARS {
        return Err(invalid("i testi sono troppo lunghi: al massimo un milione di caratteri per richiesta"));
    }
    Ok(texts)
}

fn f32_base64(v: &[f32]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>())
}

/// `POST /v1/embeddings` (OpenAI-compatible). Uses the same embedding model as the memory and the
/// knowledge base (the adviser's choice on a runtime that is already running); a profile or an
/// installed embedding model can be named in `model`. It is answered by this device only: like the
/// chat completions it is never forwarded to a paired device.
pub async fn embeddings(State(s): State<AppState>, headers: HeaderMap, raw: Result<Json<Value>, crate::extract::ApiRejection>) -> Response {
    let started = Instant::now();
    let clean_headers = sanitize_headers(&headers);
    let raw_val = match raw {
        Ok(Json(v)) => v,
        Err(e) => {
            s.gateway_logs.push(GatewayLogEntry {
                id: aiw_core::ids::new_id("gwlog"),
                timestamp: jiff::Timestamp::now().to_string(),
                protocol: GatewayProtocol::Openai,
                method: "POST".into(),
                path: "/v1/embeddings".into(),
                status: e.status().as_u16(),
                requested_model: None,
                resolved_model: None,
                latency_ms: started.elapsed().as_millis() as u64,
                ttft_ms: None,
                prompt_tokens: None,
                completion_tokens: None,
                tokens_per_sec: None,
                stream: false,
                error: Some(e.message().to_string()),
                headers: clean_headers,
                request_body: None,
                response_body: None,
                truncated: false,
            });
            return e.into_response();
        }
    };
    let req_preview = capture_if_enabled(&s.gateway_logs, &raw_val);
    let req_model_hint = raw_val["model"].as_str().and_then(non_empty);
    let b: EmbeddingsBody = match serde_json::from_value(raw_val) {
        Ok(b) => b,
        Err(e) => {
            let err = invalid(&e.to_string());
            s.gateway_logs.push(GatewayLogEntry {
                id: aiw_core::ids::new_id("gwlog"),
                timestamp: jiff::Timestamp::now().to_string(),
                protocol: GatewayProtocol::Openai,
                method: "POST".into(),
                path: "/v1/embeddings".into(),
                status: err.error.status(),
                requested_model: req_model_hint,
                resolved_model: None,
                latency_ms: started.elapsed().as_millis() as u64,
                ttft_ms: None,
                prompt_tokens: None,
                completion_tokens: None,
                tokens_per_sec: None,
                stream: false,
                error: Some(err.error.to_string()),
                headers: clean_headers,
                request_body: req_preview,
                response_body: None,
                truncated: false,
            });
            return err.into_response();
        }
    };
    let requested_model = non_empty(&b.model);
    let base64_out = match b.encoding_format.as_deref() {
        None | Some("float") => false,
        Some("base64") => true,
        Some(_) => {
            let err = invalid("`encoding_format` può essere float o base64");
            s.gateway_logs.push(GatewayLogEntry {
                id: aiw_core::ids::new_id("gwlog"),
                timestamp: jiff::Timestamp::now().to_string(),
                protocol: GatewayProtocol::Openai,
                method: "POST".into(),
                path: "/v1/embeddings".into(),
                status: err.error.status(),
                requested_model,
                resolved_model: None,
                latency_ms: started.elapsed().as_millis() as u64,
                ttft_ms: None,
                prompt_tokens: None,
                completion_tokens: None,
                tokens_per_sec: None,
                stream: false,
                error: Some(err.error.to_string()),
                headers: clean_headers,
                request_body: req_preview,
                response_body: None,
                truncated: false,
            });
            return err.into_response();
        }
    };
    let texts = match embedding_inputs(b.input) {
        Ok(t) => t,
        Err(err) => {
            s.gateway_logs.push(GatewayLogEntry {
                id: aiw_core::ids::new_id("gwlog"),
                timestamp: jiff::Timestamp::now().to_string(),
                protocol: GatewayProtocol::Openai,
                method: "POST".into(),
                path: "/v1/embeddings".into(),
                status: err.error.status(),
                requested_model,
                resolved_model: None,
                latency_ms: started.elapsed().as_millis() as u64,
                ttft_ms: None,
                prompt_tokens: None,
                completion_tokens: None,
                tokens_per_sec: None,
                stream: false,
                error: Some(err.error.to_string()),
                headers: clean_headers,
                request_body: req_preview,
                response_body: None,
                truncated: false,
            });
            return err.into_response();
        }
    };
    let Some((model, vectors)) = (match s.engine.embed_texts(&b.model, &texts).await {
        Ok(v) => v,
        Err(e) => {
            let err = ApiError::from(e);
            s.gateway_logs.push(GatewayLogEntry {
                id: aiw_core::ids::new_id("gwlog"),
                timestamp: jiff::Timestamp::now().to_string(),
                protocol: GatewayProtocol::Openai,
                method: "POST".into(),
                path: "/v1/embeddings".into(),
                status: err.error.status(),
                requested_model,
                resolved_model: None,
                latency_ms: started.elapsed().as_millis() as u64,
                ttft_ms: None,
                prompt_tokens: None,
                completion_tokens: None,
                tokens_per_sec: None,
                stream: false,
                error: Some(err.error.to_string()),
                headers: clean_headers,
                request_body: req_preview,
                response_body: None,
                truncated: false,
            });
            return err.into_response();
        }
    }) else {
        let msg = "Nessun modello di embedding è pronto: scarica un modello di embedding in Modelli e tienilo acceso, poi riprova.";
        let resp = json!({"error": msg});
        s.gateway_logs.push(GatewayLogEntry {
            id: aiw_core::ids::new_id("gwlog"),
            timestamp: jiff::Timestamp::now().to_string(),
            protocol: GatewayProtocol::Openai,
            method: "POST".into(),
            path: "/v1/embeddings".into(),
            status: StatusCode::SERVICE_UNAVAILABLE.as_u16(),
            requested_model,
            resolved_model: None,
            latency_ms: started.elapsed().as_millis() as u64,
            ttft_ms: None,
            prompt_tokens: None,
            completion_tokens: None,
            tokens_per_sec: None,
            stream: false,
            error: Some(msg.into()),
            headers: clean_headers,
            request_body: req_preview,
            response_body: capture_if_enabled(&s.gateway_logs, &resp),
            truncated: false,
        });
        return (StatusCode::SERVICE_UNAVAILABLE, Json(resp)).into_response();
    };
    let resolved_model = non_empty(&model);
    let data: Vec<Value> = vectors
        .iter()
        .enumerate()
        .map(|(i, v)| json!({"object": "embedding", "index": i, "embedding": if base64_out { json!(f32_base64(v)) } else { json!(v) }}))
        .collect();
    // The runtimes do not report token counts for embeddings: an estimate (about 4 characters a token).
    let tokens: usize = texts.iter().map(|t| t.chars().count().div_ceil(4).max(1)).sum();
    let shown = if b.model.is_empty() { model } else { b.model };
    let resp_body = json!({"object": "list", "data": data, "model": shown, "usage": {"prompt_tokens": tokens, "total_tokens": tokens}});
    s.gateway_logs.push(GatewayLogEntry {
        id: aiw_core::ids::new_id("gwlog"),
        timestamp: jiff::Timestamp::now().to_string(),
        protocol: GatewayProtocol::Openai,
        method: "POST".into(),
        path: "/v1/embeddings".into(),
        status: StatusCode::OK.as_u16(),
        requested_model,
        resolved_model,
        latency_ms: started.elapsed().as_millis() as u64,
        ttft_ms: None,
        prompt_tokens: Some(tokens as u64),
        completion_tokens: None,
        tokens_per_sec: None,
        stream: false,
        error: None,
        headers: clean_headers,
        request_body: req_preview,
        response_body: capture_if_enabled(&s.gateway_logs, &resp_body),
        truncated: false,
    });
    Json(resp_body).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use aiw_runtimes::JsonSchemaFormat;

    #[test]
    fn deserializes_and_validates_response_format_variants() {
        let obj: CompletionBody = serde_json::from_value(json!({
            "model": "qwen3",
            "messages": [{"role": "user", "content": "hi"}],
            "response_format": {"type": "json_object"}
        }))
        .unwrap();
        assert_eq!(obj.response_format, Some(ResponseFormat::JsonObject));
        assert!(obj.response_format.as_ref().unwrap().validate().is_ok());

        let schema = json!({"type": "object", "properties": {"count": {"type": "integer"}}, "required": ["count"]});
        let js: CompletionBody = serde_json::from_value(json!({
            "model": "qwen3",
            "messages": [{"role": "user", "content": "hi"}],
            "response_format": {
                "type": "json_schema",
                "json_schema": {
                    "name": "counts",
                    "schema": schema,
                    "strict": true
                }
            }
        }))
        .unwrap();
        assert_eq!(
            js.response_format,
            Some(ResponseFormat::JsonSchema {
                json_schema: JsonSchemaFormat { name: "counts".into(), description: None, schema, strict: Some(true) }
            })
        );
        assert!(js.response_format.as_ref().unwrap().validate().is_ok());
    }

    #[test]
    fn rejects_malformed_json_schema_response_format() {
        let empty_name: CompletionBody = serde_json::from_value(json!({
            "model": "qwen3",
            "messages": [{"role": "user", "content": "hi"}],
            "response_format": {
                "type": "json_schema",
                "json_schema": { "name": "   ", "schema": {"type": "object"} }
            }
        }))
        .unwrap();
        assert!(empty_name.response_format.unwrap().validate().is_err());

        let bad_type: CompletionBody = serde_json::from_value(json!({
            "model": "qwen3",
            "messages": [{"role": "user", "content": "hi"}],
            "response_format": {
                "type": "json_schema",
                "json_schema": { "name": "bad", "schema": {"type": "banana"} }
            }
        }))
        .unwrap();
        assert!(bad_type.response_format.unwrap().validate().is_err());

        let non_object: CompletionBody = serde_json::from_value(json!({
            "model": "qwen3",
            "messages": [{"role": "user", "content": "hi"}],
            "response_format": {
                "type": "json_schema",
                "json_schema": { "name": "bad", "schema": "object" }
            }
        }))
        .unwrap();
        assert!(non_object.response_format.unwrap().validate().is_err());
    }
}
