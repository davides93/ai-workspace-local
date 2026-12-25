use super::*;
use aiw_runtimes::ScriptedBackend;

pub(crate) async fn engine(turns: Vec<Vec<aiw_runtimes::ChatDelta>>) -> (Engine, tempfile::TempDir, tempfile::TempDir) {
    let data = tempfile::tempdir().unwrap();
    let ws = tempfile::tempdir().unwrap();
    let e = Engine::new(EngineOptions {
        data_dir: Some(data.path().to_path_buf()),
        workspace_root: Some(ws.path().to_path_buf()),
        mode: "embedded".into(),
        device: None,
        extra_bin_dirs: vec![],
        offline: true,
        ..Default::default()
    })
    .await
    .unwrap();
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
    (e, data, ws)
}

pub(crate) async fn wait_finished(e: &Engine, run_id: &str) {
    for _ in 0..200 {
        if e.run_done(run_id) {
            tokio::time::sleep(Duration::from_millis(100)).await;
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("run {run_id} did not finish");
}

#[tokio::test]
async fn seeds_defaults_and_lists_everything() {
    let (e, _d, _w) = engine(vec![]).await;
    assert!(e.agents().unwrap().iter().any(|a| a.id == "operator"));
    assert!(e.runtimes().len() >= 25);
    assert!(e.catalog().iter().any(|c| c.id == "qwen3-0.6b" && !c.fit.is_empty()));
    assert!(e.tools().iter().any(|t| t.name == "shell"));
    assert!(!e.workflows().unwrap().is_empty());
    let sys = e.system(true);
    assert_eq!(sys.pairing_code.as_ref().map(|c| c.len()), Some(6));
    assert!(e.pair("000000x").is_none());
    let code = e.pairing_code();
    // Pairing hands out the new device's own token, never the owner token of this computer.
    let issued = e.pair(&code).expect("paired");
    assert_ne!(issued, e.token());
    assert!(
        matches!(e.authenticate_token(&issued, None), crate::tokens::TokenCheck::Valid(a) if a.kind == crate::tokens::TokenKind::Device)
    );
}

#[tokio::test]
async fn full_run_with_approval_persists_messages_and_audit() {
    let turns = vec![
        ScriptedBackend::tool_turn("c1", "write_file", json!({"path": "nota.md", "content": "# Nota\n"})),
        ScriptedBackend::text_turn("Ho creato nota.md"),
    ];
    let (e, _d, ws) = engine(turns).await;
    let s = e.create_session("operator", None).unwrap();
    let mut bus = e.subscribe();
    let run = e.start_run(&s.id, "Crea una nota".into()).await.unwrap();
    // wait for the approval request, then approve it
    let mut approved = false;
    for _ in 0..200 {
        if let Some(a) = e.approvals().first() {
            assert_eq!(a.tool, "write_file");
            e.respond_approval(&a.id.clone(), true, true).unwrap();
            approved = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(approved, "approval was requested");
    wait_finished(&e, &run).await;
    assert_eq!(std::fs::read_to_string(ws.path().join("nota.md")).unwrap(), "# Nota\n");
    let msgs = e.messages(&s.id).unwrap();
    assert_eq!(msgs.iter().map(|m| m.role.as_str()).collect::<Vec<_>>(), vec!["user", "assistant", "tool", "assistant"]);
    let sess = e.sessions().unwrap().into_iter().find(|x| x.id == s.id).unwrap();
    assert_eq!(sess.title, "Crea una nota");
    assert_eq!(sess.last_status.as_deref(), Some("succeeded"));
    assert!(e.audit().iter().any(|a| a.decision.as_deref() == Some("approved")));
    // events were broadcast and are replayable
    let mut got_finish = false;
    while let Ok(m) = bus.try_recv() {
        if m.run_id == run && matches!(m.event.event, AgEvent::RunFinished { .. }) {
            got_finish = true;
        }
    }
    assert!(got_finish);
    assert!(e.run_events(&run).len() > 5);
}

#[tokio::test]
async fn kill_switch_cancels_pending_approvals() {
    let (e, _d, ws) = engine(vec![ScriptedBackend::tool_turn("c1", "shell", json!({"command": "touch boom"}))]).await;
    let s = e.create_session("operator", None).unwrap();
    let run = e.start_run(&s.id, "fai qualcosa".into()).await.unwrap();
    for _ in 0..200 {
        if !e.approvals().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let r = e.kill().await;
    assert_eq!(r["approvals"], 1);
    wait_finished(&e, &run).await;
    assert!(!ws.path().join("boom").exists());
}

#[tokio::test]
async fn workflow_runs_tool_and_condition_steps() {
    let (e, _d, ws) = engine(vec![]).await;
    std::fs::write(ws.path().join("a.pdf"), "x").unwrap();
    e.save_workflow(
        serde_json::from_value(json!({
            "id": "t", "name": "Test", "enabled": true, "trigger": {"kind": "manual"}, "inputs": {},
            "steps": [
                {"id": "scan", "kind": "tool", "tool": "list_dir", "args": {"path": "."}},
                {"id": "c", "kind": "condition", "if": "{{steps.scan.output}} contains pdf", "then": ["mk"]},
                {"id": "mk", "kind": "tool", "tool": "glob", "args": {"pattern": "*.pdf"}}
            ]
        }))
        .unwrap(),
    )
    .unwrap();
    let first = e.run_workflow("t", Map::new(), "user").await.unwrap();
    for _ in 0..200 {
        if e.workflow_runs().iter().any(|r| r.id == first.id && r.status == "succeeded") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let run = e.workflow_runs().into_iter().find(|r| r.id == first.id).unwrap();
    assert_eq!(run.status, "succeeded", "{run:?}");
    assert!(run.steps[2].output.as_deref().unwrap_or_default().contains("a.pdf"));
}

fn git(dir: &std::path::Path, args: &[&str]) {
    let ok = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(args)
        .status()
        .unwrap()
        .success();
    assert!(ok, "git {args:?}");
}

#[tokio::test]
async fn isolated_session_writes_in_its_worktree_until_applied() {
    let turns = vec![
        ScriptedBackend::tool_turn("c1", "write_file", json!({"path": "nota.md", "content": "# Dal worktree\n"})),
        ScriptedBackend::text_turn("Fatto"),
    ];
    let (e, _d, ws) = engine(turns).await;
    git(ws.path(), &["init", "-q"]);
    git(ws.path(), &["config", "core.autocrlf", "false"]);
    std::fs::write(ws.path().join("README.md"), "x\n").unwrap();
    git(ws.path(), &["add", "."]);
    git(ws.path(), &["commit", "-q", "-m", "init"]);

    let s = e.create_session_with("operator", None, Some("worktree")).unwrap();
    let wt = s.worktree.clone().expect("worktree");
    assert!(wt.branch.starts_with("aiw/"));
    assert_eq!(e.session_root(&s.id), std::path::PathBuf::from(&wt.root));
    let run = e.start_run(&s.id, "Scrivi una nota".into()).await.unwrap();
    for _ in 0..200 {
        if let Some(a) = e.approvals().first() {
            e.respond_approval(&a.id.clone(), true, false).unwrap();
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    wait_finished(&e, &run).await;

    // Written in the worktree only.
    assert!(!ws.path().join("nota.md").exists());
    let st = e.worktree_status(&s.id).unwrap();
    assert_eq!(st.files.iter().map(|f| (f.status.as_str(), f.path.as_str())).collect::<Vec<_>>(), vec![("A", "nota.md")]);
    assert!(e.sessions().unwrap().iter().any(|x| x.id == s.id && x.worktree.is_some()));

    e.worktree_apply(&s.id).unwrap();
    assert_eq!(std::fs::read_to_string(ws.path().join("nota.md")).unwrap(), "# Dal worktree\n");
    e.worktree_discard(&s.id).unwrap();
    assert!(!std::path::Path::new(&wt.path).exists());
    assert_eq!(e.session_root(&s.id), e.workspace_root());
    assert!(e.audit().iter().any(|a| a.action == "worktree_apply"));
    assert!(e.create_session_with("operator", None, Some("altro")).is_err());
}

fn team_def(strategy: &str, supervisor: Option<&str>, members: &[&str]) -> TeamDef {
    TeamDef {
        id: "squadra".into(),
        name: "Squadra".into(),
        description: "Un team di prova".into(),
        strategy: strategy.into(),
        supervisor: supervisor.map(String::from),
        members: members.iter().map(|a| TeamMember { agent: a.to_string(), role: format!("ruolo di {a}") }).collect(),
        aggregator: None,
        budget: None,
        output_schema: None,
    }
}

fn copy_agent(e: &Engine, from: &str, id: &str) {
    let mut a = e.agent(from).unwrap();
    a.id = id.into();
    a.name = id.into();
    e.save_agent(a).unwrap();
}

#[tokio::test]
async fn a_team_session_runs_the_supervisor_with_only_the_members_as_subagents() {
    let call = |index: usize, id: &str, agent: &str| aiw_runtimes::ChatDelta::ToolCall {
        index,
        id: Some(id.into()),
        name: Some("agent".into()),
        arguments: json!({"agent": agent, "task": format!("compito per {agent}")}).to_string(),
    };
    let backend = ScriptedBackend::new(vec![
        vec![
            call(0, "a", "membro-a"),
            call(1, "b", "membro-b"),
            aiw_runtimes::ChatDelta::Done { finish_reason: Some("tool_calls".into()) },
        ],
        ScriptedBackend::text_turn("risposta del membro"),
        ScriptedBackend::text_turn("risposta del membro"),
        ScriptedBackend::text_turn("Sintesi finale"),
    ]);
    let (e, _d, _w) = engine(vec![]).await;
    e.register_native_runtime("llama-embedded", Arc::new(backend.clone()));
    for id in ["membro-a", "membro-b", "capo"] {
        copy_agent(&e, "planner", id);
    }
    e.save_team(team_def("supervisor", Some("capo"), &["membro-a", "membro-b"])).unwrap();

    let s = e.create_session("team:squadra", None).unwrap();
    assert_eq!(s.agent_id, "team:squadra");
    let run = e.start_run(&s.id, "Fate il lavoro".into()).await.unwrap();
    wait_finished(&e, &run).await;
    let msgs = e.messages(&s.id).unwrap();
    assert_eq!(msgs.iter().map(|m| m.role.as_str()).collect::<Vec<_>>(), ["user", "assistant", "tool", "tool", "assistant"]);
    assert_eq!(msgs.last().unwrap().content, "Sintesi finale");
    assert!(msgs[2].content.contains("risposta del membro"), "{}", msgs[2].content);

    // The supervisor saw the team section and only the members as sub-agents.
    let reqs = backend.requests.lock().unwrap();
    let first = &reqs[0];
    let system = first.messages[0].text();
    assert!(system.contains("# Team «Squadra»") && system.contains("- membro-a: ruolo di membro-a"), "{system}");
    let spec = first.tools.iter().find(|t| t.function.name == "agent").unwrap();
    assert_eq!(spec.function.parameters["properties"]["agent"]["enum"], json!(["membro-a", "membro-b"]));
    let evs = e.run_events(&run);
    let child_runs: Vec<String> = evs
        .iter()
        .filter_map(|x| match &x.event.event {
            AgEvent::SubagentStarted { run_id, .. } => run_id.clone(),
            _ => None,
        })
        .collect();
    assert_eq!(child_runs.len(), 2);
    // The UI opens a member's trace from the id in SUBAGENT_STARTED: its events are stored under it.
    for id in &child_runs {
        let child = e.run_events(id);
        assert!(matches!(child.first().unwrap().event.event, AgEvent::RunStarted { .. }), "{id}");
        assert!(matches!(child.last().unwrap().event.event, AgEvent::RunFinished { .. }), "{id}");
    }
}

#[tokio::test]
async fn parallel_and_pipeline_teams_run_without_a_supervisor_model() {
    let (e, _d, _w) = engine(vec![ScriptedBackend::text_turn("uno"), ScriptedBackend::text_turn("due")]).await;
    for id in ["primo", "secondo"] {
        copy_agent(&e, "planner", id);
    }
    e.save_team(team_def("pipeline", None, &["primo", "secondo"])).unwrap();
    let s = e.create_session("team:squadra", None).unwrap();
    let run = e.start_run(&s.id, "Procedi".into()).await.unwrap();
    wait_finished(&e, &run).await;
    let msgs = e.messages(&s.id).unwrap();
    assert_eq!(msgs.iter().map(|m| (m.role.as_str(), m.content.as_str())).collect::<Vec<_>>(), [("user", "Procedi"), ("assistant", "due")]);
    let types: Vec<String> =
        e.run_events(&run).iter().map(|x| serde_json::to_value(&x.event.event).unwrap()["type"].as_str().unwrap().to_string()).collect();
    assert_eq!(types.first().unwrap(), "RUN_STARTED");
    assert_eq!(types.last().unwrap(), "RUN_FINISHED");
    assert_eq!(types.iter().filter(|t| *t == "SUBAGENT_FINISHED").count(), 2);
    assert_eq!(e.sessions().unwrap()[0].last_status.as_deref(), Some("succeeded"));
}

#[tokio::test]
async fn a_session_of_a_missing_team_is_refused_or_conflicts() {
    let (e, _d, _w) = engine(vec![]).await;
    assert!(matches!(e.create_session("team:nessuno", None), Err(Error::NotFound(_))));
    copy_agent(&e, "planner", "primo");
    e.save_team(team_def("pipeline", None, &["primo"])).unwrap();
    let s = e.create_session("team:squadra", None).unwrap();
    e.delete_team("squadra").unwrap();
    // The session still exists, its team is gone: a conflict the user can fix, not a 404.
    assert!(matches!(e.start_run(&s.id, "ciao".into()).await, Err(Error::Conflict(_))));
}

fn handoff_turn(to: &str, summary: &str) -> Vec<aiw_runtimes::ChatDelta> {
    ScriptedBackend::tool_turn("h", "handoff", json!({"agent": to, "summary": summary}))
}

/// Waits until the session has no run going and its last message satisfies `done`.
async fn wait_messages(e: &Engine, session_id: &str, done: impl Fn(&[ChatMessage]) -> bool) -> Vec<ChatMessage> {
    for _ in 0..200 {
        let msgs = e.messages(session_id).unwrap();
        let idle = e.active_run(session_id).is_none() && e.session(session_id).unwrap().last_status.as_deref() != Some("running");
        if idle && done(&msgs) {
            return msgs;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("the conversation did not settle: {:?}", e.messages(session_id).unwrap().iter().map(|m| &m.content).collect::<Vec<_>>());
}

#[tokio::test]
async fn a_handoff_moves_the_session_to_the_other_agent_and_starts_its_run() {
    let backend = ScriptedBackend::new(vec![handoff_turn("secondo", "Serve una revisione"), ScriptedBackend::text_turn("Revisione fatta")]);
    let (e, _d, _w) = engine(vec![]).await;
    e.register_native_runtime("llama-embedded", Arc::new(backend.clone()));
    copy_agent(&e, "planner", "primo");
    copy_agent(&e, "planner", "secondo");
    let s = e.create_session("primo", None).unwrap();
    let run = e.start_run(&s.id, "Aiutami".into()).await.unwrap();
    let msgs = wait_messages(&e, &s.id, |m| m.last().is_some_and(|x| x.content == "Revisione fatta")).await;

    assert_eq!(e.session(&s.id).unwrap().agent_id, "secondo");
    let shown: Vec<(&str, &str)> = msgs.iter().map(|m| (m.role.as_str(), m.content.as_str())).collect();
    assert_eq!(shown[0], ("user", "Aiutami"));
    assert_eq!(shown[3], ("assistant", "Passo la conversazione a secondo: Serve una revisione"));
    assert_eq!((shown[4].0, shown[4].1), ("user", "[Passaggio da primo] Serve una revisione"));
    assert_eq!(msgs[4].name.as_deref(), Some(HANDOFF_MESSAGE));
    assert_eq!(shown[5], ("assistant", "Revisione fatta"));
    // The first run announced it and ended normally.
    let evs = e.run_events(&run);
    assert!(evs.iter().any(|x| matches!(&x.event.event, AgEvent::Custom { name, value } if name == "aiw.handoff" && value["to"] == "secondo" && value["from"] == "primo")));
    assert!(matches!(evs.last().unwrap().event.event, AgEvent::RunFinished { .. }));
    // The second run uses the new agent's profile and sees the summary, not the first system prompt.
    let reqs = backend.requests.lock().unwrap();
    assert!(reqs[1].messages.last().unwrap().text().starts_with("[Passaggio da primo]"));
}

#[tokio::test]
async fn a_handoff_to_a_more_permissive_agent_is_refused_and_the_run_goes_on() {
    let backend = ScriptedBackend::new(vec![handoff_turn("libero", "Passa a te"), ScriptedBackend::text_turn("Resto io")]);
    let (e, _d, _w) = engine(vec![]).await;
    e.register_native_runtime("llama-embedded", Arc::new(backend.clone()));
    copy_agent(&e, "planner", "cauto");
    copy_agent(&e, "planner", "libero");
    let mut cauto = e.agent("cauto").unwrap();
    cauto.mode = "ask".into();
    e.save_agent(cauto).unwrap();
    let mut libero = e.agent("libero").unwrap();
    libero.mode = "yolo".into();
    e.save_agent(libero).unwrap();
    let s = e.create_session("cauto", None).unwrap();
    e.start_run(&s.id, "Aiutami".into()).await.unwrap();
    let msgs = wait_messages(&e, &s.id, |m| m.iter().any(|x| x.content == "Resto io")).await;
    assert_eq!(e.session(&s.id).unwrap().agent_id, "cauto");
    let tool = msgs.iter().find(|m| m.role == "tool").unwrap();
    assert!(tool.content.contains("Passaggio rifiutato") && tool.content.contains("più permissiva"), "{}", tool.content);
}

#[tokio::test]
async fn handoffs_stop_after_three_per_user_message() {
    let turns = (0..5).map(|i| handoff_turn(if i % 2 == 0 { "secondo" } else { "primo" }, "Tocca a te")).collect();
    let (e, _d, _w) = engine(turns).await;
    copy_agent(&e, "planner", "primo");
    copy_agent(&e, "planner", "secondo");
    let s = e.create_session("primo", None).unwrap();
    e.start_run(&s.id, "Aiutami".into()).await.unwrap();
    let msgs =
        wait_messages(&e, &s.id, |m| m.last().is_some_and(|x| x.name.as_deref() == Some(HANDOFF_MESSAGE) && x.role == "system")).await;
    assert!(msgs.last().unwrap().content.contains("Limite di 3 passaggi"), "{}", msgs.last().unwrap().content);
    // The user's run plus three handoffs: four handoff requests were answered, the fourth refused.
    assert_eq!(msgs.iter().filter(|m| m.role == "user" && m.name.as_deref() == Some(HANDOFF_MESSAGE)).count(), 3);
    assert_eq!(e.session(&s.id).unwrap().agent_id, "secondo", "primo → secondo → primo → secondo, the fourth is refused");
}

#[tokio::test]
async fn pipeline_members_share_the_team_state_and_the_root_run_streams_it() {
    let backend = ScriptedBackend::new(vec![
        ScriptedBackend::tool_turn("w", "team_state", json!({"op": "set", "key": "esito", "value": "trovato in /srv"})),
        ScriptedBackend::text_turn("ho scritto"),
        ScriptedBackend::tool_turn("r", "team_state", json!({"op": "get", "key": "esito"})),
        ScriptedBackend::text_turn("ho letto"),
    ]);
    let (e, _d, _w) = engine(vec![]).await;
    e.register_native_runtime("llama-embedded", Arc::new(backend.clone()));
    for id in ["primo", "secondo"] {
        copy_agent(&e, "planner", id);
        // The members list their tools by name: the team still gives them the shared state.
        let mut a = e.agent(id).unwrap();
        a.tools = vec!["read_file".into()];
        e.save_agent(a).unwrap();
    }
    e.save_team(team_def("pipeline", None, &["primo", "secondo"])).unwrap();
    let s = e.create_session("team:squadra", None).unwrap();
    let run = e.start_run(&s.id, "Procedi".into()).await.unwrap();
    wait_finished(&e, &run).await;

    // The second member's tool result carries what the first one wrote.
    let reqs = backend.requests.lock().unwrap();
    let result = reqs[3].messages.iter().rev().find(|m| m.role == "tool").unwrap().text();
    assert_eq!(result, "\"trovato in /srv\"");
    // The root run got a snapshot with the shared object (the members' own runs did not).
    let snapshots: Vec<serde_json::Value> = e
        .run_events(&run)
        .iter()
        .filter_map(|x| match &x.event.event {
            AgEvent::StateSnapshot { snapshot } => snapshot.shared.clone(),
            _ => None,
        })
        .collect();
    assert_eq!(snapshots, vec![json!({"esito": "trovato in /srv"})]);
}

#[tokio::test]
async fn team_state_is_not_offered_outside_teams() {
    let backend = ScriptedBackend::new(vec![ScriptedBackend::text_turn("ok")]);
    let (e, _d, _w) = engine(vec![]).await;
    e.register_native_runtime("llama-embedded", Arc::new(backend.clone()));
    let s = e.create_session("planner", None).unwrap();
    let run = e.start_run(&s.id, "ciao".into()).await.unwrap();
    wait_finished(&e, &run).await;
    assert!(!backend.requests.lock().unwrap()[0].tools.iter().any(|t| t.function.name == "team_state"));
}

#[tokio::test]
async fn run_events_from_active_temporary_and_2000_event_latency() {
    let (e, _d, _w) = engine(vec![]).await;

    // Unknown run returns empty with done = true.
    let (unknown_evs, unknown_done) = e.run_events_from("run_missing", 0);
    assert!(unknown_evs.is_empty());
    assert!(unknown_done);

    // Active in-memory run: returns only unseen events and done = false atomically.
    let active_rid = "run_active_offset";
    for i in 0..5u64 {
        e.emit(active_rid, AgEvent::TextMessageContent { message_id: "m1".into(), delta: format!("chunk-{i}") });
    }
    let (slice, done) = e.run_events_from(active_rid, 3);
    assert!(!done, "active run must report done = false");
    assert_eq!(slice.iter().map(|ev| ev.seq).collect::<Vec<_>>(), vec![3, 4]);
    let (empty_tail, still_active) = e.run_events_from(active_rid, 5);
    assert!(empty_tail.is_empty());
    assert!(!still_active);

    // Ephemeral / temporary session run: persists in temporary store and slices via partition_point.
    let tmp_session = e.create_temporary_session("planner", None).unwrap();
    let tmp_rid = "run_tmp_offset";
    let tmp_evs: Vec<SeqEvent> = (0..6u64)
        .map(|seq| SeqEvent {
            seq,
            event: TimedEvent::now(AgEvent::TextMessageContent { message_id: "mt".into(), delta: format!("t-{seq}") }),
        })
        .collect();
    e.0.temporary.lock().unwrap().get_mut(&tmp_session.id).unwrap().run_events.insert(tmp_rid.into(), tmp_evs);
    let (tmp_tail, tmp_done) = e.run_events_from(tmp_rid, 4);
    assert!(tmp_done, "temporary persisted run must report done = true");
    assert_eq!(tmp_tail.iter().map(|ev| ev.seq).collect::<Vec<_>>(), vec![4, 5]);
    let (tmp_past, tmp_past_done) = e.run_events_from(tmp_rid, 10);
    assert!(tmp_past.is_empty());
    assert!(tmp_past_done);

    // 2,000-event persisted run: compare baseline run_events vs offset-indexed run_events_from.
    let big_rid = "run_2000_events";
    let payload = "x".repeat(256);
    let mut big_events: Vec<SeqEvent> = (0..1999u64)
        .map(|seq| SeqEvent {
            seq,
            event: TimedEvent::now(AgEvent::TextMessageContent { message_id: "mb".into(), delta: payload.clone() }),
        })
        .collect();
    big_events.push(SeqEvent {
        seq: 1999,
        event: TimedEvent::now(AgEvent::RunFinished { thread_id: "t".into(), run_id: big_rid.into(), result: None }),
    });
    e.0.store.save_events(big_rid, &big_events).unwrap();

    // Warm up SQLite page cache, then measure repeated calls.
    let _ = e.run_events(big_rid);
    let (single, done_flag) = e.run_events_from(big_rid, 1999);
    assert!(done_flag);
    assert_eq!(single.len(), 1);
    assert_eq!(single[0].seq, 1999);

    let iters = 10;
    let t_full_start = std::time::Instant::now();
    for _ in 0..iters {
        let all = e.run_events(big_rid);
        assert_eq!(all.len(), 2000);
    }
    let full_elapsed = t_full_start.elapsed();

    let t_offset_start = std::time::Instant::now();
    for _ in 0..iters {
        let (tail, is_done) = e.run_events_from(big_rid, 1999);
        assert!(is_done);
        assert_eq!(tail.len(), 1);
        assert_eq!(tail[0].seq, 1999);
    }
    let offset_elapsed = t_offset_start.elapsed();

    assert!(
        offset_elapsed < full_elapsed,
        "expected run_events_from(1999) ({offset_elapsed:?}) to be faster than full run_events ({full_elapsed:?})"
    );
}

/// OpenAI-compatible server: the first chat asks for `write_file`, the next ones answer in text.
/// Transcriptions wait for `release`, so a test can look at the runtime while one is running.
async fn fake_sidecar(release: Arc<tokio::sync::Notify>, transcribing: Arc<tokio::sync::Notify>) -> String {
    use axum::routing::{get, post};
    use std::sync::atomic::{AtomicUsize, Ordering};
    let calls = Arc::new(AtomicUsize::new(0));
    let app = axum::Router::new()
        .route("/v1/models", get(|| async { axum::Json(json!({"data": [{"id": "m"}]})) }))
        .route(
            "/v1/chat/completions",
            post(move || {
                let n = calls.fetch_add(1, Ordering::SeqCst);
                async move {
                    let (delta, reason) = if n == 0 {
                        let call = json!({"index": 0, "id": "c1", "type": "function", "function": {
                            "name": "write_file", "arguments": "{\"path\":\"nota.md\",\"content\":\"x\"}"}});
                        (json!({"tool_calls": [call]}), "tool_calls")
                    } else {
                        (json!({"content": "Fatto."}), "stop")
                    };
                    let body = format!(
                        "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
                        json!({"choices": [{"delta": delta}]}),
                        json!({"choices": [{"delta": {}, "finish_reason": reason}]})
                    );
                    ([("content-type", "text/event-stream")], body)
                }
            }),
        )
        .route(
            "/v1/audio/transcriptions",
            post(move || {
                let (release, transcribing) = (release.clone(), transcribing.clone());
                async move {
                    transcribing.notify_one();
                    release.notified().await;
                    axum::Json(json!({"text": "ciao"}))
                }
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{addr}/v1")
}

const IDLE_TTL: Duration = Duration::from_secs(2);

async fn make_idle(e: &Engine, runtime: &str) {
    // Keep the backdate short so `Instant::checked_sub` never underflows on freshly booted CI VMs.
    if let Some(long_ago) = std::time::Instant::now().checked_sub(IDLE_TTL * 2) {
        e.0.runtimes.set_sidecar_last_used_for_test(runtime, long_ago).await;
    } else {
        tokio::time::sleep(IDLE_TTL + Duration::from_millis(50)).await;
    }
}

/// A platform system model that is not ready (see `register_system_runtime`).
struct SystemModelNotReady;

#[async_trait::async_trait]
impl aiw_runtimes::ChatBackend for SystemModelNotReady {
    async fn list_models(&self) -> aiw_core::Result<Vec<String>> {
        Ok(vec![])
    }
    async fn chat(
        &self,
        _: aiw_runtimes::ChatRequest,
        _: tokio_util::sync::CancellationToken,
    ) -> aiw_core::Result<aiw_runtimes::DeltaStream> {
        Err(aiw_core::Error::Runtime("system model not ready".into()))
    }
}

/// The runner takes its lease before the first request, when the system model is still the
/// active backend: the local model that answers instead must be held all the same.
#[tokio::test]
async fn a_run_that_fell_back_to_a_local_model_keeps_that_sidecar() {
    for cancel in [false, true] {
        let (e, _d, _w) = engine(vec![]).await;
        let url = fake_sidecar(Default::default(), Default::default()).await;
        e.0.runtimes.register_running_sidecar_for_test("llama-server", &url, Some("m")).await;
        std::fs::write(e.0.models_dir.join("m.gguf"), b"GGUF").unwrap();
        assert_eq!(e.local_fallback_model().as_deref(), Some("m"));
        for (id, runtime, model) in [("m", "llama-server", "m"), ("default", "apple-fm", "system")] {
            e.save_profile(InferenceProfile {
                id: id.into(),
                name: id.into(),
                description: None,
                runtime_id: runtime.into(),
                model: model.into(),
                params: InferenceParams::default(),
            })
            .unwrap();
        }
        e.register_system_runtime("apple-fm", Arc::new(SystemModelNotReady));
        let s = e.create_session("operator", None).unwrap();
        let run = e.start_run(&s.id, "Crea una nota".into()).await.unwrap();
        for _ in 0..200 {
            if !e.approvals().is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let approval = e.approvals().first().expect("approval was requested").id.clone();

        make_idle(&e, "llama-server").await;
        assert!(e.0.runtimes.reap_idle(IDLE_TTL).await.is_empty(), "stopped under a run that waits for approval");
        let err = e.0.runtimes.unload("llama-server").await.unwrap_err();
        assert!(matches!(err, aiw_core::Error::Conflict(_)), "{err}");

        if cancel {
            e.cancel_run(&run).unwrap();
        } else {
            e.respond_approval(&approval, true, false).unwrap();
        }
        wait_finished(&e, &run).await;

        // Nothing is left holding the fallback once the run is over: "Eject" works again.
        let mut ejected = false;
        for _ in 0..100 {
            if e.0.runtimes.unload("llama-server").await.is_ok() {
                ejected = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(ejected, "still held after the run (cancel={cancel})");
    }
}

#[tokio::test]
async fn a_run_waiting_for_approval_keeps_its_sidecar() {
    let (e, _d, _w) = engine(vec![]).await;
    let url = fake_sidecar(Default::default(), Default::default()).await;
    e.0.runtimes.register_running_sidecar_for_test("llama-server", &url, Some("m")).await;
    e.save_profile(InferenceProfile {
        id: "default".into(),
        name: "Sidecar".into(),
        description: None,
        runtime_id: "llama-server".into(),
        model: "m".into(),
        params: InferenceParams::default(),
    })
    .unwrap();
    let s = e.create_session("operator", None).unwrap();
    let run = e.start_run(&s.id, "Crea una nota".into()).await.unwrap();
    for _ in 0..200 {
        if !e.approvals().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let approval = e.approvals().first().expect("approval was requested").id.clone();

    make_idle(&e, "llama-server").await;
    assert!(e.0.runtimes.reap_idle(IDLE_TTL).await.is_empty(), "stopped under a run that waits for approval");
    let err = e.0.runtimes.unload("llama-server").await.unwrap_err();
    assert!(matches!(err, aiw_core::Error::Conflict(_)), "{err}");

    e.respond_approval(&approval, true, false).unwrap();
    wait_finished(&e, &run).await;
    let sess = e.sessions().unwrap().into_iter().find(|x| x.id == s.id).unwrap();
    assert_eq!(sess.last_status.as_deref(), Some("succeeded"));

    // Nothing is left holding the runtime once the run is over.
    let mut reaped = Vec::new();
    for _ in 0..100 {
        make_idle(&e, "llama-server").await;
        reaped = e.0.runtimes.reap_idle(IDLE_TTL).await;
        if !reaped.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(reaped, vec!["llama-server".to_string()]);
}

#[tokio::test]
async fn a_transcription_in_progress_keeps_its_sidecar() {
    let (e, _d, _w) = engine(vec![]).await;
    let release = Arc::new(tokio::sync::Notify::new());
    let transcribing = Arc::new(tokio::sync::Notify::new());
    let url = fake_sidecar(release.clone(), transcribing.clone()).await;
    e.0.runtimes.register_running_sidecar_for_test("localai", &url, None).await;
    e.set_config("global", "voice.stt_runtime", json!("localai")).unwrap();
    make_idle(&e, "localai").await;

    let engine = e.clone();
    let job = tokio::spawn(async move { engine.transcribe(b"audio", "audio/wav", None).await });
    transcribing.notified().await;

    make_idle(&e, "localai").await;
    assert!(e.0.runtimes.reap_idle(IDLE_TTL).await.is_empty(), "stopped during a transcription");
    let err = e.0.runtimes.unload("localai").await.unwrap_err();
    assert!(matches!(err, aiw_core::Error::Conflict(_)), "{err}");

    release.notify_one();
    assert_eq!(job.await.unwrap().unwrap().text, "ciao");
    // The transcription counted as use: the idle clock starts again from its end.
    assert!(e.0.runtimes.reap_idle(IDLE_TTL).await.is_empty());
    make_idle(&e, "localai").await;
    assert_eq!(e.0.runtimes.reap_idle(IDLE_TTL).await, vec!["localai".to_string()]);
}

#[tokio::test]
async fn start_run_applies_agent_inference_overrides_with_expected_precedence() {
    use aiw_core::api::{InferenceOverrides, RunOverrides};
    let backend =
        ScriptedBackend::new(vec![ScriptedBackend::text_turn("uno"), ScriptedBackend::text_turn("due"), ScriptedBackend::text_turn("tre")]);
    let (e, _d, _w) = engine(vec![]).await;
    e.register_native_runtime("llama-embedded", Arc::new(backend.clone()));

    // Base profile sets temperature=0.9, top_p=0.95, max_tokens=1000.
    let mut prof = e.profile("default").unwrap();
    prof.params.temperature = Some(0.9);
    prof.params.top_p = Some(0.95);
    prof.params.max_tokens = Some(1000);
    e.save_profile(prof).unwrap();

    // Agent overrides temperature=0.3 and max_tokens=2048; top_p inherits from profile (0.95).
    let mut custom = e.agent("planner").unwrap();
    custom.id = "custom-preset".into();
    custom.name = "Custom Preset".into();
    custom.inference_profile = "default".into();
    custom.inference_overrides =
        Some(InferenceOverrides { temperature: Some(0.3), top_p: None, max_tokens: Some(2048), context: None, response_format: None });
    e.save_agent(custom).unwrap();

    let s = e.create_session("custom-preset", None).unwrap();

    // 1) AgentProfile > InferenceProfile
    let run1 = e.start_run(&s.id, "primo".into()).await.unwrap();
    wait_finished(&e, &run1).await;

    // 2) Session > AgentProfile > InferenceProfile
    e.set_session_inference_overrides(
        &s.id,
        Some(InferenceOverrides { temperature: Some(0.5), top_p: None, max_tokens: None, context: None, response_format: None }),
    )
    .unwrap();
    let run2 = e.start_run(&s.id, "secondo".into()).await.unwrap();
    wait_finished(&e, &run2).await;

    // 3) RunBody > Session > AgentProfile > InferenceProfile
    let run3 = e
        .start_run_with_overrides(
            &s.id,
            "terzo".into(),
            None,
            None,
            None,
            vec![],
            None,
            None,
            vec![],
            Some(RunOverrides {
                inference_overrides: Some(InferenceOverrides {
                    temperature: Some(0.1),
                    top_p: Some(0.5),
                    max_tokens: None,
                    context: None,
                    response_format: None,
                }),
                system_prompt: None,
            }),
        )
        .await
        .unwrap();
    wait_finished(&e, &run3).await;

    let reqs = backend.requests.lock().unwrap();
    assert_eq!(reqs.len(), 3);
    assert_eq!(reqs[0].temperature, Some(0.3));
    assert_eq!(reqs[0].top_p, Some(0.95));
    assert_eq!(reqs[0].max_tokens, Some(2048));

    assert_eq!(reqs[1].temperature, Some(0.5));
    assert_eq!(reqs[1].top_p, Some(0.95));
    assert_eq!(reqs[1].max_tokens, Some(2048));

    assert_eq!(reqs[2].temperature, Some(0.1));
    assert_eq!(reqs[2].top_p, Some(0.5));
    assert_eq!(reqs[2].max_tokens, Some(2048));
}
