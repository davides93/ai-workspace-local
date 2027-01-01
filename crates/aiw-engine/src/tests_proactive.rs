//! The proactive assistant: gates, the filter, reminders, the briefing, the proposal lifecycle and the
//! kill switch, with a scripted model and a clock the tests move.

use super::proactive::Wake;
use super::tests::{engine, wait_finished};
use super::*;
use aiw_core::datetime::{format_rfc2822, format_rfc3339_zoned, parse_rfc3339, resolve_local_earliest, SecondsFormat};
use aiw_runtimes::{ChatDelta, ScriptedBackend};
use jiff::{SignedDuration as D, Zoned};

fn at(h: i8, m: i8) -> Zoned {
    resolve_local_earliest(Zoned::now().date().at(h, m, 0, 0)).unwrap()
}

fn rfc3339(z: &Zoned) -> String {
    format_rfc3339_zoned(z, SecondsFormat::Auto, false)
}

fn on(e: &Engine, level: &str) {
    e.set_config("global", "proactive.level", json!(level)).unwrap();
    // Keep the briefing out of the way unless a test asks for it, whatever the real time of day is.
    e.set_config("global", "proactive.briefing_time", json!("23:59")).unwrap();
}

/// An engine whose scripted backend we can inspect afterwards.
async fn rig(turns: Vec<Vec<ChatDelta>>) -> (Engine, ScriptedBackend, tempfile::TempDir, tempfile::TempDir) {
    let (e, d, w) = engine(vec![]).await;
    let backend = ScriptedBackend::new(turns);
    e.register_native_runtime("llama-embedded", Arc::new(backend.clone()));
    (e, backend, d, w)
}

fn calls(b: &ScriptedBackend) -> usize {
    b.requests.lock().unwrap().len()
}

fn open_proposals(e: &Engine) -> Vec<Proposal> {
    e.proposals(Some("open"), Some("proposal")).unwrap()
}

fn proposal(e: &Engine, instruction: &str) -> Proposal {
    let now = Zoned::now();
    let p = Proposal {
        id: new_id("prp"),
        kind: "proposal".into(),
        title: "Titolo".into(),
        noticed: "Notato".into(),
        instruction: instruction.into(),
        source: format!("test:{}", new_id("x")),
        agent_id: "operator".into(),
        status: "open".into(),
        created_at: rfc3339(&now),
        expires_at: rfc3339(&(&now + D::from_hours(7 * 24))),
        decided_at: None,
        run_id: None,
        session_id: None,
    };
    e.0.store.proposal_insert(&p).unwrap();
    p
}

fn due_reminder(e: &Engine, text: &str) -> aiw_core::api::Memory {
    e.memory_create(MemoryCreate {
        text: text.into(),
        kind: Some("reminder".into()),
        due_at: Some(rfc3339(&(Zoned::now() - D::from_hours(48)))),
        ..Default::default()
    })
    .unwrap()
}

#[tokio::test]
async fn it_is_off_by_default_and_says_so() {
    let (e, b, _d, _w) = rig(vec![]).await;
    assert_eq!(e.proactive_level(), "off");
    let r = e.proactive_tick_at(Wake::Manual, at(10, 0)).await.unwrap();
    assert_eq!((r.outcome.as_str(), calls(&b)), ("skipped", 0));
    assert!(r.reason.unwrap().contains("spento"));
    assert!(e.proactive_due_wakes(&at(10, 0)).is_empty(), "no wake source runs while it is off");
    let s = e.proactive_status_at(&at(10, 0));
    assert_eq!((s.level.as_str(), s.open_proposals, s.next_wake.is_none()), ("off", 0, true));
    assert!(s.skipped_reason.unwrap().contains("spento"));
}

#[tokio::test]
async fn quiet_hours_budget_power_and_a_busy_assistant_skip_the_tick_and_say_why() {
    let (e, b, _d, _w) = rig(vec![]).await;
    on(&e, "propose");
    due_reminder(&e, "Chiamare il dentista");
    e.set_config("global", "proactive.quiet_hours", json!("22:00-07:00")).unwrap();
    let r = e.proactive_tick_at(Wake::Interval, at(23, 0)).await.unwrap();
    assert!(r.outcome == "skipped" && r.reason.as_deref().unwrap().contains("silenzio"), "{r:?}");
    assert!(open_proposals(&e).is_empty(), "nothing is prepared during the quiet hours");
    assert_eq!(e.proactive_status_at(&at(23, 0)).skipped_reason.as_deref(), r.reason.as_deref());

    // Outside the quiet hours the same reminder becomes a proposal.
    e.set_config("global", "proactive.quiet_hours", json!("")).unwrap();
    e.set_config("global", "proactive.daily_budget_minutes", json!(0)).unwrap();
    let r = e.proactive_tick_at(Wake::Interval, at(10, 0)).await.unwrap();
    assert!(r.reason.as_deref().unwrap().contains("finito"), "an empty budget stops it: {r:?}");
    assert!(open_proposals(&e).is_empty());
    e.set_config("global", "proactive.daily_budget_minutes", json!(15)).unwrap();

    // On battery, only when the platform says so, and only if the setting asks for it.
    e.set_on_power(Some(false));
    assert!(e.proactive_tick_at(Wake::Interval, at(10, 0)).await.unwrap().reason.unwrap().contains("batteria"));
    e.set_config("global", "proactive.only_on_power", json!(false)).unwrap();
    let r = e.proactive_tick_at(Wake::Interval, at(10, 0)).await.unwrap();
    assert_eq!(r.outcome, "proposed", "{r:?}");
    assert_eq!(calls(&b), 0);
}

#[tokio::test]
async fn power_state_unknown_is_ignored() {
    let (e, _b, _d, _w) = rig(vec![]).await;
    on(&e, "propose");
    due_reminder(&e, "Pagare la bolletta");
    assert_eq!(e.0.config.get("proactive.only_on_power").and_then(|v| v.as_bool()), Some(true));
    assert_eq!(e.proactive_tick_at(Wake::Interval, at(10, 0)).await.unwrap().outcome, "proposed");
}

#[tokio::test]
async fn an_empty_context_never_calls_a_model() {
    let (e, b, _d, _w) = rig(vec![ScriptedBackend::text_turn(r#"{"act": true, "item": 1}"#)]).await;
    on(&e, "propose");
    // Pinned memories and open proposals are background, not a reason to ask.
    e.memory_create(MemoryCreate { text: "Preferisco le risposte brevi".into(), pinned: Some(true), ..Default::default() }).unwrap();
    proposal(&e, "Fai qualcosa");
    let r = e.proactive_tick_at(Wake::Interval, at(6, 0)).await.unwrap();
    assert_eq!((r.outcome.as_str(), r.model_called, calls(&b)), ("nothing", false, 0), "{r:?}");
}

#[tokio::test]
async fn a_due_reminder_becomes_a_proposal_without_a_model_and_only_once() {
    let (e, b, _d, _w) = rig(vec![]).await;
    on(&e, "propose");
    let m = due_reminder(&e, "Chiamare il dentista");
    // A reminder that is not due yet, and one that is forgotten, are left alone.
    e.memory_create(MemoryCreate {
        text: "Domani il compleanno".into(),
        kind: Some("reminder".into()),
        due_at: Some(rfc3339(&(Zoned::now() + D::from_hours(48)))),
        ..Default::default()
    })
    .unwrap();
    assert_eq!(e.proactive_due_wakes(&Zoned::now()), vec![Wake::Reminder], "a due reminder is a wake source");
    let r = e.proactive_tick_at(Wake::Reminder, Zoned::now()).await.unwrap();
    assert_eq!((r.outcome.as_str(), r.proposals.len(), r.model_called, calls(&b)), ("proposed", 1, false, 0), "{r:?}");
    let p = &open_proposals(&e)[0];
    assert_eq!((p.source.as_str(), p.status.as_str(), p.agent_id.as_str()), (format!("reminder:{}", m.id).as_str(), "open", "operator"));
    assert!(p.title.contains("dentista") && p.instruction.contains("dentista"));
    // Idempotent: the same tick again proposes nothing new, and the wake source is quiet.
    let again = e.proactive_tick_at(Wake::Reminder, Zoned::now()).await.unwrap();
    assert!(again.proposals.is_empty());
    assert_eq!(open_proposals(&e).len(), 1);
    assert!(e.proactive_due_wakes(&Zoned::now()).is_empty());
}

#[tokio::test]
async fn the_filter_picks_one_item_and_the_agent_writes_a_read_only_proposal() {
    let (e, b, _d, ws) = rig(vec![
        ScriptedBackend::text_turn(r#"{"act": true, "item": 1, "why": "file nuovo"}"#),
        ScriptedBackend::text_turn(r#"{"title": "Ordina le fatture", "noticed": "Sono arrivate due fatture.", "instruction": "Sposta le fatture in Documenti/Fatture"}"#),
    ])
    .await;
    on(&e, "propose");
    let inbox = ws.path().join("Scaricati");
    std::fs::create_dir(&inbox).unwrap();
    e.set_config("global", "proactive.watch_folders", json!([inbox.display().to_string()])).unwrap();
    // Nothing new yet: no question.
    let r = e.proactive_tick_at(Wake::Interval, Zoned::now() - D::from_secs(5)).await.unwrap();
    assert_eq!((r.outcome.as_str(), calls(&b)), ("nothing", 0));
    std::fs::write(inbox.join("fattura-001.pdf"), "x").unwrap();
    let r = e.proactive_tick_at(Wake::Interval, Zoned::now() + D::from_secs(5)).await.unwrap();
    assert_eq!((r.outcome.as_str(), r.model_called), ("proposed", true), "{r:?}");
    assert_eq!(calls(&b), 2, "one question to the filter, one run of the agent");
    {
        let reqs = b.requests.lock().unwrap();
        // The filter's question is tiny and strict; the run only has tools that read.
        assert!(reqs[0].messages[1].text().contains("fattura-001.pdf") && reqs[0].tools.is_empty());
        let names: Vec<&str> = reqs[1].tools.iter().map(|t| t.function.name.as_str()).collect();
        assert!(
            !names.is_empty() && names.iter().all(|n| !["write_file", "edit_file", "shell", "move_file", "copy_file", "delete_file", "agent", "handoff"].contains(n)),
            "{names:?}"
        );
    }
    let p = &open_proposals(&e)[0];
    assert_eq!((p.title.as_str(), p.instruction.as_str()), ("Ordina le fatture", "Sposta le fatture in Documenti/Fatture"));
    assert!(p.source.starts_with("files:"));
    // The same files are not proposed again.
    let r = e.proactive_tick_at(Wake::Interval, Zoned::now() + D::from_secs(10)).await.unwrap();
    assert_eq!((r.model_called, open_proposals(&e).len()), (false, 1));
}

#[tokio::test]
async fn a_no_or_a_malformed_filter_answer_proposes_nothing() {
    for answer in [r#"{"act": false}"#, "Secondo me sì!", r#"{"act": true, "item": 9}"#] {
        let (e, b, _d, ws) = rig(vec![ScriptedBackend::text_turn(answer)]).await;
        on(&e, "propose");
        let dir = ws.path().join("in");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("a.txt"), "x").unwrap();
        e.set_config("global", "proactive.watch_folders", json!([dir.display().to_string()])).unwrap();
        let r = e.proactive_tick_at(Wake::Interval, Zoned::now()).await.unwrap();
        assert_eq!((r.outcome.as_str(), r.model_called, calls(&b)), ("nothing", true, 1), "{answer}");
        assert!(open_proposals(&e).is_empty());
    }
}

#[tokio::test]
async fn the_morning_briefing_is_made_from_data_once_a_day_and_says_when_there_is_nothing() {
    let (e, b, _d, _w) = rig(vec![]).await;
    on(&e, "propose");
    e.set_config("global", "proactive.briefing_time", json!("08:00")).unwrap();
    // Before the briefing time: nothing.
    assert!(e.proactive_tick_at(Wake::Interval, at(7, 0)).await.unwrap().proposals.is_empty());
    // After it, with nothing to report: a note that says so, already read, no badge.
    let r = e.proactive_tick_at(Wake::Briefing, at(8, 1)).await.unwrap();
    assert_eq!(r.proposals.len(), 1);
    let brief = e.proposal(&r.proposals[0]).unwrap();
    assert_eq!((brief.kind.as_str(), brief.status.as_str()), ("briefing", "done"));
    assert!(brief.noticed.contains("Niente da segnalare"));
    assert!(e.proactive_tick_at(Wake::Interval, at(9, 0)).await.unwrap().proposals.is_empty(), "once a day");
    assert_eq!(open_proposals(&e).len(), 0);

    // Another day, with something to say, works with no connector and no model.
    let tomorrow = at(8, 5) + D::from_hours(24);
    e.memory_create(MemoryCreate {
        text: "Riunione con Anna".into(),
        kind: Some("reminder".into()),
        due_at: Some(rfc3339(&(&tomorrow + D::from_hours(3)))),
        ..Default::default()
    })
    .unwrap();
    proposal(&e, "Una cosa in sospeso");
    let r = e.proactive_tick_at(Wake::Briefing, tomorrow).await.unwrap();
    let brief = e.proposal(&r.proposals[0]).unwrap();
    assert_eq!((brief.kind.as_str(), brief.status.as_str()), ("briefing", "open"));
    assert!(brief.noticed.contains("Riunione con Anna") && brief.noticed.contains("Proposte in attesa: 1"), "{}", brief.noticed);
    assert_eq!(calls(&b), 0);
}

#[tokio::test]
async fn the_wake_sources_use_the_trigger_machinery() {
    let (e, _b, _d, _w) = rig(vec![]).await;
    on(&e, "propose");
    e.set_config("global", "proactive.briefing_time", json!("08:00")).unwrap();
    let t0 = at(7, 59) + D::from_secs(30);
    assert!(e.proactive_due_wakes(&t0).is_empty());
    assert_eq!(e.proactive_due_wakes(&(&t0 + D::from_secs(40))), vec![Wake::Briefing], "the daily time");
    assert!(e.proactive_due_wakes(&(&t0 + D::from_secs(60))).is_empty(), "fires once");
    // Default interval: every 30 minutes while the app runs.
    assert_eq!(e.proactive_due_wakes(&(&t0 + D::from_mins(31))), vec![Wake::Interval]);
    assert!(e.proactive_due_wakes(&(&t0 + D::from_mins(32))).is_empty());
}

#[tokio::test]
async fn only_one_tick_runs_at_a_time() {
    let (e, _b, _d, _w) = rig(vec![]).await;
    on(&e, "propose");
    let guard = e.0.proactive.lock.lock().await;
    let r = e.proactive_tick_at(Wake::Manual, at(10, 0)).await.unwrap();
    assert!(r.outcome == "skipped" && r.reason.as_deref().unwrap().contains("già in corso"), "{r:?}");
    drop(guard);
    assert_ne!(e.proactive_tick_at(Wake::Manual, at(10, 0)).await.unwrap().outcome, "skipped");
}

#[tokio::test]
async fn the_kill_switch_stops_it_until_the_level_is_set_again() {
    let (e, _b, _d, _w) = rig(vec![]).await;
    on(&e, "propose");
    due_reminder(&e, "Chiamare");
    e.kill().await;
    assert!(e.proactive_status().stopped_by_kill_switch);
    let r = e.proactive_tick_at(Wake::Manual, at(10, 0)).await.unwrap();
    assert!(r.outcome == "skipped" && r.reason.as_deref().unwrap().contains("emergenza"), "{r:?}");
    assert!(e.proactive_due_wakes(&at(10, 0)).is_empty() || e.proactive_status().stopped_by_kill_switch);
    assert!(open_proposals(&e).is_empty());
    on(&e, "propose");
    assert!(!e.proactive_status().stopped_by_kill_switch);
    assert_eq!(e.proactive_tick_at(Wake::Manual, at(10, 0)).await.unwrap().outcome, "proposed");
}

#[tokio::test]
async fn proposals_are_dismissed_and_expire() {
    let (e, _b, _d, _w) = rig(vec![]).await;
    let (a, b2) = (proposal(&e, "Uno"), proposal(&e, "Due"));
    let d = e.proposal_dismiss(&a.id).unwrap();
    assert_eq!((d.status.as_str(), d.decided_at.is_some()), ("dismissed", true));
    assert!(matches!(e.proposal_dismiss(&a.id), Err(Error::Conflict(_))), "a second click changes nothing");
    assert!(matches!(e.proposal("prp_none"), Err(Error::NotFound(_))));
    assert!(matches!(e.proposals(Some("boh"), None), Err(Error::Invalid(_))));
    // Past its date an open proposal expires (the clock is the stored date).
    let mut old = e.0.store.proposal_get(&b2.id).unwrap().unwrap();
    old.id = new_id("prp");
    old.expires_at = rfc3339(&(Zoned::now() - D::from_hours(1)));
    e.0.store.proposal_insert(&old).unwrap();
    assert_eq!(e.proposal(&old.id).unwrap().status, "expired");
    assert_eq!(e.proposals(Some("open"), None).unwrap().len(), 1);
}

#[tokio::test]
async fn approving_starts_a_normal_run_with_the_usual_policy_and_links_it() {
    let (e, _b, _d, ws) = rig(vec![
        ScriptedBackend::tool_turn("c1", "write_file", json!({"path": "nota.md", "content": "# Nota\n"})),
        ScriptedBackend::text_turn("Fatto."),
    ])
    .await;
    let p = proposal(&e, "Crea una nota");
    let edited = e.proposal_approve(&p.id, Some("  Crea una nota intitolata Spesa  ")).await.unwrap();
    assert_eq!((edited.status.as_str(), edited.instruction.as_str()), ("approved", "Crea una nota intitolata Spesa"));
    let (run, session) = (edited.run_id.clone().unwrap(), edited.session_id.clone().unwrap());
    // The usual policy: the agent asks before writing; nothing was written yet.
    let mut seen = None;
    for _ in 0..200 {
        if let Some(a) = e.approvals().first() {
            seen = Some(a.clone());
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let ask = seen.expect("the run asks for approval like any run");
    assert_eq!(ask.tool, "write_file");
    assert!(!ws.path().join("nota.md").exists());
    e.respond_approval(&ask.id, true, false).unwrap();
    wait_finished(&e, &run).await;
    assert_eq!(std::fs::read_to_string(ws.path().join("nota.md")).unwrap(), "# Nota\n");
    // The first message of the new session is the instruction, and the proposal is `done` once the run ended.
    assert_eq!(e.messages(&session).unwrap()[0].content, "Crea una nota intitolata Spesa");
    assert_eq!(e.proposal(&p.id).unwrap().status, "done");
    // Approving twice, or approving a briefing, is refused.
    assert!(matches!(e.proposal_approve(&p.id, None).await, Err(Error::Conflict(_))));
    let brief =
        Proposal { kind: "briefing".into(), instruction: String::new(), source: "briefing:x".into(), id: new_id("prp"), ..p.clone() };
    e.0.store.proposal_insert(&brief).unwrap();
    assert!(matches!(e.proposal_approve(&brief.id, None).await, Err(Error::Conflict(_))));
    // An empty instruction is a bad request.
    let empty = proposal(&e, "  ");
    assert!(matches!(e.proposal_approve(&empty.id, None).await, Err(Error::Invalid(_))));
}

#[tokio::test]
async fn an_agent_that_is_gone_leaves_the_proposal_open() {
    let (e, _b, _d, _w) = rig(vec![]).await;
    let mut p = proposal(&e, "Fai");
    p.id = new_id("prp");
    p.agent_id = "non-esiste".into();
    p.source = "x".into();
    e.0.store.proposal_insert(&p).unwrap();
    assert!(matches!(e.proposal_approve(&p.id, None).await, Err(Error::Conflict(_))));
    assert_eq!(e.proposal(&p.id).unwrap().status, "open");
}

#[tokio::test]
async fn the_proposal_agent_is_never_more_permissive_than_reading() {
    let (e, _b, _d, _w) = rig(vec![]).await;
    let mut a = e.agent("operator").unwrap();
    a.mode = "yolo".into();
    a.sandbox = "off".into();
    a.max_turns = 50;
    e.save_agent(a).unwrap();
    let p = e.proactive_agent("operator").unwrap();
    assert_eq!((p.mode.as_str(), p.sandbox.as_str()), ("plan", "read-only"));
    assert!(p.max_turns <= 6 && p.budget.as_ref().unwrap().max_seconds.unwrap() <= 120);
    for t in [
        "write_file",
        "shell",
        "edit_file",
        "agent",
        "handoff",
        "browser_click",
        "browser_eval",
        "browser_upload",
        "browser_select",
        "browser_hover",
        "browser_tab_close",
    ] {
        assert!(!p.tools.iter().any(|n| n == t), "{t}");
    }
    assert!(p.tools.iter().any(|t| t == "read_file"));
    assert!(!p.tools.iter().any(|t| t == "web_fetch"), "no network at `propose`");
    on(&e, "act_readonly");
    let q = e.proactive_agent("operator").unwrap();
    assert!(q.tools.iter().any(|t| t == "web_fetch") || !e.tool_registry().all().iter().any(|t| t.name() == "web_fetch"));
    assert_eq!(q.mode, "plan");
}

#[tokio::test]
async fn the_proposal_agent_may_search_the_web_only_at_act_readonly_and_while_search_is_on() {
    let (e, _b, _d, _w) = rig(vec![]).await;
    on(&e, "propose");
    assert!(!e.proactive_agent("operator").unwrap().tools.iter().any(|t| t == "web_search"), "no network at `propose`");
    on(&e, "act_readonly");
    assert!(e.proactive_agent("operator").unwrap().tools.iter().any(|t| t == "web_search"));
    e.set_config("global", "search.provider", json!("off")).unwrap();
    assert!(!e.proactive_agent("operator").unwrap().tools.iter().any(|t| t == "web_search"), "switched off in the settings");
}

#[tokio::test]
async fn the_status_reports_the_budget_the_last_tick_and_the_next_wake() {
    let (e, _b, _d, _w) = rig(vec![]).await;
    on(&e, "propose");
    due_reminder(&e, "Chiamare");
    let now = at(10, 0);
    e.proactive_tick_at(Wake::Manual, now.clone()).await.unwrap();
    let s = e.proactive_status_at(&now);
    assert_eq!((s.level.as_str(), s.budget_minutes, s.open_proposals), ("propose", 15, 1));
    assert_eq!(s.last_tick.as_ref().map(|t| t.outcome.as_str()), Some("proposed"));
    assert!(s.skipped_reason.is_none());
    let (next, _) = parse_rfc3339(&s.next_wake.unwrap()).unwrap();
    assert!(next > now.timestamp() && next <= now.timestamp() + D::from_mins(30) + D::from_secs(1), "{next}");
}

#[test]
fn the_proposals_table_migrates_safely_on_an_old_database() {
    // A database from before the table, opened twice: the table appears and nothing else changes.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("old.db");
    {
        let c = rusqlite::Connection::open(&path).unwrap();
        c.execute_batch("CREATE TABLE documents (kind TEXT NOT NULL, id TEXT NOT NULL, json TEXT NOT NULL, updated_at TEXT NOT NULL, PRIMARY KEY(kind, id)); INSERT INTO documents VALUES('x','1','{}','now');").unwrap();
    }
    for _ in 0..2 {
        let s = store::Store::open(&path).unwrap();
        assert!(s.proposal_list(None, 10).unwrap().is_empty());
        assert!(s.get_doc::<Value>("x", "1").unwrap().is_some());
    }
}

// ------------------------------------------------------------------------------------ connectors

/// A calendar file with one event today at `h`:00 and a Maildir with one message dated `mail_at`.
fn connector_fixtures(dir: &std::path::Path, mail_at: Zoned) -> (String, String) {
    let today = Zoned::now().date().strftime("%Y%m%d").to_string();
    let cal = dir.join("agenda.ics");
    std::fs::write(
        &cal,
        format!("BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:e1\r\nDTSTART:{today}T150000\r\nDTEND:{today}T160000\r\nSUMMARY:Dentista\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"),
    )
    .unwrap();
    let md = dir.join("Posta");
    for s in ["cur", "new", "tmp"] {
        std::fs::create_dir_all(md.join(s)).unwrap();
    }
    std::fs::write(
        md.join("new/1"),
        format!(
            "From: Anna Verdi <anna@example.org>\r\nSubject: Contratto da firmare\r\nDate: {}\r\n\r\nTi allego il contratto.\r\n",
            format_rfc2822(&mail_at)
        ),
    )
    .unwrap();
    (cal.display().to_string(), md.display().to_string())
}

#[tokio::test]
async fn the_connectors_are_off_by_default_and_add_nothing_to_the_briefing() {
    let (e, b, d, _w) = rig(vec![]).await;
    on(&e, "propose");
    e.set_config("global", "proactive.briefing_time", json!("08:00")).unwrap();
    let (cal, md) = connector_fixtures(d.path(), at(7, 30));
    // The sources are set but the switches are off: the tools are not offered and nothing is read.
    e.set_config("global", "connectors.calendar.sources", json!([cal])).unwrap();
    e.set_config("global", "connectors.mail.sources", json!([md])).unwrap();
    assert!(e.tool_registry().get("calendar_today").unwrap().available().is_err());
    let r = e.proactive_tick_at(Wake::Briefing, at(8, 1)).await.unwrap();
    let brief = e.proposal(&r.proposals[0]).unwrap();
    assert!(brief.noticed.contains("Niente da segnalare"), "{}", brief.noticed);
    assert_eq!(calls(&b), 0);
}

#[tokio::test]
async fn the_briefing_lists_todays_events_and_new_mail_from_data_only_and_once() {
    let (e, _b, d, _w) = rig(vec![ScriptedBackend::text_turn(r#"{"act": false}"#)]).await;
    on(&e, "propose");
    e.set_config("global", "proactive.briefing_time", json!("08:00")).unwrap();
    let (cal, md) = connector_fixtures(d.path(), at(7, 30));
    e.set_config("global", "connectors.calendar.sources", json!([cal])).unwrap();
    e.set_config("global", "connectors.mail.sources", json!([md])).unwrap();
    e.set_config("global", "connectors.calendar.enabled", json!(true)).unwrap();
    e.set_config("global", "connectors.mail.enabled", json!(true)).unwrap();
    assert!(e.tool_registry().get("mail_recent").unwrap().available().is_ok());

    let r = e.proactive_tick_at(Wake::Briefing, at(8, 1)).await.unwrap();
    let brief = e.proposal(&r.proposals[0]).unwrap();
    assert_eq!((brief.kind.as_str(), brief.status.as_str()), ("briefing", "open"), "{}", brief.noticed);
    assert!(brief.noticed.contains("In agenda oggi: 1 evento: 15:00–16:00 · Dentista"), "{}", brief.noticed);
    assert!(brief.noticed.contains("Posta nuova: 1 messaggio: «Contratto da firmare» di Anna Verdi"), "{}", brief.noticed);
    // The briefing needs no model; the heartbeat context does (once): the filter was asked about the calendar and the mail.
    assert!(r.model_called);
}

#[tokio::test]
async fn the_heartbeat_offers_the_calendar_and_the_mail_to_the_filter_once() {
    let (e, b, d, _w) = rig(vec![ScriptedBackend::text_turn(r#"{"act": false}"#), ScriptedBackend::text_turn(r#"{"act": false}"#)]).await;
    on(&e, "propose");
    let (cal, md) = connector_fixtures(d.path(), at(9, 0));
    e.set_config("global", "connectors.calendar.sources", json!([cal])).unwrap();
    e.set_config("global", "connectors.mail.sources", json!([md])).unwrap();
    e.set_config("global", "connectors.calendar.enabled", json!(true)).unwrap();
    e.set_config("global", "connectors.mail.enabled", json!(true)).unwrap();

    let r = e.proactive_tick_at(Wake::Interval, at(10, 0)).await.unwrap();
    assert!(r.model_called, "{r:?}");
    let question = b.requests.lock().unwrap()[0].messages[1].text();
    assert!(question.contains("In agenda oggi") && question.contains("Dentista"), "{question}");
    assert!(question.contains("Posta nuova: 1 messaggio") && question.contains("Contratto da firmare"), "{question}");
    assert_eq!(calls(&b), 1);

    // The mail is older than the last tick now, and the filter said no to the calendar: it is not asked again
    // about the same mail. (The calendar item is the same events, so its key is the same too once proposed;
    // a "no" does not record the key, so only the mail drops out.)
    let r = e.proactive_tick_at(Wake::Interval, at(10, 30)).await.unwrap();
    let question = b.requests.lock().unwrap()[1].messages[1].text();
    assert!(question.contains("Dentista") && !question.contains("Contratto"), "{question} / {r:?}");
}

#[tokio::test]
async fn a_proposal_run_may_use_the_connectors_when_they_are_on() {
    let (e, _b, _d, _w) = rig(vec![]).await;
    on(&e, "propose");
    let names = |a: aiw_core::api::AgentProfile| a.tools;
    let off = names(e.proactive_agent("operator").unwrap());
    assert!(!off.iter().any(|t| t == "calendar_today" || t == "mail_search"), "{off:?}");
    e.set_config("global", "connectors.calendar.enabled", json!(true)).unwrap();
    e.set_config("global", "connectors.mail.enabled", json!(true)).unwrap();
    let on_ = names(e.proactive_agent("operator").unwrap());
    for t in ["calendar_today", "calendar_upcoming", "mail_recent", "mail_search"] {
        assert!(on_.iter().any(|x| x == t), "{t} in {on_:?}");
    }
}

#[tokio::test]
async fn a_workspace_cannot_switch_the_connectors_on() {
    let (e, _b, _d, _w) = rig(vec![]).await;
    // The workspace layer is repository content: its values for these keys are ignored.
    let _ = e.set_config("workspace", "connectors.mail.enabled", json!(true));
    let _ = e.set_config("workspace", "connectors.calendar.sources", json!(["/x"]));
    assert!(!e.0.config.get_bool("connectors.mail.enabled"));
    assert!(e.0.config.get("connectors.calendar.sources").is_none_or(|v| v == json!([])));
    assert!(e.tool_registry().get("mail_recent").unwrap().available().is_err());
}

fn gguf_model(id: &str, runtimes: &[&str]) -> LocalModel {
    serde_json::from_value(json!({
        "id": id,
        "name": id,
        "path": format!("/models/{id}.gguf"),
        "format": "gguf",
        "size_bytes": (2.5 * 1024.0 * 1024.0 * 1024.0) as u64,
        "context_length": 40960,
        "capabilities": ["chat", "tools", "reasoning"],
        "runtimes": runtimes,
        "params_b": 4.0,
    }))
    .unwrap()
}

fn set_desktop_cpu(e: &Engine) {
    let mut device = e.device();
    device.memory_mb = 64 * 1024;
    device.available_memory_mb = 48 * 1024;
    device.accelerators.retain(|a| a.kind == "cpu");
    e.set_device(device);
}

struct FailingBackend(&'static str);

#[async_trait::async_trait]
impl aiw_runtimes::ChatBackend for FailingBackend {
    async fn list_models(&self) -> aiw_core::Result<Vec<String>> {
        Ok(vec!["scripted".into()])
    }

    async fn chat(
        &self,
        _req: aiw_runtimes::ChatRequest,
        _cancel: tokio_util::sync::CancellationToken,
    ) -> aiw_core::Result<futures::stream::BoxStream<'static, aiw_core::Result<ChatDelta>>> {
        Err(Error::Runtime(self.0.into()))
    }
}

#[tokio::test]
async fn auto_fallback_resolves_to_a_concrete_runtime_for_filter_and_ask_once() {
    let (e, b, _d, ws) = rig(vec![
        ScriptedBackend::text_turn(r#"{"act": true, "item": 1, "why": "nuovo file"}"#),
        ScriptedBackend::text_turn(r#"{"title": "Controlla file", "noticed": "Nuovo file trovato.", "instruction": "Leggi il file"}"#),
        ScriptedBackend::text_turn("pong"),
    ])
    .await;
    set_desktop_cpu(&e);
    on(&e, "propose");
    // Single installed model: plan_auto_roles leaves summarize as None, so proactive_filter_profile
    // falls back to resolve_auto_profile(AdviserTask::Chat) which returns runtime_id = "auto".
    *e.0.models.write().unwrap() = vec![gguf_model("qwen3-4b-q4_k_m", &["llama-embedded"])];

    let prof = e.proactive_filter_profile().await.unwrap();
    assert_eq!(prof.runtime_id, "llama-embedded", "auto runtime must be resolved before backend lookup");
    assert_eq!(prof.model, "qwen3-4b-q4_k_m");

    let inbox = ws.path().join("inbox");
    std::fs::create_dir(&inbox).unwrap();
    e.set_config("global", "proactive.watch_folders", json!([inbox.display().to_string()])).unwrap();
    let _ = e.proactive_tick_at(Wake::Interval, Zoned::now() - D::from_secs(10)).await.unwrap();
    std::fs::write(inbox.join("nota.txt"), "ciao").unwrap();
    let r = e.proactive_tick_at(Wake::Interval, Zoned::now() + D::from_secs(5)).await.unwrap();
    assert_eq!((r.outcome.as_str(), r.model_called), ("proposed", true), "{r:?}");
    assert_eq!(open_proposals(&e).len(), 1);

    // ask_once defensively resolves an unresolved auto profile as well.
    let mut raw_auto = e.resolve_auto_profile(aiw_core::api::AdviserTask::Chat).unwrap();
    assert_eq!(raw_auto.runtime_id, "auto");
    raw_auto.params.max_tokens = Some(32);
    let reply = e.ask_once(&raw_auto, vec![aiw_runtimes::Msg::user("ping")], &tokio_util::sync::CancellationToken::new()).await.unwrap();
    assert_eq!(reply, "pong");
    assert_eq!(calls(&b), 3);
}

#[tokio::test]
async fn single_model_runtime_preserves_currently_serving_model_on_auto_fallback() {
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
    set_desktop_cpu(&e);
    *e.0.models.write().unwrap() = vec![gguf_model("qwen3-4b-q4_k_m", &["llama-server"])];
    e.0.runtimes.register_running_sidecar_for_test("llama-server", "http://127.0.0.1:1", Some("already-serving-qwen")).await;

    let prof = e.proactive_filter_profile().await.unwrap();
    assert_eq!(prof.runtime_id, "llama-server");
    assert_eq!(prof.model, "already-serving-qwen", "must keep the model already served by a single-model runtime");
}

#[tokio::test]
async fn skipped_model_tick_preserves_last_tick_at_so_items_are_not_dropped() {
    let (e, _b, _d, ws) = rig(vec![]).await;
    on(&e, "propose");
    // Remove usable model from the default profile so proactive_filter_model skips the model.
    e.save_profile(InferenceProfile {
        id: "default".into(),
        name: "Empty".into(),
        description: None,
        runtime_id: "llama-embedded".into(),
        model: String::new(),
        params: InferenceParams { context: Some(8192), ..Default::default() },
    })
    .unwrap();

    let inbox = ws.path().join("inbox");
    std::fs::create_dir(&inbox).unwrap();
    e.set_config("global", "proactive.watch_folders", json!([inbox.display().to_string()])).unwrap();

    let t0 = Zoned::now() - D::from_secs(30);
    let r0 = e.proactive_tick_at(Wake::Interval, t0.clone()).await.unwrap();
    assert_eq!(r0.outcome, "nothing");
    assert_eq!(e.proactive_last_tick_at().as_deref(), Some(rfc3339(&t0).as_str()));

    std::fs::write(inbox.join("doc.txt"), "contenuto").unwrap();
    let t1 = Zoned::now() + D::from_secs(5);
    let r1 = e.proactive_tick_at(Wake::Interval, t1).await.unwrap();
    assert!(r1.model_skipped.is_some(), "expected model_skipped: {r1:?}");
    assert_eq!(
        e.proactive_last_tick_at().as_deref(),
        Some(rfc3339(&t0).as_str()),
        "last_tick_at must not advance when the model is skipped"
    );

    // Once a model becomes available, the next tick still sees doc.txt and proposes it.
    let backend = ScriptedBackend::new(vec![
        ScriptedBackend::text_turn(r#"{"act": true, "item": 1, "why": "nuovo documento"}"#),
        ScriptedBackend::text_turn(r#"{"title": "Esamina doc.txt", "noticed": "Nuovo doc.", "instruction": "Leggi doc.txt"}"#),
    ]);
    e.register_native_runtime("llama-embedded", Arc::new(backend.clone()));
    e.save_profile(InferenceProfile {
        id: "default".into(),
        name: "Ready".into(),
        description: None,
        runtime_id: "llama-embedded".into(),
        model: "scripted".into(),
        params: InferenceParams { context: Some(8192), ..Default::default() },
    })
    .unwrap();

    let t2 = Zoned::now() + D::from_secs(10);
    let r2 = e.proactive_tick_at(Wake::Interval, t2.clone()).await.unwrap();
    assert_eq!((r2.outcome.as_str(), r2.model_called, open_proposals(&e).len()), ("proposed", true, 1), "{r2:?}");
    assert_eq!(e.proactive_last_tick_at().as_deref(), Some(rfc3339(&t2).as_str()));
    assert_eq!(calls(&backend), 2);
}

#[tokio::test]
async fn failed_filter_tick_preserves_last_tick_at_and_retries_on_next_tick() {
    let (e, _b, _d, ws) = rig(vec![]).await;
    on(&e, "propose");
    e.register_native_runtime("llama-embedded", Arc::new(FailingBackend("errore temporaneo")));

    let inbox = ws.path().join("inbox");
    std::fs::create_dir(&inbox).unwrap();
    e.set_config("global", "proactive.watch_folders", json!([inbox.display().to_string()])).unwrap();

    let t0 = Zoned::now() - D::from_secs(30);
    let _ = e.proactive_tick_at(Wake::Interval, t0.clone()).await.unwrap();
    assert_eq!(e.proactive_last_tick_at().as_deref(), Some(rfc3339(&t0).as_str()));

    std::fs::write(inbox.join("report.pdf"), "pdf").unwrap();
    let t1 = Zoned::now() + D::from_secs(5);
    let r1 = e.proactive_tick_at(Wake::Interval, t1).await.unwrap();
    assert_eq!(r1.outcome, "nothing");
    assert!(r1.reason.as_deref().unwrap_or_default().contains("errore temporaneo"), "{r1:?}");
    assert_eq!(e.proactive_last_tick_at().as_deref(), Some(rfc3339(&t0).as_str()), "last_tick_at must not advance when tick_work fails");

    let backend = ScriptedBackend::new(vec![
        ScriptedBackend::text_turn(r#"{"act": true, "item": 1, "why": "nuovo report"}"#),
        ScriptedBackend::text_turn(r#"{"title": "Leggi report", "noticed": "Nuovo report.", "instruction": "Riassumi report.pdf"}"#),
    ]);
    e.register_native_runtime("llama-embedded", Arc::new(backend.clone()));

    let t2 = Zoned::now() + D::from_secs(10);
    let r2 = e.proactive_tick_at(Wake::Interval, t2.clone()).await.unwrap();
    assert_eq!((r2.outcome.as_str(), open_proposals(&e).len()), ("proposed", 1), "{r2:?}");
    assert_eq!(e.proactive_last_tick_at().as_deref(), Some(rfc3339(&t2).as_str()));
    assert_eq!(calls(&backend), 2);
}

#[tokio::test]
async fn multi_item_tick_holds_watermark_until_all_items_drain_without_duplicates() {
    let (e, b, _d, ws) = rig(vec![
        ScriptedBackend::text_turn(r#"{"act": true, "item": 1, "why": "prima cartella"}"#),
        ScriptedBackend::text_turn(r#"{"title": "Proposta A", "noticed": "File in A.", "instruction": "Controlla A"}"#),
        ScriptedBackend::text_turn(r#"{"act": true, "item": 1, "why": "seconda cartella"}"#),
        ScriptedBackend::text_turn(r#"{"title": "Proposta B", "noticed": "File in B.", "instruction": "Controlla B"}"#),
    ])
    .await;
    on(&e, "propose");
    let dir_a = ws.path().join("cartella_a");
    let dir_b = ws.path().join("cartella_b");
    std::fs::create_dir(&dir_a).unwrap();
    std::fs::create_dir(&dir_b).unwrap();
    e.set_config("global", "proactive.watch_folders", json!([dir_a.display().to_string(), dir_b.display().to_string()])).unwrap();

    let t0 = Zoned::now() - D::from_secs(30);
    let _ = e.proactive_tick_at(Wake::Interval, t0.clone()).await.unwrap();
    assert_eq!(e.proactive_last_tick_at().as_deref(), Some(rfc3339(&t0).as_str()));

    std::fs::write(dir_a.join("a.txt"), "a").unwrap();
    std::fs::write(dir_b.join("b.txt"), "b").unwrap();

    // Tick 1 with 2 fresh items: proposes item 1 and keeps last_tick_at at t0.
    let t1 = Zoned::now() + D::from_secs(5);
    let r1 = e.proactive_tick_at(Wake::Interval, t1).await.unwrap();
    assert_eq!((r1.outcome.as_str(), open_proposals(&e).len()), ("proposed", 1), "{r1:?}");
    assert_eq!(
        e.proactive_last_tick_at().as_deref(),
        Some(rfc3339(&t0).as_str()),
        "watermark must stay at t0 while another fresh item remains unproposed"
    );

    // Tick 2: skips already-proposed item via proposal_source_exists, proposes the remaining item, and advances watermark.
    let t2 = Zoned::now() + D::from_secs(10);
    let r2 = e.proactive_tick_at(Wake::Interval, t2.clone()).await.unwrap();
    assert_eq!((r2.outcome.as_str(), open_proposals(&e).len()), ("proposed", 2), "{r2:?}");
    assert_eq!(e.proactive_last_tick_at().as_deref(), Some(rfc3339(&t2).as_str()));

    // Tick 3: nothing left to drain, no duplicate proposals, no model call.
    let t3 = Zoned::now() + D::from_secs(15);
    let r3 = e.proactive_tick_at(Wake::Interval, t3.clone()).await.unwrap();
    assert_eq!((r3.outcome.as_str(), r3.model_called, open_proposals(&e).len(), calls(&b)), ("nothing", false, 2, 4), "{r3:?}");
    assert_eq!(e.proactive_last_tick_at().as_deref(), Some(rfc3339(&t3).as_str()));
}

fn seed_proposal(e: &Engine, id: &str, status: &str, expires_at: String, run_id: Option<&str>) -> Proposal {
    let now = rfc3339(&Zoned::now());
    let p = Proposal {
        id: id.into(),
        kind: "proposal".into(),
        title: format!("Proposta {id}"),
        noticed: "Notato".into(),
        instruction: "Esegui".into(),
        source: format!("test:{id}"),
        agent_id: "operator".into(),
        status: status.into(),
        created_at: now.clone(),
        expires_at,
        decided_at: (status != "open").then_some(now),
        run_id: run_id.map(String::from),
        session_id: None,
    };
    e.0.store.proposal_insert(&p).unwrap();
    p
}

fn seed_bg_task(e: &Engine, id: &str, proposal_id: Option<&str>, status: &str) {
    let task = aiw_core::api::BackgroundTask {
        id: id.into(),
        title: format!("Lavoro {id}"),
        instruction: "Esegui".into(),
        agent_id: "operator".into(),
        session_id: format!("ses_{id}"),
        origin: if proposal_id.is_some() { "proposal" } else { "user" }.into(),
        proposal_id: proposal_id.map(String::from),
        status: status.into(),
        created_at: rfc3339(&Zoned::now()),
        updated_at: rfc3339(&Zoned::now()),
        ..Default::default()
    };
    e.0.store.put_doc("bg_task", &task.id, &task).unwrap();
}

#[tokio::test]
async fn proposals_refresh_batches_bg_task_lookup_and_skips_irrelevant_filters() {
    let (e, _b, _d, _w) = rig(vec![]).await;
    let future = rfc3339(&(Zoned::now() + D::from_hours(48)));

    // With zero approved proposals, even an unfiltered read skips scanning bg_task documents.
    seed_proposal(&e, "prp_open_0", "open", future.clone(), None);
    seed_bg_task(&e, "tsk_user_0", None, "succeeded");
    e.0.store.reset_query_count();
    assert_eq!(e.proposals(None, None).unwrap().len(), 1);
    assert_eq!(e.0.store.query_count(), 0, "no bg_task scan when there are no approved proposals");

    // Seed 5 approved proposals backed by non-terminal bg_task documents.
    for i in 0..5usize {
        let pid = format!("prp_appr_{i:02}");
        seed_proposal(&e, &pid, "approved", future.clone(), Some(&format!("run_{i:02}")));
        seed_bg_task(&e, &format!("tsk_appr_{i:02}"), Some(&pid), "paused");
    }
    e.0.store.reset_query_count();
    let list_5 = e.proposals(None, None).unwrap();
    let queries_5 = e.0.store.query_count();
    assert_eq!(list_5.len(), 6);
    assert_eq!(queries_5, 1, "5 approved proposals must scan bg_task docs exactly once");

    // Grow to 50 approved proposals and extra bg_task documents: query count stays constant at 1.
    for i in 5..50usize {
        let pid = format!("prp_appr_{i:02}");
        seed_proposal(&e, &pid, "approved", future.clone(), Some(&format!("run_{i:02}")));
        seed_bg_task(&e, &format!("tsk_appr_{i:02}"), Some(&pid), "running");
    }
    for i in 0..20usize {
        seed_bg_task(&e, &format!("tsk_extra_{i:02}"), None, "succeeded");
    }
    e.0.store.reset_query_count();
    let list_50 = e.proposals(None, None).unwrap();
    let queries_50 = e.0.store.query_count();
    assert_eq!(list_50.len(), 51);
    assert_eq!(queries_50, queries_5, "bg_task query count must remain constant between 5 and 50 approved proposals");
    assert_eq!(queries_50, 1);

    // Filtered reads that cannot observe approved->done transitions perform zero bg_task scans.
    for (status, kind) in [(Some("open"), Some("proposal")), (Some("expired"), None), (Some("dismissed"), None)] {
        e.0.store.reset_query_count();
        let _ = e.proposals(status, kind).unwrap();
        assert_eq!(e.0.store.query_count(), 0, "proposals({status:?}, {kind:?}) must not scan bg_task docs");
    }

    // Single-proposal read on open/dismissed proposals performs zero bg_task scans; dismiss avoids trailing refresh.
    e.0.store.reset_query_count();
    assert_eq!(e.proposal("prp_open_0").unwrap().status, "open");
    assert_eq!(e.0.store.query_count(), 0, "Engine::proposal on open proposal must not scan bg_task docs");

    e.0.store.reset_query_count();
    let dismissed = e.proposal_dismiss("prp_open_0").unwrap();
    assert_eq!(dismissed.status, "dismissed");
    assert_eq!(e.0.store.query_count(), 0, "proposal_dismiss must not scan bg_task docs");

    e.0.store.reset_query_count();
    assert_eq!(e.proposal("prp_open_0").unwrap().status, "dismissed");
    assert_eq!(e.0.store.query_count(), 0, "Engine::proposal on dismissed proposal must not scan bg_task docs");
}

#[tokio::test]
async fn proposals_refresh_preserves_exact_transitions_for_expired_task_legacy_and_missing() {
    let (e, _b, _d, _w) = rig(vec![]).await;
    let future = rfc3339(&(Zoned::now() + D::from_hours(48)));
    let past = rfc3339(&(Zoned::now() - D::from_hours(2)));

    // 1. Expired open proposal.
    seed_proposal(&e, "prp_expired", "open", past.clone(), None);
    // 2. Task-backed approved proposals: terminal -> done, non-terminal -> stays approved.
    seed_proposal(&e, "prp_task_done", "approved", future.clone(), None);
    seed_bg_task(&e, "tsk_done", Some("prp_task_done"), "succeeded");
    seed_proposal(&e, "prp_task_running", "approved", future.clone(), None);
    seed_bg_task(&e, "tsk_running", Some("prp_task_running"), "running");
    // 3. Duplicate bg_task rows for the same proposal_id: first row in rowid order wins.
    seed_proposal(&e, "prp_dup_running_first", "approved", future.clone(), None);
    seed_bg_task(&e, "tsk_dup_a1", Some("prp_dup_running_first"), "running");
    seed_bg_task(&e, "tsk_dup_a2", Some("prp_dup_running_first"), "succeeded");
    seed_proposal(&e, "prp_dup_done_first", "approved", future.clone(), None);
    seed_bg_task(&e, "tsk_dup_b1", Some("prp_dup_done_first"), "failed");
    seed_bg_task(&e, "tsk_dup_b2", Some("prp_dup_done_first"), "running");
    // 4. Legacy run_id-backed proposals (no bg_task): active run stays approved, finished/absent run becomes done.
    e.0.runs.lock().unwrap().insert(
        "run_legacy_active".into(),
        RunHandle {
            session_id: None,
            cancel: tokio_util::sync::CancellationToken::new(),
            events: vec![],
            images: vec![],
            done: false,
            persisted: false,
            origin: None,
            ephemeral: false,
            user_msg_seq: None,
        },
    );
    seed_proposal(&e, "prp_legacy_active", "approved", future.clone(), Some("run_legacy_active"));
    seed_proposal(&e, "prp_legacy_done", "approved", future.clone(), Some("run_legacy_finished"));
    // 5. Missing-task proposal without run_id stays approved.
    seed_proposal(&e, "prp_missing_task", "approved", future.clone(), None);

    // Filtered open read expires prp_expired without scanning bg_task docs or transitioning approved proposals.
    e.0.store.reset_query_count();
    let open = e.proposals(Some("open"), Some("proposal")).unwrap();
    assert!(open.is_empty());
    assert_eq!(e.0.store.query_count(), 0);
    assert_eq!(e.0.store.proposal_get("prp_expired").unwrap().unwrap().status, "expired");
    assert_eq!(e.0.store.proposal_get("prp_task_done").unwrap().unwrap().status, "approved");

    // Full read refreshes all approved proposals in a single bg_task scan.
    e.0.store.reset_query_count();
    let all = e.proposals(None, None).unwrap();
    assert_eq!(e.0.store.query_count(), 1);
    let status_of = |id: &str| all.iter().find(|p| p.id == id).unwrap().status.as_str();
    assert_eq!(status_of("prp_expired"), "expired");
    assert_eq!(status_of("prp_task_done"), "done");
    assert_eq!(status_of("prp_task_running"), "approved");
    assert_eq!(status_of("prp_dup_running_first"), "approved");
    assert_eq!(status_of("prp_dup_done_first"), "done");
    assert_eq!(status_of("prp_legacy_active"), "approved");
    assert_eq!(status_of("prp_legacy_done"), "done");
    assert_eq!(status_of("prp_missing_task"), "approved");

    // Single-proposal read transitions only the targeted proposal (expired or approved->done).
    seed_proposal(&e, "prp_single_expired", "open", past, None);
    seed_proposal(&e, "prp_single_other_done", "approved", future.clone(), Some("run_other_finished"));
    e.0.store.reset_query_count();
    assert_eq!(e.proposal("prp_single_expired").unwrap().status, "expired");
    assert_eq!(e.0.store.query_count(), 0);
    assert_eq!(
        e.0.store.proposal_get("prp_single_other_done").unwrap().unwrap().status,
        "approved",
        "single-proposal read must not refresh unrelated approved proposals"
    );

    seed_proposal(&e, "prp_single_task_done", "approved", future, None);
    seed_bg_task(&e, "tsk_single_done", Some("prp_single_task_done"), "cancelled");
    e.0.store.reset_query_count();
    assert_eq!(e.proposal("prp_single_task_done").unwrap().status, "done");
    assert_eq!(e.0.store.query_count(), 1);
    assert_eq!(e.0.store.proposal_get("prp_single_other_done").unwrap().unwrap().status, "approved");
}
