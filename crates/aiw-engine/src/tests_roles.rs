//! Model roles at engine level: the agent setting (serde, validation), the plan a run gets, the
//! collapse to one model and the labels in the run events.

use super::tests::{engine, wait_finished};
use super::*;
use aiw_runtimes::ScriptedBackend;

fn profile(id: &str, runtime: &str, model: &str) -> InferenceProfile {
    InferenceProfile {
        id: id.into(),
        name: id.into(),
        description: None,
        runtime_id: runtime.into(),
        model: model.into(),
        params: InferenceParams { context: Some(8192), ..Default::default() },
    }
}

fn custom_events(e: &Engine, run: &str, name: &str) -> Vec<Value> {
    e.run_events(run)
        .iter()
        .filter_map(|s| match serde_json::to_value(&s.event.event).unwrap() {
            v if v["type"] == "CUSTOM" && v["name"] == name => Some(v["value"].clone()),
            _ => None,
        })
        .collect()
}

async fn with_roles(roles: Option<AgentRoles>) -> (Engine, ScriptedBackend, ScriptedBackend, tempfile::TempDir, tempfile::TempDir) {
    let (e, d, w) = engine(vec![]).await;
    let base = ScriptedBackend::new(vec![ScriptedBackend::text_turn("dal principale")]);
    let other = ScriptedBackend::new(vec![ScriptedBackend::text_turn("dal secondo")]);
    e.register_native_runtime("llama-embedded", Arc::new(base.clone()));
    e.register_native_runtime("ort-genai", Arc::new(other.clone()));
    e.save_profile(profile("grande", "ort-genai", "grande")).unwrap();
    e.save_profile(profile("stesso-motore", "llama-embedded", "altro")).unwrap();
    let mut a = e.agent("operator").unwrap();
    a.id = "ruoli".into();
    a.roles = roles;
    e.save_agent(a).unwrap();
    (e, base, other, d, w)
}

async fn run(e: &Engine) -> String {
    let s = e.create_session("ruoli", None).unwrap();
    let run = e.start_run(&s.id, "ciao".into()).await.unwrap();
    wait_finished(e, &run).await;
    run
}

#[test]
fn the_roles_setting_has_a_compatible_json_shape() {
    // Old JSON (no `roles`) stays valid and writes nothing back.
    let old = json!({"id": "a", "name": "A", "inference_profile": "default", "tools": ["*"], "mode": "ask", "sandbox": "read-only", "max_turns": 5});
    let a: AgentProfile = serde_json::from_value(old).unwrap();
    assert_eq!(a.roles, None);
    assert!(serde_json::to_value(&a).unwrap().get("roles").is_none());
    // "auto" and an object.
    let mut v = serde_json::to_value(&a).unwrap();
    v["roles"] = json!("auto");
    assert_eq!(serde_json::from_value::<AgentProfile>(v.clone()).unwrap().roles, Some(AgentRoles::Auto(AutoRoles::Auto)));
    v["roles"] = json!({"plan": "auto:reasoning", "summarize": "piccolo"});
    let b: AgentProfile = serde_json::from_value(v).unwrap();
    assert_eq!(
        b.roles,
        Some(AgentRoles::Custom(RoleProfiles {
            plan: Some("auto:reasoning".into()),
            summarize: Some("piccolo".into()),
            ..Default::default()
        }))
    );
    assert_eq!(serde_json::to_value(&b).unwrap()["roles"], json!({"plan": "auto:reasoning", "summarize": "piccolo"}));
    assert_eq!(serde_json::to_value(AgentRoles::Auto(AutoRoles::Auto)).unwrap(), json!("auto"));
}

#[tokio::test]
async fn a_role_must_name_an_existing_profile_or_an_auto_one() {
    let (e, ..) = with_roles(None).await;
    let mut a = e.agent("ruoli").unwrap();
    a.roles = Some(AgentRoles::Custom(RoleProfiles { plan: Some("non-esiste".into()), ..Default::default() }));
    let msg = match e.save_agent(a.clone()) {
        Err(Error::Invalid(m)) => m,
        other => panic!("{other:?}"),
    };
    assert!(msg.contains("non-esiste") && msg.contains("plan"), "{msg}");
    a.roles =
        Some(AgentRoles::Custom(RoleProfiles { plan: Some("auto:reasoning".into()), act: Some("grande".into()), ..Default::default() }));
    e.save_agent(a).unwrap();
}

#[tokio::test]
async fn an_agent_without_roles_runs_as_before() {
    let (e, base, other, _d, _w) = with_roles(None).await;
    let r = run(&e).await;
    assert_eq!(base.requests.lock().unwrap().len(), 1);
    assert_eq!(other.requests.lock().unwrap().len(), 0);
    for name in ["aiw.roles", "aiw.model", "aiw.check"] {
        assert!(custom_events(&e, &r, name).is_empty());
    }
}

#[tokio::test]
async fn the_plan_role_runs_on_its_own_runtime_and_the_events_say_so() {
    let roles = AgentRoles::Custom(RoleProfiles { plan: Some("grande".into()), ..Default::default() });
    let (e, base, other, _d, _w) = with_roles(Some(roles)).await;
    let r = run(&e).await;
    // The first call is the plan call: the other runtime answered, the agent's own one was not called.
    assert_eq!((other.requests.lock().unwrap().len(), base.requests.lock().unwrap().len()), (1, 0));
    let announced = custom_events(&e, &r, "aiw.roles");
    assert_eq!(announced.len(), 1);
    assert_eq!(announced[0]["plan"]["model"], "grande");
    assert_eq!(announced[0]["single"], false);
    let m = custom_events(&e, &r, "aiw.model");
    assert_eq!(
        (m[0]["role"].as_str(), m[0]["model"].as_str(), m[0]["runtime"].as_str()),
        (Some("plan"), Some("grande"), Some("ort-genai"))
    );
}

#[tokio::test]
async fn two_models_on_one_single_model_runtime_collapse_and_the_run_says_why() {
    let roles = AgentRoles::Custom(RoleProfiles { plan: Some("stesso-motore".into()), ..Default::default() });
    let (e, base, other, _d, _w) = with_roles(Some(roles)).await;
    let r = run(&e).await;
    assert_eq!((base.requests.lock().unwrap().len(), other.requests.lock().unwrap().len()), (1, 0));
    assert_eq!(base.requests.lock().unwrap()[0].model, "scripted", "the agent's own model, not the second one");
    let announced = &custom_events(&e, &r, "aiw.roles")[0];
    assert_eq!(announced["single"], true);
    assert!(announced["notes"][0].as_str().unwrap().contains("un solo modello"), "{announced}");
}

#[tokio::test]
async fn a_deleted_role_profile_does_not_stop_the_run() {
    let roles = AgentRoles::Custom(RoleProfiles { act: Some("grande".into()), ..Default::default() });
    let (e, base, _other, _d, _w) = with_roles(Some(roles)).await;
    e.0.store.delete_doc("profile", "grande").unwrap();
    let r = run(&e).await;
    assert_eq!(base.requests.lock().unwrap().len(), 1);
    assert!(custom_events(&e, &r, "aiw.roles")[0]["notes"][0].as_str().unwrap().contains("non c'è più"));
}

#[tokio::test]
async fn which_runtimes_hold_one_model() {
    let (e, ..) = engine(vec![]).await;
    let one = |id: &str| e.0.runtimes.holds_one_model(id);
    assert!(one("llama-server"), "its launch recipe names the model");
    assert!(one("llama-embedded"), "in-process engine");
    assert!(!one("ollama"), "loads models on demand");
    assert!(!one("remote-openai") && !one("aiw-peer"), "remote endpoints");
}

#[tokio::test]
async fn hybrid_auto_on_small_device_plans_in_cloud_and_acts_locally() {
    let data = tempfile::tempdir().unwrap();
    let ws = tempfile::tempdir().unwrap();
    let small_dev = aiw_core::api::DeviceProfile {
        id: "dev_small".into(),
        name: "small".into(),
        os: "linux".into(),
        os_version: String::new(),
        arch: "x86_64".into(),
        form_factor: "laptop".into(),
        cpu: aiw_core::api::CpuInfo { brand: "cpu".into(), cores: 4, threads: 8, features: vec![] },
        memory_mb: 8 * 1024,
        available_memory_mb: 8 * 1024,
        accelerators: vec![aiw_core::api::Accelerator {
            kind: "cpu".into(),
            name: "cpu".into(),
            vendor: None,
            memory_mb: None,
            memory_used_mb: None,
            memory_free_mb: None,
            driver: None,
            details: None,
        }],
        tier: String::new(),
    };
    let e = Engine::new(EngineOptions {
        data_dir: Some(data.path().to_path_buf()),
        workspace_root: Some(ws.path().to_path_buf()),
        mode: "embedded".into(),
        device: Some(small_dev),
        extra_bin_dirs: vec![],
        offline: true,
        ..Default::default()
    })
    .await
    .unwrap();

    let local = ScriptedBackend::new(vec![ScriptedBackend::text_turn("Eseguito in locale.")]);
    let cloud = ScriptedBackend::new(vec![ScriptedBackend::tool_turn("c1", "list_dir", json!({"path": "."}))]);
    e.register_native_runtime("llama-embedded", Arc::new(local.clone()));
    e.register_native_runtime("remote-openai", Arc::new(cloud.clone()));
    e.update_runtime_settings(
        "remote-openai",
        json!({
            "base_url": "https://api.example.com/v1",
            "api_key": "sk-test",
            "plan_model": "gpt-4o",
            "default_model": "gpt-4o-mini"
        })
        .as_object()
        .unwrap()
        .clone(),
    )
    .unwrap();

    e.save_profile(profile("default", "llama-embedded", "scripted")).unwrap();
    let mut a = e.agent("operator").unwrap();
    a.id = "ibrido".into();
    a.inference_profile = "default".into();
    a.roles = Some(AgentRoles::Auto(AutoRoles::Auto));
    a.mode = "auto".into();
    e.save_agent(a).unwrap();

    // In default local_only mode, cloud is never called.
    let s1 = e.create_session("ibrido", None).unwrap();
    let r1 = e.start_run(&s1.id, "elenca i file".into()).await.unwrap();
    wait_finished(&e, &r1).await;
    assert_eq!(cloud.requests.lock().unwrap().len(), 0);
    assert_eq!(local.requests.lock().unwrap().len(), 1);

    // Enable hybrid_auto: turn 1 (plan) goes to remote-openai with gpt-4o, tool runs locally,
    // turn 2 (act) runs locally on llama-embedded.
    e.set_config("global", "routing.mode", json!("hybrid_auto")).unwrap();
    let local2 = ScriptedBackend::new(vec![ScriptedBackend::text_turn("Fatto in locale.")]);
    e.register_native_runtime("llama-embedded", Arc::new(local2.clone()));

    let s2 = e.create_session("ibrido", None).unwrap();
    let r2 = e.start_run(&s2.id, "elenca i file".into()).await.unwrap();
    wait_finished(&e, &r2).await;

    let cloud_reqs = cloud.requests.lock().unwrap();
    let local_reqs = local2.requests.lock().unwrap();
    assert_eq!(cloud_reqs.len(), 1, "plan turn must run in cloud");
    assert_eq!(cloud_reqs[0].model, "gpt-4o");
    assert_eq!(local_reqs.len(), 1, "act turn must run locally");
    let announced = custom_events(&e, &r2, "aiw.roles");
    assert_eq!(announced.len(), 1);
    assert_eq!(announced[0]["plan"]["runtime"], "remote-openai");
    assert_eq!(announced[0]["plan"]["model"], "gpt-4o");
}

async fn small_hybrid_engine() -> (Engine, tempfile::TempDir, tempfile::TempDir) {
    let data = tempfile::tempdir().unwrap();
    let ws = tempfile::tempdir().unwrap();
    let small_dev = aiw_core::api::DeviceProfile {
        id: "dev_small".into(),
        name: "small".into(),
        os: "linux".into(),
        os_version: String::new(),
        arch: "x86_64".into(),
        form_factor: "laptop".into(),
        cpu: aiw_core::api::CpuInfo { brand: "cpu".into(), cores: 4, threads: 8, features: vec![] },
        memory_mb: 8 * 1024,
        available_memory_mb: 8 * 1024,
        accelerators: vec![aiw_core::api::Accelerator {
            kind: "cpu".into(),
            name: "cpu".into(),
            vendor: None,
            memory_mb: None,
            memory_used_mb: None,
            memory_free_mb: None,
            driver: None,
            details: None,
        }],
        tier: String::new(),
    };
    let e = Engine::new(EngineOptions {
        data_dir: Some(data.path().to_path_buf()),
        workspace_root: Some(ws.path().to_path_buf()),
        mode: "embedded".into(),
        device: Some(small_dev),
        extra_bin_dirs: vec![],
        offline: true,
        ..Default::default()
    })
    .await
    .unwrap();
    e.set_config("global", "routing.mode", json!("hybrid_auto")).unwrap();
    (e, data, ws)
}

#[tokio::test]
async fn local_only_session_under_hybrid_auto_workspace_disables_hybrid_planners_custom_roles_and_remote_subagents() {
    let (e, _d, _w) = small_hybrid_engine().await;
    let local = ScriptedBackend::new(vec![ScriptedBackend::text_turn("Solo locale.")]);
    let cloud = ScriptedBackend::new(vec![ScriptedBackend::text_turn("Non dovevo essere chiamato.")]);
    e.register_native_runtime("llama-embedded", Arc::new(local.clone()));
    e.register_native_runtime("remote-openai", Arc::new(cloud.clone()));
    e.update_runtime_settings(
        "remote-openai",
        json!({
            "base_url": "https://api.example.com/v1",
            "api_key": "sk-test",
            "plan_model": "gpt-4o",
            "vision_model": "gpt-4o-vision",
            "default_model": "gpt-4o-mini"
        })
        .as_object()
        .unwrap()
        .clone(),
    )
    .unwrap();
    e.save_profile(profile("default", "llama-embedded", "scripted")).unwrap();
    e.save_profile(profile("cloud-role", "remote-openai", "gpt-4o")).unwrap();
    e.save_remote_agent(RemoteAgent {
        id: "srv".into(),
        name: "RemoteSrv".into(),
        url: "http://127.0.0.1:9".into(),
        description: "agente remoto".into(),
        token: String::new(),
        skill: None,
        paired: false,
    })
    .unwrap();

    // Agent with auto roles + agent with custom remote role.
    let mut auto_agent = e.agent("operator").unwrap();
    auto_agent.id = "auto-roles".into();
    auto_agent.inference_profile = "default".into();
    auto_agent.roles = Some(AgentRoles::Auto(AutoRoles::Auto));
    e.save_agent(auto_agent.clone()).unwrap();

    let mut custom_agent = e.agent("operator").unwrap();
    custom_agent.id = "custom-remote".into();
    custom_agent.inference_profile = "default".into();
    custom_agent.roles = Some(AgentRoles::Custom(RoleProfiles { plan: Some("cloud-role".into()), ..Default::default() }));
    e.save_agent(custom_agent.clone()).unwrap();

    let s = e.create_session("auto-roles", None).unwrap();
    e.set_session_routing_mode(&s.id, Some("local_only")).unwrap();

    let base_prof = e.profile("default").unwrap();
    let input = e.build_input_at(
        "run-1",
        &s.id,
        auto_agent,
        base_prof.clone(),
        vec![],
        "ciao".into(),
        CancellationToken::new(),
        0,
        Default::default(),
        None,
    );
    assert!(input.hybrid.is_none(), "local_only session must build HybridConfig as None");
    assert!(
        input.subagents.iter().all(|(id, _)| !id.starts_with(crate::REMOTE_PREFIX)),
        "local_only session must filter remote_subagents() out of RunInput.subagents"
    );
    let plan = input.roles.as_ref().expect("auto roles should still build a local RolePlan");
    assert!(plan.plan.as_ref().is_none_or(|m| m.profile.runtime_id != "remote-openai" && m.profile.runtime_id != "aiw-peer"));

    // Custom remote role override is dropped in local_only session.
    let custom_input = e.build_input_at(
        "run-2",
        &s.id,
        custom_agent,
        base_prof,
        vec![],
        "ciao".into(),
        CancellationToken::new(),
        0,
        Default::default(),
        None,
    );
    let custom_plan = custom_input.roles.expect("custom RolePlan");
    assert!(custom_plan.plan.is_none(), "remote custom role profile must be dropped in local_only session");
    assert!(custom_plan.notes.iter().any(|n| n.contains("Solo locale")), "notes: {:?}", custom_plan.notes);

    // EngineHost::backend blocks non-primary remote profile in local_only session.
    let host = crate::host::EngineHost::new(e.clone(), Some(s.id.clone()), None);
    let remote_prof = e.profile("cloud-role").unwrap();
    let err = aiw_agent::RunHost::backend(&host, &remote_prof).await.err().expect("remote backend must be blocked");
    assert!(is_denied(&err), "{err}");

    // EngineHost::subagent blocks remote: delegation in local_only session.
    let sub_err = aiw_agent::RunHost::subagent(&host, &input, "remote:srv", "lavoro", "sub-1").await.unwrap_err();
    assert!(is_denied(&sub_err), "{sub_err}");

    // Local subagent with auto:vision stays local (fails with Conflict instead of escalating to cloud).
    let mut vis_child = e.agent("operator").unwrap();
    vis_child.id = "vis-child".into();
    vis_child.inference_profile = "auto:vision".into();
    e.save_agent(vis_child).unwrap();
    let vis_err = aiw_agent::RunHost::subagent(&host, &input, "vis-child", "guarda immagine", "sub-2").await.unwrap_err();
    assert!(matches!(vis_err, Error::Conflict(_)), "local_only child auto:vision must not escalate to cloud: {vis_err}");
    assert_eq!(cloud.requests.lock().unwrap().len(), 0);
}

#[tokio::test]
async fn hybrid_ask_session_prompts_once_for_remote_role_and_blocks_remote_subagent_when_denied() {
    let (e, _d, _w) = small_hybrid_engine().await;
    let local = ScriptedBackend::new(vec![ScriptedBackend::text_turn("Fatto in locale.")]);
    let cloud = ScriptedBackend::new(vec![ScriptedBackend::tool_turn("c1", "list_dir", json!({"path": "."}))]);
    e.register_native_runtime("llama-embedded", Arc::new(local.clone()));
    e.register_native_runtime("remote-openai", Arc::new(cloud.clone()));
    e.update_runtime_settings(
        "remote-openai",
        json!({
            "base_url": "https://api.example.com/v1",
            "api_key": "sk-test",
            "plan_model": "gpt-4o",
            "default_model": "gpt-4o-mini"
        })
        .as_object()
        .unwrap()
        .clone(),
    )
    .unwrap();
    e.save_profile(profile("default", "llama-embedded", "scripted")).unwrap();
    e.save_remote_agent(RemoteAgent {
        id: "srv".into(),
        name: "RemoteSrv".into(),
        url: "http://127.0.0.1:9".into(),
        description: "agente remoto".into(),
        token: String::new(),
        skill: None,
        paired: false,
    })
    .unwrap();

    let mut a = e.agent("operator").unwrap();
    a.id = "ask-roles".into();
    a.inference_profile = "default".into();
    a.roles = Some(AgentRoles::Auto(AutoRoles::Auto));
    a.mode = "auto".into();
    e.save_agent(a.clone()).unwrap();

    // Session tightened to hybrid_ask under hybrid_auto workspace.
    let s = e.create_session("ask-roles", None).unwrap();
    e.set_session_routing_mode(&s.id, Some("hybrid_ask")).unwrap();

    let base_prof = e.profile("default").unwrap();
    let built =
        e.build_input_at("run-check", &s.id, a, base_prof, vec![], "ciao".into(), CancellationToken::new(), 0, Default::default(), None);
    assert_eq!(built.hybrid.as_ref().map(|h| h.mode.as_str()), Some("hybrid_ask"));

    // Run in hybrid_ask: approving the single prompt must NOT trigger a second prompt for the same call.
    let run = e.start_run(&s.id, "elenca i file".into()).await.unwrap();
    let mut prompts = 0usize;
    for _ in 0..200 {
        if let Some(apr) = e.approvals().first().cloned() {
            prompts += 1;
            e.respond_approval(&apr.id, true, false).unwrap();
        }
        if e.run_done(&run) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    wait_finished(&e, &run).await;
    assert_eq!(prompts, 1, "hybrid_ask must prompt exactly once (no double prompt between EngineHost::backend and runner)");
    assert_eq!(cloud.requests.lock().unwrap().len(), 1);
    assert_eq!(local.requests.lock().unwrap().len(), 1);

    // Remote subagent in hybrid_ask prompts for approval and is denied when refused.
    let host = crate::host::EngineHost::new(e.clone(), Some(s.id.clone()), None).denying_approvals();
    let err = aiw_agent::RunHost::subagent(&host, &built, "remote:srv", "lavoro", "sub-ask").await.unwrap_err();
    assert!(is_denied(&err), "hybrid_ask remote subagent must require confirmation: {err}");
}

#[tokio::test]
async fn explicit_remote_team_member_obeys_privacy_switch_session_local_only_and_depth() {
    let (e, _d, w) = small_hybrid_engine().await;
    // Default global mode: local_only with privacy.allow_cloud_models = true.
    e.set_config("global", "routing.mode", json!("local_only")).unwrap();
    e.save_profile(profile("default", "llama-embedded", "scripted")).unwrap();
    e.save_remote_agent(RemoteAgent {
        id: "srv".into(),
        name: "RemoteSrv".into(),
        url: "http://127.0.0.1:9".into(),
        description: "agente remoto".into(),
        token: String::new(),
        skill: None,
        paired: false,
    })
    .unwrap();

    let s = e.create_session("operator", None).unwrap();
    let agent = e.agent("operator").unwrap();
    let base_prof = e.profile("default").unwrap();
    let mut team_input = e.build_input_at(
        "run-team",
        &s.id,
        agent,
        base_prof,
        vec![],
        "lavoro".into(),
        CancellationToken::new(),
        0,
        Default::default(),
        None,
    );
    team_input.in_team = true;
    let host = crate::host::EngineHost::new(e.clone(), Some(s.id.clone()), None);

    // 1. Default local_only blocks even top-level remote:* team members.
    let err = aiw_agent::RunHost::subagent(&host, &team_input, "remote:srv", "lavoro", "sub-1").await.unwrap_err();
    assert!(is_denied(&err), "default local_only must block remote team member: {err}");

    // 2. Nested subagent inside a team (depth > 0) is also blocked in local_only.
    team_input.depth = 1;
    let err = aiw_agent::RunHost::subagent(&host, &team_input, "remote:srv", "lavoro", "sub-2").await.unwrap_err();
    assert!(is_denied(&err), "nested team subagent must be blocked in local_only: {err}");
    team_input.depth = 0;

    // 3. Workspace-tightened local_only (under global hybrid_auto) blocks top-level team members.
    e.set_config("global", "routing.mode", json!("hybrid_auto")).unwrap();
    std::fs::create_dir_all(w.path().join(".aiw")).unwrap();
    std::fs::write(w.path().join(".aiw/config.json"), r#"{"routing.mode":"local_only"}"#).unwrap();
    e.0.config.set_workspace_root(Some(w.path()));
    let err = aiw_agent::RunHost::subagent(&host, &team_input, "remote:srv", "lavoro", "sub-ws").await.unwrap_err();
    assert!(is_denied(&err), "workspace local_only must block remote team member: {err}");

    // 4. Clearing workspace tightening (effective hybrid_auto) allows top-level team member past
    //    the policy gate (fails only trying to reach 127.0.0.1:9).
    std::fs::write(w.path().join(".aiw/config.json"), "{}").unwrap();
    e.0.config.set_workspace_root(Some(w.path()));
    let err = aiw_agent::RunHost::subagent(&host, &team_input, "remote:srv", "lavoro", "sub-auto").await.unwrap_err();
    assert!(!is_denied(&err), "hybrid_auto should allow remote team member past policy gate: {err}");

    // 5. Under hybrid_ask: refused when approvals are denied, allowed past policy gate when confirmed.
    e.set_config("global", "routing.mode", json!("hybrid_ask")).unwrap();
    let denying_host = crate::host::EngineHost::new(e.clone(), Some(s.id.clone()), None).denying_approvals();
    let err = aiw_agent::RunHost::subagent(&denying_host, &team_input, "remote:srv", "lavoro", "sub-ask-deny").await.unwrap_err();
    assert!(is_denied(&err), "hybrid_ask without approval must block remote team member: {err}");

    let e_approve = e.clone();
    let approver = tokio::spawn(async move {
        for _ in 0..200 {
            if let Some(apr) = e_approve.approvals().first().cloned() {
                e_approve.respond_approval(&apr.id, true, false).unwrap();
                return true;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        false
    });
    let err = aiw_agent::RunHost::subagent(&host, &team_input, "remote:srv", "lavoro", "sub-ask-allow").await.unwrap_err();
    assert!(approver.await.unwrap(), "hybrid_ask must prompt once for remote team member");
    assert!(!is_denied(&err), "confirmed hybrid_ask should allow remote team member past policy gate: {err}");

    // 6. Explicit per-session local_only override blocks top-level team members under hybrid_auto.
    e.set_config("global", "routing.mode", json!("hybrid_auto")).unwrap();
    e.set_session_routing_mode(&s.id, Some("local_only")).unwrap();
    let err = aiw_agent::RunHost::subagent(&host, &team_input, "remote:srv", "lavoro", "sub-3").await.unwrap_err();
    assert!(is_denied(&err), "explicit session local_only must block remote team member: {err}");

    // 7. Clearing session override and turning privacy.allow_cloud_models off blocks it too.
    e.set_session_routing_mode(&s.id, None).unwrap();
    e.set_config("global", "privacy.allow_cloud_models", json!(false)).unwrap();
    let err = aiw_agent::RunHost::subagent(&host, &team_input, "remote:srv", "lavoro", "sub-4").await.unwrap_err();
    assert!(is_denied(&err), "privacy.allow_cloud_models=false must block remote team member: {err}");
}

#[tokio::test]
async fn explicit_remote_primary_profile_obeys_local_only_and_hybrid_policies() {
    let (e, _d, w) = small_hybrid_engine().await;
    // Default global mode: local_only with privacy.allow_cloud_models = true.
    e.set_config("global", "routing.mode", json!("local_only")).unwrap();
    let cloud = ScriptedBackend::new(vec![ScriptedBackend::text_turn("ok")]);
    e.register_native_runtime("remote-openai", Arc::new(cloud));

    let primary = profile("explicit-remote", "remote-openai", "fake-model");
    let other_remote = profile("other-remote", "remote-openai", "gpt-4o");
    e.save_profile(primary.clone()).unwrap();
    e.save_profile(other_remote.clone()).unwrap();

    let s = e.create_session("operator", None).unwrap();
    let host = crate::host::EngineHost::new(e.clone(), Some(s.id.clone()), None).with_route("run-primary".into(), None);

    // 1. Default local_only denies both explicit primary and non-primary remote profiles.
    let err = aiw_agent::RunHost::backend(&host, &primary).await.err().expect("default local_only must block primary remote profile");
    assert!(is_denied(&err), "{err}");
    let err = aiw_agent::RunHost::backend(&host, &other_remote).await.err().expect("non-primary remote profile must be blocked");
    assert!(is_denied(&err), "{err}");

    // 2. Workspace-tightened local_only (under global hybrid_auto) denies primary remote profile.
    e.set_config("global", "routing.mode", json!("hybrid_auto")).unwrap();
    std::fs::create_dir_all(w.path().join(".aiw")).unwrap();
    std::fs::write(w.path().join(".aiw/config.json"), r#"{"routing.mode":"local_only"}"#).unwrap();
    e.0.config.set_workspace_root(Some(w.path()));
    let err = aiw_agent::RunHost::backend(&host, &primary).await.err().expect("workspace local_only must block primary remote profile");
    assert!(is_denied(&err), "{err}");

    // 3. Clearing workspace tightening (effective hybrid_auto) allows primary remote profile.
    std::fs::write(w.path().join(".aiw/config.json"), "{}").unwrap();
    e.0.config.set_workspace_root(Some(w.path()));
    assert!(aiw_agent::RunHost::backend(&host, &primary).await.is_ok());

    // 4. Under hybrid_ask: denied when approvals are refused, allowed when confirmed interactively.
    e.set_config("global", "routing.mode", json!("hybrid_ask")).unwrap();
    let denying_host =
        crate::host::EngineHost::new(e.clone(), Some(s.id.clone()), None).with_route("run-ask-deny".into(), None).denying_approvals();
    let err = aiw_agent::RunHost::backend(&denying_host, &primary)
        .await
        .err()
        .expect("hybrid_ask without approval must block primary remote profile");
    assert!(is_denied(&err), "{err}");

    let e_approve = e.clone();
    let approver = tokio::spawn(async move {
        for _ in 0..200 {
            if let Some(apr) = e_approve.approvals().first().cloned() {
                e_approve.respond_approval(&apr.id, true, false).unwrap();
                return true;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        false
    });
    assert!(aiw_agent::RunHost::backend(&host, &primary).await.is_ok());
    assert!(approver.await.unwrap(), "hybrid_ask must prompt once for explicit remote profile");

    // 5. Explicit per-session local_only override blocks primary remote profile under hybrid_auto.
    e.set_config("global", "routing.mode", json!("hybrid_auto")).unwrap();
    e.set_session_routing_mode(&s.id, Some("local_only")).unwrap();
    let err = aiw_agent::RunHost::backend(&host, &primary).await.err().expect("session local_only must block primary remote profile");
    assert!(is_denied(&err), "{err}");

    // 6. Clearing session override and turning privacy.allow_cloud_models off blocks it too.
    e.set_session_routing_mode(&s.id, None).unwrap();
    e.set_config("global", "privacy.allow_cloud_models", json!(false)).unwrap();
    let err = aiw_agent::RunHost::backend(&host, &primary).await.err().expect("allow_cloud_models=false must block primary remote profile");
    assert!(is_denied(&err), "{err}");
}

/// An error is a denial, also when it carries a machine code (`Error::Coded` around `Error::Denied`).
fn is_denied(e: &Error) -> bool {
    match e {
        Error::Denied(_) => true,
        Error::Coded { inner, .. } => is_denied(inner),
        _ => false,
    }
}
