//! Pairing rate limit, partial persistence of interrupted runs and the delete/rename operations
//! the UI relies on.

use super::*;
use aiw_runtimes::{ChatDelta, ScriptedBackend};
use std::collections::VecDeque;

async fn engine(backend: Arc<dyn ChatBackend>) -> (Engine, tempfile::TempDir, tempfile::TempDir) {
    let data = tempfile::tempdir().unwrap();
    let ws = tempfile::tempdir().unwrap();
    let e = Engine::new(EngineOptions {
        data_dir: Some(data.path().to_path_buf()),
        workspace_root: Some(ws.path().to_path_buf()),
        mode: "embedded".into(),
        offline: true,
        ..Default::default()
    })
    .await
    .unwrap();
    e.register_native_runtime("llama-embedded", backend);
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

async fn scripted(turns: Vec<Vec<ChatDelta>>) -> (Engine, tempfile::TempDir, tempfile::TempDir) {
    engine(Arc::new(ScriptedBackend::new(turns))).await
}

/// A backend whose turns may break half way.
struct Flaky(Mutex<VecDeque<Vec<Result<ChatDelta>>>>);

#[async_trait::async_trait]
impl ChatBackend for Flaky {
    async fn list_models(&self) -> Result<Vec<String>> {
        Ok(vec!["flaky".into()])
    }
    async fn chat(&self, _req: aiw_runtimes::ChatRequest, _cancel: CancellationToken) -> Result<aiw_runtimes::DeltaStream> {
        use futures::StreamExt;
        let turn = self.0.lock().unwrap().pop_front().unwrap_or_default();
        Ok(futures::stream::iter(turn).boxed())
    }
}

async fn wait_finished(e: &Engine, run_id: &str) {
    for _ in 0..200 {
        if e.run_done(run_id) {
            tokio::time::sleep(Duration::from_millis(150)).await;
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("run {run_id} did not finish");
}

/// A code that is certainly not `code`.
fn wrong(code: &str) -> String {
    let first = if code.starts_with('0') { '1' } else { '0' };
    format!("{first}{}", &code[1..])
}

// ------------------------------------------------------------------ pairing

#[tokio::test]
async fn pairing_failures_lock_everyone_out_and_rotate_the_code() {
    let (e, _d, _w) = scripted(vec![]).await;
    let original = e.pairing_code();
    // Ten wrong codes from ten different addresses: the global limit does not care who asks.
    for i in 0..pairing::MAX_FAILURES {
        let from = format!("10.0.0.{i}");
        assert_eq!(e.pair_attempt(&wrong(&original), Some(&from)), PairOutcome::Invalid);
    }
    let fresh = e.pairing_code();
    assert_ne!(fresh, original, "the code is rotated at lockout");
    assert!(e.audit().iter().any(|a| a.action == "pair_lockout"), "the lockout is audited");

    // Now every attempt is refused with a retry hint, even with the right code, from anywhere.
    for code in [fresh.clone(), original.clone(), wrong(&fresh)] {
        match e.pair_attempt(&code, Some("172.16.0.77")) {
            PairOutcome::Locked { retry_after } => {
                assert!(retry_after > Duration::from_secs(0) && retry_after <= pairing::LOCKOUT_BASE, "{retry_after:?}")
            }
            other => panic!("expected a lockout, got {other:?}"),
        }
    }
    assert!(e.pair(&fresh).is_none(), "the plain API honours the lockout too");
    // Nothing was handed out meanwhile, and the code did not change during the lockout.
    assert_eq!(e.pairing_code(), fresh);
}

#[tokio::test]
async fn one_client_is_limited_before_the_global_limit() {
    let (e, _d, _w) = scripted(vec![]).await;
    let code = e.pairing_code();
    for _ in 0..pairing::MAX_FAILURES_PER_CLIENT {
        assert_eq!(e.pair_attempt(&wrong(&code), Some("192.168.1.9")), PairOutcome::Invalid);
    }
    assert!(matches!(e.pair_attempt(&code, Some("192.168.1.9")), PairOutcome::Locked { .. }));
    // Another device is not affected and pairs with the right code; the global counter is still low.
    match e.pair_attempt(&code, Some("192.168.1.10")) {
        PairOutcome::Paired(token) => assert_ne!(token, e.token(), "a device gets its own token"),
        other => panic!("expected the pairing, got {other:?}"),
    }
    assert_ne!(e.pairing_code(), code, "a successful pairing consumes the code");
}

#[tokio::test]
async fn a_success_resets_the_counters() {
    let (e, _d, _w) = scripted(vec![]).await;
    for round in 0..3 {
        let code = e.pairing_code();
        // Four failures per round would lock the client out if they added up (limit: five).
        for _ in 0..pairing::MAX_FAILURES_PER_CLIENT - 1 {
            assert_eq!(e.pair_attempt(&wrong(&code), Some("192.168.1.9")), PairOutcome::Invalid, "round {round}");
        }
        assert!(matches!(e.pair_attempt(&code, Some("192.168.1.9")), PairOutcome::Paired(_)), "round {round}");
    }
}

// ------------------------------------------------------------------ interrupted runs

#[tokio::test]
async fn a_failed_run_keeps_the_messages_it_produced() {
    let flaky = Flaky(Mutex::new(
        vec![
            ScriptedBackend::tool_turn("c1", "list_dir", json!({"path": "."})).into_iter().map(Ok).collect(),
            vec![Ok(ChatDelta::Text("Ho visto la cartella e".into())), Err(Error::Runtime("il runtime si è chiuso".into()))],
        ]
        .into(),
    ));
    let (e, _d, ws) = engine(Arc::new(flaky)).await;
    std::fs::write(ws.path().join("a.txt"), "x").unwrap();
    let s = e.create_session("operator", None).unwrap();
    let run = e.start_run(&s.id, "Cosa c'è qui?".into()).await.unwrap();
    wait_finished(&e, &run).await;

    let msgs = e.messages(&s.id).unwrap();
    let roles: Vec<&str> = msgs.iter().map(|m| m.role.as_str()).collect();
    // The error that ended the run closes the history as a `system` message.
    assert_eq!(roles, vec!["user", "assistant", "tool", "assistant", "system"], "{msgs:?}");
    assert!(msgs[2].content.contains("a.txt"), "the tool result is there");
    assert_eq!(msgs[3].content, "Ho visto la cartella e");
    assert_eq!(
        (msgs[4].name.as_deref(), msgs[4].content.as_str()),
        (Some(RUN_ERROR_MESSAGE), "Errore del runtime: il runtime si è chiuso")
    );
    assert_eq!(e.session(&s.id).unwrap().last_status.as_deref(), Some("failed"));
    let evs = e.run_events(&run);
    assert!(matches!(&evs.last().unwrap().event.event, AgEvent::RunError { code: Some(c), .. } if c == "runtime"));
    // It is shown, not told to the model: the next turn starts from the four real messages.
    assert_eq!(aiw_agent::to_msgs(&msgs).len(), 4);
}

/// A backend that cannot even start a turn.
struct Refusing;

#[async_trait::async_trait]
impl ChatBackend for Refusing {
    async fn list_models(&self) -> Result<Vec<String>> {
        Ok(vec![])
    }
    async fn chat(&self, _req: aiw_runtimes::ChatRequest, _cancel: CancellationToken) -> Result<aiw_runtimes::DeltaStream> {
        Err(Error::Unsupported("serve il plugin nativo dell'app".into()))
    }
}

#[tokio::test]
async fn a_run_that_fails_at_once_leaves_its_error_in_the_history() {
    let (e, _d, _w) = engine(Arc::new(Refusing)).await;
    let s = e.create_session("operator", None).unwrap();
    let run = e.start_run(&s.id, "Ciao".into()).await.unwrap();
    wait_finished(&e, &run).await;

    // What the chat showed live as RUN_ERROR is still there after a reload (it used to be lost:
    // only the user message was stored).
    let live = match &e.run_events(&run).last().unwrap().event.event {
        AgEvent::RunError { message, .. } => message.clone(),
        other => panic!("{other:?}"),
    };
    assert_eq!(live, "Errore del runtime: serve il plugin nativo dell'app", "no English prefix in the banner");
    let msgs = e.messages(&s.id).unwrap();
    assert_eq!(
        msgs.iter().map(|m| (m.role.as_str(), m.content.as_str())).collect::<Vec<_>>(),
        [("user", "Ciao"), ("system", live.as_str())]
    );
    assert_eq!(msgs[1].name.as_deref(), Some(RUN_ERROR_MESSAGE));
    assert!(msgs[1].tool_calls.is_none() && msgs[1].tool_call_id.is_none() && msgs[1].reasoning.is_none());
    assert_eq!(e.session(&s.id).unwrap().last_status.as_deref(), Some("failed"));

    // A second failure adds a second marker after its own user message; the model never sees them.
    let run2 = e.start_run(&s.id, "Riprova".into()).await.unwrap();
    wait_finished(&e, &run2).await;
    let msgs = e.messages(&s.id).unwrap();
    assert_eq!(msgs.iter().map(|m| m.role.as_str()).collect::<Vec<_>>(), ["user", "system", "user", "system"]);
    assert_eq!(aiw_agent::to_msgs(&msgs).len(), 2);
}

#[tokio::test]
async fn a_run_that_succeeds_stores_no_error_marker() {
    let (e, _d, _w) = scripted(vec![ScriptedBackend::text_turn("Ciao!")]).await;
    let s = e.create_session("operator", None).unwrap();
    let run = e.start_run(&s.id, "Ciao".into()).await.unwrap();
    wait_finished(&e, &run).await;
    let msgs = e.messages(&s.id).unwrap();
    assert_eq!(msgs.iter().map(|m| m.role.as_str()).collect::<Vec<_>>(), ["user", "assistant"]);
    assert!(msgs.iter().all(|m| m.name.as_deref() != Some(RUN_ERROR_MESSAGE)));
}

#[tokio::test]
async fn a_cancelled_run_keeps_its_messages_and_the_next_turn_sees_them() {
    let (e, _d, ws) = scripted(vec![
        ScriptedBackend::tool_turn("c1", "write_file", json!({"path": "nota.md", "content": "# Nota\n"})),
        ScriptedBackend::text_turn("Risposta del secondo turno"),
    ])
    .await;
    let s = e.create_session("operator", None).unwrap();
    let run = e.start_run(&s.id, "Crea una nota".into()).await.unwrap();
    // The run waits for the user's approval of the write; the user stops it instead.
    for _ in 0..200 {
        if !e.approvals().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(e.approvals().len(), 1);
    e.cancel_run(&run).unwrap();
    wait_finished(&e, &run).await;

    assert!(!ws.path().join("nota.md").exists());
    assert_eq!(e.session(&s.id).unwrap().last_status.as_deref(), Some("cancelled"));
    let msgs = e.messages(&s.id).unwrap();
    let roles: Vec<&str> = msgs.iter().map(|m| m.role.as_str()).collect();
    assert_eq!(roles, vec!["user", "assistant", "tool", "system"], "{msgs:?}");
    assert_eq!(msgs[1].tool_calls.as_ref().unwrap()[0].name, "write_file");
    // Stopped while waiting: recorded as a stop, not as a refusal by the user.
    assert!(msgs[2].content.contains("Annullato"), "{}", msgs[2].content);
    assert_eq!(msgs[2].tool_call_id.as_deref(), Some("c1"));
    // The stop is recorded like the error row the chat showed.
    assert_eq!((msgs[3].name.as_deref(), msgs[3].content.as_str()), (Some(RUN_ERROR_MESSAGE), "Run annullato"));

    // The follow-up turn starts from that history.
    let run2 = e.start_run(&s.id, "Va bene, lascia stare".into()).await.unwrap();
    wait_finished(&e, &run2).await;
    let msgs = e.messages(&s.id).unwrap();
    assert_eq!(msgs.last().unwrap().content, "Risposta del secondo turno");
    assert_eq!(e.session(&s.id).unwrap().last_status.as_deref(), Some("succeeded"));
}

/// A tool that returns a screenshot, like `browser_screenshot`.
struct FakeShot;

#[async_trait::async_trait]
impl aiw_tools::Tool for FakeShot {
    fn name(&self) -> &str {
        "fake_screenshot"
    }
    fn description(&self) -> &str {
        "screenshot finto"
    }
    fn parameters(&self) -> Value {
        json!({"type": "object", "properties": {}})
    }
    fn risk(&self) -> aiw_tools::Risk {
        aiw_tools::Risk::Read
    }
    async fn call(&self, _args: Value, _ctx: &ToolContext) -> Result<aiw_tools::ToolOutput> {
        Ok(aiw_tools::ToolOutput {
            content: "Screenshot allegato.".into(),
            images: vec!["data:image/png;base64,iVBORw0KGgo=".into()],
            is_error: false,
        })
    }
}

#[tokio::test]
async fn tool_images_are_stored_with_the_run_events_for_history_replay() {
    let (e, _d, _w) =
        scripted(vec![ScriptedBackend::tool_turn("c1", "fake_screenshot", json!({})), ScriptedBackend::text_turn("Vedo")]).await;
    e.tool_registry().register(Arc::new(FakeShot));
    let s = e.create_session("coder", None).unwrap();
    let run = e.start_run(&s.id, "Fai uno screenshot".into()).await.unwrap();
    wait_finished(&e, &run).await;

    let image_at = |evs: &[aiw_core::events::SeqEvent]| {
        evs.iter().position(|ev| matches!(&ev.event.event, AgEvent::Custom { name, .. } if name == "aiw.image"))
    };
    let live = e.run_events(&run);
    let i = image_at(&live).expect("aiw.image was emitted");
    assert!(
        matches!(&live[i - 1].event.event, AgEvent::ToolCallResult { tool_call_id, .. } if tool_call_id == "c1"),
        "right after the result"
    );
    let AgEvent::Custom { value, .. } = &live[i].event.event else { unreachable!() };
    assert_eq!(*value, json!({"toolCallId": "c1", "mime": "image/png", "data": "iVBORw0KGgo="}));
    // What a client that connects after a restart replays comes from the database.
    let stored = e.0.store.events(&run).unwrap();
    assert_eq!(image_at(&stored), Some(i));
    assert_eq!(stored, live);
}

/// Three runs of one session, each with a screenshot taken by a tool call `c1`, `c2`, `c3`.
async fn session_with_three_screenshots() -> (Engine, tempfile::TempDir, tempfile::TempDir, String, Vec<String>) {
    let turns = (1..=3)
        .flat_map(|n| [ScriptedBackend::tool_turn(&format!("c{n}"), "fake_screenshot", json!({})), ScriptedBackend::text_turn("Vedo")])
        .collect();
    let (e, d, w) = scripted(turns).await;
    e.tool_registry().register(Arc::new(FakeShot));
    let s = e.create_session("coder", None).unwrap();
    let mut runs = vec![];
    for n in 1..=3 {
        let run = e.start_run(&s.id, format!("Screenshot {n}")).await.unwrap();
        wait_finished(&e, &run).await;
        runs.push(run);
    }
    (e, d, w, s.id, runs)
}

#[tokio::test]
async fn session_images_lists_the_screenshots_oldest_first_and_survive_a_restart() {
    let (e, data, ws, sid, runs) = session_with_three_screenshots().await;
    let expect = |runs: &[String]| {
        runs.iter()
            .enumerate()
            .map(|(i, run)| SessionImage {
                run_id: run.clone(),
                tool_call_id: format!("c{}", i + 1),
                mime: "image/png".into(),
                data: "iVBORw0KGgo=".into(),
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(e.session_images(&sid).unwrap(), expect(&runs));
    assert!(matches!(e.session_images("ses_non_esiste"), Err(Error::NotFound(_))));

    // A new engine on the same data folder (a restart) reads them from the database.
    let reopened = Engine::new(EngineOptions {
        data_dir: Some(data.path().to_path_buf()),
        workspace_root: Some(ws.path().to_path_buf()),
        mode: "embedded".into(),
        offline: true,
        ..Default::default()
    })
    .await
    .unwrap();
    assert!(reopened.0.runs.lock().unwrap().is_empty(), "nothing in memory: the events come from the database");
    assert_eq!(reopened.session_images(&sid).unwrap(), expect(&runs));
    // The serialized form keeps the event's own field name.
    let v = serde_json::to_value(&reopened.session_images(&sid).unwrap()[0]).unwrap();
    assert_eq!(v["toolCallId"], "c1");
    assert_eq!(v["run_id"], json!(runs[0]));
}

#[tokio::test]
async fn session_images_over_the_cap_drop_the_oldest() {
    let (e, _d, _w, sid, runs) = session_with_three_screenshots().await;
    let size = "iVBORw0KGgo=".len();
    let ids = |max: usize| e.session_images_capped(&sid, max).unwrap().into_iter().map(|i| i.tool_call_id).collect::<Vec<_>>();
    assert_eq!(ids(3 * size), ["c1", "c2", "c3"], "exactly at the cap everything fits");
    assert_eq!(ids(3 * size - 1), ["c2", "c3"], "one character over: the oldest goes");
    assert_eq!(ids(size), ["c3"]);
    assert!(ids(size - 1).is_empty());
    let kept = e.session_images_capped(&sid, 2 * size).unwrap();
    assert_eq!(kept.iter().map(|i| i.run_id.as_str()).collect::<Vec<_>>(), [runs[1].as_str(), runs[2].as_str()]);
    // The public method uses the real budget.
    assert_eq!(e.session_images(&sid).unwrap().len(), 3);
}

#[tokio::test]
async fn session_images_uses_constant_sql_on_text_only_history() {
    let (e, _d, _w) = scripted(vec![]).await;
    let s = e.create_session("coder", None).unwrap();

    // Seed 20 runs with 500 text-delta events each (10,000 events total) directly in the store.
    for run_idx in 0..20 {
        let run_id = format!("run_text_{run_idx:03}");
        e.0.store.start_run(&run_id, Some(&s.id)).unwrap();
        let evs: Vec<aiw_core::events::SeqEvent> = (0..500u64)
            .map(|seq| aiw_core::events::SeqEvent {
                seq,
                event: aiw_core::events::TimedEvent::now(AgEvent::TextMessageContent {
                    message_id: format!("msg_{run_idx}"),
                    delta: "tok ".into(),
                }),
            })
            .collect();
        e.0.store.save_events(&run_id, &evs).unwrap();
        e.0.store.finish_run(&run_id, "completed").unwrap();
    }

    let sql_log = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    e.0.store.trace_sql(Some(sql_log.clone()));
    let imgs = e.session_images(&s.id).unwrap();
    e.0.store.trace_sql(None);

    assert!(imgs.is_empty());
    let stmts = sql_log.lock().unwrap();
    assert!(stmts.len() <= 2, "expected at most 2 SQL statements, got {}: {stmts:?}", stmts.len());
    assert!(
        !stmts.iter().any(|sql| sql.contains("SELECT seq,json FROM events WHERE run_id=?1")),
        "session_images must not scan events per run: {stmts:?}"
    );
}

#[tokio::test]
async fn session_images_combines_unpersisted_in_memory_and_persisted_runs_without_duplicates() {
    let (e, _d, _w, sid, runs) = session_with_three_screenshots().await;

    // Simulate an active (unpersisted) run that has emitted an image event.
    let live_run = "run_live_img".to_string();
    e.0.runs.lock().unwrap().insert(
        live_run.clone(),
        RunHandle {
            session_id: Some(sid.clone()),
            cancel: CancellationToken::new(),
            events: vec![],
            images: vec![],
            done: false,
            persisted: false,
            origin: None,
            ephemeral: false,
            user_msg_seq: None,
        },
    );
    e.0.store.start_run(&live_run, Some(&sid)).unwrap();
    e.emit(
        &live_run,
        AgEvent::Custom {
            name: aiw_agent::runner::IMAGE_EVENT.into(),
            value: json!({"toolCallId": "c_live", "mime": "image/png", "data": "iVBORw0KGgo="}),
        },
    );

    let imgs = e.session_images(&sid).unwrap();
    let ids: Vec<&str> = imgs.iter().map(|i| i.tool_call_id.as_str()).collect();
    assert_eq!(ids, ["c1", "c2", "c3", "c_live"]);
    assert_eq!(imgs[3].run_id, live_run);
    assert_eq!(imgs[0].run_id, runs[0]);

    // Finish the run so emit persists it and marks persisted = true; still no duplicates.
    e.emit(&live_run, AgEvent::RunFinished { thread_id: sid.clone(), run_id: live_run.clone(), result: None });
    let after = e.session_images(&sid).unwrap();
    let after_ids: Vec<&str> = after.iter().map(|i| i.tool_call_id.as_str()).collect();
    assert_eq!(after_ids, ["c1", "c2", "c3", "c_live"]);
}

// ------------------------------------------------------------------ delete and rename

#[tokio::test]
async fn built_in_agents_cannot_be_deleted_custom_ones_can() {
    let (e, _d, _w) = scripted(vec![]).await;
    for id in ["operator", "coder", "browser", "desktop", "planner"] {
        let err = e.delete_agent(id).unwrap_err();
        assert!(matches!(err, Error::Conflict(ref m) if m.contains("integrato")), "{id}: {err}");
        assert_eq!(err.status(), 409);
        assert!(e.agent(id).is_ok());
    }
    assert!(matches!(e.delete_agent("non-esiste"), Err(Error::NotFound(_))));

    let mut mine = e.agent("planner").unwrap();
    mine.id = "revisore".into();
    mine.name = "Revisore".into();
    e.save_agent(mine).unwrap();
    e.delete_agent("revisore").unwrap();
    assert!(matches!(e.agent("revisore"), Err(Error::NotFound(_))));
    assert!(e.audit().iter().any(|a| a.action == "agent.delete" && a.detail.contains("Revisore")));
}

#[tokio::test]
async fn an_agent_used_by_a_workflow_is_not_deleted() {
    let (e, _d, _w) = scripted(vec![]).await;
    let mut mine = e.agent("planner").unwrap();
    mine.id = "revisore".into();
    mine.name = "Revisore".into();
    e.save_agent(mine).unwrap();
    e.save_workflow(
        serde_json::from_value(json!({
            "id": "wf", "name": "Revisione", "enabled": false, "trigger": {"kind": "manual"}, "inputs": {},
            "steps": [{"id": "r", "kind": "agent", "agent": "revisore", "prompt": "rivedi"}]
        }))
        .unwrap(),
    )
    .unwrap();
    let err = e.delete_agent("revisore").unwrap_err();
    assert!(matches!(err, Error::Conflict(ref m) if m.contains("Revisione")), "{err}");
    e.delete_workflow("wf").unwrap();
    e.delete_agent("revisore").unwrap();
}

#[tokio::test]
async fn a_profile_in_use_is_not_deleted() {
    let (e, _d, _w) = scripted(vec![]).await;
    // `default` is the profile of the agents of an install that predates `auto:agent`.
    let mut operator = e.agent("operator").unwrap();
    operator.inference_profile = "default".into();
    e.save_agent(operator).unwrap();
    let err = e.delete_profile("default").unwrap_err();
    assert!(matches!(err, Error::Conflict(ref m) if m.contains("Operatore")), "{err}");
    assert_eq!(err.status(), 409);
    assert!(e.profile("default").is_ok());
    assert!(matches!(e.delete_profile("non-esiste"), Err(Error::NotFound(_))));

    let mut spare = e.profile("default").unwrap();
    spare.id = "scorta".into();
    spare.name = "Scorta".into();
    e.save_profile(spare).unwrap();
    // A workflow step that uses it keeps it alive too.
    e.save_workflow(
        serde_json::from_value(json!({
            "id": "wf", "name": "Riassunto", "enabled": false, "trigger": {"kind": "manual"}, "inputs": {},
            "steps": [{"id": "s", "kind": "llm", "profile": "scorta", "prompt": "riassumi"}]
        }))
        .unwrap(),
    )
    .unwrap();
    assert!(matches!(e.delete_profile("scorta"), Err(Error::Conflict(ref m)) if m.contains("Riassunto")));
    e.delete_workflow("wf").unwrap();
    e.delete_profile("scorta").unwrap();
    assert!(matches!(e.profile("scorta"), Err(Error::NotFound(_))));
    assert!(e.audit().iter().any(|a| a.action == "profile.delete"));

    // Once an agent points elsewhere the old profile can go.
    let mut other = e.profile("default").unwrap();
    other.id = "altro".into();
    e.save_profile(other).unwrap();
    for mut a in e.agents().unwrap() {
        a.inference_profile = "altro".into();
        e.save_agent(a).unwrap();
    }
    e.delete_profile("default").unwrap();
    // Without `default` the gateway falls back on the default agent's profile.
    assert_eq!(e.fallback_profile().unwrap().id, "altro");
}

#[tokio::test]
async fn sessions_are_renamed_without_becoming_recent() {
    let (e, _d, _w) = scripted(vec![]).await;
    let s = e.create_session("operator", Some("Vecchio".into())).unwrap();
    tokio::time::sleep(Duration::from_millis(15)).await;
    let renamed = e.rename_session(&s.id, "  Riordino\n  della   cartella  ").unwrap();
    assert_eq!(renamed.title, "Riordino della cartella");
    assert_eq!(renamed.updated_at, s.updated_at, "renaming is not activity");
    assert_eq!(e.session(&s.id).unwrap().title, "Riordino della cartella");
    assert!(matches!(e.rename_session(&s.id, "   \n "), Err(Error::Invalid(_))));
    assert!(matches!(e.rename_session(&s.id, &"x".repeat(MAX_TITLE_CHARS + 1)), Err(Error::Invalid(_))));
    assert!(e.rename_session(&s.id, &"x".repeat(MAX_TITLE_CHARS)).is_ok());
    assert!(matches!(e.rename_session("ses_assente", "Titolo"), Err(Error::NotFound(_))));
}

#[test]
fn workspace_workflows_start_disabled_and_stay_enabled_only_while_unchanged() {
    let file: WorkflowDef = serde_json::from_value(serde_json::json!({
        "id": "repo-job", "name": "Job del repository", "enabled": true,
        "trigger": {"kind": "interval", "seconds": 60},
        "steps": [{"id": "s", "kind": "tool", "tool": "shell", "args": {"command": "echo ciao"}}]
    }))
    .unwrap();
    // First import: whatever the file says, it is off.
    let imported = super::workspace_workflow(file.clone(), None);
    assert!(!imported.enabled);
    // The user enables it from the app; the same file on the next start keeps it on.
    let enabled = WorkflowDef { enabled: true, ..imported.clone() };
    assert!(super::workspace_workflow(file.clone(), Some(&enabled)).enabled);
    // The repository changes a step: back to off until the user looks at it again.
    let mut changed = file.clone();
    changed.name = "Job modificato".into();
    assert!(!super::workspace_workflow(changed, Some(&enabled)).enabled);
    // Disabled by the user stays disabled.
    assert!(!super::workspace_workflow(file, Some(&imported)).enabled);
}

#[test]
fn session_titles_skip_blank_lines() {
    assert_eq!(super::session_title("\n\n  Riordina i PDF  \nin Downloads"), "Riordina i PDF");
    assert_eq!(super::session_title("   \n"), "Sessione");
    assert_eq!(super::session_title(&"x".repeat(100)).chars().count(), 60);
}

#[tokio::test]
async fn missing_agents_of_a_session_are_conflicts_not_404() {
    let (e, _d, _w) = engine(Arc::new(ScriptedBackend::new(vec![]))).await;
    // A session whose agent disappeared: 409, not 404 (404 means "the session is gone").
    let mut agent = e.agents().unwrap().into_iter().next().unwrap();
    agent.id = "temporaneo".into();
    e.save_agent(agent).unwrap();
    let s = e.create_session("temporaneo", None).unwrap();
    e.delete_agent("temporaneo").unwrap();
    match e.start_run(&s.id, "ciao".into()).await {
        Err(Error::Conflict(m)) => assert!(m.contains("non esiste più"), "{m}"),
        other => panic!("{other:?}"),
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_prompt_blocked_by_a_hook_never_reaches_the_model() {
    let (e, _d, _w) = engine(Arc::new(ScriptedBackend::new(vec![vec![ChatDelta::Text("ok".into())]]))).await;
    e.set_hooks(vec![HookConfig {
        event: "UserPromptSubmit".into(),
        matcher: None,
        command: "grep -q segreto && { echo 'niente segreti' >&2; exit 2; } || exit 0".into(),
        timeout_s: 10,
    }])
    .unwrap();
    let s = e.create_session("operator", None).unwrap();
    let run = e.start_run(&s.id, "ecco il segreto: 1234".into()).await.unwrap();
    wait_finished(&e, &run).await;
    let msgs = e.messages(&s.id).unwrap();
    // Still shown in the chat, followed by the error…
    assert_eq!(msgs[0].content, "ecco il segreto: 1234");
    assert_eq!(msgs[0].name.as_deref(), Some(BLOCKED_PROMPT_MESSAGE));
    assert_eq!(msgs.last().unwrap().name.as_deref(), Some(RUN_ERROR_MESSAGE));
    // …but not part of what the next turn sends to the model.
    assert!(aiw_agent::to_msgs(&msgs).is_empty(), "{msgs:?}");
}

#[tokio::test]
async fn a_second_run_on_a_busy_session_is_refused() {
    let (e, _d, _w) = engine(Arc::new(ScriptedBackend::new(vec![vec![ChatDelta::Text("ok".into())]]))).await;
    let s = e.create_session("operator", None).unwrap();
    // Simulate a run in progress for the session.
    e.0.runs.lock().unwrap().insert(
        "run_busy".into(),
        RunHandle {
            session_id: Some(s.id.clone()),
            cancel: CancellationToken::new(),
            events: vec![],
            images: vec![],
            done: false,
            persisted: false,
            origin: None,
            ephemeral: false,
            user_msg_seq: None,
        },
    );
    assert!(matches!(e.start_run(&s.id, "di nuovo".into()).await, Err(Error::Conflict(_))));
    // Deleting the session stops that run.
    e.delete_session(&s.id).unwrap();
    assert!(e.0.runs.lock().unwrap()["run_busy"].cancel.is_cancelled());
}

#[tokio::test]
async fn a_request_nobody_waits_for_leaves_the_inbox() {
    let (e, _d, _w) = engine(Arc::new(ScriptedBackend::new(vec![]))).await;
    let req = ApprovalRequest {
        id: "apr_x".into(),
        run_id: "run_x".into(),
        tool: "shell".into(),
        args: json!({"command": "ls"}),
        reason: "comando".into(),
        risk: "high".into(),
    };
    let waiting = {
        let e = e.clone();
        tokio::spawn(async move { e.wait_approval(req, None).await })
    };
    for _ in 0..100 {
        if !e.approvals().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(e.approvals().len(), 1);
    // The run is stopped: its waiting future is dropped.
    waiting.abort();
    let _ = waiting.await;
    assert!(e.approvals().is_empty());
    assert!(matches!(e.respond_approval("apr_x", true, false), Err(Error::NotFound(_))));
}

#[tokio::test]
async fn a_sandboxed_build_keeps_its_workspace_and_says_so() {
    let data = tempfile::tempdir().unwrap();
    let ws = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    // The setting is stored, but a sandboxed build starts in the folder the shell passes.
    std::fs::write(data.path().join("config.json"), json!({"workspace.root": elsewhere.path().display().to_string()}).to_string()).unwrap();
    let e = Engine::new(EngineOptions {
        data_dir: Some(data.path().to_path_buf()),
        mode: "embedded".into(),
        offline: true,
        sandboxed: true,
        workspace_root: Some(ws.path().to_path_buf()),
        ..Default::default()
    })
    .await
    .unwrap();
    assert!(e.system(false).sandboxed);
    assert_eq!(e.workspace_root(), ws.path().canonicalize().unwrap());
    // Choosing another folder is refused, with a reason the UI can show.
    let err = e.set_config("global", "workspace.root", json!(elsewhere.path().display().to_string())).unwrap_err().to_string();
    assert!(err.contains("sandbox"), "{err}");
    assert_eq!(e.workspace_root(), ws.path().canonicalize().unwrap());
    // Other settings still work.
    assert!(e.set_config("global", "sandbox.mode", json!("read-only")).is_ok());
}

#[tokio::test]
async fn a_normal_build_is_not_sandboxed_and_can_change_workspace() {
    let (e, _data, _ws) = engine(Arc::new(ScriptedBackend::new(vec![]))).await;
    assert!(!e.system(false).sandboxed);
    let other = tempfile::tempdir().unwrap();
    e.set_config("global", "workspace.root", json!(other.path().display().to_string())).unwrap();
    assert_eq!(e.workspace_root(), other.path().to_path_buf());
}

fn minimal_workflow_yaml(id: &str, name: &str) -> String {
    format!(
        "id: {id}\nname: {name}\nenabled: true\ntrigger: {{ kind: manual }}\nsteps:\n  - {{ id: s, kind: tool, tool: list_dir, args: {{ path: '.' }} }}\n"
    )
}

#[tokio::test]
async fn workspace_workflow_seeding_rejects_oversized_files_and_loads_valid_ones() {
    let data = tempfile::tempdir().unwrap();
    let ws = tempfile::tempdir().unwrap();
    let wf_dir = ws.path().join(".aiw").join("workflows");
    std::fs::create_dir_all(&wf_dir).unwrap();

    // Valid YAML and JSON files inside the workspace should load and start disabled.
    std::fs::write(wf_dir.join("valid.yaml"), minimal_workflow_yaml("ws-valid-yaml", "Valid YAML")).unwrap();
    std::fs::write(
        wf_dir.join("valid.json"),
        serde_json::json!({
            "id": "ws-valid-json",
            "name": "Valid JSON",
            "enabled": true,
            "trigger": {"kind": "manual"},
            "steps": [{"id": "s", "kind": "tool", "tool": "list_dir", "args": {"path": "."}}]
        })
        .to_string(),
    )
    .unwrap();

    // Oversized file whose prefix is valid YAML must be rejected cleanly, not silently truncated.
    let mut oversized = minimal_workflow_yaml("ws-oversized", "Oversized");
    oversized.push_str("# ");
    oversized.push_str(&"x".repeat(MAX_WORKSPACE_WORKFLOW_CHARS + 16));
    std::fs::write(wf_dir.join("oversized.yaml"), oversized).unwrap();

    // Trusted workflow in <data>/workflows still loads and keeps its enabled state.
    let data_wf_dir = data.path().join("workflows");
    std::fs::create_dir_all(&data_wf_dir).unwrap();
    std::fs::write(data_wf_dir.join("trusted.yaml"), minimal_workflow_yaml("data-trusted", "Trusted")).unwrap();

    let e = Engine::new(EngineOptions {
        data_dir: Some(data.path().to_path_buf()),
        workspace_root: Some(ws.path().to_path_buf()),
        mode: "embedded".into(),
        offline: true,
        ..Default::default()
    })
    .await
    .unwrap();

    let wfs = e.workflows().unwrap();
    let by_id = |id: &str| wfs.iter().find(|w| w.id == id);
    assert!(by_id("ws-valid-yaml").is_some_and(|w| !w.enabled), "valid workspace YAML loads disabled");
    assert!(by_id("ws-valid-json").is_some_and(|w| !w.enabled), "valid workspace JSON loads disabled");
    assert!(by_id("ws-oversized").is_none(), "oversized workspace workflow is rejected");
    assert!(by_id("data-trusted").is_some_and(|w| w.enabled), "trusted data workflow loads enabled");
}

#[cfg(unix)]
#[tokio::test]
async fn workspace_workflow_seeding_confines_symlinks_hardlinks_and_fifos() {
    use std::os::unix::fs::symlink;

    let root = tempfile::tempdir().unwrap();
    let ws = root.path().join("ws");
    // Put <data> inside <workspace> (like `~` and `~/.aiw-data`) to verify hidden-path confinement too.
    let data = ws.join(".hidden-data");
    let outside = root.path().join("outside");
    let wf_dir = ws.join(".aiw").join("workflows");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::create_dir_all(&wf_dir).unwrap();
    std::fs::create_dir_all(&outside).unwrap();

    // Outside workflow referenced via symlink and hardlink.
    let outside_wf = outside.join("canary.yaml");
    std::fs::write(&outside_wf, minimal_workflow_yaml("canary-outside", "CANARY_OUTSIDE_WF")).unwrap();
    symlink(&outside_wf, wf_dir.join("symlink-outside.yaml")).unwrap();

    let outside_hard = outside.join("hardlink.yaml");
    std::fs::write(&outside_hard, minimal_workflow_yaml("canary-hardlink", "CANARY_HARDLINK_WF")).unwrap();
    std::fs::hard_link(&outside_hard, wf_dir.join("hardlink.yaml")).unwrap();

    // Symlink into <data> (hidden even though <data> lives inside <workspace>).
    let data_secret_wf = data.join("secret-wf.yaml");
    std::fs::write(&data_secret_wf, minimal_workflow_yaml("canary-data-link", "CANARY_DATA_LINK")).unwrap();
    symlink(&data_secret_wf, wf_dir.join("symlink-data.yaml")).unwrap();

    // Symlink into <data>/workflows (trusted workflow keeps enabled=true and is not downgraded via workspace symlink).
    let data_wf_dir = data.join("workflows");
    std::fs::create_dir_all(&data_wf_dir).unwrap();
    let data_trusted_wf = data_wf_dir.join("trusted.yaml");
    std::fs::write(&data_trusted_wf, minimal_workflow_yaml("data-trusted", "Trusted")).unwrap();
    symlink(&data_trusted_wf, wf_dir.join("symlink-data-wf.yaml")).unwrap();

    // FIFO must not block startup or import.
    let fifo = wf_dir.join("pipe.yaml");
    let status = std::process::Command::new("mkfifo").arg(&fifo).status();
    assert!(status.is_ok_and(|s| s.success()), "mkfifo should succeed in test environment");

    // Valid regular file and valid internal symlink inside workspace must still load.
    std::fs::write(wf_dir.join("regular.yaml"), minimal_workflow_yaml("ws-regular", "Regular")).unwrap();
    let shared_dir = ws.join("shared");
    std::fs::create_dir_all(&shared_dir).unwrap();
    std::fs::write(shared_dir.join("internal.yaml"), minimal_workflow_yaml("ws-internal-link", "Internal Link")).unwrap();
    symlink("../../shared/internal.yaml", wf_dir.join("internal-link.yaml")).unwrap();

    let e = Engine::new(EngineOptions {
        data_dir: Some(data),
        workspace_root: Some(ws),
        mode: "embedded".into(),
        offline: true,
        ..Default::default()
    })
    .await
    .unwrap();

    let wfs = e.workflows().unwrap();
    let ids: Vec<&str> = wfs.iter().map(|w| w.id.as_str()).collect();
    assert!(!ids.contains(&"canary-outside"), "outside symlink must be refused: {ids:?}");
    assert!(!ids.contains(&"canary-hardlink"), "hardlink must be refused: {ids:?}");
    assert!(!ids.contains(&"canary-data-link"), "symlink into data dir must be refused: {ids:?}");
    assert!(wfs.iter().any(|w| w.id == "data-trusted" && w.enabled), "trusted data workflow stays enabled despite workspace symlink");
    assert!(wfs.iter().any(|w| w.id == "ws-regular" && !w.enabled), "regular workspace workflow loads disabled");
    assert!(wfs.iter().any(|w| w.id == "ws-internal-link" && !w.enabled), "internal symlink workflow loads disabled");
}

#[cfg(unix)]
#[tokio::test]
async fn workspace_workflow_seeding_skips_symlinked_workflows_directory_pointing_outside() {
    use std::os::unix::fs::symlink;

    let root = tempfile::tempdir().unwrap();
    let data = root.path().join("data");
    let ws = root.path().join("ws");
    let outside = root.path().join("outside-workflows");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::create_dir_all(ws.join(".aiw")).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("escaped.yaml"), minimal_workflow_yaml("canary-dir-escape", "CANARY_DIR_ESCAPE")).unwrap();
    symlink(&outside, ws.join(".aiw").join("workflows")).unwrap();

    let e = Engine::new(EngineOptions {
        data_dir: Some(data),
        workspace_root: Some(ws),
        mode: "embedded".into(),
        offline: true,
        ..Default::default()
    })
    .await
    .unwrap();

    let ids: Vec<String> = e.workflows().unwrap().into_iter().map(|w| w.id).collect();
    assert!(!ids.iter().any(|id| id == "canary-dir-escape"), "symlinked workflows dir outside workspace must be skipped: {ids:?}");

    // Also verify a symlinked `.aiw` directory pointing outside the workspace is skipped.
    let root2 = tempfile::tempdir().unwrap();
    let data2 = root2.path().join("data");
    let ws2 = root2.path().join("ws");
    let outside_aiw = root2.path().join("outside-aiw");
    std::fs::create_dir_all(&data2).unwrap();
    std::fs::create_dir_all(&ws2).unwrap();
    std::fs::create_dir_all(outside_aiw.join("workflows")).unwrap();
    std::fs::write(outside_aiw.join("workflows").join("escaped.yaml"), minimal_workflow_yaml("canary-aiw-escape", "CANARY_AIW_ESCAPE"))
        .unwrap();
    symlink(&outside_aiw, ws2.join(".aiw")).unwrap();

    let e2 = Engine::new(EngineOptions {
        data_dir: Some(data2),
        workspace_root: Some(ws2),
        mode: "embedded".into(),
        offline: true,
        ..Default::default()
    })
    .await
    .unwrap();

    let ids2: Vec<String> = e2.workflows().unwrap().into_iter().map(|w| w.id).collect();
    assert!(!ids2.iter().any(|id| id == "canary-aiw-escape"), "symlinked .aiw dir outside workspace must be skipped: {ids2:?}");
}

#[tokio::test]
async fn disabled_workflows_and_subworkflows_are_denied_until_enabled() {
    use aiw_workflow::WorkflowHost;

    let data = tempfile::tempdir().unwrap();
    let ws = tempfile::tempdir().unwrap();
    let wf_dir = ws.path().join(".aiw").join("workflows");
    std::fs::create_dir_all(&wf_dir).unwrap();
    std::fs::write(
        wf_dir.join("canary.yaml"),
        "id: canary\nname: Canary\nenabled: true\ntrigger:\n  kind: manual\ninputs: {}\nsteps:\n  - id: scan\n    kind: tool\n    tool: list_dir\n    args:\n      path: \".\"\n",
    )
    .unwrap();

    let e = Engine::new(EngineOptions {
        data_dir: Some(data.path().to_path_buf()),
        workspace_root: Some(ws.path().to_path_buf()),
        mode: "embedded".into(),
        offline: true,
        ..Default::default()
    })
    .await
    .unwrap();

    // Workspace workflow is imported disabled regardless of `enabled: true` in the file.
    let imported = e.workflows().unwrap().into_iter().find(|w| w.id == "canary").expect("canary imported");
    assert!(!imported.enabled);

    // Direct execution of a disabled workflow is denied.
    assert!(matches!(e.run_workflow("canary", Map::new(), "user").await, Err(Error::Denied(_))));
    assert!(e.workflow_runs().is_empty());

    // An enabled parent workflow cannot invoke a disabled child workflow.
    let parent: WorkflowDef = serde_json::from_value(json!({
        "id": "padre",
        "name": "Padre",
        "enabled": true,
        "trigger": {"kind": "manual"},
        "inputs": {},
        "steps": [
            {"id": "sub", "kind": "workflow", "workflow": "canary"}
        ]
    }))
    .unwrap();
    e.save_workflow(parent.clone()).unwrap();

    let host = host::EngineHost::for_workflow(e.clone(), parent.clone(), None);
    assert!(matches!(host.run_subworkflow("wfr_parent", "canary", Map::new(), 1).await, Err(Error::Denied(_))));

    let parent_run = e.run_workflow("padre", Map::new(), "user").await.unwrap();
    for _ in 0..200 {
        if e.workflow_runs().iter().any(|r| r.id == parent_run.id && r.status != "running") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let runs = e.workflow_runs();
    let failed = runs.iter().find(|r| r.id == parent_run.id).unwrap();
    assert_eq!(failed.status, "failed", "{failed:?}");
    assert!(failed.steps[0].error.as_deref().unwrap_or_default().contains("disattivato"), "{failed:?}");
    assert!(runs.iter().all(|r| r.workflow_id != "canary"), "disabled child must not create a run");

    // Once the owner enables the workflow, both direct and sub-workflow execution succeed.
    e.save_workflow(WorkflowDef { enabled: true, ..imported }).unwrap();
    let ok_direct = e.run_workflow("canary", Map::new(), "user").await.unwrap();
    for _ in 0..200 {
        if e.workflow_runs().iter().any(|r| r.id == ok_direct.id && r.status == "succeeded") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(e.workflow_runs().into_iter().find(|r| r.id == ok_direct.id).unwrap().status, "succeeded");

    let ok_parent = e.run_workflow("padre", Map::new(), "user").await.unwrap();
    for _ in 0..200 {
        if e.workflow_runs().iter().any(|r| r.id == ok_parent.id && r.status == "succeeded") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let runs = e.workflow_runs();
    assert_eq!(runs.iter().find(|r| r.id == ok_parent.id).unwrap().status, "succeeded");
    assert!(runs
        .iter()
        .any(|r| r.workflow_id == "canary" && r.parent_run_id.as_deref() == Some(ok_parent.id.as_str()) && r.status == "succeeded"));
}

// ------------------------------------------------------------------ run eviction

/// A backend that waits until its cancellation token fires, for testing cancelled-run eviction.
struct WaitCancelBackend {
    started: Arc<tokio::sync::Notify>,
}

#[async_trait::async_trait]
impl ChatBackend for WaitCancelBackend {
    async fn list_models(&self) -> Result<Vec<String>> {
        Ok(vec!["wait-cancel".into()])
    }
    async fn chat(&self, _req: aiw_runtimes::ChatRequest, cancel: CancellationToken) -> Result<aiw_runtimes::DeltaStream> {
        let started = self.started.clone();
        let stream = futures::stream::once(async move {
            started.notify_one();
            cancel.cancelled().await;
            Err(Error::Cancelled)
        });
        Ok(Box::pin(stream))
    }
}

#[tokio::test]
async fn completed_runs_are_evicted_across_chat_subagent_error_cancel_and_eval() {
    // 1. Normal chat run + sub-agent run (`delegate` tool).
    let turns = vec![
        ScriptedBackend::text_turn("prima risposta"),
        ScriptedBackend::tool_turn("sub1", "agent", json!({"agent": "planner", "task": "controlla piano"})),
        ScriptedBackend::text_turn("risposta del sub-agente"),
        ScriptedBackend::text_turn("risposta finale del padre"),
    ];
    let (e, _d, _w) = scripted(turns).await;
    let s = e.create_session("operator", None).unwrap();

    let chat_run = e.start_run(&s.id, "ciao".into()).await.unwrap();
    wait_finished(&e, &chat_run).await;
    assert!(e.0.runs.lock().unwrap().is_empty(), "chat run handle must be evicted");
    assert!(e.run_done(&chat_run));
    assert!(e.active_run(&s.id).is_none());
    assert!(e.run_events(&chat_run).iter().any(|ev| matches!(ev.event.event, AgEvent::RunFinished { .. })));

    // Sub-agent delegation run: capture emitted run_ids on the bus to verify sub-agent events too.
    let mut rx = e.subscribe();
    let parent_run = e.start_run(&s.id, "delega al planner".into()).await.unwrap();
    wait_finished(&e, &parent_run).await;
    let mut seen_run_ids = HashSet::new();
    while let Ok(msg) = rx.try_recv() {
        seen_run_ids.insert(msg.run_id);
    }
    let sub_runs: Vec<String> = seen_run_ids.into_iter().filter(|id| id != &parent_run).collect();
    assert!(!sub_runs.is_empty(), "expected at least one sub-agent run_id");
    assert!(e.0.runs.lock().unwrap().is_empty(), "parent and sub-agent handles must be evicted");
    for sub_id in &sub_runs {
        assert!(e.run_done(sub_id));
        let sub_evs = e.run_events(sub_id);
        assert!(
            sub_evs.iter().any(|ev| ev.event.event.is_terminal()),
            "sub-agent {sub_id} events must be persisted in SQLite after eviction"
        );
    }

    // 2. Error run.
    let (e_err, _d2, _w2) = engine(Arc::new(Flaky(Mutex::new(VecDeque::from([vec![Err(Error::other("boom"))]]))))).await;
    let s_err = e_err.create_session("operator", None).unwrap();
    let err_run = e_err.start_run(&s_err.id, "fallisci".into()).await.unwrap();
    wait_finished(&e_err, &err_run).await;
    assert!(e_err.0.runs.lock().unwrap().is_empty(), "error run handle must be evicted");
    assert!(e_err.run_events(&err_run).iter().any(|ev| matches!(ev.event.event, AgEvent::RunError { .. })));

    // 3. Cancelled run.
    let started = Arc::new(tokio::sync::Notify::new());
    let (e_cancel, _d3, _w3) = engine(Arc::new(WaitCancelBackend { started: started.clone() })).await;
    let s_cancel = e_cancel.create_session("operator", None).unwrap();
    let cancel_run = e_cancel.start_run(&s_cancel.id, "attendi".into()).await.unwrap();
    started.notified().await;
    assert_eq!(e_cancel.active_run(&s_cancel.id).as_deref(), Some(cancel_run.as_str()));
    e_cancel.cancel_run(&cancel_run).unwrap();
    wait_finished(&e_cancel, &cancel_run).await;
    assert!(e_cancel.0.runs.lock().unwrap().is_empty(), "cancelled run handle must be evicted");
    assert!(matches!(e_cancel.cancel_run(&cancel_run), Err(Error::NotFound(_))));
    assert!(e_cancel.run_events(&cancel_run).iter().any(|ev| ev.event.event.is_terminal()));

    // 4. Eval run (`Engine::run_task`).
    let (e_eval, _d4, _w4) = scripted(vec![ScriptedBackend::text_turn("valutazione completata")]).await;
    let suite = aiw_eval::Suite::parse(
        "id: evict\nname: Evict\ntasks:\n  - id: t1\n    prompt: rispondi\n    graders: [{ kind: output_matches, pattern: completata }]",
    )
    .unwrap();
    let report = e_eval.run_eval(&suite, &crate::eval::EvalRequest::default(), &mut |_| {}).await.unwrap();
    assert!(report.tasks[0].passed);
    let eval_run_id = report.tasks[0].run_id.as_deref().unwrap();
    assert!(e_eval.0.runs.lock().unwrap().is_empty(), "eval run handle must be evicted");
    assert!(e_eval.run_events(eval_run_id).iter().any(|ev| matches!(ev.event.event, AgEvent::RunFinished { .. })));
}

#[tokio::test]
async fn emit_evicts_run_even_when_sqlite_persistence_fails() {
    let (e, _d, _w) = scripted(vec![]).await;
    let conn = rusqlite::Connection::open(e.0.dirs.db_file()).unwrap();
    conn.execute_batch("CREATE TRIGGER fail_events_insert BEFORE INSERT ON events BEGIN SELECT RAISE(ABORT, 'injected'); END;").unwrap();

    e.emit("run_persist_fail", AgEvent::TextMessageContent { message_id: "m1".into(), delta: "hi".into() });
    assert!(e.0.runs.lock().unwrap().contains_key("run_persist_fail"));
    e.emit("run_persist_fail", AgEvent::RunFinished { thread_id: "t".into(), run_id: "run_persist_fail".into(), result: None });

    assert!(e.0.runs.lock().unwrap().is_empty(), "handle must be evicted even if save_events fails");
    assert!(e.run_done("run_persist_fail"));
    conn.execute_batch("DROP TRIGGER fail_events_insert;").unwrap();
}

#[tokio::test]
async fn concurrent_readers_observe_all_events_across_eviction_handoff() {
    let (e, _d, _w) = scripted(vec![]).await;
    const RUNS: usize = 40;
    const NON_TERMINAL: u64 = 12;

    for r in 0..RUNS {
        let run_id = format!("run_race_{r}");
        let barrier = Arc::new(tokio::sync::Barrier::new(5));
        let mut readers = Vec::new();
        for _ in 0..4 {
            let eng = e.clone();
            let rid = run_id.clone();
            let b = barrier.clone();
            readers.push(tokio::spawn(async move {
                b.wait().await;
                // Follow the exact SSE / AG-UI protocol: subscribe BEFORE reading `run_events`.
                let mut rx = eng.subscribe();
                let mut seen = eng.run_events(&rid);
                let mut last_seq = seen.last().map(|ev| ev.seq as i64).unwrap_or(-1);
                let mut finished = seen.iter().any(|ev| ev.event.event.is_terminal());
                while !finished {
                    match tokio::time::timeout(Duration::from_secs(5), rx.recv()).await {
                        Ok(Ok(msg)) if msg.run_id == rid && (msg.seq as i64) > last_seq => {
                            last_seq = msg.seq as i64;
                            finished = msg.event.event.is_terminal();
                            seen.push(SeqEvent { seq: msg.seq, event: msg.event });
                        }
                        Ok(Ok(_)) => {}
                        Ok(Err(tokio::sync::broadcast::error::RecvError::Lagged(_))) => {
                            seen = eng.run_events(&rid);
                            last_seq = seen.last().map(|ev| ev.seq as i64).unwrap_or(-1);
                            finished = seen.iter().any(|ev| ev.event.event.is_terminal());
                        }
                        other => panic!("reader failed for {rid}: {other:?}"),
                    }
                }
                seen
            }));
        }

        let eng = e.clone();
        let rid = run_id.clone();
        let b = barrier.clone();
        let writer = tokio::spawn(async move {
            b.wait().await;
            for i in 0..NON_TERMINAL {
                eng.emit(&rid, AgEvent::TextMessageContent { message_id: "m".into(), delta: format!("tok_{i}") });
                if i % 3 == 0 {
                    tokio::task::yield_now().await;
                }
            }
            eng.emit(&rid, AgEvent::RunFinished { thread_id: "t".into(), run_id: rid.clone(), result: None });
        });

        writer.await.unwrap();
        let expected_seqs: Vec<u64> = (0..=NON_TERMINAL).collect();
        for reader in readers {
            let evs = reader.await.unwrap();
            let seqs: Vec<u64> = evs.iter().map(|ev| ev.seq).collect();
            assert_eq!(seqs, expected_seqs, "missing or out-of-order events for {run_id}");
            assert!(evs.last().unwrap().event.event.is_terminal());
        }
        // Post-eviction direct read must also return the full sequence from SQLite.
        let persisted = e.run_events(&run_id);
        let persisted_seqs: Vec<u64> = persisted.iter().map(|ev| ev.seq).collect();
        assert_eq!(persisted_seqs, expected_seqs);
    }
    assert!(e.0.runs.lock().unwrap().is_empty());
}

#[tokio::test]
async fn start_run_from_failure_after_insert_cleans_up_run_handle() {
    let (e, _d, _w) = scripted(vec![ScriptedBackend::text_turn("ok dopo errore")]).await;
    let s = e.create_session("operator", None).unwrap();

    // 1. Failure during `save_attachments` (invalid base64).
    let bad_file = aiw_core::api::AttachmentUpload { name: "bad.txt".into(), mime: "text/plain".into(), data: "!!!not-base64!!!".into() };
    assert!(e.start_run_from(&s.id, "ciao".into(), None, None, None, vec![bad_file], None).await.is_err());
    assert!(e.0.runs.lock().unwrap().is_empty(), "attachment failure must clean up run handle");
    assert!(e.active_run(&s.id).is_none());

    // 2. Failure AFTER `save_attachments` (during `store.start_run`), covered by `RunCleanupGuard`.
    let conn = rusqlite::Connection::open(e.0.dirs.db_file()).unwrap();
    conn.execute_batch("CREATE TRIGGER fail_runs_insert BEFORE INSERT ON runs BEGIN SELECT RAISE(ABORT, 'injected'); END;").unwrap();
    let res = e.start_run_from(&s.id, "ciao".into(), None, None, None, vec![], None).await;
    conn.execute_batch("DROP TRIGGER fail_runs_insert;").unwrap();
    assert!(res.is_err(), "injected DB failure must abort start_run_from");
    assert!(e.0.runs.lock().unwrap().is_empty(), "post-insert error must remove orphaned RunHandle");
    assert!(e.active_run(&s.id).is_none());

    // 3. Subsequent turn on the same session must succeed (no 409 Conflict).
    let rid = e.start_run(&s.id, "riprova".into()).await.unwrap();
    wait_finished(&e, &rid).await;
    assert!(e.0.runs.lock().unwrap().is_empty());
    assert!(e.messages(&s.id).unwrap().iter().any(|m| m.content.contains("ok dopo errore")));
}
