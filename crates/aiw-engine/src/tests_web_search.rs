//! Per-run web search override: `off` blocks `web_search` on parent and subagents,
//! `on` only keeps `web_search` for agents that already list it (never widens the allowlist) and counts as `off`
//! under local-only routing or strict privacy, and global `search.provider = "off"`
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
async fn web_search_on_exposes_tool_when_the_agent_lists_it() {
    let (e, backend, _d, _w) = web_search_engine(vec![ScriptedBackend::text_turn("ok")]).await;
    e.set_config("global", "search.provider", json!("duckduckgo")).unwrap();
    e.set_config("global", "routing.mode", json!("hybrid_ask")).unwrap();
    // `operator` lists `web_search` itself; `assistant` does not (it delegates), so `on` must not grant it there.
    let s = e.create_session("operator", None).unwrap();
    let run = e.start_run_from(&s.id, "notizie di oggi".into(), None, None, Some(WebSearchMode::On), vec![], None).await.unwrap();
    wait_finished(&e, &run).await;

    let reqs = backend.requests.lock().unwrap();
    assert_eq!(reqs.len(), 1);
    assert!(reqs[0].tools.iter().any(|t| t.function.name == "web_search"), "web_search should be exposed when `on` and the agent lists it");
    let sys = reqs[0].messages[0].text();
    assert!(sys.contains("# Ricerca web"), "system prompt should instruct model to use web_search");
}

#[tokio::test]
async fn global_search_provider_off_still_blocks_web_search_when_on_is_requested() {
    let (e, backend, _d, _w) = web_search_engine(vec![ScriptedBackend::text_turn("solo locale")]).await;
    e.set_config("global", "search.provider", json!("off")).unwrap();
    e.set_config("global", "routing.mode", json!("hybrid_ask")).unwrap();
    let s = e.create_session(defaults::ASSISTANT_ID, None).unwrap();
    let run = e.start_run_from(&s.id, "notizie di oggi".into(), None, None, Some(WebSearchMode::On), vec![], None).await.unwrap();
    wait_finished(&e, &run).await;

    let reqs = backend.requests.lock().unwrap();
    assert_eq!(reqs.len(), 1);
    assert!(!reqs[0].tools.iter().any(|t| t.function.name == "web_search"), "web_search must remain blocked when search.provider is off");
    let sys = reqs[0].messages[0].text();
    assert!(!sys.contains("# Ricerca web"), "system prompt must omit search instruction when search.provider is off");
}

async fn fail_closed_hides_web_search_on_operator_and_subagent(setup: impl Fn(&Engine)) {
    for mode in [Some(WebSearchMode::On), Some(WebSearchMode::Auto), None] {
        // Direct run on `operator` (which explicitly lists `web_search`).
        let (e, backend, _d, _w) = web_search_engine(vec![ScriptedBackend::text_turn("ok")]).await;
        e.set_config("global", "search.provider", json!("duckduckgo")).unwrap();
        setup(&e);
        let s = e.create_session("operator", None).unwrap();
        let run = e.start_run_from(&s.id, "notizie di oggi".into(), None, None, mode, vec![], None).await.unwrap();
        wait_finished(&e, &run).await;
        {
            let reqs = backend.requests.lock().unwrap();
            assert_eq!(reqs.len(), 1, "expected 1 request for mode {mode:?}");
            assert!(
                !reqs[0].tools.iter().any(|t| t.function.name == "web_search"),
                "operator must not expose web_search for mode {mode:?}"
            );
            assert!(!reqs[0].messages[0].text().contains("# Ricerca web"), "system prompt must omit search hint for mode {mode:?}");
        }

        // Delegated run: `assistant` delegates to `operator`.
        let turns = vec![
            ScriptedBackend::tool_turn("d1", "agent", json!({"agent_id": "operator", "task": "cerca"})),
            ScriptedBackend::text_turn("subagent ok"),
            ScriptedBackend::text_turn("parent ok"),
        ];
        let (e, backend, _d, _w) = web_search_engine(turns).await;
        e.set_config("global", "search.provider", json!("duckduckgo")).unwrap();
        setup(&e);
        let s = e.create_session(defaults::ASSISTANT_ID, None).unwrap();
        let run = e.start_run_from(&s.id, "notizie di oggi".into(), None, None, mode, vec![], None).await.unwrap();
        wait_finished(&e, &run).await;
        let reqs = backend.requests.lock().unwrap();
        assert!(reqs.len() >= 2, "expected parent and delegated subagent requests for mode {mode:?}, got {}", reqs.len());
        for (idx, req) in reqs.iter().enumerate() {
            assert!(
                !req.tools.iter().any(|t| t.function.name == "web_search"),
                "request {idx} must not expose web_search on parent or subagent for mode {mode:?}"
            );
            assert!(!req.messages[0].text().contains("# Ricerca web"), "request {idx} must omit search hint for mode {mode:?}");
        }
    }
}

#[tokio::test]
async fn web_search_fail_closed_with_local_only_routing() {
    fail_closed_hides_web_search_on_operator_and_subagent(|e| {
        e.set_config("global", "routing.mode", json!("local_only")).unwrap();
    })
    .await;
}

#[tokio::test]
async fn web_search_fail_closed_with_strict_privacy() {
    fail_closed_hides_web_search_on_operator_and_subagent(|e| {
        e.set_config("global", "routing.mode", json!("hybrid_ask")).unwrap();
        e.set_config("global", "privacy.cloud_masking_mode", json!("strict")).unwrap();
    })
    .await;
}

#[tokio::test]
async fn web_search_fail_closed_when_cloud_models_blocked() {
    fail_closed_hides_web_search_on_operator_and_subagent(|e| {
        e.set_config("global", "routing.mode", json!("hybrid_ask")).unwrap();
        e.set_config("global", "privacy.allow_cloud_models", json!(false)).unwrap();
    })
    .await;
}

#[tokio::test]
async fn web_search_on_does_not_grant_the_tool_to_an_agent_without_it() {
    let (e, backend, _d, _w) = web_search_engine(vec![ScriptedBackend::text_turn("ok")]).await;
    e.set_config("global", "search.provider", json!("duckduckgo")).unwrap();
    e.set_config("global", "routing.mode", json!("hybrid_ask")).unwrap();
    let s = e.create_session(defaults::ASSISTANT_ID, None).unwrap();
    let run = e.start_run_from(&s.id, "notizie".into(), None, None, Some(WebSearchMode::On), vec![], None).await.unwrap();
    wait_finished(&e, &run).await;
    let reqs = backend.requests.lock().unwrap();
    assert!(!reqs[0].tools.iter().any(|t| t.function.name == "web_search"), "assistant does not list web_search");
}

#[tokio::test]
async fn edit_regenerate_and_retry_preserve_stored_web_search_off_when_omitted() {
    let turns = vec![
        ScriptedBackend::text_turn("v1"),
        ScriptedBackend::text_turn("v2 edited"),
        ScriptedBackend::text_turn("v3 regenerated"),
        ScriptedBackend::text_turn("v4 retried"),
    ];
    let (e, backend, _d, _w) = web_search_engine(turns).await;
    e.set_config("global", "search.provider", json!("duckduckgo")).unwrap();
    e.set_config("global", "routing.mode", json!("hybrid_ask")).unwrap();
    let s = e.create_session("operator", None).unwrap();

    // Initial turn explicitly turns web_search off.
    let run1 = e.start_run_from(&s.id, "domanda".into(), None, None, Some(WebSearchMode::Off), vec![], None).await.unwrap();
    wait_finished(&e, &run1).await;

    let msgs = e.messages(&s.id).unwrap();
    let user_id = msgs.iter().find(|m| m.role == "user").unwrap().id.clone();

    // 1) Edit omitting web_search preserves Off.
    let run2 = e.edit_message(&s.id, &user_id, "domanda modificata".into(), None, None, vec![], None).await.unwrap();
    wait_finished(&e, &run2).await;

    // 2) Regenerate omitting web_search preserves Off.
    let msgs = e.messages(&s.id).unwrap();
    let assistant_id = msgs.iter().rev().find(|m| m.role == "assistant").unwrap().id.clone();
    let run3 = e.regenerate_message(&s.id, &assistant_id, None, None, vec![], None).await.unwrap();
    wait_finished(&e, &run3).await;

    // 3) Retry omitting web_search preserves Off.
    let run4 = e.retry_run(&s.id, None, None, vec![], None).await.unwrap();
    wait_finished(&e, &run4).await;

    let reqs = backend.requests.lock().unwrap();
    assert_eq!(reqs.len(), 4);
    for (idx, req) in reqs.iter().enumerate() {
        assert!(!req.tools.iter().any(|t| t.function.name == "web_search"), "request {idx} must preserve web_search=off");
    }
}

#[tokio::test]
async fn edit_regenerate_and_retry_honor_explicit_web_search_off_override() {
    let turns = vec![
        ScriptedBackend::text_turn("v1 auto"),
        ScriptedBackend::text_turn("v2 edited off"),
        ScriptedBackend::text_turn("v3 regen on"),
        ScriptedBackend::text_turn("v4 regen off"),
        ScriptedBackend::text_turn("v5 retry off"),
    ];
    let (e, backend, _d, _w) = web_search_engine(turns).await;
    e.set_config("global", "search.provider", json!("duckduckgo")).unwrap();
    e.set_config("global", "routing.mode", json!("hybrid_ask")).unwrap();
    let s = e.create_session("operator", None).unwrap();

    // Initial turn uses default (None / Auto) so web_search is exposed.
    let run1 = e.start_run_from(&s.id, "domanda".into(), None, None, None, vec![], None).await.unwrap();
    wait_finished(&e, &run1).await;

    let msgs = e.messages(&s.id).unwrap();
    let user_id = msgs.iter().find(|m| m.role == "user").unwrap().id.clone();

    // Edit with explicit Off hides web_search.
    let run2 = e.edit_message(&s.id, &user_id, "domanda 2".into(), None, Some(WebSearchMode::Off), vec![], None).await.unwrap();
    wait_finished(&e, &run2).await;

    // Regenerate with explicit On re-enables web_search.
    let msgs = e.messages(&s.id).unwrap();
    let assistant_id = msgs.iter().rev().find(|m| m.role == "assistant").unwrap().id.clone();
    let run3 = e.regenerate_message(&s.id, &assistant_id, None, Some(WebSearchMode::On), vec![], None).await.unwrap();
    wait_finished(&e, &run3).await;

    // Regenerate with explicit Off hides web_search again.
    let msgs = e.messages(&s.id).unwrap();
    let assistant_id = msgs.iter().rev().find(|m| m.role == "assistant").unwrap().id.clone();
    let run4 = e.regenerate_message(&s.id, &assistant_id, None, Some(WebSearchMode::Off), vec![], None).await.unwrap();
    wait_finished(&e, &run4).await;

    // Retry with explicit Off keeps web_search hidden.
    let run5 = e.retry_run(&s.id, None, Some(WebSearchMode::Off), vec![], None).await.unwrap();
    wait_finished(&e, &run5).await;

    let reqs = backend.requests.lock().unwrap();
    assert_eq!(reqs.len(), 5);
    assert!(reqs[0].tools.iter().any(|t| t.function.name == "web_search"), "initial auto turn exposes web_search");
    assert!(!reqs[1].tools.iter().any(|t| t.function.name == "web_search"), "edit with off hides web_search");
    assert!(reqs[2].tools.iter().any(|t| t.function.name == "web_search"), "regenerate with on exposes web_search");
    assert!(!reqs[3].tools.iter().any(|t| t.function.name == "web_search"), "regenerate with off hides web_search");
    assert!(!reqs[4].tools.iter().any(|t| t.function.name == "web_search"), "retry with off hides web_search");
}
