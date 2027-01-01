//! Workspace SSE event stream (`GET /api/events`): auth & scope enforcement, owner-only topic filtering,
//! lightweight payload guarantee, and lagged-subscriber wildcard recovery.

use super::tests_security::{fixture, req, LAN};
use super::*;
use aiw_engine::WorkspaceTopic;
use http_body_util::BodyExt;

fn parse_sse_json_frames(buf: &str) -> Vec<Value> {
    let complete = buf.rfind('\n').map_or("", |i| &buf[..i]);
    complete
        .lines()
        .filter_map(|l| l.strip_prefix("data:"))
        .map(|d| serde_json::from_str(d.trim()).unwrap_or_else(|e| panic!("invalid SSE JSON ({e}): {d}")))
        .collect()
}

async fn read_events_until(body: &mut axum::body::Body, pred: impl Fn(&[Value]) -> bool) -> Vec<Value> {
    let mut text = String::new();
    let fut = async {
        loop {
            let events = parse_sse_json_frames(&text);
            if pred(&events) {
                return events;
            }
            match body.frame().await {
                Some(Ok(frame)) => {
                    if let Ok(data) = frame.into_data() {
                        text.push_str(&String::from_utf8_lossy(&data));
                    }
                }
                _ => return parse_sse_json_frames(&format!("{text}\n")),
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(5), fut).await.unwrap_or_else(|_| panic!("timed out waiting for workspace SSE events"))
}

#[tokio::test]
async fn events_stream_requires_device_or_owner_scope() {
    let (app, e, _d, _w) = fixture(vec![]).await;
    let dev = e.create_api_token("Phone", "device", None, None, None).unwrap().token;
    let gw = e.create_api_token("App", "gateway", None, None, None).unwrap().token;

    // Unauthenticated from LAN is rejected.
    let res =
        tower::ServiceExt::oneshot(app.clone(), req("GET", "/api/events", Some(LAN), &[("host", "192.168.1.5:7777")], None)).await.unwrap();
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);

    // Gateway token is rejected (requires DEVICE).
    let auth_gw = format!("Bearer {gw}");
    let res = tower::ServiceExt::oneshot(
        app.clone(),
        req("GET", "/api/events", Some(LAN), &[("host", "192.168.1.5:7777"), ("authorization", &auth_gw)], None),
    )
    .await
    .unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN);

    // Device token via ?token= query parameter succeeds.
    let uri = format!("/api/events?token={dev}");
    let res = tower::ServiceExt::oneshot(app.clone(), req("GET", &uri, Some(LAN), &[("host", "192.168.1.5:7777")], None)).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
}

#[tokio::test]
async fn events_stream_owner_receives_all_topics_with_topic_and_ts_only() {
    let (app, e, _d, _w) = fixture(vec![]).await;
    let res = tower::ServiceExt::oneshot(app.clone(), req("GET", "/api/events", None, &[], None)).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let mut body = res.into_body();

    // Wait for initial `: connected` frame so the broadcast subscription is active.
    let first = tokio::time::timeout(Duration::from_secs(2), body.frame()).await.unwrap().unwrap().unwrap();
    let first_str = String::from_utf8_lossy(first.data_ref().unwrap());
    assert!(first_str.contains(": connected"), "expected initial comment frame, got: {first_str:?}");

    e.notify(WorkspaceTopic::Approvals);
    e.notify(WorkspaceTopic::Browser);
    e.notify(WorkspaceTopic::BrowserView);
    e.notify(WorkspaceTopic::Channels);
    e.notify(WorkspaceTopic::System);

    let events = read_events_until(&mut body, |evs| evs.len() >= 5).await;
    let topics: Vec<&str> = events.iter().map(|v| v["topic"].as_str().unwrap()).collect();
    assert_eq!(topics, vec!["approvals", "browser", "browser_view", "channels", "system"]);
    for ev in &events {
        let obj = ev.as_object().unwrap();
        assert_eq!(obj.len(), 2, "event must only contain topic and ts: {ev}");
        assert!(obj["ts"].as_u64().unwrap() > 0);
    }
}

#[tokio::test]
async fn events_stream_device_filters_out_owner_only_topics() {
    let (app, e, _d, _w) = fixture(vec![]).await;
    let dev = e.create_api_token("Phone", "device", None, None, None).unwrap().token;
    let uri = format!("/api/events?token={dev}");
    let res = tower::ServiceExt::oneshot(app.clone(), req("GET", &uri, Some(LAN), &[("host", "192.168.1.5:7777")], None)).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let mut body = res.into_body();

    let _ = tokio::time::timeout(Duration::from_secs(2), body.frame()).await.unwrap().unwrap().unwrap();

    // Emit owner-only topics interleaved with device-visible topics.
    e.notify(WorkspaceTopic::Browser);
    e.notify(WorkspaceTopic::Approvals);
    e.notify(WorkspaceTopic::BrowserView);
    e.notify(WorkspaceTopic::Questions);
    e.notify(WorkspaceTopic::Channels);
    e.notify(WorkspaceTopic::Contexts);
    e.notify(WorkspaceTopic::Mesh);
    e.notify(WorkspaceTopic::SecretRequests);
    e.notify(WorkspaceTopic::McpElicitations);
    e.notify(WorkspaceTopic::EmailDrafts);
    e.notify(WorkspaceTopic::Lessons);
    e.notify(WorkspaceTopic::Audit);
    e.notify(WorkspaceTopic::Memories);
    e.notify(WorkspaceTopic::Kb);
    e.notify(WorkspaceTopic::Train);
    e.notify(WorkspaceTopic::System);

    let events = read_events_until(&mut body, |evs| evs.iter().any(|v| v["topic"] == "system")).await;
    let topics: Vec<&str> = events.iter().map(|v| v["topic"].as_str().unwrap()).collect();
    assert_eq!(
        topics,
        vec![
            "approvals",
            "questions",
            "secret_requests",
            "mcp_elicitations",
            "email_drafts",
            "lessons",
            "audit",
            "memories",
            "kb",
            "train",
            "system",
        ]
    );
    assert!(!topics.contains(&"browser"));
    assert!(!topics.contains(&"browser_view"));
    assert!(!topics.contains(&"channels"));
    assert!(!topics.contains(&"contexts"));
    assert!(!topics.contains(&"mesh"));
}

#[tokio::test]
async fn events_stream_lagged_subscriber_receives_wildcard_recovery() {
    let (app, e, _d, _w) = fixture(vec![]).await;
    let res = tower::ServiceExt::oneshot(app.clone(), req("GET", "/api/events", None, &[], None)).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let mut body = res.into_body();

    let _ = tokio::time::timeout(Duration::from_secs(2), body.frame()).await.unwrap().unwrap().unwrap();

    // Exceed broadcast channel capacity (1024) before polling the stream.
    for _ in 0..1200 {
        e.notify(WorkspaceTopic::Approvals);
    }

    let events = read_events_until(&mut body, |evs| evs.iter().any(|v| v["topic"] == "*")).await;
    assert!(events.iter().any(|v| v["topic"] == "*"), "expected wildcard recovery event on lag: {events:?}");
}
