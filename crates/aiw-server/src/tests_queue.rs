use super::tests::app;
use super::*;
use base64::Engine as _;

#[tokio::test]
async fn session_queue_rest_crud_and_send_now() {
    let (app, e, _d, _w) = app().await;

    // Create a saved session.
    let (st, created) = dispatch(app.clone(), "POST", "/api/sessions", Some(json!({"agent_id": "operator", "title": "Queue REST"}))).await;
    assert_eq!(st, 200, "{created}");
    let sid = created["id"].as_str().unwrap().to_string();

    // Initially empty.
    let (st, list) = dispatch(app.clone(), "GET", &format!("/api/sessions/{sid}/queue"), None).await;
    assert_eq!(st, 200, "{list}");
    assert_eq!(list.as_array().unwrap().len(), 0);

    // Enqueue with attachment + knowledge + thinking + web_search.
    let att_b64 = base64::engine::general_purpose::STANDARD.encode(b"queue attachment");
    let (st, item1) = dispatch(
        app.clone(),
        "POST",
        &format!("/api/sessions/{sid}/queue"),
        Some(json!({
            "input": "Follow up 1",
            "attachments": [{"name": "a.txt", "mime": "text/plain", "data": att_b64}],
            "knowledge_collections": ["col-1"],
            "thinking": "deep",
            "web_search": "on"
        })),
    )
    .await;
    assert_eq!(st, 200, "{item1}");
    let id1 = item1["id"].as_str().unwrap().to_string();
    assert_eq!(item1["seq"].as_i64(), Some(1));
    assert_eq!(item1["attachments"][0]["name"].as_str(), Some("a.txt"));

    // Enqueue second item.
    let (st, item2) = dispatch(app.clone(), "POST", &format!("/api/sessions/{sid}/queue"), Some(json!({"input": "Follow up 2"}))).await;
    assert_eq!(st, 200, "{item2}");
    let id2 = item2["id"].as_str().unwrap().to_string();

    // Invalid empty enqueue returns 400.
    let (st, err) = dispatch(app.clone(), "POST", &format!("/api/sessions/{sid}/queue"), Some(json!({"input": "   "}))).await;
    assert_eq!(st, 400, "{err}");

    // Patch item1.
    let (st, patched) =
        dispatch(app.clone(), "PATCH", &format!("/api/sessions/{sid}/queue/{id1}"), Some(json!({"input": "Follow up 1 edited"}))).await;
    assert_eq!(st, 200, "{patched}");
    assert_eq!(patched["input"].as_str(), Some("Follow up 1 edited"));

    // Delete item2.
    let (st, del) = dispatch(app.clone(), "DELETE", &format!("/api/sessions/{sid}/queue/{id2}"), None).await;
    assert_eq!(st, 200, "{del}");

    // List shows only edited item1.
    let (st, list) = dispatch(app.clone(), "GET", &format!("/api/sessions/{sid}/queue"), None).await;
    assert_eq!(st, 200, "{list}");
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!(list[0]["input"].as_str(), Some("Follow up 1 edited"));

    // Send now dispatches item1 and empties the queue.
    let (st, sent) = dispatch(app.clone(), "POST", &format!("/api/sessions/{sid}/queue/{id1}/send-now"), None).await;
    assert_eq!(st, 200, "{sent}");
    let run_id = sent["run_id"].as_str().unwrap();
    for _ in 0..200 {
        if e.run_done(run_id) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(e.run_done(run_id));

    let (st, list_after) = dispatch(app.clone(), "GET", &format!("/api/sessions/{sid}/queue"), None).await;
    assert_eq!(st, 200, "{list_after}");
    assert!(list_after.as_array().unwrap().is_empty());
}

#[tokio::test]
async fn a_null_in_the_edit_of_a_queued_message_clears_the_setting() {
    let (app, _e, _d, _w) = app().await;
    let (_, created) = dispatch(app.clone(), "POST", "/api/sessions", Some(json!({"agent_id": "operator"}))).await;
    let sid = created["id"].as_str().unwrap().to_string();
    let body = json!({"input": "hi", "thinking": "deep", "web_search": "on"});
    let (_, item) = dispatch(app.clone(), "POST", &format!("/api/sessions/{sid}/queue"), Some(body)).await;
    let path = format!("/api/sessions/{sid}/queue/{}", item["id"].as_str().unwrap());
    let (st, same) = dispatch(app.clone(), "PATCH", &path, Some(json!({"input": "hi"}))).await;
    assert_eq!((st, &same["thinking"], &same["web_search"]), (200, &json!("deep"), &json!("on")));
    let (st, cleared) = dispatch(app.clone(), "PATCH", &path, Some(json!({"input": "hi", "thinking": null}))).await;
    assert_eq!((st, &cleared["thinking"], &cleared["web_search"]), (200, &Value::Null, &json!("on")));
}
