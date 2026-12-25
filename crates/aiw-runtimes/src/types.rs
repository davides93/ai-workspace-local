pub use aiw_core::api::{JsonSchemaFormat, ResponseFormat};
use aiw_core::Result;
use async_trait::async_trait;
use futures::stream::BoxStream;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

/// OpenAI-format chat message (the lingua franca of every adapter).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Msg {
    pub role: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<MsgContent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<Vec<OaiToolCall>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum MsgContent {
    Text(String),
    Parts(Vec<ContentPart>),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ContentPart {
    Text { text: String },
    ImageUrl { image_url: ImageUrl },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ImageUrl {
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct OaiToolCall {
    pub id: String,
    #[serde(rename = "type", default = "function_kind")]
    pub kind: String,
    pub function: OaiFunctionCall,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct OaiFunctionCall {
    pub name: String,
    pub arguments: String,
}

fn function_kind() -> String {
    "function".into()
}

impl Msg {
    pub fn system(s: impl Into<String>) -> Self {
        Self { role: "system".into(), content: Some(MsgContent::Text(s.into())), ..Default::default() }
    }
    pub fn user(s: impl Into<String>) -> Self {
        Self { role: "user".into(), content: Some(MsgContent::Text(s.into())), ..Default::default() }
    }
    pub fn assistant(s: impl Into<String>) -> Self {
        Self { role: "assistant".into(), content: Some(MsgContent::Text(s.into())), ..Default::default() }
    }
    pub fn tool(call_id: impl Into<String>, name: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            role: "tool".into(),
            content: Some(MsgContent::Text(content.into())),
            tool_call_id: Some(call_id.into()),
            name: Some(name.into()),
            ..Default::default()
        }
    }
    /// Concatenated text of the message.
    pub fn text(&self) -> String {
        match &self.content {
            Some(MsgContent::Text(t)) => t.clone(),
            Some(MsgContent::Parts(p)) => p
                .iter()
                .filter_map(|x| if let ContentPart::Text { text } = x { Some(text.as_str()) } else { None })
                .collect::<Vec<_>>()
                .join("\n"),
            None => String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ToolSpec {
    #[serde(rename = "type")]
    pub kind: String,
    pub function: FunctionSpec,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FunctionSpec {
    pub name: String,
    pub description: String,
    pub parameters: Value,
}

impl ToolSpec {
    pub fn function(name: impl Into<String>, description: impl Into<String>, parameters: Value) -> Self {
        Self { kind: "function".into(), function: FunctionSpec { name: name.into(), description: description.into(), parameters } }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ChatRequest {
    pub model: String,
    pub messages: Vec<Msg>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<ToolSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_p: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stop: Vec<String>,
    /// Whether this call should reason; `None` sends nothing (the model's own default). The
    /// backend translates it as its manifest says ([`crate::thinking`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking: Option<ThinkingRequest>,
    /// Optional structured output constraint (`text`, `json_object`, or `json_schema`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_format: Option<ResponseFormat>,
}

/// Reasoning asked for one model call, already resolved from the profile and the run
/// (`aiw_agent::thinking::resolve`).
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ThinkingRequest {
    pub enabled: bool,
    /// `deep` mode: the highest effort the runtime offers.
    #[serde(default)]
    pub deep: bool,
    /// Most tokens to spend reasoning, for runtimes that can limit it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct TokenUsage {
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub tokens_per_s: Option<f64>,
    pub ttft_ms: Option<u64>,
}

/// Normalised streaming delta produced by every backend.
#[derive(Debug, Clone, PartialEq)]
pub enum ChatDelta {
    Text(String),
    Reasoning(String),
    ToolCall { index: usize, id: Option<String>, name: Option<String>, arguments: String },
    Usage(TokenUsage),
    Done { finish_reason: Option<String> },
}

pub type DeltaStream = BoxStream<'static, Result<ChatDelta>>;

/// Opaque hold on the server behind a backend, released on drop (see [`ChatBackend::lease`]).
pub type Lease = Box<dyn std::any::Any + Send + Sync>;

/// One inference backend (an adapter instance bound to an endpoint or a native engine).
#[async_trait]
pub trait ChatBackend: Send + Sync {
    /// Model identifiers the backend can serve right now.
    async fn list_models(&self) -> Result<Vec<String>>;
    /// Streams a chat completion. Implementations must stop promptly when `cancel` fires.
    async fn chat(&self, req: ChatRequest, cancel: CancellationToken) -> Result<DeltaStream>;
    /// Semantic vectors of `texts`, one per text, in order (`model` is the embedding model the
    /// server should use). Not every runtime offers it: the default says so, and callers fall
    /// back to keyword search.
    async fn embed(&self, model: &str, texts: &[String]) -> Result<Vec<Vec<f32>>> {
        let _ = (model, texts);
        Err(aiw_core::Error::Unsupported("questo runtime non calcola embedding".into()))
    }
    /// For in-process engines that depend on something installed separately: why they cannot
    /// run yet (shown in the runtime list).
    fn availability(&self) -> std::result::Result<(), String> {
        Ok(())
    }
    /// Context window the server behind this backend was actually launched with, when AIW
    /// knows it (a sidecar it started). It can be smaller than the profile's: a larger one is
    /// not applied while requests are in flight. Callers size their prompts with the smaller.
    fn served_context(&self) -> Option<u32> {
        None
    }
    /// A view of this backend that runs with the context window of an inference profile.
    /// Meant for in-process engines whose context is fixed when a generation starts; sidecars
    /// receive the profile context at launch instead, so the default is `None` (no change).
    fn with_context(&self, _ctx: u32) -> Option<std::sync::Arc<dyn ChatBackend>> {
        None
    }
    /// A view of this backend that loads models with the routed GPU layer count (`-1` = all
    /// layers on GPU, `0` = CPU only). Meant for in-process engines; sidecars receive the
    /// offload count at launch instead, so the default is `None` (no change).
    fn with_gpu_layers(&self, _gpu_layers: i32) -> Option<std::sync::Arc<dyn ChatBackend>> {
        None
    }
    /// Keeps the server behind this backend running while the returned value lives, also between
    /// requests (an agent run waiting for an approval). `None` when there is nothing to hold.
    fn lease(&self) -> Option<crate::types::Lease> {
        None
    }
    /// Drops any resident model from an in-process cache to free RAM/VRAM.
    /// Returns `true` if a loaded model was unloaded.
    fn unload(&self) -> bool {
        false
    }
    /// How long an in-process resident model has been idle (`None` when no model is loaded
    /// or the backend does not manage an in-process cache).
    fn idle_duration(&self) -> Option<std::time::Duration> {
        None
    }
    /// Models currently resident in an in-process cache (empty when unloaded or not applicable).
    fn loaded_models(&self) -> Vec<String> {
        Vec::new()
    }
    /// A view of this backend that runs generations with an explicit CPU thread count. Meant for
    /// in-process engines; sidecars receive the thread count at launch instead, so the default is
    /// `None` (no change).
    fn with_threads(&self, _threads: u32) -> Option<std::sync::Arc<dyn ChatBackend>> {
        None
    }
}
