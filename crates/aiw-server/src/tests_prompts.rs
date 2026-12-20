//! Saved prompt library CRUD routes over HTTP (`/api/prompts`).

use super::*;

#[tokio::test]
async fn prompt_crud_and_duplicate_slug_rejection() {
    let (app, _e, _d, _w) = super::tests::app().await;

    // Initially empty.
    let (st, list) = dispatch(app.clone(), "GET", "/api/prompts", None).await;
    assert_eq!(st, 200, "{list}");
    assert_eq!(list, json!([]));

    // Create a prompt with variables and tags.
    let (st, created) = dispatch(
        app.clone(),
        "POST",
        "/api/prompts",
        Some(json!({
            "slug": "summarize",
            "title": "Summarize PDF folder",
            "description": "Scan a local directory and summarize PDFs.",
            "body": "Summarize PDFs in {{folder}} with a {{tone}} tone.",
            "tags": ["pdf", "docs", "PDF"],
            "pinned": true
        })),
    )
    .await;
    assert_eq!(st, 200, "{created}");
    let id = created["id"].as_str().unwrap().to_string();
    assert_eq!(created["slug"], "summarize");
    assert_eq!(created["title"], "Summarize PDF folder");
    assert_eq!(created["pinned"], true);
    assert_eq!(created["tags"], json!(["pdf", "docs"]));
    assert!(!created["updated_at"].as_str().unwrap().is_empty());

    // Duplicate slug is rejected with 409.
    let (st, dup) = dispatch(
        app.clone(),
        "POST",
        "/api/prompts",
        Some(json!({
            "slug": "summarize",
            "title": "Another summarize",
            "body": "Other body"
        })),
    )
    .await;
    assert_eq!(st, 409, "{dup}");

    // Invalid (uppercase / whitespace) slug is rejected with 400.
    let (st, bad) = dispatch(
        app.clone(),
        "POST",
        "/api/prompts",
        Some(json!({
            "slug": "Summarize",
            "title": "Bad slug",
            "body": "Body"
        })),
    )
    .await;
    assert_eq!(st, 400, "{bad}");

    // Create a second prompt (unpinned).
    let (st, second) = dispatch(
        app.clone(),
        "POST",
        "/api/prompts",
        Some(json!({
            "slug": "meeting-brief",
            "title": "Meeting brief",
            "body": "Draft a brief in {{tone}} tone."
        })),
    )
    .await;
    assert_eq!(st, 200, "{second}");
    let second_id = second["id"].as_str().unwrap().to_string();

    // GET returns pinned first.
    let (st, list) = dispatch(app.clone(), "GET", "/api/prompts", None).await;
    assert_eq!(st, 200, "{list}");
    let arr = list.as_array().unwrap();
    assert_eq!(arr.len(), 2);
    assert_eq!(arr[0]["slug"], "summarize");
    assert_eq!(arr[1]["slug"], "meeting-brief");

    // PATCH with conflicting slug is rejected with 409.
    let (st, conflict) = dispatch(app.clone(), "PATCH", &format!("/api/prompts/{second_id}"), Some(json!({"slug": "summarize"}))).await;
    assert_eq!(st, 409, "{conflict}");

    // PATCH updating title, slug, and pinned succeeds.
    let (st, patched) = dispatch(
        app.clone(),
        "PATCH",
        &format!("/api/prompts/{second_id}"),
        Some(json!({"slug": "agenda-brief", "title": "Agenda brief", "pinned": true})),
    )
    .await;
    assert_eq!(st, 200, "{patched}");
    assert_eq!(patched["slug"], "agenda-brief");
    assert_eq!(patched["title"], "Agenda brief");
    assert_eq!(patched["pinned"], true);

    // PATCH with same slug (self) succeeds.
    let (st, self_patch) =
        dispatch(app.clone(), "PATCH", &format!("/api/prompts/{id}"), Some(json!({"slug": "summarize", "pinned": false}))).await;
    assert_eq!(st, 200, "{self_patch}");
    assert_eq!(self_patch["pinned"], false);

    // DELETE removes prompt, second DELETE returns 404.
    let (st, _) = dispatch(app.clone(), "DELETE", &format!("/api/prompts/{id}"), None).await;
    assert_eq!(st, 204);
    let (st, _) = dispatch(app.clone(), "DELETE", &format!("/api/prompts/{id}"), None).await;
    assert_eq!(st, 404);

    // Only second prompt remains.
    let (st, list) = dispatch(app.clone(), "GET", "/api/prompts", None).await;
    assert_eq!(st, 200, "{list}");
    let arr = list.as_array().unwrap();
    assert_eq!(arr.len(), 1);
    assert_eq!(arr[0]["slug"], "agenda-brief");
}

#[tokio::test]
async fn a_device_token_reads_the_library_but_only_the_owner_writes_it_and_the_body_is_bounded() {
    use super::tests_security::{fixture, req, send, LAN};
    let (app, e, _d, _w) = fixture(vec![]).await;
    let dev = e.create_api_token("Telefono", "device", None, None, None).unwrap().token;
    let auth = format!("Bearer {dev}");
    let hdr = [("host", "192.168.1.5:7777"), ("authorization", auth.as_str())];

    let created = e
        .prompt_create(aiw_core::api::SavedPromptCreate {
            slug: "riassumi".into(),
            title: "Riassumi".into(),
            body: "Riassumi: {{testo}}".into(),
            ..Default::default()
        })
        .unwrap();

    let (st, _, body) = send(&app, req("GET", "/api/prompts", Some(LAN), &hdr, None)).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body.as_array().unwrap().len(), 1);

    let new = json!({"slug": "nuovo", "title": "Nuovo", "body": "x"});
    let (st, _, body) = send(&app, req("POST", "/api/prompts", Some(LAN), &hdr, Some(new))).await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{body}");
    let (st, _, body) =
        send(&app, req("PATCH", &format!("/api/prompts/{}", created.id), Some(LAN), &hdr, Some(json!({"body": "cambiato"})))).await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{body}");
    let (st, _, body) = send(&app, req("DELETE", &format!("/api/prompts/{}", created.id), Some(LAN), &hdr, None)).await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(e.prompts().unwrap().len(), 1);
    assert_eq!(e.prompts().unwrap()[0].body, "Riassumi: {{testo}}");

    // The owner (loopback) writes, within the length limit.
    let owner = [("host", "127.0.0.1:7777")];
    let long = "x".repeat(32_001);
    let (st, _, body) = send(
        &app,
        req("POST", "/api/prompts", Some([127, 0, 0, 1]), &owner, Some(json!({"slug": "lungo", "title": "Lungo", "body": long}))),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");
    let (st, _, body) = send(
        &app,
        req("PATCH", &format!("/api/prompts/{}", created.id), Some([127, 0, 0, 1]), &owner, Some(json!({"body": "y".repeat(32_001)}))),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");
    let (st, _, body) = send(
        &app,
        req("POST", "/api/prompts", Some([127, 0, 0, 1]), &owner, Some(json!({"slug": "ok", "title": "Ok", "body": "x".repeat(32_000)}))),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
}
