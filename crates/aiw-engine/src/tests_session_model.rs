//! The model of a conversation chosen from the chat: it wins over the agent's profile for the next runs and can be cleared.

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

#[tokio::test]
async fn the_chosen_model_is_used_by_the_next_runs_and_can_be_cleared() {
    let (e, _d, _w) = engine(vec![]).await;
    let base =
        ScriptedBackend::new(vec![ScriptedBackend::text_turn("dal principale"), ScriptedBackend::text_turn("ancora dal principale")]);
    let other = ScriptedBackend::new(vec![ScriptedBackend::text_turn("dal secondo")]);
    e.register_native_runtime("llama-embedded", Arc::new(base.clone()));
    e.register_native_runtime("ort-genai", Arc::new(other.clone()));
    e.save_profile(profile("grande", "ort-genai", "grande")).unwrap();
    let s = e.create_session("operator", None).unwrap();
    assert_eq!(s.profile, None);

    // Unknown profile: refused, nothing stored.
    assert!(e.set_session_profile(&s.id, Some("non-esiste")).is_err());
    assert_eq!(e.session(&s.id).unwrap().profile, None);

    let s = e.set_session_profile(&s.id, Some("grande")).unwrap();
    assert_eq!(s.profile.as_deref(), Some("grande"));
    assert_eq!(e.sessions().unwrap().iter().find(|x| x.id == s.id).unwrap().profile.as_deref(), Some("grande"));
    let run = e.start_run(&s.id, "ciao".into()).await.unwrap();
    wait_finished(&e, &run).await;
    assert_eq!(other.requests.lock().unwrap().len(), 1, "the chosen model answered");
    assert_eq!(base.requests.lock().unwrap().len(), 0);

    // Back to the agent's own profile.
    let s = e.set_session_profile(&s.id, None).unwrap();
    assert_eq!(s.profile, None);
}

#[tokio::test]
async fn a_team_session_refuses_a_model_of_its_own() {
    let (e, _d, _w) = engine(vec![]).await;
    e.save_profile(profile("grande", "llama-embedded", "grande")).unwrap();
    let team = e.teams().unwrap().into_iter().next();
    if let Some(t) = team {
        let s = e.create_session(&format!("{TEAM_PREFIX}{}", t.id), None).unwrap();
        assert!(e.set_session_profile(&s.id, Some("grande")).is_err());
    }
}

#[tokio::test]
async fn pinned_and_archived_timestamps_roundtrip() {
    let (e, _d, _w) = engine(vec![]).await;
    let s = e.create_session("operator", Some("Importante".into())).unwrap();
    assert_eq!(s.pinned_at, None);
    assert_eq!(s.archived_at, None);

    let s = e.set_session_pinned(&s.id, true).unwrap();
    assert!(s.pinned_at.is_some());
    assert_eq!(s.archived_at, None);
    let listed = e.sessions().unwrap();
    assert!(listed.iter().find(|x| x.id == s.id).unwrap().pinned_at.is_some());

    let s = e.set_session_archived(&s.id, true).unwrap();
    assert!(s.pinned_at.is_some());
    assert!(s.archived_at.is_some());
    assert!(!e.sessions().unwrap().iter().any(|x| x.id == s.id));
    assert!(e.sessions_filtered(None, true).unwrap().iter().any(|x| x.id == s.id));

    let s = e.set_session_pinned(&s.id, false).unwrap();
    assert_eq!(s.pinned_at, None);
    assert!(s.archived_at.is_some());
    let s = e.set_session_archived(&s.id, false).unwrap();
    assert_eq!(s.archived_at, None);

    assert!(matches!(e.set_session_pinned("ses_missing", true), Err(Error::NotFound(_))));
    assert!(matches!(e.set_session_archived("ses_missing", true), Err(Error::NotFound(_))));
}

#[tokio::test]
async fn engine_sessions_hides_proactive_sessions_by_default() {
    let (e, _d, _w) = engine(vec![]).await;
    let normal = e.create_session("operator", Some("Normale".into())).unwrap();
    let proactive = e.create_session(&format!("{}operator", proactive::PROACTIVE_PREFIX), Some("Proposta".into())).unwrap();

    let visible = e.sessions().unwrap();
    assert!(visible.iter().any(|x| x.id == normal.id));
    assert!(!visible.iter().any(|x| x.id == proactive.id));

    let exported = e.0.store.all_sessions().unwrap();
    assert!(exported.iter().any(|x| x.id == normal.id));
    assert!(exported.iter().any(|x| x.id == proactive.id));
}

#[tokio::test]
async fn the_chosen_approval_mode_overrides_session_and_can_be_cleared() {
    let (e, _d, _w) = engine(vec![]).await;
    let s = e.create_session("operator", None).unwrap();
    assert_eq!(s.mode, None);

    assert!(e.set_session_mode(&s.id, Some("invalid")).is_err());
    assert_eq!(e.session(&s.id).unwrap().mode, None);

    let s = e.set_session_mode(&s.id, Some("plan")).unwrap();
    assert_eq!(s.mode.as_deref(), Some("plan"));
    assert_eq!(e.sessions().unwrap().iter().find(|x| x.id == s.id).unwrap().mode.as_deref(), Some("plan"));

    let s = e.set_session_mode(&s.id, None).unwrap();
    assert_eq!(s.mode, None);
}

#[tokio::test]
async fn starting_a_new_run_supersedes_a_run_paused_on_ask_user() {
    let ask_turn = ScriptedBackend::tool_turn(
        "c1",
        "ask_user",
        serde_json::json!({
            "kind": "confirm",
            "message": "Procedo con il riordino?"
        }),
    );
    let follow_turn = ScriptedBackend::text_turn("Va bene, cambio argomento!");
    let (e, _d, _w) = engine(vec![ask_turn, follow_turn]).await;
    let s = e.create_session("assistant", None).unwrap();
    let origin = RunOrigin { owner: true, questions: true, secrets: true };
    let run1 = e.start_run_from(&s.id, "riordina i file".into(), None, None, vec![], Some(origin)).await.unwrap();

    // Wait until the first run pauses on the open question.
    for _ in 0..100 {
        if !e.questions().is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!(e.questions().len(), 1, "first run should pause on ask_user");

    // Sending a new message on the same session declines the open question and supersedes run1 without 409.
    let run2 = e.start_run(&s.id, "Anzi, parliamo d'altro".into()).await.expect("must supersede without Conflict");
    assert_ne!(run1, run2);
    wait_finished(&e, &run2).await;
    assert!(e.questions().is_empty(), "open question must be closed");

    let evs = e.run_events(&run1);
    assert!(
        evs.iter().any(|ev| matches!(&ev.event.event, AgEvent::Custom { name, value } if name == "aiw.question_resolved" && value["outcome"] == "declined")),
        "paused question must be resolved as declined before superseding"
    );
}

#[tokio::test]
async fn starting_a_new_run_declines_open_secret_request_before_starting_normal_turn() {
    let secret_turn = ScriptedBackend::tool_turn(
        "c1",
        "aiw_secret_request",
        serde_json::json!({
            "target": "setting:search.brave_api_key",
            "label": "Brave API key"
        }),
    );
    let follow_turn = ScriptedBackend::text_turn("Ok, saltiamo la chiave.");
    let (e, _d, _w) = engine(vec![secret_turn, follow_turn]).await;
    let s = e.create_session("assistant", None).unwrap();
    let origin = RunOrigin { owner: true, questions: true, secrets: true };
    let run1 = e.start_run_from(&s.id, "configura la ricerca".into(), None, None, vec![], Some(origin)).await.unwrap();

    for _ in 0..100 {
        if !e.secret_requests().is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!(e.secret_requests().len(), 1, "first run should pause on aiw_secret_request");

    // Free-text turn during an open secret prompt must decline the secret request and start a normal chat turn.
    let run2 = e.start_run(&s.id, "Lascia stare la chiave, fai altro".into()).await.expect("must supersede without Conflict");
    assert_ne!(run1, run2);
    wait_finished(&e, &run2).await;
    assert!(e.secret_requests().is_empty(), "secret request must be closed");

    let evs = e.run_events(&run1);
    assert!(
        evs.iter().any(|ev| matches!(&ev.event.event, AgEvent::Custom { name, value } if name == "aiw.secret_resolved" && value["outcome"] == "declined")),
        "paused secret request must be resolved as declined"
    );
}
