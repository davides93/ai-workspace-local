//! Durable workflows: state saved at every step and resumed after a restart.

use super::*;
use aiw_runtimes::ScriptedBackend;
use serde_json::json;

fn options(data: &std::path::Path, ws: &std::path::Path) -> EngineOptions {
    EngineOptions {
        data_dir: Some(data.to_path_buf()),
        workspace_root: Some(ws.to_path_buf()),
        mode: "embedded".into(),
        offline: true,
        ..Default::default()
    }
}

async fn wait_until(what: &str, mut ok: impl FnMut() -> bool) {
    for _ in 0..300 {
        if ok() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("timeout: {what}");
}

fn approval_workflow() -> WorkflowDef {
    serde_json::from_value(json!({
        "id": "durable", "name": "Durable", "enabled": true, "trigger": {"kind": "manual"}, "inputs": {},
        "steps": [
            {"id": "scan", "kind": "tool", "tool": "list_dir", "args": {"path": "."}},
            {"id": "ok", "kind": "approval", "message": "Procedo?"},
            {"id": "after", "kind": "tool", "tool": "glob", "args": {"pattern": "*.txt"}}
        ]
    }))
    .unwrap()
}

#[tokio::test]
async fn every_step_is_saved_and_a_waiting_approval_survives_a_restart() {
    let data = tempfile::tempdir().unwrap();
    let ws = tempfile::tempdir().unwrap();
    std::fs::write(ws.path().join("a.txt"), "x").unwrap();

    // First process: the workflow stops at the approval.
    let e1 = Engine::new(options(data.path(), ws.path())).await.unwrap();
    e1.save_workflow(approval_workflow()).unwrap();
    let first = e1.run_workflow("durable", Map::new(), "test").await.unwrap();
    wait_until("approval requested", || !e1.approvals().is_empty()).await;
    let saved = e1.0.store.workflow_states().unwrap();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].run.id, first.id);
    assert_eq!(saved[0].next, 1, "the approval is the step to run again");
    assert_eq!(e1.0.store.workflow_run(&first.id).unwrap().unwrap().status, "waiting_approval", "the run is saved at every change");

    // "Restart": a second engine on the same data folder pauses the interrupted run instead of auto-replaying it.
    let e2 = Engine::new(options(data.path(), ws.path())).await.unwrap();
    assert!(e2.approvals().is_empty(), "restart must not replay steps or re-ask approvals automatically");
    let paused = e2.workflow_runs().into_iter().find(|r| r.id == first.id).unwrap();
    assert_eq!(paused.status, "paused", "{paused:?}");
    assert_eq!(paused.pause_reason.as_deref(), Some("restart"));
    assert!(paused.pause_text.as_deref().unwrap_or_default().contains("riavvio"));
    assert!(e2.audit().iter().any(|a| a.action == "workflow.paused" && a.run_id.as_deref() == Some(first.id.as_str())));

    // Explicit user resume continues from the interrupted step and asks for approval again.
    e2.resume_workflow_run(&first.id, false).await.unwrap();
    wait_until("approval asked again", || !e2.approvals().is_empty()).await;
    assert!(e2.audit().iter().any(|a| a.action == "workflow.resume" && a.run_id.as_deref() == Some(first.id.as_str())));
    let req = e2.approvals().remove(0);
    assert_eq!(req.run_id, first.id);
    e2.respond_approval(&req.id, true, false).unwrap();
    wait_until("run succeeded", || e2.workflow_runs().iter().any(|r| r.id == first.id && r.status == "succeeded")).await;
    let run = e2.workflow_runs().into_iter().find(|r| r.id == first.id).unwrap();
    assert!(run.steps.iter().all(|s| s.status == "done"), "{run:?}");
    assert!(run.steps[2].output.as_deref().unwrap_or_default().contains("a.txt"));
    assert!(e2.0.store.workflow_states().unwrap().is_empty(), "the state goes away with the run");
}

#[tokio::test]
async fn a_run_of_a_deleted_workflow_is_marked_failed_and_a_finished_one_is_left_alone() {
    let data = tempfile::tempdir().unwrap();
    let ws = tempfile::tempdir().unwrap();
    let e1 = Engine::new(options(data.path(), ws.path())).await.unwrap();
    e1.save_workflow(approval_workflow()).unwrap();
    let first = e1.run_workflow("durable", Map::new(), "test").await.unwrap();
    wait_until("approval requested", || !e1.approvals().is_empty()).await;
    // A stale state of a run that already finished.
    let mut done = e1.0.store.workflow_states().unwrap().remove(0);
    done.run.id = "wfr_done".into();
    done.run.status = "running".into();
    let mut finished = done.run.clone();
    finished.status = "succeeded".into();
    e1.0.store.save_workflow_run(&finished).unwrap();
    e1.0.store.save_workflow_state(&done).unwrap();
    e1.delete_workflow("durable").unwrap();

    let e2 = Engine::new(options(data.path(), ws.path())).await.unwrap();
    let run = e2.workflow_runs().into_iter().find(|r| r.id == first.id).unwrap();
    assert_eq!(run.status, "failed");
    assert!(run.steps[1].error.as_deref().unwrap().contains("non esiste più"), "{run:?}");
    assert!(e2.0.store.workflow_states().unwrap().is_empty());
    assert!(e2.approvals().is_empty());
}

#[tokio::test]
async fn approval_step_takes_its_default_when_time_runs_out() {
    let data = tempfile::tempdir().unwrap();
    let ws = tempfile::tempdir().unwrap();
    let e = Engine::new(options(data.path(), ws.path())).await.unwrap();
    e.save_workflow(
        serde_json::from_value(json!({
            "id": "late", "name": "Late", "enabled": true, "trigger": {"kind": "manual"}, "inputs": {},
            "steps": [
                {"id": "ok", "kind": "approval", "message": "Procedo?", "timeout_s": 1, "default": "allow"},
                {"id": "after", "kind": "tool", "tool": "list_dir", "args": {"path": "."}}
            ]
        }))
        .unwrap(),
    )
    .unwrap();
    let first = e.run_workflow("late", Map::new(), "test").await.unwrap();
    wait_until("run succeeded", || e.workflow_runs().iter().any(|r| r.id == first.id && r.status == "succeeded")).await;
    let run = e.workflow_runs().into_iter().find(|r| r.id == first.id).unwrap();
    assert_eq!(run.steps[0].output.as_deref(), Some("scaduto: approvato"));
    assert!(e.approvals().is_empty(), "the expired request is withdrawn");
    assert!(e
        .audit()
        .iter()
        .any(|a| a.action == "approval" && a.decision.as_deref() == Some("timeout") && a.run_id.as_deref() == Some(first.id.as_str())));

    // Default deny: the run is cancelled.
    let mut wf = e.workflows().unwrap().into_iter().find(|w| w.id == "late").unwrap();
    if let WorkflowStep::Approval { on_timeout, .. } = &mut wf.steps[0] {
        *on_timeout = ApprovalDefault::Deny;
    }
    e.save_workflow(wf).unwrap();
    let second = e.run_workflow("late", Map::new(), "test").await.unwrap();
    wait_until("run cancelled", || e.workflow_runs().iter().any(|r| r.id == second.id && r.status == "cancelled")).await;
    let run = e.workflow_runs().into_iter().find(|r| r.id == second.id).unwrap();
    assert_eq!(run.steps[0].error.as_deref(), Some("scaduto: rifiutato"));
}

#[tokio::test]
async fn tool_approvals_expire_with_the_setting() {
    let data = tempfile::tempdir().unwrap();
    let ws = tempfile::tempdir().unwrap();
    let e = Engine::new(options(data.path(), ws.path())).await.unwrap();
    // Off by default: the request stays pending.
    assert_eq!(e.approval_timeout(), None);
    e.set_config("global", "approvals.timeout_s", json!(1)).unwrap();
    assert_eq!(e.approval_timeout(), Some(Duration::from_secs(1)));
    let err = e.execute_tool("run_t", "workflow", "Test", "write_file", json!({"path": "nota.md", "content": "x"})).await.unwrap_err();
    assert!(err.to_string().contains("tempo limite"), "{err}");
    assert!(!ws.path().join("nota.md").exists());
    assert!(e.approvals().is_empty());
    assert!(e.audit().iter().any(|a| a.decision.as_deref() == Some("timeout")));
}

#[tokio::test]
async fn an_agent_whose_approval_expires_gets_an_explanation() {
    let data = tempfile::tempdir().unwrap();
    let ws = tempfile::tempdir().unwrap();
    let e = Engine::new(options(data.path(), ws.path())).await.unwrap();
    let turns =
        vec![ScriptedBackend::tool_turn("c1", "write_file", json!({"path": "nota.md", "content": "x"})), ScriptedBackend::text_turn("Ok")];
    e.register_native_runtime("llama-embedded", Arc::new(ScriptedBackend::new(turns)));
    e.save_profile(InferenceProfile {
        id: "default".into(),
        name: "Test".into(),
        description: None,
        runtime_id: "llama-embedded".into(),
        model: "scripted".into(),
        params: InferenceParams { context: Some(8192), ..Default::default() },
    })
    .unwrap();
    e.set_config("global", "approvals.timeout_s", json!(1)).unwrap();
    let s = e.create_session("operator", None).unwrap();
    let run = e.start_run(&s.id, "Crea una nota".into()).await.unwrap();
    wait_until("run done", || e.run_done(&run)).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let tool_msg = e.messages(&s.id).unwrap().into_iter().find(|m| m.role == "tool").expect("tool result");
    assert!(tool_msg.content.contains("tempo limite") && tool_msg.content.contains("approvals.timeout_s"), "{}", tool_msg.content);
    assert!(!ws.path().join("nota.md").exists());
    assert!(e.approvals().is_empty());
    assert!(e.audit().iter().any(|a| a.decision.as_deref() == Some("timeout")));
}

#[tokio::test]
async fn agents_running_together_in_a_workflow_get_their_own_sessions() {
    let data = tempfile::tempdir().unwrap();
    let ws = tempfile::tempdir().unwrap();
    let e = Engine::new(options(data.path(), ws.path())).await.unwrap();
    e.register_native_runtime(
        "llama-embedded",
        Arc::new(ScriptedBackend::new(vec![ScriptedBackend::text_turn("risposta"), ScriptedBackend::text_turn("risposta")])),
    );
    e.save_profile(InferenceProfile {
        id: "default".into(),
        name: "Test".into(),
        description: None,
        runtime_id: "llama-embedded".into(),
        model: "scripted".into(),
        params: InferenceParams { context: Some(8192), ..Default::default() },
    })
    .unwrap();
    e.save_workflow(
        serde_json::from_value(json!({
            "id": "par", "name": "Par", "enabled": true, "trigger": {"kind": "manual"}, "inputs": {},
            "steps": [
                {"id": "both", "kind": "parallel", "steps": [
                    {"id": "a", "kind": "agent", "agent": "operator", "prompt": "primo"},
                    {"id": "b", "kind": "agent", "agent": "operator", "prompt": "secondo"}
                ]}
            ]
        }))
        .unwrap(),
    )
    .unwrap();
    let first = e.run_workflow("par", Map::new(), "test").await.unwrap();
    wait_until("run finished", || e.workflow_runs().iter().any(|r| r.id == first.id && r.status != "running")).await;
    let run = e.workflow_runs().into_iter().find(|r| r.id == first.id).unwrap();
    assert_eq!(run.status, "succeeded", "{run:?}");
    assert_eq!(run.steps[0].output.as_deref(), Some(r#"{"a":"risposta","b":"risposta"}"#));
    assert!(e.sessions().unwrap().iter().filter(|s| s.title.starts_with("⚙ Par")).count() >= 2);
}

/// An engine whose scripted model answers `turns` in order, with two copies of an agent for a team.
async fn engine_with_team_members(turns: Vec<Vec<aiw_runtimes::ChatDelta>>) -> (Engine, tempfile::TempDir, tempfile::TempDir) {
    let data = tempfile::tempdir().unwrap();
    let ws = tempfile::tempdir().unwrap();
    let e = Engine::new(options(data.path(), ws.path())).await.unwrap();
    e.register_native_runtime("llama-embedded", Arc::new(ScriptedBackend::new(turns)));
    e.save_profile(InferenceProfile {
        id: "default".into(),
        name: "Test".into(),
        description: None,
        runtime_id: "llama-embedded".into(),
        model: "scripted".into(),
        params: InferenceParams { context: Some(8192), ..Default::default() },
    })
    .unwrap();
    for id in ["primo", "secondo"] {
        let mut a = e.agent("planner").unwrap();
        a.id = id.into();
        a.name = id.into();
        e.save_agent(a).unwrap();
    }
    e.save_team(TeamDef {
        id: "squadra".into(),
        name: "Squadra".into(),
        description: "Un team di prova".into(),
        strategy: "pipeline".into(),
        supervisor: None,
        members: ["primo", "secondo"].iter().map(|a| TeamMember { agent: a.to_string(), role: format!("ruolo di {a}") }).collect(),
        aggregator: None,
        budget: None,
        output_schema: None,
    })
    .unwrap();
    (e, data, ws)
}

#[tokio::test]
async fn a_team_step_runs_the_team_in_its_own_session_and_its_answer_is_the_output() {
    let (e, _d, _w) = engine_with_team_members(vec![ScriptedBackend::text_turn("uno"), ScriptedBackend::text_turn("due")]).await;
    e.save_workflow(serde_json::from_value(json!({
        "id": "notturno", "name": "Notturno", "enabled": true, "trigger": {"kind": "cron", "expr": "0 3 * * *"}, "inputs": {"tema": "AI"},
        "steps": [{"id": "squad", "kind": "team", "team": "squadra", "prompt": "Studia {{inputs.tema}}", "retry": 1}]
    }))
    .unwrap())
    .unwrap();
    let first = e.run_workflow("notturno", Map::new(), "test").await.unwrap();
    wait_until("run finished", || e.workflow_runs().iter().any(|r| r.id == first.id && r.status != "running")).await;
    let run = e.workflow_runs().into_iter().find(|r| r.id == first.id).unwrap();
    assert_eq!(run.status, "succeeded", "{run:?}");
    assert_eq!(run.steps[0].output.as_deref(), Some("due"), "the answer of the last member of the pipeline");
    let session = e.sessions().unwrap().into_iter().find(|s| s.title.starts_with("⚙ Notturno")).expect("the team session");
    assert_eq!(session.agent_id, "team:squadra");
    assert_eq!(e.messages(&session.id).unwrap().first().unwrap().content, "Studia AI");
}

#[tokio::test]
async fn a_team_step_of_a_missing_team_fails_the_run_and_a_used_team_cannot_be_deleted() {
    let (e, _d, _w) = engine_with_team_members(vec![]).await;
    let wf = |id: &str, team: &str| {
        serde_json::from_value::<WorkflowDef>(json!({
            "id": id, "name": id, "enabled": true, "trigger": {"kind": "manual"}, "inputs": {},
            "steps": [{"id": "squad", "kind": "parallel", "steps": [{"id": "in", "kind": "team", "team": team, "prompt": "x"}]}]
        }))
        .unwrap()
    };
    e.save_workflow(wf("ghost", "nessuno")).unwrap();
    let first = e.run_workflow("ghost", Map::new(), "test").await.unwrap();
    wait_until("run finished", || e.workflow_runs().iter().any(|r| r.id == first.id && r.status != "running")).await;
    let run = e.workflow_runs().into_iter().find(|r| r.id == first.id).unwrap();
    assert_eq!(run.status, "failed", "{run:?}");

    // A team named by a step, even an inline one, cannot be deleted from under the workflow.
    e.save_workflow(wf("usa", "squadra")).unwrap();
    let err = e.delete_team("squadra").unwrap_err();
    assert!(matches!(err, Error::Conflict(_)) && err.to_string().contains("usa"), "{err}");
    e.delete_workflow("usa").unwrap();
    e.delete_team("squadra").unwrap();
}

fn simple_workflow(id: &str, steps: serde_json::Value) -> WorkflowDef {
    serde_json::from_value(json!({"id": id, "name": id, "enabled": true, "trigger": {"kind": "manual"}, "inputs": {}, "steps": steps}))
        .unwrap()
}

#[tokio::test]
async fn a_subworkflow_is_a_normal_run_that_points_at_its_parent() {
    let data = tempfile::tempdir().unwrap();
    let ws = tempfile::tempdir().unwrap();
    std::fs::write(ws.path().join("a.txt"), "x").unwrap();
    let e = Engine::new(options(data.path(), ws.path())).await.unwrap();
    e.save_workflow(simple_workflow(
        "figlio",
        json!([{"id": "scan", "kind": "tool", "tool": "list_dir", "args": {"path": "{{inputs.dir}}"}}]),
    ))
    .unwrap();
    e.save_workflow(simple_workflow(
        "padre",
        json!([
            {"id": "sub", "kind": "workflow", "workflow": "figlio", "inputs": {"dir": "."}},
            {"id": "glob", "kind": "tool", "tool": "glob", "args": {"pattern": "*.txt", "note": "{{steps.sub.output}}"}}
        ]),
    ))
    .unwrap();
    let first = e.run_workflow("padre", Map::new(), "test").await.unwrap();
    wait_until("parent succeeded", || e.workflow_runs().iter().any(|r| r.id == first.id && r.status == "succeeded")).await;
    let runs = e.workflow_runs();
    let child = runs.iter().find(|r| r.workflow_id == "figlio").expect("child run listed");
    assert_eq!(child.parent_run_id.as_deref(), Some(first.id.as_str()));
    assert_eq!(child.status, "succeeded");
    let parent = runs.iter().find(|r| r.id == first.id).unwrap();
    assert!(parent.steps[0].output.as_deref().unwrap().contains("a.txt"));
    assert!(e.0.store.workflow_states().unwrap().is_empty());
}

#[tokio::test]
async fn a_restart_runs_the_parent_again_from_the_subworkflow_step_and_closes_the_old_child() {
    let data = tempfile::tempdir().unwrap();
    let ws = tempfile::tempdir().unwrap();
    let e1 = Engine::new(options(data.path(), ws.path())).await.unwrap();
    e1.save_workflow(simple_workflow("figlio", json!([{"id": "ok", "kind": "approval", "message": "Procedo?"}, {"id": "end", "kind": "tool", "tool": "list_dir", "args": {"path": "."}}]))).unwrap();
    e1.save_workflow(simple_workflow("padre", json!([{"id": "sub", "kind": "workflow", "workflow": "figlio"}]))).unwrap();
    let first = e1.run_workflow("padre", Map::new(), "test").await.unwrap();
    wait_until("child waiting", || !e1.approvals().is_empty()).await;
    let old_child = e1.workflow_runs().into_iter().find(|r| r.workflow_id == "figlio").unwrap();

    let e2 = Engine::new(options(data.path(), ws.path())).await.unwrap();
    // The old child is closed and the parent stays paused until explicitly resumed.
    assert!(e2.approvals().is_empty(), "parent must stay paused after restart");
    let runs = e2.workflow_runs();
    let old = runs.iter().find(|r| r.id == old_child.id).unwrap();
    assert_eq!(old.status, "cancelled");
    let parent = runs.iter().find(|r| r.id == first.id).unwrap();
    assert_eq!(parent.status, "paused");
    assert_eq!(parent.pause_reason.as_deref(), Some("restart"));

    // Explicit resume restarts the parent from the sub-workflow step through a new child.
    e2.resume_workflow_run(&first.id, false).await.unwrap();
    wait_until("new child waiting", || !e2.approvals().is_empty()).await;
    let runs = e2.workflow_runs();
    let new_child = runs.iter().find(|r| r.workflow_id == "figlio" && r.id != old_child.id).expect("a new child");
    assert_eq!(new_child.parent_run_id.as_deref(), Some(first.id.as_str()));
    let req = e2.approvals().remove(0);
    e2.respond_approval(&req.id, true, false).unwrap();
    wait_until("parent succeeded", || e2.workflow_runs().iter().any(|r| r.id == first.id && r.status == "succeeded")).await;
    assert!(e2.0.store.workflow_states().unwrap().is_empty());
}

#[tokio::test]
async fn rewind_restores_originals_deletes_created_files_and_refuses_a_running_run() {
    use aiw_tools::fs::tools;
    use aiw_tools::ToolContext;
    let data = tempfile::tempdir().unwrap();
    let ws = tempfile::tempdir().unwrap();
    let engine = Engine::new(options(data.path(), ws.path())).await.unwrap();
    std::fs::write(ws.path().join("vecchio.md"), "originale").unwrap();

    let mut ctx = ToolContext::new("run_rw", engine.workspace_root());
    ctx.checkpoint_dir = Some(engine.0.dirs.checkpoints());
    let t = |n: &str| tools().into_iter().find(|t| t.name() == n).unwrap();
    t("write_file").call(json!({"path": "vecchio.md", "content": "cambiato"}), &ctx).await.unwrap();
    t("write_file").call(json!({"path": "nuovo.md", "content": "creato"}), &ctx).await.unwrap();

    assert!(matches!(engine.checkpoint_info("run_nessuno"), Err(Error::NotFound(_))));
    assert!(matches!(engine.checkpoint_info("../fuori"), Err(Error::Invalid(_))));
    let info = engine.checkpoint_info("run_rw").unwrap();
    assert_eq!(info.restore, vec!["vecchio.md"]);
    assert_eq!(info.delete, vec!["nuovo.md"]);

    // A run that is still going cannot be rewound.
    engine.0.runs.lock().unwrap().insert(
        "run_rw".into(),
        RunHandle {
            session_id: None,
            cancel: CancellationToken::new(),
            events: vec![],
            images: vec![],
            done: false,
            persisted: false,
            origin: None,
            ephemeral: false,
        },
    );
    assert!(matches!(engine.rewind("run_rw"), Err(Error::Conflict(_))));
    assert_eq!(std::fs::read_to_string(ws.path().join("vecchio.md")).unwrap(), "cambiato");
    engine.0.runs.lock().unwrap().get_mut("run_rw").unwrap().done = true;

    let res = engine.rewind("run_rw").unwrap();
    assert_eq!(res.restored, vec!["vecchio.md"]);
    assert_eq!(res.deleted, vec!["nuovo.md"]);
    assert_eq!(std::fs::read_to_string(ws.path().join("vecchio.md")).unwrap(), "originale");
    assert!(!ws.path().join("nuovo.md").exists());
    assert!(engine.audit().iter().any(|a| a.action == "checkpoint.rewind" && a.run_id.as_deref() == Some("run_rw")));
    // Nothing left to rewind.
    assert!(matches!(engine.rewind("run_rw"), Err(Error::NotFound(_))));
}

fn webhook_workflow(id: &str) -> WorkflowDef {
    serde_json::from_value(json!({
        "id": id,
        "name": format!("Webhook {id}"),
        "enabled": true,
        "trigger": {"kind": "webhook", "secret": "0123456789abcdef"},
        "inputs": {},
        "steps": [
            {"id": "scan", "kind": "tool", "tool": "list_dir", "args": {"path": "."}}
        ]
    }))
    .unwrap()
}

#[tokio::test]
async fn webhook_triggers_honor_quiet_hours_battery_budget_and_the_kill_switch() {
    let data = tempfile::tempdir().unwrap();
    let ws = tempfile::tempdir().unwrap();
    let e = Engine::new(options(data.path(), ws.path())).await.unwrap();
    let wf = e.save_workflow(webhook_workflow("hook_gate")).unwrap();
    let aiw_core::api::WorkflowTrigger::Webhook { secret } = wf.trigger else { panic!("trigger") };

    let now = aiw_core::datetime::Local::now();
    let h = now.time().hour();
    let quiet_spec = if h == 23 { "23:00-00:00".to_string() } else { format!("{h:02}:00-{:02}:00", h + 1) };
    e.set_config("global", "proactive.quiet_hours", json!(quiet_spec)).unwrap();
    let quiet = e.trigger_webhook("hook_gate", Some(secret.as_str()), None, b"{}").await;
    assert!(matches!(quiet, Err(Error::Conflict(_))), "{quiet:?}");
    assert!(e.audit().iter().any(|a| a.action == "workflow.skipped" && a.decision.as_deref() == Some("quiet_hours")));

    e.set_config("global", "proactive.quiet_hours", json!("")).unwrap();
    e.set_config("global", "proactive.only_on_power", json!(true)).unwrap();
    e.set_on_power(Some(false));
    let battery = e.trigger_webhook("hook_gate", Some(secret.as_str()), None, b"{}").await;
    assert!(matches!(battery, Err(Error::Conflict(_))), "{battery:?}");
    assert!(e.audit().iter().any(|a| a.decision.as_deref() == Some("battery")));

    e.set_on_power(Some(true));
    e.set_config("global", "proactive.daily_budget_minutes", json!(0)).unwrap();
    let budget = e.trigger_webhook("hook_gate", Some(secret.as_str()), None, b"{}").await;
    assert!(matches!(budget, Err(Error::Conflict(_))), "{budget:?}");
    assert!(e.audit().iter().any(|a| a.decision.as_deref() == Some("daily_budget")));

    e.set_config("global", "proactive.daily_budget_minutes", json!(15)).unwrap();
    e.kill().await;
    let killed = e.trigger_webhook("hook_gate", Some(secret.as_str()), None, b"{}").await;
    assert!(matches!(killed, Err(Error::Conflict(_))), "{killed:?}");
    assert!(e.workflow_runs().iter().all(|r| r.workflow_id != "hook_gate"));
}

fn scheduled_workflow(id: &str) -> WorkflowDef {
    serde_json::from_value(json!({
        "id": id,
        "name": format!("Routine {id}"),
        "enabled": true,
        "trigger": {"kind": "interval", "seconds": 1},
        "inputs": {},
        "steps": [
            {"id": "scan", "kind": "tool", "tool": "list_dir", "args": {"path": "."}}
        ]
    }))
    .unwrap()
}

fn at_time(h: u32, m: u32) -> aiw_core::datetime::DateTime<aiw_core::datetime::Local> {
    use aiw_core::datetime::{Local, NaiveTime};
    let d = Local::now().date_naive();
    Local.from_local_datetime(&d.and_time(NaiveTime::from_hms_opt(h, m, 0).unwrap())).earliest().unwrap()
}

#[tokio::test]
async fn kill_switch_cancels_active_workflows_and_blocks_scheduled_triggers_until_reenabled() {
    let data = tempfile::tempdir().unwrap();
    let ws = tempfile::tempdir().unwrap();
    let e = Engine::new(options(data.path(), ws.path())).await.unwrap();
    e.save_workflow(approval_workflow()).unwrap();
    e.save_workflow(scheduled_workflow("sched_kill")).unwrap();

    // Start a workflow that blocks on approval.
    let active = e.run_workflow("durable", Map::new(), "user").await.unwrap();
    wait_until("approval requested", || !e.approvals().is_empty()).await;

    // Trigger kill switch.
    let res = e.kill().await;
    assert_eq!(res["workflows"], json!(1), "{res}");
    assert!(e.approvals().is_empty());
    let stopped = e.workflow_runs().into_iter().find(|r| r.id == active.id).unwrap();
    assert_eq!(stopped.status, "cancelled");
    assert_eq!(stopped.pause_reason.as_deref(), Some("kill_switch"));
    assert!(stopped.pause_text.as_deref().unwrap_or_default().contains("emergenza"));
    assert!(e.0.store.workflow_states().unwrap().is_empty());

    // Prime scheduler baseline, then advance past interval (>= 30s) while kill switch is active.
    let t0 = at_time(10, 0);
    let _ = e.scheduled_workflows_pass(t0).await;
    let t1 = t0 + aiw_core::datetime::Duration::seconds(60);
    assert_eq!(e.scheduled_workflows_pass(t1).await, 0);
    assert!(e.workflow_runs().iter().all(|r| r.workflow_id != "sched_kill"));
    assert!(e.proactive_status_at(t1).workflow_skipped_reason.as_deref().unwrap_or_default().contains("emergenza"));
    assert!(e.audit().iter().any(|a| a.action == "workflow.skipped" && a.decision.as_deref() == Some("kill_switch")));

    // Manual run is refused without explicit confirmation, allowed with confirmation.
    // A non-user actor cannot flip the same flag and walk past the kill switch.
    assert!(matches!(e.run_workflow("durable", Map::new(), "user").await, Err(Error::Conflict(_))));
    assert!(matches!(e.run_workflow_with_confirm("sched_kill", Map::new(), "webhook", true).await, Err(Error::Conflict(_))));
    let manual = e.run_workflow_with_confirm("sched_kill", Map::new(), "user", true).await.unwrap();
    wait_until("manual succeeded", || e.workflow_runs().iter().any(|r| r.id == manual.id && r.status == "succeeded")).await;

    // Re-enabling proactive automation lifts the kill switch for scheduled triggers.
    e.set_config("global", "proactive.level", json!("propose")).unwrap();
    let t2 = t1 + aiw_core::datetime::Duration::seconds(60);
    assert_eq!(e.scheduled_workflows_pass(t2).await, 1);
}

#[tokio::test]
async fn scheduled_workflows_respect_quiet_hours_battery_and_shared_daily_budget() {
    let data = tempfile::tempdir().unwrap();
    let ws = tempfile::tempdir().unwrap();
    let e = Engine::new(options(data.path(), ws.path())).await.unwrap();
    e.save_workflow(scheduled_workflow("sched_gate")).unwrap();

    // 1. Quiet hours block scheduled trigger and record reason.
    e.set_config("global", "proactive.quiet_hours", json!("22:00-07:00")).unwrap();
    let night0 = at_time(22, 58);
    let _ = e.scheduled_workflows_pass(night0).await;
    let night = night0 + aiw_core::datetime::Duration::seconds(60);
    assert_eq!(e.scheduled_workflows_pass(night).await, 0);
    assert!(e.proactive_status_at(night).in_quiet_hours);
    assert_eq!(e.proactive_status_at(night).quiet_hours.as_deref(), Some("22:00-07:00"));
    assert!(e.proactive_status_at(night).workflow_skipped_reason.as_deref().unwrap_or_default().contains("silenzio"));

    // 2. Battery blocks scheduled trigger when only_on_power is true.
    e.set_config("global", "proactive.quiet_hours", json!("")).unwrap();
    e.set_config("global", "proactive.only_on_power", json!(true)).unwrap();
    e.set_on_power(Some(false));
    let day = night + aiw_core::datetime::Duration::seconds(60);
    assert_eq!(e.scheduled_workflows_pass(day).await, 0);
    assert!(e.proactive_status_at(day).workflow_skipped_reason.as_deref().unwrap_or_default().contains("batteria"));

    // 3. Exhausted shared daily budget blocks scheduled trigger.
    e.set_on_power(Some(true));
    e.set_config("global", "proactive.daily_budget_minutes", json!(1)).unwrap();
    let day2 = day + aiw_core::datetime::Duration::seconds(60);
    e.spend_add(day2, 65.0);
    assert_eq!(e.scheduled_workflows_pass(day2).await, 0);
    assert!(e.proactive_status_at(day2).workflow_skipped_reason.as_deref().unwrap_or_default().contains("finito"));

    // 4. With budget available, scheduled trigger runs and charges the shared counter.
    e.set_config("global", "proactive.daily_budget_minutes", json!(15)).unwrap();
    let day3 = day2 + aiw_core::datetime::Duration::seconds(60);
    let before = e.tasks_seconds_today(aiw_core::datetime::Local::now());
    assert_eq!(e.scheduled_workflows_pass(day3).await, 1);
    wait_until("scheduled workflow finished", || {
        e.workflow_runs().iter().any(|r| r.workflow_id == "sched_gate" && r.status == "succeeded")
    })
    .await;
    wait_until("shared budget charged", || e.tasks_seconds_today(aiw_core::datetime::Local::now()) > before).await;
}

#[tokio::test]
async fn paused_workflow_run_can_be_cancelled_explicitly() {
    let data = tempfile::tempdir().unwrap();
    let ws = tempfile::tempdir().unwrap();
    let e1 = Engine::new(options(data.path(), ws.path())).await.unwrap();
    e1.save_workflow(approval_workflow()).unwrap();
    let first = e1.run_workflow("durable", Map::new(), "user").await.unwrap();
    wait_until("approval requested", || !e1.approvals().is_empty()).await;

    let e2 = Engine::new(options(data.path(), ws.path())).await.unwrap();
    let paused = e2.workflow_runs().into_iter().find(|r| r.id == first.id).unwrap();
    assert_eq!(paused.status, "paused");

    let cancelled = e2.cancel_workflow_run(&first.id).unwrap();
    assert_eq!(cancelled.status, "cancelled");
    assert!(cancelled.finished_at.is_some());
    assert!(e2.0.store.workflow_states().unwrap().is_empty());
    assert!(e2.audit().iter().any(|a| a.action == "workflow.cancel" && a.run_id.as_deref() == Some(first.id.as_str())));
}

#[tokio::test]
async fn webhook_secrets_are_masked_on_list_preserved_on_resave_and_known_to_diagnostics() {
    let data = tempfile::tempdir().unwrap();
    let ws = tempfile::tempdir().unwrap();
    let e = Engine::new(options(data.path(), ws.path())).await.unwrap();

    // 1. Creation with an explicit secret returns it once in plaintext.
    let canary = "inert-webhook-canary-123456";
    let mut def = webhook_workflow("wf-canary");
    def.trigger = aiw_core::api::WorkflowTrigger::Webhook { secret: canary.into() };
    let created = e.save_workflow(def).unwrap();
    assert_eq!(created.trigger, aiw_core::api::WorkflowTrigger::Webhook { secret: canary.into() });

    // 2. Listing workflows masks the secret with SECRET_MASK.
    let listed = e.workflows().unwrap().into_iter().find(|w| w.id == "wf-canary").unwrap();
    assert_eq!(listed.trigger, aiw_core::api::WorkflowTrigger::Webhook { secret: aiw_core::api::SECRET_MASK.into() });

    // 3. Engine::known_secrets includes the stored webhook secret for diagnostics/trace redaction.
    assert!(e.known_secrets().iter().any(|s| s == canary), "known_secrets should contain the webhook secret");

    // 4. Re-saving with SECRET_MASK preserves the stored secret and returns SECRET_MASK (does not re-expose).
    let mut edited = listed.clone();
    edited.name = "Webhook Canary Renamed".into();
    let resaved = e.save_workflow(edited).unwrap();
    assert_eq!(resaved.trigger, aiw_core::api::WorkflowTrigger::Webhook { secret: aiw_core::api::SECRET_MASK.into() });
    let stored: WorkflowDef = e.0.store.get_doc("workflow", "wf-canary").unwrap().unwrap();
    assert_eq!(stored.trigger, aiw_core::api::WorkflowTrigger::Webhook { secret: canary.into() });

    // 5. Re-saving an existing webhook workflow with an empty secret also preserves the stored secret.
    let mut empty_edit = listed.clone();
    empty_edit.trigger = aiw_core::api::WorkflowTrigger::Webhook { secret: String::new() };
    let resaved_empty = e.save_workflow(empty_edit).unwrap();
    assert_eq!(resaved_empty.trigger, aiw_core::api::WorkflowTrigger::Webhook { secret: aiw_core::api::SECRET_MASK.into() });
    let stored_after_empty: WorkflowDef = e.0.store.get_doc("workflow", "wf-canary").unwrap().unwrap();
    assert_eq!(stored_after_empty.trigger, aiw_core::api::WorkflowTrigger::Webhook { secret: canary.into() });

    // 6. Explicit rotation with a new secret stores and returns the new secret once.
    let rotated_secret = "rotated-webhook-secret-987654";
    let mut rotated_def = listed;
    rotated_def.trigger = aiw_core::api::WorkflowTrigger::Webhook { secret: rotated_secret.into() };
    let rotated = e.save_workflow(rotated_def).unwrap();
    assert_eq!(rotated.trigger, aiw_core::api::WorkflowTrigger::Webhook { secret: rotated_secret.into() });
    assert!(e.known_secrets().iter().any(|s| s == rotated_secret));
    assert!(!e.known_secrets().iter().any(|s| s == canary));

    // 7. Creating a brand-new webhook workflow with empty or SECRET_MASK generates a fresh random secret.
    let mut fresh = webhook_workflow("wf-fresh");
    fresh.trigger = aiw_core::api::WorkflowTrigger::Webhook { secret: aiw_core::api::SECRET_MASK.into() };
    let created_fresh = e.save_workflow(fresh).unwrap();
    let aiw_core::api::WorkflowTrigger::Webhook { secret: gen_secret } = created_fresh.trigger else { panic!("trigger") };
    assert!(gen_secret.len() >= 32 && gen_secret != aiw_core::api::SECRET_MASK, "unexpected generated secret: {gen_secret}");
}

#[tokio::test]
async fn execute_tool_refuses_explicit_grant_tools_without_approval_or_allow_audit() {
    let data = tempfile::tempdir().unwrap();
    let ws = tempfile::tempdir().unwrap();
    let e = Engine::new(options(data.path(), ws.path())).await.unwrap();
    // Even in auto mode, explicit_grant() tools must be refused before policy evaluation.
    e.set_config("global", "policy.mode", json!("auto")).unwrap();

    for (tool, args) in [
        ("delete_file", json!({"path": "nonexistent.txt"})),
        ("channel_send", json!({"channel": "inert", "text": "hello"})),
        ("browser_eval", json!({"expression": "1+1"})),
        ("web_fetch_auth", json!({"url": "https://example.com", "credential": "x"})),
        ("training_harness", json!({"action": "status"})),
    ] {
        let err = e.execute_tool("wfr_explicit", "workflow", "Workflow Test", tool, args).await.unwrap_err();
        assert!(matches!(err, aiw_core::Error::Denied(_)), "{tool}: expected Denied, got {err:?}");
        assert!(
            !e.audit().iter().any(|a| a.tool.as_deref() == Some(tool) && a.decision.as_deref() == Some("allow")),
            "{tool}: must not write an allow audit entry"
        );
    }
    assert!(e.approvals().is_empty(), "refused explicit_grant tools must not create approval requests");
}
