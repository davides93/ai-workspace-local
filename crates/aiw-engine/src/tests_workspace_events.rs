//! Workspace event stream: topic serialization, owner-only classification, and engine mutation notifications.

use super::tests::engine;
use super::*;

#[test]
fn workspace_event_carries_only_topic_and_ts_and_owner_flags() {
    for (topic, expected_name) in [
        (WorkspaceTopic::SecretRequests, "secret_requests"),
        (WorkspaceTopic::Audit, "audit"),
        (WorkspaceTopic::Contexts, "contexts"),
        (WorkspaceTopic::Mesh, "mesh"),
        (WorkspaceTopic::Memories, "memories"),
        (WorkspaceTopic::Kb, "kb"),
        (WorkspaceTopic::Train, "train"),
    ] {
        let ev = WorkspaceEvent { topic, ts: 1_700_000_000_000 };
        let v = serde_json::to_value(&ev).unwrap();
        let obj = v.as_object().unwrap();
        assert_eq!(obj.len(), 2, "event must carry only topic and ts: {v}");
        assert_eq!(obj["topic"], expected_name);
        assert_eq!(obj["ts"], 1_700_000_000_000u64);
    }

    for owner_only in
        [WorkspaceTopic::Browser, WorkspaceTopic::BrowserView, WorkspaceTopic::Channels, WorkspaceTopic::Contexts, WorkspaceTopic::Mesh]
    {
        assert!(owner_only.is_owner_only(), "{owner_only:?} should be owner-only");
    }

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
        WorkspaceTopic::Audit,
        WorkspaceTopic::Memories,
        WorkspaceTopic::Kb,
        WorkspaceTopic::Train,
    ] {
        assert!(!t.is_owner_only(), "{t:?} should not be owner-only");
    }
}

fn drain_topics(rx: &mut tokio::sync::broadcast::Receiver<WorkspaceEvent>) -> Vec<WorkspaceTopic> {
    let mut topics = Vec::new();
    while let Ok(ev) = rx.try_recv() {
        assert!(ev.ts > 0);
        topics.push(ev.topic);
    }
    topics
}

#[tokio::test]
async fn engine_emits_workspace_events_on_state_mutations() {
    let (e, _d, _w) = engine(vec![]).await;
    let mut rx = e.subscribe_workspace();

    // System kill switch (also notifies proactive/channels/etc., including System)
    let _ = e.kill().await;
    let kill_topics = drain_topics(&mut rx);
    assert!(kill_topics.contains(&WorkspaceTopic::System), "expected System from kill(), got {kill_topics:?}");

    // Browser view request -> decide -> revoke
    e.browser_view_request("tok-a", "iPhone").unwrap();
    let topics = drain_topics(&mut rx);
    assert!(topics.contains(&WorkspaceTopic::BrowserView), "expected BrowserView, got {topics:?}");

    let req_id = e.browser_view_requests()[0].id.clone();
    e.browser_view_decide(&req_id, true).unwrap();
    let topics = drain_topics(&mut rx);
    assert!(topics.contains(&WorkspaceTopic::BrowserView), "expected BrowserView, got {topics:?}");

    e.browser_view_revoke_all();
    let topics = drain_topics(&mut rx);
    assert!(topics.contains(&WorkspaceTopic::BrowserView), "expected BrowserView, got {topics:?}");

    // Proactive level change -> proposals
    e.proactive_level_set();
    let ev = tokio::time::timeout(Duration::from_secs(2), rx.recv()).await.unwrap().unwrap();
    assert_eq!(ev.topic, WorkspaceTopic::Proposals);
}

#[tokio::test]
async fn engine_emits_workspace_events_for_six_extended_domains() {
    let (e, _d, _w) = engine(vec![]).await;
    let mut rx = e.subscribe_workspace();

    // 1. Audit
    e.audit_system("test.audit", "hello");
    let topics = drain_topics(&mut rx);
    assert!(topics.contains(&WorkspaceTopic::Audit), "expected Audit from audit_system(), got {topics:?}");

    // 2. Memories (create -> update -> forget -> restore -> delete)
    let mem = e.memory_create(MemoryCreate { text: "Preferisco risposte brevi".into(), ..Default::default() }).unwrap();
    assert!(drain_topics(&mut rx).contains(&WorkspaceTopic::Memories));
    e.memory_update(&mem.id, MemoryPatch { pinned: Some(true), ..Default::default() }).unwrap();
    assert!(drain_topics(&mut rx).contains(&WorkspaceTopic::Memories));
    e.memory_forget(&mem.id).unwrap();
    assert!(drain_topics(&mut rx).contains(&WorkspaceTopic::Memories));
    e.memory_restore(&mem.id).unwrap();
    assert!(drain_topics(&mut rx).contains(&WorkspaceTopic::Memories));
    e.memory_delete(&mem.id).unwrap();
    assert!(drain_topics(&mut rx).contains(&WorkspaceTopic::Memories));

    // 3. Knowledge base (collection create -> update -> delete)
    let col = e
        .kb_create_collection(KbCollectionCreate {
            name: "Note".into(),
            description: None,
            chunk_size: None,
            chunk_overlap: None,
            top_k: None,
            min_similarity: None,
        })
        .unwrap();
    assert!(drain_topics(&mut rx).contains(&WorkspaceTopic::Kb));
    e.kb_update_collection(
        &col.id,
        KbCollectionPatch {
            name: Some("Note 2".into()),
            description: None,
            chunk_size: None,
            chunk_overlap: None,
            top_k: None,
            min_similarity: None,
        },
    )
    .unwrap();
    assert!(drain_topics(&mut rx).contains(&WorkspaceTopic::Kb));
    e.kb_delete_collection(&col.id).unwrap();
    assert!(drain_topics(&mut rx).contains(&WorkspaceTopic::Kb));

    // 4. Contexts (create -> patch -> delete)
    let ch = e
        .channel_create(ChannelCreate {
            name: "TG".into(),
            kind: "telegram".into(),
            agent_id: Some("operator".into()),
            mode: None,
            allowed: vec!["12345".into()],
            secrets: std::collections::BTreeMap::from([("bot_token".into(), "123:abc".into())]),
            settings: Default::default(),
        })
        .unwrap();
    let _ = drain_topics(&mut rx);
    let ctx = e
        .context_create(ContextCreate {
            name: "Mario".into(),
            members: vec![ContextMember { channel_id: ch.channel.id.clone(), sender: "12345".into() }],
        })
        .unwrap();
    assert!(drain_topics(&mut rx).contains(&WorkspaceTopic::Contexts));
    e.context_patch(&ctx.context.id, ContextPatch { name: Some("Mario 2".into()), members: None }).unwrap();
    assert!(drain_topics(&mut rx).contains(&WorkspaceTopic::Contexts));
    e.context_delete(&ctx.context.id).unwrap();
    assert!(drain_topics(&mut rx).contains(&WorkspaceTopic::Contexts));

    // 5. Mesh (remove_peer emits Mesh)
    let peer = PeerDevice {
        id: "peer-1".into(),
        name: "Studio".into(),
        os: "linux".into(),
        address: "http://127.0.0.1:19999".into(),
        status: "online".into(),
        shared_runtimes: vec![],
        hardware: None,
    };
    e.0.store.put_doc("peer", &peer.id, &peer).unwrap();
    e.remove_peer(&peer.id).await.unwrap();
    assert!(drain_topics(&mut rx).contains(&WorkspaceTopic::Mesh));

    // 6. Train (interrupted job transition emits Train)
    let job = TrainJob {
        id: "trn_test_1".into(),
        method: "sft".into(),
        trainer: "trl".into(),
        base_model: "qwen3-1.7b".into(),
        dataset_id: "ds_1".into(),
        params: Default::default(),
        status: "running".into(),
        created_at: now_rfc3339(),
        started_at: Some(now_rfc3339()),
        finished_at: None,
        log_path: String::new(),
        progress: None,
        adapter_id: None,
        metrics: None,
        error: None,
        name: None,
        eval_suite: None,
        eval_profile: None,
        reward_suite: None,
    };
    e.0.store.save_train_job(&job.id, &job.method, &job.trainer, &job.status, &job.created_at, &job).unwrap();
    e.fail_interrupted_train_jobs().unwrap();
    assert!(drain_topics(&mut rx).contains(&WorkspaceTopic::Train));
}

#[tokio::test]
async fn audit_notifications_coalesce_high_frequency_bursts() {
    let (e, _d, _w) = engine(vec![]).await;
    let mut rx = e.subscribe_workspace();

    // With default 5,000 ms interval: a burst of 10 audit entries emits only 1 immediate event.
    for i in 0..10 {
        e.audit_system("burst.default", &format!("item {i}"));
    }
    let immediate: Vec<_> = drain_topics(&mut rx).into_iter().filter(|t| *t == WorkspaceTopic::Audit).collect();
    assert_eq!(immediate.len(), 1, "expected 1 leading Audit event during 5s window, got {}", immediate.len());

    // With a short test interval: burst emits 1 leading event immediately and 1 coalesced trailing event after the window.
    e.set_audit_notify_interval(Duration::from_millis(40));
    for i in 0..5 {
        e.audit_system("burst.short", &format!("item {i}"));
    }
    let leading: Vec<_> = drain_topics(&mut rx).into_iter().filter(|t| *t == WorkspaceTopic::Audit).collect();
    assert_eq!(leading.len(), 1, "expected 1 leading event");

    let trailing = tokio::time::timeout(Duration::from_millis(300), rx.recv()).await.unwrap().unwrap();
    assert_eq!(trailing.topic, WorkspaceTopic::Audit);

    // No further duplicate trailing events should arrive after the coalesced flush.
    tokio::time::sleep(Duration::from_millis(80)).await;
    let extra: Vec<_> = drain_topics(&mut rx).into_iter().filter(|t| *t == WorkspaceTopic::Audit).collect();
    assert!(extra.is_empty(), "expected no extra trailing Audit events, got {extra:?}");
}
