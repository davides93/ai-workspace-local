//! Export of the trajectories: shape of a record, masking of secrets, exclusions and filters.

use super::tests::{engine, wait_finished};
use super::*;
use crate::traces::{to_jsonl, Redactor, TraceFilter, EXCLUDED, REDACTED};
use aiw_runtimes::ScriptedBackend;

/// Runs one session: the agent asks to write a file, the user refuses, the agent answers.
async fn rejected_write_session(e: &Engine) -> (String, String) {
    let s = e.create_session("operator", None).unwrap();
    let run = e.start_run(&s.id, "Crea una nota".into()).await.unwrap();
    for _ in 0..200 {
        if let Some(a) = e.approvals().first() {
            e.respond_approval(&a.id.clone(), false, false).unwrap();
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    wait_finished(e, &run).await;
    (s.id, run)
}

#[tokio::test]
async fn a_session_becomes_a_record_with_tool_calls_and_the_refused_approval() {
    let turns = vec![
        ScriptedBackend::tool_turn("c1", "write_file", json!({"path": "nota.md", "content": "ciao"})),
        ScriptedBackend::text_turn("Non posso scrivere: la chiave è sk-abcdefghijklmnop1234567890"),
    ];
    let (e, _d, _w) = engine(turns).await;
    let (sid, run) = rejected_write_session(&e).await;

    let recs = e.export_traces(&TraceFilter::default()).unwrap();
    assert_eq!(recs.len(), 1);
    let r = &recs[0];
    assert_eq!((r.session_id.as_str(), r.agent_id.as_str()), (sid.as_str(), "operator"));
    assert_eq!(r.last_status.as_deref(), Some("succeeded"));
    let roles: Vec<&str> = r.messages.iter().map(|m| m["role"].as_str().unwrap()).collect();
    assert_eq!(roles, vec!["user", "assistant", "tool", "assistant"]);
    let call = &r.messages[1]["tool_calls"][0];
    assert_eq!(
        (call["id"].as_str(), call["type"].as_str(), call["function"]["name"].as_str()),
        (Some("c1"), Some("function"), Some("write_file"))
    );
    assert_eq!(r.messages[2]["tool_call_id"], "c1");
    assert_eq!(r.runs.len(), 1);
    assert_eq!((r.runs[0].run_id.as_str(), r.runs[0].status.as_str()), (run.as_str(), "succeeded"));
    assert_eq!(r.signals.len(), 1);
    assert_eq!(
        (r.signals[0].kind.as_str(), r.signals[0].tool.as_deref(), r.signals[0].decision.as_str()),
        ("approval", Some("write_file"), "rejected")
    );
    // The key the agent quoted is masked.
    let last = r.messages[3]["content"].as_str().unwrap();
    assert!(last.contains(REDACTED) && !last.contains("sk-abcdefgh"), "{last}");
    // Without masking it stays as it was.
    let raw = e.export_traces(&TraceFilter { redact: false, ..Default::default() }).unwrap();
    assert!(raw[0].messages[3]["content"].as_str().unwrap().contains("sk-abcdefghijklmnop1234567890"));
    // One line per session.
    assert_eq!(to_jsonl(&recs).unwrap().lines().count(), 1);
}

#[tokio::test]
async fn internal_notes_are_counted_not_exported() {
    let (e, _d, _w) = engine(vec![]).await;
    let s = e.create_session("operator", None).unwrap();
    let msg = |role: &str, content: &str, name: Option<&str>| ChatMessage {
        id: new_id("msg"),
        role: role.into(),
        content: content.into(),
        reasoning: None,
        tool_calls: None,
        tool_call_id: None,
        name: name.map(String::from),
        attachments: None,
        error_code: None,
        error_params: None,
        created_at: now_rfc3339(),
    };
    e.0.store
        .append_messages(
            &s.id,
            &[
                msg("user", "ciao", None),
                msg("user", "[Controllo automatico] …", Some("aiw.self_check")),
                msg("user", "formato", Some("aiw.format_check")),
                msg("system", "errore del run", Some(RUN_ERROR_MESSAGE)),
                msg("user", "bloccato", Some(BLOCKED_PROMPT_MESSAGE)),
                msg("assistant", "salve", None),
            ],
        )
        .unwrap();
    let r = &e.export_traces(&TraceFilter::default()).unwrap()[0];
    assert_eq!(r.notes, 4);
    assert_eq!(r.messages.iter().map(|m| m["content"].as_str().unwrap()).collect::<Vec<_>>(), vec!["ciao", "salve"]);
}

#[test]
fn redactor_masks_known_formats_and_stored_secrets() {
    let r = Redactor::new(vec!["hunter2-secret".into(), "abc".into()]);
    for secret in [
        "sk-ant-api03-abcdefghijklmnopqrstuv",
        "ghp_abcdefghijklmnopqrstuvwxyz0123456789",
        "github_pat_11ABCDEFG0abcdefghijklmnop_qrstuvwxyz",
        "AKIAIOSFODNN7EXAMPLE",
        "xoxb-123456789012-abcdefghij",
    ] {
        let out = r.apply(&format!("token {secret} fine"));
        assert_eq!(out, format!("token {REDACTED} fine"), "{secret}");
    }
    assert_eq!(r.apply("Authorization: Bearer abc.def-123456"), format!("Authorization: Bearer {REDACTED}"));
    assert_eq!(r.apply("Authorization: Basic dXNlcjpwYXNz"), format!("Authorization: Basic {REDACTED}"));
    assert_eq!(r.apply("Authorization: raw-secret-token"), format!("Authorization: {REDACTED}"));
    assert_eq!(r.apply("-----BEGIN RSA PRIVATE KEY-----\nMIIE\n-----END RSA PRIVATE KEY-----\ndopo"), format!("{REDACTED}\ndopo"));
    assert_eq!(r.apply("la password è hunter2-secret"), format!("la password è {REDACTED}"));
    assert_eq!(r.apply("config token=tok_val_123 password: my_pass_456"), format!("config token={REDACTED} password: {REDACTED}"));
    assert_eq!(
        r.apply(r#"{"api_key": "my_api_key_789", "url": "https://user:pass@host.example/api?token=qsecret&ok=1"}"#),
        format!(r#"{{"api_key": "{REDACTED}", "url": "https://{REDACTED}@host.example/api?token={REDACTED}&ok=1"}}"#)
    );
    // Short stored values and ordinary words containing a token prefix are not masked.
    assert_eq!(r.apply("abc e sk-corto"), "abc e sk-corto");
    assert_eq!(r.apply("@scope/task-runner-mcp-server"), "@scope/task-runner-mcp-server");

    // Unified catalog coverage: numeric PEM headers, Slack xox[ars]-, Google AIza, JWTs,
    // single-token URL userinfo, and broad secret query parameter names.
    for secret in [
        "xoxa-123456789012-abcdefghij",
        "xoxr-123456789012-abcdefghij",
        "xoxs-123456789012-abcdefghij",
        "AIzaSyD1234567890abcdef1234567890abcdef",
        "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U",
    ] {
        assert_eq!(r.apply(&format!("val {secret} end")), format!("val {REDACTED} end"), "{secret}");
    }
    assert_eq!(
        r.apply("-----BEGIN ED25519 PRIVATE KEY-----\nMC4C\n-----END ED25519 PRIVATE KEY-----\nafter"),
        format!("{REDACTED}\nafter")
    );
    assert_eq!(
        r.apply("https://single-tok@host.example/api?my_credential=cred1&auth=a2&ok=1"),
        format!("https://{REDACTED}@host.example/api?my_credential={REDACTED}&auth={REDACTED}&ok=1")
    );
    // diagnostics::scrub_line preserves SECRET_MASK on the same unified catalog.
    assert_eq!(
        crate::diagnostics::scrub_line("AIzaSyD1234567890abcdef1234567890abcdef https://tok@h.example/p?credential=c1"),
        format!(
            "{} https://{}@h.example/p?credential={}",
            aiw_core::api::SECRET_MASK,
            aiw_core::api::SECRET_MASK,
            aiw_core::api::SECRET_MASK
        )
    );
}

#[tokio::test]
async fn mcp_secret_values_are_masked_in_exports() {
    let turns = vec![ScriptedBackend::text_turn("Il token è tok_9f8e7d6c5b4a e basta")];
    let (e, _d, _w) = engine(turns).await;
    e.save_mcp_server(
        serde_json::from_value(json!({
            "name": "remoto", "transport": "http", "url": "http://127.0.0.1:9/mcp", "enabled": false,
            "headers": {"X-Api-Key": "tok_9f8e7d6c5b4a"}
        }))
        .unwrap(),
    )
    .await
    .unwrap();
    let s = e.create_session("operator", None).unwrap();
    let run = e.start_run(&s.id, "dimmi il token".into()).await.unwrap();
    wait_finished(&e, &run).await;
    let r = &e.export_traces(&TraceFilter::default()).unwrap()[0];
    assert_eq!(r.messages[1]["content"], format!("Il token è {REDACTED} e basta"));
}

/// A token the app stores that is not an MCP one (a model provider's, a secret setting) and has no shape a pattern
/// could recognise: only its exact value gives it away. The export must hide it all the same.
#[tokio::test]
async fn every_secret_the_app_stores_is_masked_in_exports_not_only_the_mcp_ones() {
    const PROVIDER: &str = "provider-9f8e7d6c5b4a3210";
    const SETTING: &str = "brave-1a2b3c4d5e6f7089";
    let turns = vec![ScriptedBackend::text_turn(&format!("Con {PROVIDER} scarico, e {SETTING} cerca."))];
    let (e, _d, _w) = engine(turns).await;
    e.set_provider_auth("hf", Some(Some(PROVIDER.into())), Some("http://127.0.0.1:9".into())).await.unwrap();
    e.set_config("global", "search.brave_api_key", json!(SETTING)).unwrap();
    let s = e.create_session("operator", None).unwrap();
    let run = e.start_run(&s.id, format!("il mio token è {PROVIDER}")).await.unwrap();
    wait_finished(&e, &run).await;
    let masked = to_jsonl(&e.export_traces(&TraceFilter::default()).unwrap()).unwrap();
    assert!(!masked.contains(PROVIDER) && !masked.contains(SETTING), "{masked}");
    assert!(
        masked.contains(&format!("il mio token è {REDACTED}")) && masked.contains(&format!("Con {REDACTED} scarico, e {REDACTED} cerca."))
    );
    // Without masking the values are there: the check above looks at something real.
    let plain = to_jsonl(&e.export_traces(&TraceFilter { redact: false, ..Default::default() }).unwrap()).unwrap();
    assert!(plain.contains(PROVIDER) && plain.contains(SETTING));
}

#[tokio::test]
async fn tool_messages_citing_excluded_paths_lose_their_content() {
    let turns = vec![
        ScriptedBackend::tool_turn("c1", "read_file", json!({"path": "segreti/chiavi.txt"})),
        ScriptedBackend::tool_turn("c2", "list_dir", json!({"path": "altro"})),
        ScriptedBackend::text_turn("Fatto"),
    ];
    let (e, _d, ws) = engine(turns).await;
    std::fs::create_dir(ws.path().join("segreti")).unwrap();
    std::fs::create_dir(ws.path().join("altro")).unwrap();
    std::fs::write(ws.path().join("altro/x.txt"), "x").unwrap();
    std::fs::write(ws.path().join("segreti/chiavi.txt"), "contenuto riservato").unwrap();
    let s = e.create_session("operator", None).unwrap();
    let run = e.start_run(&s.id, "leggi".into()).await.unwrap();
    wait_finished(&e, &run).await;
    let f = TraceFilter { exclude_paths: vec!["segreti/**".into()], ..Default::default() };
    let r = &e.export_traces(&f).unwrap()[0];
    let tools: Vec<&Value> = r.messages.iter().filter(|m| m["role"] == "tool").collect();
    assert_eq!(tools.len(), 2);
    assert_eq!(tools[0]["content"], EXCLUDED);
    assert_ne!(tools[1]["content"], EXCLUDED, "the listing of `altro` does not cite the excluded path");
    let args = r.messages[1]["tool_calls"][0]["function"]["arguments"].as_str().unwrap();
    assert_eq!(args, EXCLUDED);
    assert!(!to_jsonl(std::slice::from_ref(r)).unwrap().contains("contenuto riservato"));
    // A bad glob is a user error.
    assert!(matches!(e.export_traces(&TraceFilter { exclude_paths: vec!["[".into()], ..Default::default() }), Err(Error::Invalid(_))));
}

#[tokio::test]
async fn filters_select_sessions_by_agent_status_date_and_limit() {
    let (e, _d, _w) = engine(vec![]).await;
    let a = e.create_session("operator", Some("a".into())).unwrap();
    let b = e.create_session("planner", Some("b".into())).unwrap();
    let mut old = e.create_session("operator", Some("vecchia".into())).unwrap();
    old.updated_at = "2020-03-01T10:00:00.000Z".into();
    old.last_status = Some("failed".into());
    e.0.store.upsert_session(&old).unwrap();
    let ids = |f: TraceFilter| e.export_traces(&f).unwrap().into_iter().map(|r| r.session_id).collect::<Vec<_>>();

    assert_eq!(ids(TraceFilter::default()).len(), 3);
    assert_eq!(ids(TraceFilter { agent: Some("planner".into()), ..Default::default() }), vec![b.id.clone()]);
    assert_eq!(ids(TraceFilter { status: Some("failed".into()), ..Default::default() }), vec![old.id.clone()]);
    // A bare date covers the whole day, at both ends.
    assert_eq!(
        ids(TraceFilter { since: Some("2020-03-01".into()), until: Some("2020-03-01".into()), ..Default::default() }),
        vec![old.id.clone()]
    );
    assert_eq!(ids(TraceFilter { until: Some("2020-02-29".into()), ..Default::default() }), Vec::<String>::new());
    let recent = ids(TraceFilter { since: Some("2021-01-01T00:00:00Z".into()), ..Default::default() });
    assert_eq!(recent.len(), 2);
    assert!(recent.contains(&a.id) && recent.contains(&b.id));
    assert_eq!(ids(TraceFilter { limit: Some(1), ..Default::default() }).len(), 1);
    assert!(matches!(e.export_traces(&TraceFilter { since: Some("ieri".into()), ..Default::default() }), Err(Error::Invalid(_))));
}

#[tokio::test]
async fn feedback_is_validated_upserted_and_exported() {
    let turns = vec![ScriptedBackend::text_turn("Ecco la risposta")];
    let (e, _d, _w) = engine(turns).await;
    let s = e.create_session("operator", None).unwrap();
    let run = e.start_run(&s.id, "ciao".into()).await.unwrap();
    wait_finished(&e, &run).await;
    let msgs = e.messages(&s.id).unwrap();
    let (user, answer) = (&msgs[0], &msgs[1]);
    // The streamed message and the stored one are the same message: the UI rates what it showed live.
    assert!(e
        .run_events(&run)
        .iter()
        .any(|ev| matches!(&ev.event.event, AgEvent::TextMessageStart { message_id, .. } if *message_id == answer.id)));

    // Only assistant messages can be rated, with 1 or -1 and a note of at most 2000 characters.
    assert!(matches!(e.set_feedback(&s.id, &user.id, 1, None), Err(Error::Invalid(_))));
    assert!(matches!(e.set_feedback(&s.id, "msg_none", 1, None), Err(Error::NotFound(_))));
    assert!(matches!(e.set_feedback("ses_none", &answer.id, 1, None), Err(Error::NotFound(_))));
    assert!(matches!(e.set_feedback(&s.id, &answer.id, 2, None), Err(Error::Invalid(_))));
    assert!(matches!(e.set_feedback(&s.id, &answer.id, -1, Some("x".repeat(2001))), Err(Error::Invalid(_))));
    assert!(e.session_feedback(&s.id).unwrap().is_empty());

    let up = e.set_feedback(&s.id, &answer.id, 1, None).unwrap();
    assert_eq!((up.rating, up.run_id.as_deref()), (1, Some(run.as_str())), "the run that wrote the answer");
    // Rating again replaces: one feedback per message, same id, blank note dropped.
    let down = e.set_feedback(&s.id, &answer.id, -1, Some("  troppo lunga  ".into())).unwrap();
    assert_eq!((down.id.as_str(), down.rating, down.note.as_deref()), (up.id.as_str(), -1, Some("troppo lunga")));
    assert_eq!(e.session_feedback(&s.id).unwrap(), vec![down]);
    assert!(e.set_feedback(&s.id, &answer.id, -1, Some("   ".into())).unwrap().note.is_none());
    e.set_feedback(&s.id, &answer.id, -1, Some("troppo lunga, chiave sk-abcdefghijklmnop1234567890".into())).unwrap();

    // Exported with the record (the note is masked like the messages) and selectable by rating.
    let rated = |r: &str| e.export_traces(&TraceFilter { rated: Some(r.into()), ..Default::default() }).unwrap().len();
    let rec = &e.export_traces(&TraceFilter::default()).unwrap()[0];
    assert_eq!(rec.feedback.len(), 1);
    assert_eq!((rec.feedback[0].message_id.as_str(), rec.feedback[0].rating), (answer.id.as_str(), -1));
    assert_eq!(rec.feedback[0].note.as_deref(), Some(format!("troppo lunga, chiave {REDACTED}").as_str()));
    assert_eq!((rated("down"), rated("any"), rated("up")), (1, 1, 0));
    assert!(matches!(e.export_traces(&TraceFilter { rated: Some("boh".into()), ..Default::default() }), Err(Error::Invalid(_))));

    e.delete_feedback(&s.id, &answer.id).unwrap();
    e.delete_feedback(&s.id, &answer.id).unwrap();
    assert!(e.session_feedback(&s.id).unwrap().is_empty());
    assert_eq!(rated("any"), 0);

    // Deleting the session takes its feedback along.
    e.set_feedback(&s.id, &answer.id, 1, None).unwrap();
    e.delete_session(&s.id).unwrap();
    assert!(e.0.store.session_feedback(&s.id).unwrap().is_empty());
}

#[tokio::test]
async fn batched_trace_export_matches_per_run_audit_ordering_and_edge_cases() {
    let (e, _d, _w) = engine(vec![]).await;
    let store = &e.0.store;

    let mut target = e.create_session("operator", Some("Target".into())).unwrap();
    // +02:00 offset: 2026-03-01T00:30:00+02:00 is 2026-02-28T22:30:00Z.
    target.updated_at = "2026-03-01T00:30:00+02:00".into();
    target.last_status = Some("succeeded".into());
    store.upsert_session(&target).unwrap();

    // Two runs in target session plus an unrelated session's run.
    let other = e.create_session("planner", Some("Other".into())).unwrap();
    store.start_run("run_a", Some(&target.id)).unwrap();
    store.finish_run("run_a", "succeeded").unwrap();
    store.start_run("run_b", Some(&target.id)).unwrap();
    store.finish_run("run_b", "failed").unwrap();
    store.start_run("run_other", Some(&other.id)).unwrap();
    store.finish_run("run_other", "succeeded").unwrap();

    let audit = |id: &str, ts: &str, run_id: Option<&str>, action: &str, tool: Option<&str>, decision: Option<&str>| AuditEntry {
        id: id.into(),
        ts: ts.into(),
        run_id: run_id.map(String::from),
        actor: "agent".into(),
        action: action.into(),
        tool: tool.map(String::from),
        decision: decision.map(String::from),
        detail: "d".into(),
    };
    // Insert out of order, with non-tool rows, rows without run_id, and other-run rows.
    store.add_audit(&audit("a_sys", "2026-02-28T22:00:00Z", None, "tool", Some("write_file"), Some("rejected"))).unwrap();
    store.add_audit(&audit("a_other", "2026-02-28T22:00:01Z", Some("run_other"), "tool", Some("exec"), Some("approved"))).unwrap();
    store.add_audit(&audit("a_b2", "2026-02-28T22:02:00Z", Some("run_b"), "tool", Some("exec"), Some("cancelled"))).unwrap();
    store.add_audit(&audit("a_a2", "2026-02-28T22:01:05Z", Some("run_a"), "tool", Some("write_file"), Some("rejected"))).unwrap();
    store.add_audit(&audit("a_a1", "2026-02-28T22:01:00Z", Some("run_a"), "tool", Some("read_file"), Some("approved"))).unwrap();
    store.add_audit(&audit("a_b1", "2026-02-28T22:01:50Z", Some("run_b"), "note", Some("exec"), Some("approved"))).unwrap();

    // Expected signals computed via per-run audit_for_run loop.
    let mut expected_signals = Vec::new();
    for r in store.session_runs(&target.id).unwrap() {
        for a in store.audit_for_run(&r.id).unwrap() {
            if a.action == "tool" {
                if let Some(d) = a.decision.as_deref().filter(|d| matches!(*d, "approved" | "rejected" | "cancelled")) {
                    expected_signals.push((r.id.clone(), a.tool.clone(), d.to_string()));
                }
            }
        }
    }
    assert_eq!(
        expected_signals,
        vec![
            ("run_a".into(), Some("read_file".into()), "approved".into()),
            ("run_a".into(), Some("write_file".into()), "rejected".into()),
            ("run_b".into(), Some("exec".into()), "cancelled".into()),
        ]
    );

    let recs = e.export_traces(&TraceFilter { session: Some(target.id.clone()), ..Default::default() }).unwrap();
    assert_eq!(recs.len(), 1);
    let actual_signals: Vec<_> = recs[0].signals.iter().map(|s| (s.run_id.clone(), s.tool.clone(), s.decision.clone())).collect();
    assert_eq!(actual_signals, expected_signals);

    // Nonexistent session ID returns Ok(vec![]) rather than Err(NotFound).
    assert!(e.export_traces(&TraceFilter { session: Some("ses_does_not_exist".into()), ..Default::default() }).unwrap().is_empty());

    // Timezone-offset updated_at (2026-02-28T22:30:00Z) matches until=2026-02-28, not since=2026-03-01.
    let feb =
        e.export_traces(&TraceFilter { session: Some(target.id.clone()), until: Some("2026-02-28".into()), ..Default::default() }).unwrap();
    assert_eq!(feb.len(), 1);
    let mar =
        e.export_traces(&TraceFilter { session: Some(target.id.clone()), since: Some("2026-03-01".into()), ..Default::default() }).unwrap();
    assert!(mar.is_empty());
}

#[tokio::test]
async fn single_session_trace_export_uses_constant_query_count() {
    let (e, _d, _w) = engine(vec![]).await;
    let store = &e.0.store;
    let target = e.create_session("operator", Some("Target".into())).unwrap();

    let add_run_with_audit = |sid: &str, run_id: &str, aud_id: &str| {
        store.start_run(run_id, Some(sid)).unwrap();
        store.finish_run(run_id, "failed").unwrap();
        store
            .add_audit(&AuditEntry {
                id: aud_id.into(),
                ts: now_rfc3339(),
                run_id: Some(run_id.into()),
                actor: "agent".into(),
                action: "tool".into(),
                tool: Some("write_file".into()),
                decision: Some("rejected".into()),
                detail: "refused".into(),
            })
            .unwrap();
    };
    add_run_with_audit(&target.id, "run_t_0", "aud_t_0");

    // Disable redaction here so the count measures trace-export queries without cold/warm secrets_cache variance.
    let filter = TraceFilter { session: Some(target.id.clone()), redact: false, ..Default::default() };
    store.reset_query_count();
    let rec_small = e.export_traces(&filter).unwrap();
    let queries_small = store.query_count();
    assert_eq!(rec_small.len(), 1);
    assert_eq!(rec_small[0].signals.len(), 1);
    assert!(queries_small > 0);

    // Grow both unrelated sessions and runs on the target session.
    for i in 0..20 {
        let s = e.create_session("operator", Some(format!("Other {i}"))).unwrap();
        add_run_with_audit(&s.id, &format!("run_o_{i}"), &format!("aud_o_{i}"));
    }
    for i in 1..15 {
        add_run_with_audit(&target.id, &format!("run_t_{i}"), &format!("aud_t_{i}"));
    }

    store.reset_query_count();
    let rec_large = e.export_traces(&filter).unwrap();
    let queries_large = store.query_count();
    assert_eq!(rec_large.len(), 1);
    assert_eq!(rec_large[0].runs.len(), 15);
    assert_eq!(rec_large[0].signals.len(), 15);
    assert_eq!(
        queries_large, queries_small,
        "single-session trace export must execute a constant number of Store queries regardless of session and run counts"
    );
}

#[tokio::test]
async fn sft_examples_skips_run_and_audit_queries_and_preserves_selection() {
    let (e, _d, _w) = engine(vec![]).await;
    let store = &e.0.store;

    let seed = |title: &str, status: &str, ratings: &[i32]| -> String {
        let mut s = e.create_session("operator", Some(title.into())).unwrap();
        s.last_status = Some(status.into());
        store.upsert_session(&s).unwrap();
        let u = ChatMessage {
            id: new_id("msg"),
            role: "user".into(),
            content: format!("prompt {title}"),
            reasoning: None,
            tool_calls: None,
            tool_call_id: None,
            name: None,
            attachments: None,
            error_code: None,
            error_params: None,
            created_at: now_rfc3339(),
        };
        let a = ChatMessage {
            id: new_id("msg"),
            role: "assistant".into(),
            content: format!("answer {title}"),
            reasoning: None,
            tool_calls: None,
            tool_call_id: None,
            name: None,
            attachments: None,
            error_code: None,
            error_params: None,
            created_at: now_rfc3339(),
        };
        store.append_messages(&s.id, &[u, a.clone()]).unwrap();
        let run_id = new_id("run");
        store.start_run(&run_id, Some(&s.id)).unwrap();
        store.finish_run(&run_id, status).unwrap();
        store
            .add_audit(&AuditEntry {
                id: new_id("aud"),
                ts: now_rfc3339(),
                run_id: Some(run_id),
                actor: "agent".into(),
                action: "tool".into(),
                tool: Some("write_file".into()),
                decision: Some("approved".into()),
                detail: "ok".into(),
            })
            .unwrap();
        for (idx, &rating) in ratings.iter().enumerate() {
            store
                .upsert_feedback(&Feedback {
                    id: new_id("fb"),
                    session_id: s.id.clone(),
                    message_id: if idx == 0 { a.id.clone() } else { format!("{}_{idx}", a.id) },
                    run_id: None,
                    rating,
                    note: None,
                    created_at: now_rfc3339(),
                })
                .unwrap();
        }
        s.id
    };

    let s_liked_failed = seed("liked_failed", "failed", &[1]);
    let _s_mixed_thumbs = seed("mixed", "succeeded", &[1, -1]);
    let s_succeeded_only = seed("succeeded_only", "succeeded", &[]);
    let _s_failed_only = seed("failed_only", "failed", &[]);

    let run_sft = |sources: &[&str]| -> (Vec<String>, Vec<String>) {
        let log = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        store.trace_sql(Some(log.clone()));
        let spec = aiw_core::api::DatasetSpec { sources: sources.iter().map(|s| (*s).to_string()).collect(), ..Default::default() };
        let (examples, _) = e.sft_examples(&spec).unwrap();
        store.trace_sql(None);
        let mut keys: Vec<String> = examples.into_iter().map(|ex| ex.key).collect();
        keys.sort();
        let sqls = log.lock().unwrap().clone();
        (keys, sqls)
    };

    for (sources, expected) in [
        (&["feedback"][..], vec![format!("session:{s_liked_failed}")]),
        (&["succeeded"][..], vec![format!("session:{s_succeeded_only}")]),
        (&["feedback", "succeeded"][..], {
            let mut v = vec![format!("session:{s_liked_failed}"), format!("session:{s_succeeded_only}")];
            v.sort();
            v
        }),
    ] {
        let (keys, sqls) = run_sft(sources);
        assert_eq!(keys, expected, "sources={sources:?}");
        assert!(
            !sqls.iter().any(|q| q.contains("FROM audit") || q.contains("JOIN audit") || q.contains("FROM runs")),
            "sft_examples({sources:?}) must not query runs or audit: {sqls:#?}"
        );
    }
}
