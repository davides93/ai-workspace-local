use super::*;

fn dev(s: &str) -> DeviceId {
    DeviceId::parse(s).unwrap()
}

fn lease(d: &str) -> Lease {
    Lease::new(dev(d), 1_000, 60_000, vec!["bank".into()], Approve::PerAction).unwrap()
}

fn fake(caps: Vec<Capability>) -> FakeAdapter {
    let f = FakeAdapter::new(dev("adb:pixel-7"), Platform::Android, caps, 100, 200);
    f.set_now(2_000);
    f
}

fn tap(id: &str, frame_id: u64, x: u32, y: u32) -> Action {
    Action { id: id.into(), frame_id, kind: ActionKind::Tap { x, y } }
}

fn rejected(o: &Outcome) -> bool {
    matches!(o, Outcome::Rejected { .. })
}

#[test]
fn device_id_parse() {
    for ok in ["local", "adb:emulator-5554", "peer:a.b_c", "computer:Mac1"] {
        assert!(DeviceId::parse(ok).is_ok(), "{ok}");
    }
    for bad in ["", "adb:", "ios:x", "adb:a b", "adb:a/b", "local:x", "Local", "peer:è"] {
        assert!(matches!(DeviceId::parse(bad), Err(aiw_core::Error::Invalid(_))), "{bad}");
    }
}

#[test]
fn lease_ttl_bounds() {
    let mk = |ttl| Lease::new(dev("local"), 0, ttl, vec![], Approve::Session);
    assert!(mk(0).is_err());
    assert!(mk(1).is_ok());
    assert!(mk(600_000).is_ok());
    assert!(mk(600_001).is_err());
}

#[tokio::test]
async fn expired_lease_is_rejected() {
    let f = fake(vec![Capability::Touch]);
    let l = lease("adb:pixel-7");
    let o = f.observe().await.unwrap();
    f.set_now(61_000);
    assert!(rejected(&f.act(&tap("a", o.frame_id, 1, 1), &l).await.unwrap()));
    assert!(f.executed().is_empty());
    assert!(l.valid_at(1_000) && l.valid_at(60_999) && !l.valid_at(61_000) && !l.valid_at(999));
}

#[tokio::test]
async fn lease_of_other_device_is_rejected() {
    let f = fake(vec![Capability::Touch]);
    let o = f.observe().await.unwrap();
    assert!(rejected(&f.act(&tap("a", o.frame_id, 1, 1), &lease("adb:other")).await.unwrap()));
    assert!(f.executed().is_empty());
}

#[tokio::test]
async fn stale_frame_is_rejected() {
    let f = fake(vec![Capability::Touch]);
    let l = lease("adb:pixel-7");
    let old = f.observe().await.unwrap();
    let new = f.observe().await.unwrap();
    assert!(rejected(&f.act(&tap("a", old.frame_id, 1, 1), &l).await.unwrap()));
    assert_eq!(f.act(&tap("b", new.frame_id, 1, 1), &l).await.unwrap(), Outcome::Done);
    assert_eq!(f.executed().len(), 1);
}

#[tokio::test]
async fn point_bounds() {
    let f = fake(vec![Capability::Touch]);
    let l = lease("adb:pixel-7");
    let o = f.observe().await.unwrap();
    assert!(rejected(&f.act(&tap("a", o.frame_id, 100, 0), &l).await.unwrap()));
    assert!(rejected(&f.act(&tap("b", o.frame_id, 0, 200), &l).await.unwrap()));
    assert_eq!(f.act(&tap("c", o.frame_id, 99, 199), &l).await.unwrap(), Outcome::Done);
    let drag = Action { id: "d".into(), frame_id: o.frame_id, kind: ActionKind::Drag { x1: 1, y1: 1, x2: 100, y2: 1 } };
    assert!(rejected(&f.act(&drag, &l).await.unwrap()));
}

#[tokio::test]
async fn denied_app_is_rejected() {
    let f = fake(vec![Capability::Touch]);
    let l = lease("adb:pixel-7");
    f.set_app(Some("bank".into()));
    let o = f.observe().await.unwrap();
    assert!(rejected(&f.act(&tap("a", o.frame_id, 1, 1), &l).await.unwrap()));
    f.set_app(Some("mail".into()));
    let o = f.observe().await.unwrap();
    assert_eq!(f.act(&tap("b", o.frame_id, 1, 1), &l).await.unwrap(), Outcome::Done);
}

#[tokio::test]
async fn denied_launch_is_rejected() {
    let f = fake(vec![Capability::Launch]);
    let l = lease("adb:pixel-7");
    let o = f.observe().await.unwrap();
    let go = |id: &str, app: &str| Action { id: id.into(), frame_id: o.frame_id, kind: ActionKind::Launch { app: app.into() } };
    assert!(rejected(&f.act(&go("a", "bank"), &l).await.unwrap()));
    assert_eq!(f.act(&go("b", "maps"), &l).await.unwrap(), Outcome::Done);
}

#[tokio::test]
async fn type_without_text_cap_is_rejected() {
    let f = fake(vec![Capability::Touch, Capability::Keys]);
    let l = lease("adb:pixel-7");
    let o = f.observe().await.unwrap();
    let t = Action { id: "a".into(), frame_id: o.frame_id, kind: ActionKind::Type { text: "hi".into() } };
    assert!(rejected(&f.act(&t, &l).await.unwrap()));
    assert!(f.executed().is_empty());
}

#[tokio::test]
async fn unknown_then_same_id_is_rejected() {
    let f = fake(vec![Capability::Touch]);
    let l = lease("adb:pixel-7");
    f.script(vec![Outcome::Unknown]);
    let o = f.observe().await.unwrap();
    let a = tap("a", o.frame_id, 1, 1);
    assert_eq!(f.act(&a, &l).await.unwrap(), Outcome::Unknown);
    assert_eq!(f.executed().len(), 1);
    assert!(rejected(&f.act(&a, &l).await.unwrap()));
    assert_eq!(f.executed().len(), 1);
}

#[test]
fn serde_roundtrip() {
    let a = Action { id: "x".into(), frame_id: 3, kind: ActionKind::Scroll { x: 1, y: 2, dx: -5, dy: 7 } };
    let j = serde_json::to_string(&a).unwrap();
    assert_eq!(serde_json::from_str::<Action>(&j).unwrap(), a);
    let a2 = Action { id: "y".into(), frame_id: 4, kind: ActionKind::Back };
    assert_eq!(serde_json::from_str::<Action>(&serde_json::to_string(&a2).unwrap()).unwrap(), a2);
    let l = lease("peer:abc");
    let j = serde_json::to_string(&l).unwrap();
    assert_eq!(serde_json::from_str::<Lease>(&j).unwrap(), l);
}

#[tokio::test]
async fn frame_id_increases() {
    let f = fake(vec![]);
    let a = f.observe().await.unwrap();
    let b = f.observe().await.unwrap();
    assert!(b.frame_id > a.frame_id);
    assert_eq!(f.id().as_str(), "adb:pixel-7");
    assert_eq!(f.platform(), Platform::Android);
    assert!(f.caps().await.unwrap().is_empty());
}

#[test]
fn deserialize_rejects_invalid_device_id_and_lease() {
    assert!(serde_json::from_str::<DeviceId>("\"adb:ok-1\"").is_ok());
    for bad in ["\"\"", "\"adb:\"", "\"adb:a b\"", "\"foo:x\"", "\"local \""] {
        assert!(serde_json::from_str::<DeviceId>(bad).is_err(), "{bad}");
    }
    let l = |dev: &str, ttl: u64| format!(r#"{{"device":"{dev}","granted_at_ms":0,"ttl_ms":{ttl},"deny_apps":[],"approve":"session"}}"#);
    assert!(serde_json::from_str::<Lease>(&l("local", 1000)).is_ok());
    assert!(serde_json::from_str::<Lease>(&l("bad id", 1000)).is_err());
    assert!(serde_json::from_str::<Lease>(&l("local", 0)).is_err());
    assert!(serde_json::from_str::<Lease>(&l("local", MAX_LEASE_MS + 1)).is_err());
    assert!(serde_json::from_str::<Lease>(&l("local", u64::MAX)).is_err());
}
