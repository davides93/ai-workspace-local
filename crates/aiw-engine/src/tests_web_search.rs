//! Per-run web search override: `off` blocks `web_search` on parent and subagents,
//! `on` exposes `web_search` on `assistant` (`Assistente`), and global `search.provider = "off"`
//! still blocks `web_search` even when `on` is requested.

use super::tests::{engine, wait_finished};
use super::*;
use aiw_runtimes::ScriptedBackend;

async fn web_search_engine(turns: Vec<Vec<aiw_runtimes::ChatDelta>>) -> (Engine, ScriptedBackend, tempfile::TempDir, tempfile::TempDir) {
    let (e, d, w) = engine(vec![]).await;
    let backend = ScriptedBackend::new(turns);
    e.register_native_runtime("llama-embedded", Arc::new(backend.clone()));
    (e, backend, d, w)
}

#[tokio::test]
async fn web_search_off_blocks_parent_and_delegated_subagent() {
    let turns = vec![
        // Parent (`assistant`) delegates to `operator` (which normally has `*` / `web_search`).
        ScriptedBackend::tool_turn("d1", "agent", json!({"agent_id": "operator", "task": "controlla"})),
        // Subagent (`operator`) answers.
        ScriptedBackend::text_turn("subagent ok"),
        // Parent finishes.
        ScriptedBackend::text_turn("parent ok"),
    ];
    let (e, backend, _d, _w) = web_search_engine(turns).await;
    e.set_config("global", "search.provider", json!("duckduckgo")).unwrap();
    let s = e.create_session(defaults::ASSISTANT_ID, None).unwrap();
    let run = e.start_run_from(&s.id, "ciao".into(), None, None, Some(WebSearchMode::Off), vec![], None).await.unwrap();
    wait_finished(&e, &run).await;

    let reqs = backend.requests.lock().unwrap();
    assert!(reqs.len() >= 2, "expected parent and subagent requests, got {}", reqs.len());
    for (idx, req) in reqs.iter().enumerate() {
        assert!(!req.tools.iter().any(|t| t.function.name == "web_search"), "request {idx} must not expose web_search when mode is off");
    }
}

#[tokio::test]
async fn web_search_on_exposes_tool_directly_on_assistant() {
    let (e, backend, _d, _w) = web_search_engine(vec![ScriptedBackend::text_turn("ok")]).await;
    e.set_config("global", "search.provider", json!("duckduckgo")).unwrap();
    let s = e.create_session(defaults::ASSISTANT_ID, None).unwrap();
    let run = e.start_run_from(&s.id, "notizie di oggi".into(), None, None, Some(WebSearchMode::On), vec![], None).await.unwrap();
    wait_finished(&e, &run).await;

    let reqs = backend.requests.lock().unwrap();
    assert_eq!(reqs.len(), 1);
    assert!(
        reqs[0].tools.iter().any(|t| t.function.name == "web_search"),
        "web_search should be exposed directly on Assistente when web_search is on"
    );
    let sys = reqs[0].messages[0].text();
    assert!(sys.contains("# Ricerca web"), "system prompt should instruct model to use web_search");
}

#[tokio::test]
async fn global_search_provider_off_still_blocks_web_search_when_on_is_requested() {
    let (e, backend, _d, _w) = web_search_engine(vec![ScriptedBackend::text_turn("solo locale")]).await;
    e.set_config("global", "search.provider", json!("off")).unwrap();
    let s = e.create_session(defaults::ASSISTANT_ID, None).unwrap();
    let run = e.start_run_from(&s.id, "notizie di oggi".into(), None, None, Some(WebSearchMode::On), vec![], None).await.unwrap();
    wait_finished(&e, &run).await;

    let reqs = backend.requests.lock().unwrap();
    assert_eq!(reqs.len(), 1);
    assert!(!reqs[0].tools.iter().any(|t| t.function.name == "web_search"), "web_search must remain blocked when search.provider is off");
    let sys = reqs[0].messages[0].text();
    assert!(!sys.contains("# Ricerca web"), "system prompt must omit search instruction when search.provider is off");
}
