//! Text tool protocol for in-process engines without native function calling (llama.cpp
//! embedded, ONNX Runtime GenAI): tools are described in the system message, calls travel as
//! `<tool_call>{"name": …, "arguments": …}</tool_call>` blocks (parsed by the agent loop) and
//! results come back as `<tool_response>` user turns.

use crate::types::{ChatDelta, ChatRequest, ContentPart, DeltaStream, Msg, MsgContent, TokenUsage};
use aiw_core::{Error, Result};
use futures::StreamExt;
use std::time::Instant;

/// Message returned when a text-only embedded engine receives image parts.
/// Matches `FailureKind::UnsupportedCapability`, `is_capability_or_context_error`, and `looks_like_vision_error`.
pub const EMBEDDED_VISION_UNSUPPORTED: &str =
    "llama-embedded non supporta le immagini (vision / multimodal): usa llama-server o un runtime con visione";

/// Fails closed with [`Error::Unsupported`] when any message in `req` contains a [`ContentPart::ImageUrl`].
pub fn reject_embedded_images(req: &ChatRequest) -> Result<()> {
    let has_image = req.messages.iter().any(|m| {
        matches!(
            &m.content,
            Some(MsgContent::Parts(parts)) if parts.iter().any(|p| matches!(p, ContentPart::ImageUrl { .. }))
        )
    });
    if has_image {
        return Err(Error::Unsupported(EMBEDDED_VISION_UNSUPPORTED.into()));
    }
    Ok(())
}

/// The conversation as `(role, content)` turns ready for a chat template.
pub fn chat_turns(req: &ChatRequest) -> Vec<(String, String)> {
    let tools = if req.tools.is_empty() {
        String::new()
    } else {
        let list: Vec<String> = req
            .tools
            .iter()
            .map(|t| format!("- {}: {} (argomenti: {})", t.function.name, t.function.description, t.function.parameters))
            .collect();
        format!(
            "\n\n# Strumenti\nPer usare uno strumento rispondi SOLO con un blocco <tool_call>{{\"name\": \"nome\", \"arguments\": {{...}}}}</tool_call>.\n{}",
            list.join("\n")
        )
    };
    let mut turns: Vec<(String, String)> = Vec::new();
    let mut system_done = false;
    let mut last_user: Option<usize> = None;
    for m in &req.messages {
        let text = m.text();
        match m.role.as_str() {
            "system" => {
                turns.push(("system".into(), format!("{text}{tools}")));
                system_done = true;
            }
            "assistant" => {
                let calls = m
                    .tool_calls
                    .as_ref()
                    .map(|c| {
                        c.iter()
                            .map(|t| {
                                format!(
                                    "<tool_call>{{\"name\": \"{}\", \"arguments\": {}}}</tool_call>",
                                    t.function.name, t.function.arguments
                                )
                            })
                            .collect::<Vec<_>>()
                            .join("\n")
                    })
                    .unwrap_or_default();
                turns.push(("assistant".into(), format!("{text}{calls}")));
            }
            "tool" => turns.push((
                "user".into(),
                format!("<tool_response name=\"{}\">\n{text}\n</tool_response>", m.name.clone().unwrap_or_default()),
            )),
            _ => {
                last_user = Some(turns.len());
                turns.push(("user".into(), text));
            }
        }
    }
    // These engines have no request field for it: Qwen3 takes the reasoning switch as text in the
    // last thing the user said (see [`crate::thinking`]).
    if let (Some(t), Some(i)) = (&req.thinking, last_user) {
        let mut one = [Msg::user(std::mem::take(&mut turns[i].1))];
        crate::thinking::apply_prompt_suffix(&req.model, t, &mut one);
        turns[i].1 = one[0].text();
    }
    if !system_done && !tools.is_empty() {
        turns.insert(0, ("system".into(), tools.trim_start().to_string()));
    }
    turns
}

/// ChatML rendering, for models that ship no chat template.
pub fn chatml(turns: &[(String, String)]) -> String {
    let mut s = String::new();
    for (role, content) in turns {
        s.push_str(&format!("<|im_start|>{role}\n{content}<|im_end|>\n"));
    }
    s.push_str("<|im_start|>assistant\n");
    s
}

/// Emits the longest valid UTF-8 prefix of `pending`, keeping an incomplete tail for later.
#[cfg_attr(all(target_os = "ios", not(feature = "llama-embedded")), allow(dead_code))]
pub(crate) fn take_utf8(pending: &mut Vec<u8>) -> String {
    match std::str::from_utf8(pending) {
        Ok(s) => {
            let out = s.to_string();
            pending.clear();
            out
        }
        Err(e) => {
            let valid = e.valid_up_to();
            let out = String::from_utf8_lossy(&pending[..valid]).into_owned();
            pending.drain(..valid);
            if e.error_len().is_some() {
                pending.clear(); // invalid bytes, not just an unfinished sequence
            }
            out
        }
    }
}

/// Spawns blocking generation work on a named OS thread, forwarding any returned error into an
/// unbounded channel and exposing the receiver as a [`DeltaStream`].
#[cfg_attr(all(target_os = "ios", not(feature = "llama-embedded")), allow(dead_code))]
pub(crate) fn spawn_delta_stream<F>(thread_name: &str, work: F) -> Result<DeltaStream>
where
    F: FnOnce(tokio::sync::mpsc::UnboundedSender<Result<ChatDelta>>) -> Result<()> + Send + 'static,
{
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let tx2 = tx.clone();
    std::thread::Builder::new()
        .name(thread_name.into())
        .spawn(move || {
            if let Err(e) = work(tx2.clone()) {
                let _ = tx2.send(Err(e));
            }
        })
        .map_err(|e| Error::Runtime(e.to_string()))?;
    drop(tx);
    Ok(futures::stream::poll_fn(move |cx| rx.poll_recv(cx)).boxed())
}

/// Emits the final [`ChatDelta::Usage`] and [`ChatDelta::Done`] events for a completed generation.
#[cfg_attr(all(target_os = "ios", not(feature = "llama-embedded")), allow(dead_code))]
pub(crate) fn emit_usage_and_done(
    tx: &tokio::sync::mpsc::UnboundedSender<Result<ChatDelta>>,
    started: Instant,
    prompt_tokens: u64,
    completion_tokens: u64,
    finish_reason: &str,
) {
    let secs = started.elapsed().as_secs_f64().max(1e-6);
    let _ = tx.send(Ok(ChatDelta::Usage(TokenUsage {
        prompt_tokens,
        completion_tokens,
        tokens_per_s: Some(completion_tokens as f64 / secs),
        ttft_ms: None,
    })));
    let _ = tx.send(Ok(ChatDelta::Done { finish_reason: Some(finish_reason.into()) }));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{Msg, ToolSpec};

    #[test]
    fn tools_go_in_the_system_turn_and_results_are_user_turns() {
        let mut tool_msg = Msg::tool("c1", "list_dir", "a.txt");
        tool_msg.name = Some("list_dir".into());
        let req = ChatRequest {
            messages: vec![Msg::system("Sei utile."), Msg::user("Elenca"), tool_msg],
            tools: vec![ToolSpec::function("list_dir", "Elenca una cartella", serde_json::json!({"type": "object"}))],
            ..Default::default()
        };
        let t = chat_turns(&req);
        assert_eq!(t[0].0, "system");
        assert!(t[0].1.contains("<tool_call>") && t[0].1.contains("list_dir"));
        assert_eq!(t[2].0, "user");
        assert!(t[2].1.starts_with("<tool_response name=\"list_dir\">"));
        assert!(chatml(&t).ends_with("<|im_start|>assistant\n"));
    }

    #[test]
    fn the_reasoning_switch_is_text_in_the_last_user_turn_not_in_a_tool_response() {
        use crate::types::ThinkingRequest;
        let req = ChatRequest {
            model: "qwen3-4b".into(),
            messages: vec![Msg::system("s"), Msg::user("elenca"), Msg::tool("c1", "list_dir", "a.txt")],
            thinking: Some(ThinkingRequest { enabled: false, deep: false, budget: None }),
            ..Default::default()
        };
        let t = chat_turns(&req);
        assert_eq!(t[1].1, "elenca /no_think");
        assert!(!t[2].1.contains("/no_think"));
        let plain = ChatRequest { thinking: None, ..req.clone() };
        assert_eq!(chat_turns(&plain)[1].1, "elenca");
    }

    #[test]
    fn reject_embedded_images_fails_closed_on_image_parts() {
        use crate::types::ImageUrl;

        let text_only = ChatRequest {
            model: "qwen3-4b".into(),
            messages: vec![Msg {
                role: "user".into(),
                content: Some(MsgContent::Parts(vec![ContentPart::Text { text: "solo testo".into() }])),
                ..Default::default()
            }],
            ..Default::default()
        };
        assert!(reject_embedded_images(&text_only).is_ok());

        let with_image = ChatRequest {
            model: "qwen3-vl".into(),
            messages: vec![Msg {
                role: "user".into(),
                content: Some(MsgContent::Parts(vec![
                    ContentPart::Text { text: "che cosa vedi?".into() },
                    ContentPart::ImageUrl { image_url: ImageUrl { url: "data:image/png;base64,AAAA".into() } },
                ])),
                ..Default::default()
            }],
            ..Default::default()
        };
        let err = reject_embedded_images(&with_image).expect_err("image request must fail closed");
        assert!(matches!(err, Error::Unsupported(_)), "expected Error::Unsupported, got {err:?}");
        let msg = err.to_string().to_lowercase();
        assert!(msg.contains("vision") && msg.contains("non supporta le immagini"), "{msg}");
    }

    #[test]
    fn utf8_pieces_are_reassembled() {
        let mut p = "è".as_bytes()[..1].to_vec();
        assert_eq!(take_utf8(&mut p), "");
        p.extend(&"è".as_bytes()[1..]);
        p.extend(b"!");
        assert_eq!(take_utf8(&mut p), "è!");
        assert!(p.is_empty());
    }

    #[test]
    fn take_utf8_clears_invalid_byte_sequences_after_valid_prefix() {
        let mut p = b"ok\xfftail".to_vec();
        assert_eq!(take_utf8(&mut p), "ok");
        assert!(p.is_empty());
    }

    #[tokio::test]
    async fn spawn_delta_stream_preserves_thread_name_and_delta_order() {
        let mut stream = spawn_delta_stream("aiw-test-worker", |tx| {
            let name = std::thread::current().name().unwrap_or_default().to_string();
            tx.send(Ok(ChatDelta::Text(name))).unwrap();
            tx.send(Ok(ChatDelta::Done { finish_reason: Some("stop".into()) })).unwrap();
            Ok(())
        })
        .unwrap();

        let first = stream.next().await.unwrap().unwrap();
        let second = stream.next().await.unwrap().unwrap();
        assert_eq!(first, ChatDelta::Text("aiw-test-worker".into()));
        assert_eq!(second, ChatDelta::Done { finish_reason: Some("stop".into()) });
        assert!(stream.next().await.is_none());
    }

    #[tokio::test]
    async fn spawn_delta_stream_forwards_worker_errors() {
        let mut stream = spawn_delta_stream("aiw-test-err", |tx| {
            tx.send(Ok(ChatDelta::Text("partial".into()))).unwrap();
            Err(Error::Runtime("boom".into()))
        })
        .unwrap();

        assert_eq!(stream.next().await.unwrap().unwrap(), ChatDelta::Text("partial".into()));
        let err = stream.next().await.unwrap().expect_err("worker error must be forwarded");
        assert!(matches!(err, Error::Runtime(ref msg) if msg == "boom"), "unexpected error: {err:?}");
        assert!(stream.next().await.is_none());
    }

    #[tokio::test]
    async fn spawn_delta_stream_handles_dropped_receiver() {
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let stream = spawn_delta_stream("aiw-test-drop", move |tx| {
            // Wait until receiver is dropped, then verify send fails gracefully without panicking.
            std::thread::sleep(std::time::Duration::from_millis(10));
            let _ = tx.send(Ok(ChatDelta::Text("ignored".into())));
            let _ = done_tx.send(());
            Err(Error::Runtime("after drop".into()))
        })
        .unwrap();
        drop(stream);
        done_rx.recv_timeout(std::time::Duration::from_secs(2)).expect("worker thread should finish cleanly");
    }

    #[test]
    fn emit_usage_and_done_sends_usage_then_done() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let started = Instant::now();
        emit_usage_and_done(&tx, started, 42, 12, "stop");

        let usage_delta = rx.try_recv().unwrap().unwrap();
        match usage_delta {
            ChatDelta::Usage(usage) => {
                assert_eq!(usage.prompt_tokens, 42);
                assert_eq!(usage.completion_tokens, 12);
                assert_eq!(usage.ttft_ms, None);
                let tps = usage.tokens_per_s.expect("tokens_per_s must be set");
                assert!(tps.is_finite() && tps > 0.0, "expected finite positive tokens_per_s, got {tps}");
            }
            other => panic!("expected ChatDelta::Usage, got {other:?}"),
        }
        assert_eq!(rx.try_recv().unwrap().unwrap(), ChatDelta::Done { finish_reason: Some("stop".into()) });
        assert!(rx.try_recv().is_err());

        // Dropped receiver must not panic.
        drop(rx);
        emit_usage_and_done(&tx, Instant::now(), 1, 0, "cancelled");
    }
}
