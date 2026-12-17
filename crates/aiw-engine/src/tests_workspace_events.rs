//! Workspace event stream: topic serialization, owner-only classification, and engine mutation notifications.

use super::tests::engine;
use super::*;

#[test]
fn workspace_event_carries_only_topic_and_ts_and_owner_flags() {
    let ev = WorkspaceEvent { topic: WorkspaceTopic::SecretRequests, ts: 1_700_000_000_000 };
    let v = serde_json::to_value(&ev).unwrap();
    let obj = v.as_object().unwrap();
    assert_eq!(obj.len(), 2, "event must carry only topic and ts: {v}");
    assert_eq!(obj["topic"], "secret_requests");
    assert_eq!(obj["ts"], 1_700_000_000_000u64);

    assert!(WorkspaceTopic::Browser.is_owner_only());
    assert!(WorkspaceTopic::BrowserView.is_owner_only());
    assert!(WorkspaceTopic::Channels.is_owner_only());

    for t in [
        WorkspaceTopic::Approvals,
        WorkspaceTopic::Questions,
        WorkspaceTopic::SecretRequests,
        WorkspaceTopic::McpElicitations,
        WorkspaceTopic::EmailDrafts,
        WorkspaceTopic::Lessons,
        WorkspaceTopic::System,
        WorkspaceTopic::Proposals,
        WorkspaceTopic::Tasks,
        WorkspaceTopic::Update,
        WorkspaceTopic::Sessions,
    ] {
        assert!(!t.is_owner_only(), "{t:?} should not be owner-only");
    }
}

#[tokio::test]
async fn engine_emits_workspace_events_on_state_mutations() {
    let (e, _d, _w) = engine(vec![]).await;
    let mut rx = e.subscribe_workspace();

    // System kill switch (also notifies proactive/channels/etc., including System)
    let _ = e.kill().await;
    let mut kill_topics = Vec::new();
    while let Ok(ev) = rx.try_recv() {
        assert!(ev.ts > 0);
        kill_topics.push(ev.topic);
    }
    assert!(kill_topics.contains(&WorkspaceTopic::System), "expected System from kill(), got {kill_topics:?}");

    // Browser view request -> decide -> revoke
    e.browser_view_request("tok-a", "iPhone").unwrap();
    let ev = tokio::time::timeout(Duration::from_secs(2), rx.recv()).await.unwrap().unwrap();
    assert_eq!(ev.topic, WorkspaceTopic::BrowserView);

    let req_id = e.browser_view_requests()[0].id.clone();
    e.browser_view_decide(&req_id, true).unwrap();
    let ev = tokio::time::timeout(Duration::from_secs(2), rx.recv()).await.unwrap().unwrap();
    assert_eq!(ev.topic, WorkspaceTopic::BrowserView);

    e.browser_view_revoke_all();
    let ev = tokio::time::timeout(Duration::from_secs(2), rx.recv()).await.unwrap().unwrap();
    assert_eq!(ev.topic, WorkspaceTopic::BrowserView);

    // Proactive level change -> proposals
    e.proactive_level_set();
    let ev = tokio::time::timeout(Duration::from_secs(2), rx.recv()).await.unwrap().unwrap();
    assert_eq!(ev.topic, WorkspaceTopic::Proposals);
}
