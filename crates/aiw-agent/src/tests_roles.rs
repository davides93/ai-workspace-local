//! Loop-level tests of the model roles: which backend gets which call, the `check` pass, and
//! that a run without roles is untouched.

use crate::roles::{RoleModel, RolePlan, CHECK_NAME};
use crate::runner::{AgentRunner, RunHost, RunInput};
use crate::tests_support::{input, setup, TestHost};
use crate::RunBudget;
use aiw_core::api::{InferenceParams, InferenceProfile};
use aiw_runtimes::ScriptedBackend;
use serde_json::json;
use std::sync::Arc;

fn prof(model: &str) -> InferenceProfile {
    InferenceProfile {
        id: model.into(),
        name: model.into(),
        description: None,
        runtime_id: "scripted".into(),
        model: model.into(),
        params: InferenceParams { context: Some(8192), ..Default::default() },
    }
}

fn role(model: &str) -> Option<RoleModel> {
    Some(RoleModel { profile: prof(model), can_reason: true })
}

fn plan(check: bool) -> RolePlan {
    RolePlan {
        plan: role("big"),
        act: role("fast"),
        check: check.then(|| RoleModel { profile: prof("rev"), can_reason: true }),
        summarize: None,
        base_can_reason: true,
        check_enabled: check,
        mode: "custom".into(),
        notes: vec![],
    }
}

fn give(host: &TestHost, model: &str, turns: Vec<Vec<aiw_runtimes::ChatDelta>>) -> ScriptedBackend {
    let b = ScriptedBackend::new(turns);
    host.by_model.lock().unwrap().insert(model.into(), b.clone());
    b
}

fn write_call() -> Vec<aiw_runtimes::ChatDelta> {
    ScriptedBackend::tool_turn("w1", "write_file", json!({"path": "out.txt", "content": "ciao"}))
}

fn custom_events(host: &TestHost, name: &str) -> Vec<serde_json::Value> {
    host.events
        .lock()
        .unwrap()
        .iter()
        .filter_map(|e| match serde_json::to_value(e).unwrap() {
            v if v["type"] == "CUSTOM" && v["name"] == name => Some(v["value"].clone()),
            _ => None,
        })
        .collect()
}

fn with_roles(dir: &std::path::Path, plan: RolePlan) -> RunInput {
    let mut i = input(dir, "auto");
    i.roles = Some(plan);
    i
}

#[tokio::test]
async fn plan_gets_the_first_call_and_act_the_calls_after_successful_tools() {
    let (host, dir) = setup(vec![], true);
    let big = give(&host, "big", vec![ScriptedBackend::tool_turn("c1", "list_dir", json!({"path": "."}))]);
    let fast = give(&host, "fast", vec![ScriptedBackend::text_turn("Fatto.")]);
    let out = AgentRunner::run(with_roles(dir.path(), plan(false)), host.clone()).await.unwrap();
    assert_eq!(out.final_text, "Fatto.");
    let (b, f) = (big.requests.lock().unwrap(), fast.requests.lock().unwrap());
    assert_eq!((b.len(), f.len()), (1, 1));
    assert_eq!((b[0].model.as_str(), f[0].model.as_str()), ("big", "fast"));
    // Plan thinks, act does not.
    assert!(b[0].thinking.unwrap().enabled);
    assert!(!f[0].thinking.unwrap().enabled);
    // The history is shared: the act model sees the plan model's tool call and its result.
    assert!(f[0].messages.iter().any(|m| m.role == "tool") && f[0].messages.iter().any(|m| m.tool_calls.is_some()));
    // The inspector knows who handled each call.
    let models = custom_events(&host, "aiw.model");
    let seen: Vec<(&str, &str)> = models.iter().map(|v| (v["role"].as_str().unwrap(), v["model"].as_str().unwrap())).collect();
    assert_eq!(seen, vec![("plan", "big"), ("act", "fast")]);
    assert_eq!(custom_events(&host, "aiw.roles").len(), 1);
}

#[tokio::test]
async fn the_call_after_a_failed_tool_goes_back_to_the_plan_model() {
    let (host, dir) = setup(vec![], true);
    let big = give(
        &host,
        "big",
        vec![ScriptedBackend::tool_turn("c1", "read_file", json!({"path": "manca.txt"})), ScriptedBackend::text_turn("Fatto.")],
    );
    let fast = give(&host, "fast", vec![]);
    AgentRunner::run(with_roles(dir.path(), plan(false)), host.clone()).await.unwrap();
    // call 1 (first) and call 2 (after the failed read) are plan calls; the self-check note after the final text is a failure too.
    assert!(big.requests.lock().unwrap().len() >= 2);
    assert_eq!(fast.requests.lock().unwrap().len(), 0);
}

#[tokio::test]
async fn check_runs_once_after_acting_tools_and_a_failure_continues_the_run() {
    let (host, dir) = setup(vec![], true);
    let big = give(&host, "big", vec![write_call(), ScriptedBackend::text_turn("Corretto.")]);
    let fast = give(&host, "fast", vec![ScriptedBackend::text_turn("Fatto.")]);
    let rev = give(
        &host,
        "rev",
        vec![ScriptedBackend::text_turn("FAIL: il file non contiene il testo richiesto"), ScriptedBackend::text_turn("FAIL: ancora no")],
    );
    let mut i = with_roles(dir.path(), plan(true));
    i.budget = Arc::new(RunBudget::unlimited());
    let budget = i.budget.clone();
    let out = AgentRunner::run(i, host.clone()).await.unwrap();
    // One review only, however many times the run finishes; the correction came from the plan model.
    assert_eq!(rev.requests.lock().unwrap().len(), 1);
    assert_eq!(out.final_text, "Corretto.");
    assert_eq!((big.requests.lock().unwrap().len(), fast.requests.lock().unwrap().len()), (2, 1));
    let note = out.new_messages.iter().find(|m| m.name.as_deref() == Some(CHECK_NAME)).expect("feedback stored");
    assert!(note.content.contains("il file non contiene il testo richiesto"));
    let checks = custom_events(&host, "aiw.check");
    assert_eq!(checks.len(), 1);
    assert_eq!(checks[0]["passed"], false);
    // The review is a model call like any other: plan, act, check, plan.
    assert_eq!(budget.used_turns(), 4);
    // The reviewer sees the request and the action, not the whole conversation.
    let r = &rev.requests.lock().unwrap()[0];
    assert_eq!(r.messages.len(), 2);
    assert!(r.messages[1].text().contains("write_file"));
}

#[tokio::test]
async fn a_passing_check_ends_the_run_and_read_only_runs_are_not_checked() {
    // acted + PASS
    let (host, dir) = setup(vec![], true);
    give(&host, "big", vec![write_call()]);
    give(&host, "fast", vec![ScriptedBackend::text_turn("Fatto.")]);
    let rev = give(&host, "rev", vec![ScriptedBackend::text_turn("PASS: il file c'è")]);
    let out = AgentRunner::run(with_roles(dir.path(), plan(true)), host.clone()).await.unwrap();
    assert_eq!(out.final_text, "Fatto.");
    assert_eq!(rev.requests.lock().unwrap().len(), 1);
    assert_eq!(custom_events(&host, "aiw.check")[0]["passed"], true);

    // only reads: no check
    let (host, dir) = setup(vec![], true);
    give(&host, "big", vec![ScriptedBackend::tool_turn("c1", "list_dir", json!({"path": "."}))]);
    give(&host, "fast", vec![ScriptedBackend::text_turn("Vuota.")]);
    let rev = give(&host, "rev", vec![]);
    AgentRunner::run(with_roles(dir.path(), plan(true)), host.clone()).await.unwrap();
    assert_eq!(rev.requests.lock().unwrap().len(), 0);
    assert!(custom_events(&host, "aiw.check").is_empty());
}

#[tokio::test]
async fn a_failed_acting_tool_does_not_trigger_the_check_and_a_garbled_verdict_passes() {
    let (host, dir) = setup(vec![], true);
    give(&host, "big", vec![write_call()]);
    give(&host, "fast", vec![ScriptedBackend::text_turn("Fatto.")]);
    let rev = give(&host, "rev", vec![ScriptedBackend::text_turn("boh, forse")]);
    let out = AgentRunner::run(with_roles(dir.path(), plan(true)), host.clone()).await.unwrap();
    assert_eq!(out.final_text, "Fatto.");
    assert_eq!(rev.requests.lock().unwrap().len(), 1);

    // the write is refused (plan mode): nothing acted, nothing to check
    let (host, dir) = setup(vec![], false);
    give(&host, "big", vec![write_call()]);
    give(&host, "fast", vec![ScriptedBackend::text_turn("Non ho potuto.")]);
    let rev = give(&host, "rev", vec![]);
    let mut i = with_roles(dir.path(), plan(true));
    i.policy.mode = "ask".into();
    AgentRunner::run(i, host.clone()).await.unwrap();
    assert_eq!(rev.requests.lock().unwrap().len(), 0);
}

#[tokio::test]
async fn a_role_that_cannot_start_falls_back_to_the_agents_own_model() {
    let (host, dir) = setup(vec![ScriptedBackend::text_turn("Ciao.")], true);
    host.unavailable.lock().unwrap().insert("big".into());
    let out = AgentRunner::run(with_roles(dir.path(), plan(false)), host.clone()).await.unwrap();
    assert_eq!(out.final_text, "Ciao.");
    // the default backend of the host (the agent's own) answered
    assert_eq!(host.backend.requests.lock().unwrap().len(), 1);
    assert_eq!(host.backend.requests.lock().unwrap()[0].model, "scripted");
}

#[tokio::test]
async fn compaction_uses_the_summarize_model() {
    let (host, dir) = setup(vec![], true);
    let tiny = give(&host, "tiny", vec![ScriptedBackend::text_turn("Riassunto breve.")]);
    give(&host, "big", vec![ScriptedBackend::text_turn("Ok.")]);
    let mut p = plan(false);
    p.summarize = role("tiny");
    let mut i = with_roles(dir.path(), p);
    i.compact_at = 0.0001;
    i.history = (0..8).map(|n| aiw_runtimes::Msg::user(format!("messaggio numero {n} con un po' di testo per fare volume"))).collect();
    AgentRunner::run(i, host.clone()).await.unwrap();
    let t = tiny.requests.lock().unwrap();
    assert_eq!(t.len(), 1);
    assert_eq!(t[0].model, "tiny");
    assert!(t[0].messages[0].text().contains("Riassumi"));
}

#[tokio::test]
async fn without_roles_nothing_changes() {
    let (host, dir) = setup(vec![write_call_turn(), ScriptedBackend::text_turn("Fatto.")], true);
    let out = AgentRunner::run(input(dir.path(), "auto"), host.clone()).await.unwrap();
    assert_eq!(out.final_text, "Fatto.");
    let reqs = host.backend.requests.lock().unwrap();
    // exactly the two calls of the loop, no review, the agent's own model, no thinking flag
    assert_eq!(reqs.len(), 2);
    assert!(reqs.iter().all(|r| r.model == "scripted" && r.thinking.is_none()));
    for name in ["aiw.model", "aiw.roles", "aiw.check"] {
        assert!(custom_events(&host, name).is_empty(), "{name} must not appear without roles");
    }
    assert!(out.new_messages.iter().all(|m| m.name.as_deref() != Some(CHECK_NAME)));
}

fn write_call_turn() -> Vec<aiw_runtimes::ChatDelta> {
    write_call()
}

fn cloud_prof(model: &str) -> InferenceProfile {
    InferenceProfile {
        id: model.into(),
        name: model.into(),
        description: None,
        runtime_id: "remote-openai".into(),
        model: model.into(),
        params: InferenceParams { context: Some(128_000), ..Default::default() },
    }
}

#[tokio::test]
async fn vision_and_long_context_escalations_switch_only_the_needing_turn() {
    use crate::runner::{HybridConfig, CLOUD_BUDGET_EVENT, ESCALATION_EVENT};

    // Vision escalation: turn 1 has an image -> cloud vision; turn 2 is text-only -> local.
    let (host, dir) = setup(vec![ScriptedBackend::text_turn("Risposta locale.")], true);
    let cloud_vis = give(&host, "cloud-vis", vec![ScriptedBackend::tool_turn("c1", "list_dir", json!({"path": "."}))]);
    let mut i = input(dir.path(), "auto");
    i.user_extra.images = vec!["data:image/png;base64,AA==".into()];
    i.hybrid = Some(HybridConfig {
        mode: "hybrid_auto".into(),
        cloud_roles: vec!["vision".into(), "long_context".into()],
        local_supports_vision: false,
        vision_profile: Some(cloud_prof("cloud-vis")),
        long_context_profile: None,
    });
    let out = AgentRunner::run(i, host.clone()).await.unwrap();
    assert_eq!(out.final_text, "Risposta locale.");
    assert_eq!(cloud_vis.requests.lock().unwrap().len(), 1);
    assert_eq!(host.backend.requests.lock().unwrap().len(), 1);
    let esc = custom_events(&host, ESCALATION_EVENT);
    assert_eq!(esc.len(), 1);
    assert_eq!(esc[0]["reason"], "vision");
    assert_eq!(esc[0]["model"], "cloud-vis");

    // Long context escalation: local context is tiny (50), prompt exceeds it -> cloud long_context.
    let (host, dir) = setup(vec![], true);
    let cloud_long = give(&host, "cloud-long", vec![ScriptedBackend::text_turn("Gestito in cloud.")]);
    let mut i = input(dir.path(), "auto");
    i.profile.params.context = Some(50);
    i.compact_at = 10.0; // avoid compaction shrinking before escalation check
    i.user_input = "parola ".repeat(120);
    i.hybrid = Some(HybridConfig {
        mode: "hybrid_auto".into(),
        cloud_roles: vec!["long_context".into()],
        local_supports_vision: true,
        vision_profile: None,
        long_context_profile: Some(cloud_prof("cloud-long")),
    });
    let out = AgentRunner::run(i, host.clone()).await.unwrap();
    assert_eq!(out.final_text, "Gestito in cloud.");
    assert_eq!(cloud_long.requests.lock().unwrap().len(), 1);
    assert_eq!(host.backend.requests.lock().unwrap().len(), 0);
    let esc = custom_events(&host, ESCALATION_EVENT);
    assert_eq!(esc.len(), 1);
    assert_eq!(esc[0]["reason"], "long_context");
    assert!(custom_events(&host, CLOUD_BUDGET_EVENT).is_empty());
    let snapshots: Vec<aiw_core::api::RunState> = host
        .events
        .lock()
        .unwrap()
        .iter()
        .filter_map(|e| match e {
            aiw_core::events::AgEvent::StateSnapshot { snapshot } => Some(snapshot.clone()),
            _ => None,
        })
        .collect();
    assert!(
        snapshots.iter().any(|s| s.runtime.as_deref() == Some("remote-openai") && s.model.as_deref() == Some("cloud-long")),
        "expected StateSnapshot with escalated cloud runtime/model, got: {snapshots:?}"
    );
    // Later snapshots (usage) do not repeat runtime and model: the last one that names them is what the clients show.
    let last_snap = snapshots.iter().rev().find(|s| s.runtime.is_some()).expect("at least one StateSnapshot with a runtime");
    assert_eq!(last_snap.runtime.as_deref(), Some("remote-openai"));
    assert_eq!(last_snap.model.as_deref(), Some("cloud-long"));

    // local_only never escalates even when vision_profile is present.
    let (host, dir) = setup(vec![ScriptedBackend::text_turn("Solo locale.")], true);
    let cloud_vis = give(&host, "cloud-vis", vec![]);
    let mut i = input(dir.path(), "auto");
    i.user_extra.images = vec!["data:image/png;base64,AA==".into()];
    i.hybrid = Some(HybridConfig {
        mode: "local_only".into(),
        cloud_roles: vec!["vision".into()],
        local_supports_vision: false,
        vision_profile: Some(cloud_prof("cloud-vis")),
        long_context_profile: None,
    });
    let out = AgentRunner::run(i, host.clone()).await.unwrap();
    assert_eq!(out.final_text, "Solo locale.");
    assert_eq!(cloud_vis.requests.lock().unwrap().len(), 0);
    assert_eq!(host.backend.requests.lock().unwrap().len(), 1);

    // hybrid_ask denies escalation when host.approve returns false.
    let (host, dir) = setup(vec![ScriptedBackend::text_turn("Negato, resto locale.")], false);
    let cloud_vis = give(&host, "cloud-vis", vec![]);
    let mut i = input(dir.path(), "auto");
    i.user_extra.images = vec!["data:image/png;base64,AA==".into()];
    i.hybrid = Some(HybridConfig {
        mode: "hybrid_ask".into(),
        cloud_roles: vec!["vision".into()],
        local_supports_vision: false,
        vision_profile: Some(cloud_prof("cloud-vis")),
        long_context_profile: None,
    });
    let out = AgentRunner::run(i, host.clone()).await.unwrap();
    assert_eq!(out.final_text, "Negato, resto locale.");
    assert_eq!(cloud_vis.requests.lock().unwrap().len(), 0);
    assert_eq!(host.backend.requests.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn cloud_budget_exhaustion_falls_back_to_local_and_emits_event() {
    use crate::runner::CLOUD_BUDGET_EVENT;

    let (host, dir) = setup(vec![ScriptedBackend::text_turn("Fallback locale.")], true);
    // Cloud plan turn uses 60 tokens (exceeding the 50-token cloud budget).
    let mut turn1 = ScriptedBackend::tool_turn("c1", "list_dir", json!({"path": "."}));
    turn1.push(aiw_runtimes::ChatDelta::Usage(aiw_runtimes::TokenUsage {
        prompt_tokens: 40,
        completion_tokens: 20,
        tokens_per_s: None,
        ttft_ms: None,
    }));
    let cloud_plan = give(&host, "cloud-plan", vec![turn1]);
    let mut rp = RolePlan::default();
    let cp = Some(RoleModel { profile: cloud_prof("cloud-plan"), can_reason: true });
    rp.plan = cp.clone();
    rp.act = cp; // also remote, so turn 2 would try cloud if budget were not exceeded
    let mut i = with_roles(dir.path(), rp);
    i.hybrid = Some(crate::runner::HybridConfig {
        mode: "hybrid_auto".into(),
        cloud_roles: vec!["plan".into()],
        local_supports_vision: true,
        vision_profile: None,
        long_context_profile: None,
    });
    i.budget = Arc::new(RunBudget::unlimited().with_cloud_budget(Some(50)));

    let out = AgentRunner::run(i, host.clone()).await.unwrap();
    assert_eq!(out.final_text, "Fallback locale.");
    assert_eq!(cloud_plan.requests.lock().unwrap().len(), 1, "only turn 1 used cloud");
    assert_eq!(host.backend.requests.lock().unwrap().len(), 1, "turn 2 fell back to local");
    let budget_events = custom_events(&host, CLOUD_BUDGET_EVENT);
    assert_eq!(budget_events.len(), 1);
    assert_eq!(budget_events[0]["fallback"], "local");
    assert_eq!(budget_events[0]["used"], 60);
    assert_eq!(budget_events[0]["limit"], 50);
}

#[tokio::test]
async fn missing_hybrid_config_refuses_cloud_and_peer_turns() {
    let (host, dir) = setup(vec![ScriptedBackend::text_turn("Resto locale.")], true);
    let cloud = give(&host, "cloud-plan", vec![ScriptedBackend::text_turn("non dovevo")]);
    let rp = RolePlan { plan: Some(RoleModel { profile: cloud_prof("cloud-plan"), can_reason: true }), ..Default::default() };
    let i = with_roles(dir.path(), rp);
    assert!(i.hybrid.is_none());
    let out = AgentRunner::run(i, host.clone()).await.unwrap();
    assert_eq!(out.final_text, "Resto locale.");
    assert_eq!(cloud.requests.lock().unwrap().len(), 0, "missing hybrid config must not call the cloud");
    assert!(!host.backend.requests.lock().unwrap().is_empty());

    // The plan role itself is the paired peer: the first call must stay local.
    let (host, dir) = setup(vec![ScriptedBackend::text_turn("Resto locale.")], true);
    let peer_be = give(&host, "peer-model", vec![ScriptedBackend::text_turn("non dovevo")]);
    let mut peer = cloud_prof("peer-model");
    peer.runtime_id = "aiw-peer".into();
    let rp = RolePlan { plan: Some(RoleModel { profile: peer, can_reason: false }), ..Default::default() };
    let i = with_roles(dir.path(), rp);
    let out = AgentRunner::run(i, host.clone()).await.unwrap();
    assert_eq!(out.final_text, "Resto locale.");
    assert_eq!(peer_be.requests.lock().unwrap().len(), 0, "missing hybrid config must not call a paired peer");
}

#[tokio::test]
async fn peer_budget_exhaustion_falls_back_to_local() {
    use crate::runner::CLOUD_BUDGET_EVENT;

    let (host, dir) = setup(vec![ScriptedBackend::text_turn("Fallback locale.")], true);
    let mut turn1 = ScriptedBackend::tool_turn("c1", "list_dir", json!({"path": "."}));
    turn1.push(aiw_runtimes::ChatDelta::Usage(aiw_runtimes::TokenUsage {
        prompt_tokens: 40,
        completion_tokens: 20,
        tokens_per_s: None,
        ttft_ms: None,
    }));
    let mut peer = cloud_prof("peer-plan");
    peer.runtime_id = "aiw-peer".into();
    let peer_be = give(&host, "peer-plan", vec![turn1]);
    let rp = RolePlan {
        plan: Some(RoleModel { profile: peer.clone(), can_reason: true }),
        act: Some(RoleModel { profile: peer, can_reason: false }),
        ..Default::default()
    };
    let mut i = with_roles(dir.path(), rp);
    i.hybrid = Some(crate::runner::HybridConfig {
        mode: "hybrid_auto".into(),
        cloud_roles: vec!["plan".into()],
        local_supports_vision: true,
        vision_profile: None,
        long_context_profile: None,
    });
    i.budget = Arc::new(RunBudget::unlimited().with_cloud_budget(Some(50)));
    let out = AgentRunner::run(i, host.clone()).await.unwrap();
    assert_eq!(out.final_text, "Fallback locale.");
    assert_eq!(peer_be.requests.lock().unwrap().len(), 1, "only the first turn may use the peer");
    assert_eq!(host.backend.requests.lock().unwrap().len(), 1, "the next turn stays local once the budget is spent");
    assert_eq!(custom_events(&host, CLOUD_BUDGET_EVENT).len(), 1);
}

#[tokio::test]
async fn check_pass_does_not_escalate_to_cloud_without_confirmation() {
    let (host, dir) = setup(vec![], false);
    give(&host, "big", vec![write_call()]);
    give(&host, "fast", vec![ScriptedBackend::text_turn("Fatto.")]);
    let cloud = give(&host, "cloud-check", vec![ScriptedBackend::text_turn("PASS")]);
    let mut rp = plan(false);
    rp.check = Some(RoleModel { profile: cloud_prof("cloud-check"), can_reason: false });
    rp.check_enabled = true;
    let mut i = with_roles(dir.path(), rp);
    i.policy.mode = "auto".into();
    i.hybrid = Some(crate::runner::HybridConfig {
        mode: "hybrid_ask".into(),
        cloud_roles: vec!["plan".into()],
        local_supports_vision: true,
        vision_profile: None,
        long_context_profile: None,
    });
    let out = AgentRunner::run(i, host.clone()).await.unwrap();
    assert_eq!(out.final_text, "Fatto.");
    assert_eq!(cloud.requests.lock().unwrap().len(), 0, "a check pass must not call the cloud when confirmation is refused");
}

#[tokio::test]
async fn external_sidecar_enforces_hybrid_gate_confirmation_budget_and_check_pass() {
    use crate::runner::{HybridConfig, CLOUD_BUDGET_EVENT, MODEL_EVENT};

    let sidecar_prof = |model: &str| InferenceProfile {
        id: model.into(),
        name: model.into(),
        description: None,
        runtime_id: "ollama".into(),
        model: model.into(),
        params: InferenceParams { context: Some(8192), ..Default::default() },
    };

    // 1. Without HybridConfig, a turn targeting a non-loopback sidecar fails closed to local.
    let (host, dir) = setup(vec![ScriptedBackend::text_turn("Resto locale.")], true);
    host.remote_runtimes.lock().unwrap().insert("ollama".into());
    let ext_plan = give(&host, "ext-ollama", vec![ScriptedBackend::text_turn("non dovevo")]);
    let rp = RolePlan { plan: Some(RoleModel { profile: sidecar_prof("ext-ollama"), can_reason: true }), ..Default::default() };
    let i = with_roles(dir.path(), rp);
    assert!(i.hybrid.is_none());
    let out = AgentRunner::run(i, host.clone()).await.unwrap();
    assert_eq!(out.final_text, "Resto locale.");
    assert_eq!(ext_plan.requests.lock().unwrap().len(), 0, "missing HybridConfig must block external sidecar");
    assert_eq!(host.backend.requests.lock().unwrap().len(), 1);

    // 2. Under hybrid_ask, denying cloud_escalation keeps the turn local; approving calls the
    //    external sidecar, emits MODEL_EVENT with remote: true, and charges cloud_budget_tokens.
    let (host, dir) = setup(vec![ScriptedBackend::text_turn("Negato locale.")], false);
    host.remote_runtimes.lock().unwrap().insert("ollama".into());
    let ext_plan = give(&host, "ext-ollama", vec![ScriptedBackend::text_turn("non dovevo")]);
    let rp = RolePlan { plan: Some(RoleModel { profile: sidecar_prof("ext-ollama"), can_reason: true }), ..Default::default() };
    let mut i = with_roles(dir.path(), rp);
    i.hybrid = Some(HybridConfig {
        mode: "hybrid_ask".into(),
        cloud_roles: vec!["plan".into()],
        local_supports_vision: true,
        vision_profile: None,
        long_context_profile: None,
    });
    let out = AgentRunner::run(i, host.clone()).await.unwrap();
    assert_eq!(out.final_text, "Negato locale.");
    assert_eq!(ext_plan.requests.lock().unwrap().len(), 0);
    assert!(
        host.approval_requests.lock().unwrap().iter().any(|r| r.tool == "cloud_escalation" && r.args["runtime"] == "ollama"),
        "hybrid_ask must request cloud_escalation for external sidecar"
    );

    // Approved under hybrid_ask: turn 1 charges 60 cloud tokens (> 50 budget), so turn 2 falls back to local.
    let (host, dir) = setup(vec![ScriptedBackend::text_turn("Fallback budget locale.")], true);
    host.remote_runtimes.lock().unwrap().insert("ollama".into());
    let mut turn1 = ScriptedBackend::tool_turn("c1", "list_dir", json!({"path": "."}));
    turn1.push(aiw_runtimes::ChatDelta::Usage(aiw_runtimes::TokenUsage {
        prompt_tokens: 40,
        completion_tokens: 20,
        tokens_per_s: None,
        ttft_ms: None,
    }));
    let ext_plan = give(&host, "ext-ollama", vec![turn1]);
    let sp = Some(RoleModel { profile: sidecar_prof("ext-ollama"), can_reason: true });
    let rp = RolePlan { plan: sp.clone(), act: sp, ..Default::default() };
    let mut i = with_roles(dir.path(), rp);
    i.hybrid = Some(HybridConfig {
        mode: "hybrid_ask".into(),
        cloud_roles: vec!["plan".into()],
        local_supports_vision: true,
        vision_profile: None,
        long_context_profile: None,
    });
    i.budget = Arc::new(RunBudget::unlimited().with_cloud_budget(Some(50)));
    let budget = i.budget.clone();
    let out = AgentRunner::run(i, host.clone()).await.unwrap();
    assert_eq!(out.final_text, "Fallback budget locale.");
    assert_eq!(ext_plan.requests.lock().unwrap().len(), 1);
    assert_eq!(host.backend.requests.lock().unwrap().len(), 1);
    assert_eq!(budget.used_cloud_tokens(), 60);
    assert_eq!(custom_events(&host, CLOUD_BUDGET_EVENT).len(), 1);
    let models = custom_events(&host, MODEL_EVENT);
    assert!(
        models.iter().any(|v| v["runtime"] == "ollama" && v["remote"] == true),
        "MODEL_EVENT must report remote: true for external sidecar: {models:?}"
    );
    assert!(
        host.approval_requests.lock().unwrap().iter().any(|r| r.tool == "cloud_escalation" && r.args["runtime"] == "ollama"),
        "hybrid_ask must prompt for external sidecar turn"
    );

    // 3. maybe_check pass targeting an external sidecar: refused when hybrid_ask denies;
    //    approved charges cloud budget and emits remote: true in MODEL_EVENT.
    let (host, dir) = setup(vec![ScriptedBackend::text_turn("PASS")], false);
    host.remote_runtimes.lock().unwrap().insert("ollama".into());
    give(&host, "big", vec![write_call()]);
    give(&host, "fast", vec![ScriptedBackend::text_turn("Fatto.")]);
    let ext_check = give(&host, "ext-check", vec![ScriptedBackend::text_turn("PASS")]);
    let mut rp = plan(false);
    rp.check = Some(RoleModel { profile: sidecar_prof("ext-check"), can_reason: false });
    rp.check_enabled = true;
    let mut i = with_roles(dir.path(), rp);
    i.policy.mode = "auto".into();
    i.hybrid = Some(HybridConfig {
        mode: "hybrid_ask".into(),
        cloud_roles: vec!["plan".into()],
        local_supports_vision: true,
        vision_profile: None,
        long_context_profile: None,
    });
    let out = AgentRunner::run(i, host.clone()).await.unwrap();
    assert_eq!(out.final_text, "Fatto.");
    assert_eq!(ext_check.requests.lock().unwrap().len(), 0, "denied hybrid_ask must block external sidecar check pass");
    assert!(
        host.approval_requests
            .lock()
            .unwrap()
            .iter()
            .any(|r| r.tool == "cloud_escalation" && r.args["role"] == "check" && r.args["runtime"] == "ollama"),
        "hybrid_ask must prompt for external sidecar check pass"
    );

    let (host, dir) = setup(vec![], true);
    host.remote_runtimes.lock().unwrap().insert("ollama".into());
    give(&host, "big", vec![write_call()]);
    give(&host, "fast", vec![ScriptedBackend::text_turn("Fatto.")]);
    let check_turn = vec![
        aiw_runtimes::ChatDelta::Text("PASS".into()),
        aiw_runtimes::ChatDelta::Usage(aiw_runtimes::TokenUsage {
            prompt_tokens: 15,
            completion_tokens: 5,
            tokens_per_s: None,
            ttft_ms: None,
        }),
        aiw_runtimes::ChatDelta::Done { finish_reason: Some("stop".into()) },
    ];
    let ext_check = give(&host, "ext-check", vec![check_turn]);
    let mut rp = plan(false);
    rp.check = Some(RoleModel { profile: sidecar_prof("ext-check"), can_reason: false });
    rp.check_enabled = true;
    let mut i = with_roles(dir.path(), rp);
    i.policy.mode = "auto".into();
    i.hybrid = Some(HybridConfig {
        mode: "hybrid_ask".into(),
        cloud_roles: vec!["plan".into()],
        local_supports_vision: true,
        vision_profile: None,
        long_context_profile: None,
    });
    i.budget = Arc::new(RunBudget::unlimited().with_cloud_budget(Some(100)));
    let budget = i.budget.clone();
    let out = AgentRunner::run(i, host.clone()).await.unwrap();
    assert_eq!(out.final_text, "Fatto.");
    assert_eq!(ext_check.requests.lock().unwrap().len(), 1);
    assert_eq!(budget.used_cloud_tokens(), 20);
    let models = custom_events(&host, MODEL_EVENT);
    assert!(
        models.iter().any(|v| v["role"] == "check" && v["runtime"] == "ollama" && v["remote"] == true),
        "check pass MODEL_EVENT must report remote: true for external sidecar: {models:?}"
    );
}

#[tokio::test]
async fn compaction_respects_local_only_hybrid_ask_and_cloud_budget_with_local_and_trim_fallback() {
    use crate::runner::CLOUD_BUDGET_EVENT;

    let long_history = || {
        (0..8)
            .map(|n| aiw_runtimes::Msg::user(format!("messaggio numero {n} con abbastanza testo da attivare la compattazione")))
            .collect::<Vec<_>>()
    };

    // 1. Missing HybridConfig (local_only): cloud summarizer is skipped and local base summarizes.
    let (host, dir) = setup(vec![ScriptedBackend::text_turn("Riassunto locale."), ScriptedBackend::text_turn("Risposta finale.")], true);
    let cloud_summ = give(&host, "cloud-summ", vec![ScriptedBackend::text_turn("non dovevo")]);
    let rp = RolePlan { summarize: Some(RoleModel { profile: cloud_prof("cloud-summ"), can_reason: false }), ..Default::default() };
    let mut i = with_roles(dir.path(), rp);
    i.compact_at = 0.0001;
    i.history = long_history();
    assert!(i.hybrid.is_none());
    let out = AgentRunner::run(i, host.clone()).await.unwrap();
    assert_eq!(out.final_text, "Risposta finale.");
    assert_eq!(cloud_summ.requests.lock().unwrap().len(), 0, "local_only must not call cloud summarizer");
    assert_eq!(host.backend.requests.lock().unwrap().len(), 2, "local base must summarize and answer");

    // 2. hybrid_ask denied: cloud summarizer is not called; falls back to local base.
    let (host, dir) =
        setup(vec![ScriptedBackend::text_turn("Riassunto locale dopo rifiuto."), ScriptedBackend::text_turn("Fatto locale.")], false);
    let cloud_summ = give(&host, "cloud-summ", vec![ScriptedBackend::text_turn("non dovevo")]);
    let rp = RolePlan { summarize: Some(RoleModel { profile: cloud_prof("cloud-summ"), can_reason: false }), ..Default::default() };
    let mut i = with_roles(dir.path(), rp);
    i.compact_at = 0.0001;
    i.history = long_history();
    i.hybrid = Some(crate::runner::HybridConfig {
        mode: "hybrid_ask".into(),
        cloud_roles: vec!["plan".into()],
        local_supports_vision: true,
        vision_profile: None,
        long_context_profile: None,
    });
    let out = AgentRunner::run(i, host.clone()).await.unwrap();
    assert_eq!(out.final_text, "Fatto locale.");
    assert_eq!(cloud_summ.requests.lock().unwrap().len(), 0, "denied hybrid_ask must not call cloud summarizer");
    assert_eq!(host.backend.requests.lock().unwrap().len(), 2);

    // 3. cloud_budget_exceeded() with cloud base model (no local model available):
    // skips cloud summarizer and completes via deterministic_trim without calling any remote summarizer.
    let (host, dir) = setup(vec![ScriptedBackend::text_turn("Risposta dopo trim.")], true);
    let cloud_summ = give(&host, "cloud-summ", vec![ScriptedBackend::text_turn("non dovevo")]);
    let rp = RolePlan { summarize: Some(RoleModel { profile: cloud_prof("cloud-summ"), can_reason: false }), ..Default::default() };
    let mut i = with_roles(dir.path(), rp);
    i.profile.runtime_id = "remote-openai".into();
    i.compact_at = 0.0001;
    i.history = (0..8).map(|n| aiw_runtimes::Msg::user(format!("messaggio {n} {}", "x".repeat(400)))).collect();
    i.hybrid = Some(crate::runner::HybridConfig {
        mode: "hybrid_auto".into(),
        cloud_roles: vec!["plan".into()],
        local_supports_vision: true,
        vision_profile: None,
        long_context_profile: None,
    });
    let budget = Arc::new(RunBudget::unlimited().with_cloud_budget(Some(50)));
    budget.record_cloud_tokens(60); // already exceeded
    i.budget = budget;
    let out = AgentRunner::run(i, host.clone()).await.unwrap();
    assert_eq!(out.final_text, "Risposta dopo trim.");
    assert_eq!(cloud_summ.requests.lock().unwrap().len(), 0, "over-budget compaction must not call cloud summarizer");
    assert_eq!(host.backend.requests.lock().unwrap().len(), 1, "only the main turn ran; compaction used deterministic_trim");
    assert!(!custom_events(&host, "aiw.compacted").is_empty(), "deterministic_trim must emit aiw.compacted");
    assert!(!custom_events(&host, CLOUD_BUDGET_EVENT).is_empty(), "budget exhaustion event must be emitted");
}

#[tokio::test]
async fn compaction_records_total_and_cloud_token_usage_into_run_budget() {
    let long_history: Vec<aiw_runtimes::Msg> = (0..8)
        .map(|n| aiw_runtimes::Msg::user(format!("messaggio numero {n} con abbastanza testo da attivare la compattazione")))
        .collect();

    // Cloud summarizer records both total and cloud tokens.
    let (host, dir) = setup(vec![ScriptedBackend::text_turn("Risposta locale.")], true);
    let summ_turn = vec![
        aiw_runtimes::ChatDelta::Text("Riassunto cloud compatto.".into()),
        aiw_runtimes::ChatDelta::Usage(aiw_runtimes::TokenUsage {
            prompt_tokens: 70,
            completion_tokens: 30,
            tokens_per_s: None,
            ttft_ms: None,
        }),
        aiw_runtimes::ChatDelta::Done { finish_reason: None },
    ];
    let cloud_summ = give(&host, "cloud-summ", vec![summ_turn]);
    let rp = RolePlan { summarize: Some(RoleModel { profile: cloud_prof("cloud-summ"), can_reason: false }), ..Default::default() };
    let mut i = with_roles(dir.path(), rp);
    i.compact_at = 0.0001;
    i.history = long_history.clone();
    i.hybrid = Some(crate::runner::HybridConfig {
        mode: "hybrid_auto".into(),
        cloud_roles: vec!["plan".into()],
        local_supports_vision: true,
        vision_profile: None,
        long_context_profile: None,
    });
    let budget = Arc::new(RunBudget::unlimited().with_cloud_budget(Some(500)));
    i.budget = budget.clone();
    let out = AgentRunner::run(i, host.clone()).await.unwrap();
    assert_eq!(out.final_text, "Risposta locale.");
    assert_eq!(cloud_summ.requests.lock().unwrap().len(), 1);
    let main_tokens = out.usage.prompt_tokens + out.usage.completion_tokens;
    assert_eq!(
        budget.used_tokens(),
        100 + main_tokens,
        "summarize_chunked must record total tokens into RunBudget in addition to the main turn"
    );
    assert_eq!(budget.used_cloud_tokens(), 100, "cloud summarizer must record cloud tokens into RunBudget");

    // Local summarizer records total tokens only (0 cloud tokens).
    let local_summ_turn = vec![
        aiw_runtimes::ChatDelta::Text("Riassunto locale compatto.".into()),
        aiw_runtimes::ChatDelta::Usage(aiw_runtimes::TokenUsage {
            prompt_tokens: 45,
            completion_tokens: 15,
            tokens_per_s: None,
            ttft_ms: None,
        }),
        aiw_runtimes::ChatDelta::Done { finish_reason: None },
    ];
    let (host, dir) = setup(vec![local_summ_turn, ScriptedBackend::text_turn("Risposta locale.")], true);
    let mut i = input(dir.path(), "auto");
    i.compact_at = 0.0001;
    i.history = long_history;
    let local_budget = Arc::new(RunBudget::unlimited().with_cloud_budget(Some(500)));
    i.budget = local_budget.clone();
    let out = AgentRunner::run(i, host.clone()).await.unwrap();
    assert_eq!(out.final_text, "Risposta locale.");
    let local_main_tokens = out.usage.prompt_tokens + out.usage.completion_tokens;
    assert_eq!(local_budget.used_tokens(), 60 + local_main_tokens, "local summarizer must record total tokens");
    assert_eq!(local_budget.used_cloud_tokens(), 0, "local summarizer must not charge cloud tokens");
}

#[tokio::test]
async fn hybrid_vision_run_on_llama_embedded_escalates_image_turn_to_vision_profile() {
    let (host, dir) = setup(vec![ScriptedBackend::text_turn("non dovevo rispondere localmente")], true);
    let cloud_vision = give(&host, "gpt-4o-vision", vec![ScriptedBackend::text_turn("Vedo un gatto nell'immagine.")]);
    let mut i = input(dir.path(), "auto");
    i.profile.runtime_id = "llama-embedded".into();
    i.profile.model = "gemma3-vl-4b".into();
    i.user_input = "Che cosa vedi?".into();
    i.user_extra.images = vec!["data:image/png;base64,iVBORw0KGgo=".into()];
    i.hybrid = Some(crate::runner::HybridConfig {
        mode: "hybrid_auto".into(),
        cloud_roles: vec!["vision".into()],
        local_supports_vision: false,
        vision_profile: Some(cloud_prof("gpt-4o-vision")),
        long_context_profile: None,
    });
    let out = AgentRunner::run(i, host.clone()).await.unwrap();
    assert_eq!(out.final_text, "Vedo un gatto nell'immagine.");
    assert_eq!(cloud_vision.requests.lock().unwrap().len(), 1, "image turn must escalate to cloud vision_profile");
    assert_eq!(host.backend.requests.lock().unwrap().len(), 0, "llama-embedded must not receive the image turn");
}

#[allow(dead_code)]
fn _assert_host_is_run_host(h: &TestHost) -> &dyn RunHost {
    h
}
