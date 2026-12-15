//! Lessons over HTTP: reflection on request, the list, approval and rejection.

use super::*;
use aiw_runtimes::ScriptedBackend;
use std::sync::Arc;

#[tokio::test]
async fn a_lesson_is_proposed_listed_edited_approved_or_rejected() {
    let (app, e, data, _w) = super::tests::app().await;
    let lesson = |kind: &str, title: &str| {
        ScriptedBackend::text_turn(
            &json!({"kind": kind, "title": title, "content": "Controlla sempre la cartella.", "reason": "serve"}).to_string(),
        )
    };
    e.register_native_runtime(
        "llama-embedded",
        Arc::new(ScriptedBackend::new(vec![
            ScriptedBackend::text_turn("Fatto"),
            lesson("skill", "Controlla la cartella"),
            lesson("memory", "Nota"),
        ])),
    );
    let (_, ses) = dispatch(app.clone(), "POST", "/api/sessions", Some(json!({"agent_id": "planner"}))).await;
    let sid = ses["id"].as_str().unwrap().to_string();
    let (_, run) = dispatch(app.clone(), "POST", &format!("/api/sessions/{sid}/runs"), Some(json!({"input": "Ciao"}))).await;
    for _ in 0..200 {
        if e.run_done(run["run_id"].as_str().unwrap()) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    tokio::time::sleep(Duration::from_millis(150)).await;

    let (st, a) = dispatch(app.clone(), "POST", &format!("/api/sessions/{sid}/reflect"), None).await;
    assert_eq!(st, 200, "{a}");
    assert_eq!((a["status"].as_str(), a["kind"].as_str(), a["session_id"].as_str()), (Some("pending"), Some("skill"), Some(sid.as_str())));
    let (st, b) = dispatch(app.clone(), "POST", &format!("/api/sessions/{sid}/reflect"), Some(json!({}))).await;
    assert_eq!(st, 200, "{b}");
    assert_eq!(dispatch(app.clone(), "POST", "/api/sessions/none/reflect", None).await.0, 404);

    let (_, all) = dispatch(app.clone(), "GET", "/api/lessons", None).await;
    assert_eq!(all.as_array().unwrap().len(), 2);
    let (_, pending) = dispatch(app.clone(), "GET", "/api/lessons?status=pending", None).await;
    assert_eq!(pending.as_array().unwrap().len(), 2);
    assert_eq!(dispatch(app.clone(), "GET", "/api/lessons?status=boh", None).await.0, 400);

    let id_a = a["id"].as_str().unwrap();
    let (st, done) = dispatch(
        app.clone(),
        "POST",
        &format!("/api/lessons/{id_a}/approve"),
        Some(json!({"title": "Controlla la cartella 2", "content": "Passi nuovi."})),
    )
    .await;
    assert_eq!(st, 200, "{done}");
    assert_eq!(
        (done["status"].as_str(), done["title"].as_str(), done["content"].as_str()),
        (Some("approved"), Some("Controlla la cartella 2"), Some("Passi nuovi."))
    );
    let skill = std::fs::read_to_string(data.path().join("skills/controlla-la-cartella-2/SKILL.md")).unwrap();
    assert!(skill.contains("Passi nuovi."), "{skill}");
    assert_eq!(dispatch(app.clone(), "POST", &format!("/api/lessons/{id_a}/approve"), None).await.0, 409);
    assert_eq!(dispatch(app.clone(), "POST", &format!("/api/lessons/{id_a}/reject"), None).await.0, 409);
    assert_eq!(dispatch(app.clone(), "POST", &format!("/api/lessons/{id_a}/approve"), Some(json!({"title": " "}))).await.0, 409);

    let id_b = b["id"].as_str().unwrap();
    assert_eq!(dispatch(app.clone(), "POST", &format!("/api/lessons/{id_b}/approve"), Some(json!({"title": " "}))).await.0, 400);
    let (st, rejected) = dispatch(app.clone(), "POST", &format!("/api/lessons/{id_b}/reject"), None).await;
    assert_eq!((st, rejected["status"].as_str()), (200, Some("rejected")));
    assert!(!data.path().join("AGENTS.md").exists());
    assert_eq!(dispatch(app.clone(), "POST", "/api/lessons/les_none/reject", None).await.0, 404);
    let (_, left) = dispatch(app, "GET", "/api/lessons?status=pending", None).await;
    assert!(left.as_array().unwrap().is_empty());
}

#[tokio::test]
async fn a_device_token_cannot_approve_lessons_but_can_list_and_reject_them() {
    use super::tests_security::{fixture, req, send, LAN, LOOPBACK};

    let lesson = |kind: &str, title: &str| {
        ScriptedBackend::text_turn(&json!({"kind": kind, "title": title, "content": "Contenuto iniziale.", "reason": "serve"}).to_string())
    };
    let (app, e, data, _w) =
        fixture(vec![ScriptedBackend::text_turn("Fatto"), lesson("memory", "Nota di sistema"), lesson("skill", "Skill di prova")]).await;

    let (_, ses) = dispatch(app.clone(), "POST", "/api/sessions", Some(json!({"agent_id": "planner"}))).await;
    let sid = ses["id"].as_str().unwrap().to_string();
    let (_, run) = dispatch(app.clone(), "POST", &format!("/api/sessions/{sid}/runs"), Some(json!({"input": "Ciao"}))).await;
    for _ in 0..200 {
        if e.run_done(run["run_id"].as_str().unwrap()) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    tokio::time::sleep(Duration::from_millis(150)).await;

    let (st, mem) = dispatch(app.clone(), "POST", &format!("/api/sessions/{sid}/reflect"), None).await;
    assert_eq!(st, 200, "{mem}");
    let (st, sk) = dispatch(app.clone(), "POST", &format!("/api/sessions/{sid}/reflect"), None).await;
    assert_eq!(st, 200, "{sk}");
    let mem_id = mem["id"].as_str().unwrap().to_string();
    let sk_id = sk["id"].as_str().unwrap().to_string();

    let dev = e.create_api_token("Telefono", "device", None, None, None).unwrap().token;
    let auth = format!("Bearer {dev}");
    let lan_headers = [("host", "192.168.1.5:7777"), ("authorization", auth.as_str())];
    let loopback_headers = [("host", "127.0.0.1:7777"), ("authorization", auth.as_str())];

    // A paired device can still list pending lessons.
    let (st, _, listed) = send(&app, req("GET", "/api/lessons", Some(LAN), &lan_headers, None)).await;
    assert_eq!(st, StatusCode::OK, "{listed}");
    assert_eq!(listed.as_array().unwrap().len(), 2);

    // Approving either a memory or a skill lesson with a Device token is rejected with 403
    // (over LAN or loopback, and with or without a trailing slash) and writes nothing to disk.
    let mem_payload = json!({"title": "Canary Memory Lesson", "content": "INERT_AGENTS_MD_CANARY"});
    let (st, _, body) =
        send(&app, req("POST", &format!("/api/lessons/{mem_id}/approve"), Some(LOOPBACK), &loopback_headers, Some(mem_payload.clone())))
            .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{body}");

    let (st, _, body) =
        send(&app, req("POST", &format!("/api/lessons/{mem_id}/approve/"), Some(LAN), &lan_headers, Some(mem_payload))).await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{body}");

    let sk_payload = json!({"title": "Canary Skill Lesson", "content": "INERT_SKILL_MD_CANARY"});
    let (st, _, body) = send(&app, req("POST", &format!("/api/lessons/{sk_id}/approve"), Some(LAN), &lan_headers, Some(sk_payload))).await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{body}");

    let skills_empty = |root: &std::path::Path| {
        let dir = root.join("skills");
        !dir.exists() || std::fs::read_dir(&dir).unwrap().next().is_none()
    };

    assert!(!data.path().join("AGENTS.md").exists(), "AGENTS.md must not be created");
    assert!(skills_empty(data.path()), "skills/ must remain empty");

    // Rejecting a lesson with a Device token still succeeds and writes nothing to disk.
    let (st, _, rejected) = send(&app, req("POST", &format!("/api/lessons/{sk_id}/reject"), Some(LAN), &lan_headers, None)).await;
    assert_eq!(st, StatusCode::OK, "{rejected}");
    assert_eq!(rejected["status"].as_str(), Some("rejected"));
    assert!(!data.path().join("AGENTS.md").exists());
    assert!(skills_empty(data.path()));

    // An owner token over TLS can still approve the remaining pending lesson.
    let owner_auth = format!("Bearer {}", e.token());
    let owner_headers = [("host", "192.168.1.5:7777"), ("authorization", owner_auth.as_str())];
    let mut r = req("POST", &format!("/api/lessons/{mem_id}/approve"), Some(LAN), &owner_headers, None);
    r.extensions_mut().insert(security::TlsConn);
    let (st, _, approved) = send(&app, r).await;
    assert_eq!(st, StatusCode::OK, "{approved}");
    assert_eq!(approved["status"].as_str(), Some("approved"));
    assert!(data.path().join("AGENTS.md").exists());
}
