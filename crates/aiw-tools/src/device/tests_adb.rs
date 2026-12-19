use super::adb::*;
use super::*;
use std::sync::{Arc, Mutex};
use std::time::Duration;

type Handler = Box<dyn Fn(&str) -> std::result::Result<CmdOut, RunError> + Send + Sync>;

struct FakeRunner {
    calls: Mutex<Vec<(String, Vec<String>, Duration)>>,
    handler: Mutex<Handler>,
}

impl FakeRunner {
    fn new(h: Handler) -> Arc<FakeRunner> {
        Arc::new(FakeRunner { calls: Mutex::new(Vec::new()), handler: Mutex::new(h) })
    }
    fn set(&self, h: Handler) {
        *self.handler.lock().unwrap() = h;
    }
    fn calls(&self) -> Vec<(String, Vec<String>, Duration)> {
        self.calls.lock().unwrap().clone()
    }
    fn count(&self) -> usize {
        self.calls().len()
    }
    /// Calls that run `input`/`monkey` on the phone.
    fn input_calls(&self) -> Vec<Vec<String>> {
        self.calls()
            .into_iter()
            .map(|c| c.1)
            .filter(|a| a.get(2).map(String::as_str) == Some("shell") && a.get(3).is_some_and(|w| w == "'input'" || w == "'monkey'"))
            .collect()
    }
}

#[async_trait]
impl CommandRunner for FakeRunner {
    async fn run(&self, program: &str, args: &[String], timeout: Duration) -> std::result::Result<CmdOut, RunError> {
        self.calls.lock().unwrap().push((program.to_string(), args.to_vec(), timeout));
        (self.handler.lock().unwrap())(&args.join(" "))
    }
}

fn ok(stdout: &[u8]) -> std::result::Result<CmdOut, RunError> {
    Ok(CmdOut { status: 0, stdout: stdout.to_vec(), stderr: vec![] })
}

fn png(w: u32, h: u32) -> Vec<u8> {
    let mut v = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13, b'I', b'H', b'D', b'R'];
    v.extend(w.to_be_bytes());
    v.extend(h.to_be_bytes());
    v.extend([8, 6, 0, 0, 0]);
    v
}

const DUMPSYS: &str = "  mCurrentFocus=Window{4a1b2c3 u0 com.android.chrome/com.google.android.apps.chrome.Main}\n  mFocusedApp=ActivityRecord{9f u0 com.android.chrome/org.chromium.Main t12}\n";

/// Healthy phone: PNG 1080x2400, a UI dump with noise, `dumpsys` showing Chrome.
fn phone(args: &str) -> std::result::Result<CmdOut, RunError> {
    if args.contains("screencap") {
        ok(&png(1080, 2400))
    } else if args.contains("uiautomator") {
        ok(b"WARNING noise\n<?xml version='1.0'?><hierarchy rotation=\"0\"><node/></hierarchy>UI hierarchy dumped to: /dev/tty")
    } else if args.contains("dumpsys") {
        ok(DUMPSYS.as_bytes())
    } else if args.contains("get-state") {
        ok(b"device\n")
    } else {
        ok(b"")
    }
}

fn adapter_at(now: u64) -> (AdbAdapter, Arc<FakeRunner>, Arc<Mutex<u64>>) {
    let runner = FakeRunner::new(Box::new(phone));
    let clock = Arc::new(Mutex::new(now));
    let c = clock.clone();
    let a = AdbAdapter::new("emu-5554", runner.clone(), Arc::new(move || *c.lock().unwrap())).unwrap();
    (a, runner, clock)
}

fn adapter() -> (AdbAdapter, Arc<FakeRunner>) {
    let (a, r, _) = adapter_at(2_000);
    (a, r)
}

fn lease_for(d: &str, deny: &[&str]) -> Lease {
    Lease::new(DeviceId::parse(d).unwrap(), 1_000, 60_000, deny.iter().map(|s| s.to_string()).collect(), Approve::PerAction).unwrap()
}

fn lease() -> Lease {
    lease_for("adb:emu-5554", &[])
}

fn act(id: &str, frame_id: u64, kind: ActionKind) -> Action {
    Action { id: id.into(), frame_id, kind }
}

fn is_rejected(o: &Outcome) -> bool {
    matches!(o, Outcome::Rejected { .. })
}

#[tokio::test]
async fn bad_serial_and_unauthorized() {
    let r = FakeRunner::new(Box::new(phone));
    assert!(matches!(AdbAdapter::new("x;y", r.clone(), Arc::new(|| 0)), Err(Error::Invalid(_))));
    let (a, runner) = adapter();
    assert!(a.caps().await.unwrap().contains(&Capability::A11yTree));
    runner.set(Box::new(|_| ok(b"unauthorized\n")));
    assert!(matches!(a.caps().await, Err(Error::Unsupported(_))));
}

#[tokio::test]
async fn observe_reads_png_tree_and_counts_frames() {
    let (a, runner) = adapter();
    let o1 = a.observe().await.unwrap();
    assert_eq!((o1.w, o1.h, o1.frame_id, o1.taken_at_ms), (1080, 2400, 1, 2_000));
    assert_eq!(o1.tree.as_deref(), Some("<?xml version='1.0'?><hierarchy rotation=\"0\"><node/></hierarchy>"));
    assert_eq!(a.observe().await.unwrap().frame_id, 2);
    assert!(runner.calls().iter().all(|c| c.0 == "adb" && c.1[..2] == ["-s", "emu-5554"]));
    runner.set(Box::new(|_| ok(b"not a png")));
    assert!(matches!(a.observe().await, Err(Error::Invalid(_))));
}

#[tokio::test]
async fn foreground_app_parsed() {
    let (a, runner) = adapter();
    assert_eq!(a.observe().await.unwrap().app.as_deref(), Some("com.android.chrome"));
    runner.set(Box::new(|args| if args.contains("dumpsys") { ok(b"nothing useful\nmCurrentFocus=null\n") } else { phone(args) }));
    assert_eq!(a.observe().await.unwrap().app, None);
}

#[tokio::test]
async fn tap_has_exact_argv_and_timeout() {
    let (a, runner) = adapter();
    let o = a.observe().await.unwrap();
    let n = runner.count();
    let out = a.act(&act("t1", o.frame_id, ActionKind::Tap { x: 10, y: 20 }), &lease()).await.unwrap();
    assert_eq!(out, Outcome::Done);
    let (prog, args, timeout) = runner.calls().pop().unwrap();
    assert_eq!(prog, "adb");
    assert_eq!(args, ["-s", "emu-5554", "shell", "'input'", "'tap'", "'10'", "'20'"]);
    assert_eq!(timeout, ACT_TIMEOUT);
    assert!(runner.count() > n);
}

#[tokio::test]
async fn text_is_escaped_or_rejected() {
    let (a, runner) = adapter();
    let o = a.observe().await.unwrap();
    let kind = |t: &str| ActionKind::Type { text: t.into() };
    assert_eq!(a.act(&act("a", o.frame_id, kind("a b'; reboot")), &lease()).await.unwrap(), Outcome::Done);
    assert_eq!(runner.calls().pop().unwrap().1.last().unwrap(), "'a%sb'\\'';%sreboot'");
    let before = runner.input_calls().len();
    for (i, bad) in ["50%", "caf\u{e9}", "a\nb", &"x".repeat(1001)].iter().enumerate() {
        let out = a.act(&act(&format!("b{i}"), o.frame_id, kind(bad)), &lease()).await.unwrap();
        assert!(is_rejected(&out), "{bad:?}");
    }
    assert_eq!(runner.input_calls().len(), before);
}

#[tokio::test]
async fn expired_wrong_lease_and_no_observe_run_nothing() {
    let (a, runner, clock) = adapter_at(2_000);
    let tap = ActionKind::Tap { x: 1, y: 1 };
    assert!(is_rejected(&a.act(&act("n", 1, tap.clone()), &lease()).await.unwrap()));
    assert_eq!(runner.count(), 0);
    let o = a.observe().await.unwrap();
    let n = runner.count();
    assert!(is_rejected(&a.act(&act("w", o.frame_id, tap.clone()), &lease_for("adb:other", &[])).await.unwrap()));
    *clock.lock().unwrap() = 1_000_000;
    assert!(is_rejected(&a.act(&act("e", o.frame_id, tap), &lease()).await.unwrap()));
    assert_eq!(runner.count(), n);
}

#[tokio::test]
async fn deny_apps_fail_closed() {
    let (a, runner) = adapter();
    let o = a.observe().await.unwrap();
    let tap = ActionKind::Tap { x: 1, y: 1 };
    runner.set(Box::new(|args| if args.contains("dumpsys") { ok(b"mCurrentFocus=null\n") } else { phone(args) }));
    assert!(is_rejected(&a.act(&act("u", o.frame_id, tap.clone()), &lease_for("adb:emu-5554", &["com.bank"])).await.unwrap()));
    assert_eq!(a.act(&act("v", o.frame_id, tap.clone()), &lease()).await.unwrap(), Outcome::Done);
    runner.set(Box::new(phone));
    assert!(is_rejected(&a.act(&act("d", o.frame_id, tap.clone()), &lease_for("adb:emu-5554", &["com.android.chrome"])).await.unwrap()));
    assert_eq!(a.act(&act("ok", o.frame_id, tap), &lease_for("adb:emu-5554", &["com.bank"])).await.unwrap(), Outcome::Done);
    let launch = |app: &str| ActionKind::Launch { app: app.into() };
    assert!(is_rejected(&a.act(&act("l1", o.frame_id, launch("com.bank")), &lease_for("adb:emu-5554", &["com.bank"])).await.unwrap()));
    assert_eq!(a.act(&act("l2", o.frame_id, launch("com.android.settings")), &lease()).await.unwrap(), Outcome::Done);
    let last = runner.calls().pop().unwrap().1;
    assert_eq!(&last[2..], ["shell", "'monkey'", "'-p'", "'com.android.settings'", "'-c'", "'android.intent.category.LAUNCHER'", "'1'"]);
}

#[tokio::test]
async fn failure_is_unknown_and_never_repeated() {
    let (a, runner) = adapter();
    let o = a.observe().await.unwrap();
    let tap = ActionKind::Tap { x: 1, y: 1 };
    runner
        .set(Box::new(|args| if args.contains("input") { Ok(CmdOut { status: 1, stdout: vec![], stderr: vec![] }) } else { phone(args) }));
    assert_eq!(a.act(&act("f", o.frame_id, tap.clone()), &lease()).await.unwrap(), Outcome::Unknown);
    let n = runner.count();
    assert!(is_rejected(&a.act(&act("f", o.frame_id, tap.clone()), &lease()).await.unwrap()));
    assert_eq!(runner.count(), n);
    runner.set(Box::new(|args| if args.contains("input") { Err(RunError::Timeout) } else { phone(args) }));
    assert_eq!(a.act(&act("g", o.frame_id, tap.clone()), &lease()).await.unwrap(), Outcome::Unknown);
    runner.set(Box::new(|args| if args.contains("input") { Err(RunError::Spawn("no adb".into())) } else { phone(args) }));
    assert!(is_rejected(&a.act(&act("h", o.frame_id, tap), &lease()).await.unwrap()));
}

#[tokio::test]
async fn keys_packages_and_scroll() {
    let (a, runner) = adapter();
    let o = a.observe().await.unwrap();
    let key = |k: &str| ActionKind::Key { key: k.into() };
    assert_eq!(a.act(&act("k1", o.frame_id, key("KEYCODE_ENTER")), &lease()).await.unwrap(), Outcome::Done);
    assert_eq!(runner.calls().pop().unwrap().1[3..], ["'input'", "'keyevent'", "'KEYCODE_ENTER'"]);
    let before = runner.input_calls().len();
    assert!(is_rejected(&a.act(&act("k2", o.frame_id, key("ENTER; ls")), &lease()).await.unwrap()));
    assert!(is_rejected(&a.act(&act("k3", o.frame_id, key("KEYCODE_enter")), &lease()).await.unwrap()));
    assert!(is_rejected(&a.act(&act("p", o.frame_id, ActionKind::Launch { app: "com.x;rm".into() }), &lease()).await.unwrap()));
    assert_eq!(runner.input_calls().len(), before);
    let scroll = ActionKind::Scroll { x: 500, y: 100, dx: 9999, dy: -9999 };
    assert_eq!(a.act(&act("s", o.frame_id, scroll), &lease()).await.unwrap(), Outcome::Done);
    assert_eq!(runner.calls().pop().unwrap().1[3..], ["'input'", "'swipe'", "'500'", "'100'", "'1079'", "'0'", "'300'"]);
}
