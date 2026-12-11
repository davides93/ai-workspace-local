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
async fn pinned_and_archived_flags_roundtrip_and_clean_up_on_delete() {
    let (e, _d, _w) = engine(vec![]).await;
    let s = e.create_session("operator", Some("Importante".into())).unwrap();
    assert_eq!(s.pinned, None);
    assert_eq!(s.archived, None);

    // Pinning and archiving persist via the documents table and appear in both session() and sessions().
    let s = e.set_session_pinned(&s.id, true).unwrap();
    assert_eq!(s.pinned, Some(true));
    assert_eq!(s.archived, None);
    let listed = e.sessions().unwrap();
    assert_eq!(listed.iter().find(|x| x.id == s.id).unwrap().pinned, Some(true));

    let s = e.set_session_archived(&s.id, true).unwrap();
    assert_eq!(s.pinned, Some(true));
    assert_eq!(s.archived, Some(true));
    let listed = e.sessions().unwrap();
    assert_eq!(listed.iter().find(|x| x.id == s.id).unwrap().archived, Some(true));

    // Clearing removes the optional flags cleanly.
    let s = e.set_session_pinned(&s.id, false).unwrap();
    assert_eq!(s.pinned, None);
    assert_eq!(s.archived, Some(true));
    let s = e.set_session_archived(&s.id, false).unwrap();
    assert_eq!(s.archived, None);

    // Setting flags on an unknown session returns NotFound.
    assert!(matches!(e.set_session_pinned("ses_missing", true), Err(Error::NotFound(_))));
    assert!(matches!(e.set_session_archived("ses_missing", true), Err(Error::NotFound(_))));

    // Deleting the session cleans up its stored flag documents.
    e.set_session_pinned(&s.id, true).unwrap();
    e.set_session_archived(&s.id, true).unwrap();
    e.delete_session(&s.id).unwrap();
    assert_eq!(e.0.store.get_doc::<bool>("session_pinned", &s.id).unwrap(), None);
    assert_eq!(e.0.store.get_doc::<bool>("session_archived", &s.id).unwrap(), None);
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
