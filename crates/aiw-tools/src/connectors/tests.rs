//! The connector tools end to end, on fixture files.

use super::*;
use aiw_core::datetime::format_rfc2822;
use jiff::civil;

fn day(offset: i64) -> civil::Date {
    Zoned::now().date() + SignedDuration::from_hours(offset * 24)
}

fn ics_for(date: civil::Date, h: u32, summary: &str) -> String {
    format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:{summary}\r\nDTSTART:{}T{h:02}0000\r\nDTEND:{}T{:02}0000\r\nSUMMARY:{summary}\r\nLOCATION:Ufficio\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",
        date.strftime("%Y%m%d"),
        date.strftime("%Y%m%d"),
        h + 1
    )
}

fn ctx() -> ToolContext {
    ToolContext::new("r", std::env::temp_dir())
}

fn tool(shared: &Shared, name: &str) -> Arc<dyn Tool> {
    tools(shared.clone()).into_iter().find(|t| t.name() == name).unwrap()
}

#[test]
fn tools_are_hidden_until_switched_on_and_are_read_only() {
    let shared = ConnectorSettings::new(Config::default());
    for t in tools(shared.clone()) {
        assert_eq!(t.risk(), Risk::Read, "{}", t.name());
        assert!(t.available().is_err(), "{} is off by default", t.name());
    }
    shared.set(Config { calendar_enabled: true, ..Default::default() });
    assert!(tool(&shared, "calendar_today").available().is_ok());
    assert!(tool(&shared, "mail_recent").available().is_err(), "mail has its own switch");
    let names: Vec<String> = tools(shared).iter().map(|t| t.name().to_string()).collect();
    assert_eq!(names, ["calendar_today", "calendar_upcoming", "mail_recent", "mail_search"]);
}

#[tokio::test]
async fn calendar_today_and_upcoming_read_a_file_and_a_folder() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("lavoro.ics"), ics_for(day(0), 22, "Chiusura")).unwrap();
    std::fs::create_dir(dir.path().join("sub")).unwrap();
    std::fs::write(dir.path().join("sub/altro.ics"), ics_for(day(3), 10, "Dentista")).unwrap();
    std::fs::write(dir.path().join("note.txt"), "non un calendario").unwrap();
    let shared = ConnectorSettings::new(Config {
        calendar_enabled: true,
        calendar_sources: vec![dir.path().display().to_string(), dir.path().join("manca.ics").display().to_string()],
        ..Default::default()
    });
    let today = tool(&shared, "calendar_today").call(json!({}), &ctx()).await.unwrap().content;
    assert!(today.contains("Chiusura") && today.contains("22:00–23:00") && today.contains("(Ufficio)"), "{today}");
    assert!(!today.contains("Dentista"));
    assert!(today.contains("manca.ics") && today.contains("non esiste"), "an unreadable source is reported: {today}");

    let week = tool(&shared, "calendar_upcoming").call(json!({"days": 7}), &ctx()).await.unwrap().content;
    assert!(week.contains("Dentista") && week.contains("10:00–11:00"), "{week}");
    let short = tool(&shared, "calendar_upcoming").call(json!({"days": 1}), &ctx()).await.unwrap().content;
    assert!(!short.contains("Dentista"), "{short}");
}

#[tokio::test]
async fn without_sources_the_tools_say_what_to_do() {
    let shared = ConnectorSettings::new(Config { calendar_enabled: true, mail_enabled: true, ..Default::default() });
    let c = tool(&shared, "calendar_today").call(json!({}), &ctx()).await.unwrap().content;
    assert!(c.contains("Nessun calendario scelto"));
    let m = tool(&shared, "mail_recent").call(json!({}), &ctx()).await.unwrap().content;
    assert!(m.contains("Nessuna posta scelta"));
    // A disabled tool refuses to run even if called directly.
    shared.set(Config::default());
    assert!(tool(&shared, "mail_recent").call(json!({}), &ctx()).await.is_err());
}

fn eml(from: &str, subject: &str, date: &Zoned, body: &str) -> String {
    format!("From: {from}\r\nSubject: {subject}\r\nDate: {}\r\n\r\n{body}\r\n", format_rfc2822(date))
}

#[tokio::test]
async fn mail_recent_and_search_on_a_maildir_and_an_eml() {
    let dir = tempfile::tempdir().unwrap();
    let inbox = dir.path().join("Maildir");
    for s in ["cur", "new", "tmp"] {
        std::fs::create_dir_all(inbox.join(s)).unwrap();
    }
    let now = Zoned::now();
    std::fs::write(
        inbox.join("new/a"),
        eml(
            "Anna <anna@example.org>",
            "Fattura di marzo",
            &(&now - SignedDuration::from_hours(2)),
            "Ti mando la fattura da pagare entro venerdì.",
        ),
    )
    .unwrap();
    // A colon is not allowed in a Windows file name: Maildir there separates the flags with ';'.
    let read = if cfg!(windows) { "cur/b;2,S" } else { "cur/b:2,S" };
    std::fs::write(inbox.join(read), eml("Bruno <b@example.org>", "Cena", &(&now - SignedDuration::from_hours(30)), "Sabato alle otto?"))
        .unwrap();
    let single = dir.path().join("ciao.eml");
    std::fs::write(&single, eml("Carla <c@example.org>", "Ciao", &(&now - SignedDuration::from_mins(10)), "Come stai?")).unwrap();
    let shared = ConnectorSettings::new(Config {
        mail_enabled: true,
        mail_sources: vec![inbox.display().to_string(), single.display().to_string()],
        ..Default::default()
    });
    let recent = tool(&shared, "mail_recent").call(json!({"hours": 24}), &ctx()).await.unwrap().content;
    assert!(recent.contains("Fattura di marzo") && recent.contains("Anna") && recent.contains("Ti mando la fattura"), "{recent}");
    assert!(recent.contains("Ciao") && !recent.contains("Cena"), "{recent}");
    assert!(recent.find("Ciao").unwrap() < recent.find("Fattura").unwrap(), "newest first");
    let found = tool(&shared, "mail_search").call(json!({"query": "fattura venerdì"}), &ctx()).await.unwrap().content;
    assert!(found.contains("Fattura di marzo") && !found.contains("Cena"), "{found}");
    let none = tool(&shared, "mail_search").call(json!({"query": "inesistente"}), &ctx()).await.unwrap().content;
    assert!(none.contains("nessun messaggio"));
    assert!(tool(&shared, "mail_search").call(json!({}), &ctx()).await.is_err());
    // Read-only: nothing was moved.
    assert!(inbox.join("new/a").exists());
}

#[test]
fn urls_are_recognised_and_secrets_are_not_shown() {
    assert!(is_url("webcal://example.org/a.ics") && is_url("HTTPS://x.y/z") && !is_url("/home/x/a.ics"));
    assert_eq!(as_http("webcal://example.org/a.ics"), "https://example.org/a.ics");
    assert_eq!(shorten_url("https://example.org/cal.ics?token=SEGRETO"), "https://example.org/cal.ics");
}

#[test]
fn day_labels_are_in_italian() {
    let d = resolve_local_earliest(civil::date(2030, 6, 10).at(9, 0, 0, 0)).unwrap();
    assert_eq!(day_label(&d), "lunedì 10 giugno");
}

/// Test-only vetting hook that pins a single synthetic public host (`public_host:public_addr.port()`)
/// to a local test server while applying the real `vet_public_url` policy to every other URL.
fn stand_in_vet(public_host: &'static str, public_addr: std::net::SocketAddr) -> IcsVetFn {
    Arc::new(move |u: String| {
        Box::pin(async move {
            if let Ok(parsed) = reqwest::Url::parse(&u) {
                if parsed.host_str().is_some_and(|h| h.eq_ignore_ascii_case(public_host))
                    && parsed.port_or_known_default() == Some(public_addr.port())
                {
                    return Ok(crate::web::Vetted { url: parsed, addrs: vec![public_addr] });
                }
            }
            crate::web::vet_public_url(&u).await
        })
    })
}

#[tokio::test]
async fn calendar_remote_urls_and_local_files_are_fetched_concurrently() {
    use axum::{routing::get, Router};

    use std::sync::atomic::{AtomicUsize, Ordering};

    let (inflight, peak) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let d = day(0);
    let body1 = ics_for(d, 10, "Remoto Beta");
    let body2 = ics_for(d, 9, "Remoto Alfa");
    let body3 = ics_for(d, 11, "Remoto Gamma");
    let delay = std::time::Duration::from_millis(400);

    let app = Router::new()
        .route(
            "/cal1.ics",
            get({
                let (inflight, peak) = (inflight.clone(), peak.clone());
                move || {
                    let b = body1.clone();
                    let (inflight, peak) = (inflight.clone(), peak.clone());
                    async move {
                        peak.fetch_max(inflight.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
                        tokio::time::sleep(delay).await;
                        inflight.fetch_sub(1, Ordering::SeqCst);
                        b
                    }
                }
            }),
        )
        .route(
            "/cal2.ics",
            get({
                let (inflight, peak) = (inflight.clone(), peak.clone());
                move || {
                    let b = body2.clone();
                    let (inflight, peak) = (inflight.clone(), peak.clone());
                    async move {
                        peak.fetch_max(inflight.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
                        tokio::time::sleep(delay).await;
                        inflight.fetch_sub(1, Ordering::SeqCst);
                        b
                    }
                }
            }),
        )
        .route(
            "/cal3.ics",
            get({
                let (inflight, peak) = (inflight.clone(), peak.clone());
                move || {
                    let b = body3.clone();
                    let (inflight, peak) = (inflight.clone(), peak.clone());
                    async move {
                        peak.fetch_max(inflight.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
                        tokio::time::sleep(delay).await;
                        inflight.fetch_sub(1, Ordering::SeqCst);
                        b
                    }
                }
            }),
        );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let dir = tempfile::tempdir().unwrap();
    let local_ics = dir.path().join("locale.ics");
    std::fs::write(&local_ics, ics_for(d, 8, "Locale Zero")).unwrap();

    let port = addr.port();
    let shared = ConnectorSettings::with_ics_vet(
        Config {
            calendar_enabled: true,
            calendar_sources: vec![
                format!("http://cal.example:{port}/cal1.ics"),
                format!("http://cal.example:{port}/cal2.ics"),
                format!("http://cal.example:{port}/cal3.ics"),
                local_ics.display().to_string(),
            ],
            ..Default::default()
        },
        stand_in_vet("cal.example", addr),
    );

    let start_day = midnight(&Zoned::now());
    let t0 = std::time::Instant::now();
    let (events, notes) = shared.calendar_events(&start_day, &(&start_day + SignedDuration::from_hours(24))).await;
    let elapsed = t0.elapsed();

    assert!(notes.is_empty(), "{notes:?}");
    let summaries: Vec<&str> = events.iter().map(|e| e.summary.as_str()).collect();
    assert_eq!(summaries, vec!["Locale Zero", "Remoto Alfa", "Remoto Beta", "Remoto Gamma"]);
    // Counted by overlap, not by the clock (a slow runner stretches any time bound): one after the other, no more than one request is ever in flight.
    assert!(peak.load(Ordering::SeqCst) >= 2, "the remote ICS fetches did not overlap (elapsed {elapsed:?})");
}

#[tokio::test]
async fn fetch_ics_blocks_direct_loopback_private_and_metadata_targets() {
    use axum::{routing::get, Router};
    use std::sync::atomic::{AtomicUsize, Ordering};

    let canary_hits = Arc::new(AtomicUsize::new(0));
    let hits_clone = canary_hits.clone();
    let app = Router::new().route(
        "/ics-ssrf-canary",
        get(move || {
            let h = hits_clone.clone();
            async move {
                h.fetch_add(1, Ordering::SeqCst);
                "BEGIN:VCALENDAR\r\nEND:VCALENDAR\r\n"
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let canary_port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let shared = ConnectorSettings::new(Config { calendar_enabled: true, ..Default::default() });
    let blocked_urls = [
        format!("http://127.0.0.1:{canary_port}/ics-ssrf-canary"),
        format!("webcal://127.0.0.1:{canary_port}/ics-ssrf-canary"),
        format!("http://[::1]:{canary_port}/ics-ssrf-canary"),
        format!("http://localhost:{canary_port}/ics-ssrf-canary"),
        "http://169.254.169.254/latest/meta-data/".to_string(),
        "http://10.0.0.1/cal.ics".to_string(),
        "http://192.168.1.1/cal.ics".to_string(),
        "http://[::ffff:127.0.0.1]/cal.ics".to_string(),
    ];

    for url in &blocked_urls {
        let err = shared.fetch_ics(url).await.expect_err(&format!("{url} must be blocked"));
        assert!(err.contains("non riesco a scaricare il calendario"), "{url}: {err}");
    }
    assert_eq!(canary_hits.load(Ordering::SeqCst), 0, "blocked direct targets must never be contacted");
}

#[tokio::test]
async fn fetch_ics_blocks_redirects_to_internal_targets_and_bounds_hops() {
    use axum::{http::StatusCode, response::IntoResponse, routing::get, Router};
    use std::sync::atomic::{AtomicUsize, Ordering};

    let canary_hits = Arc::new(AtomicUsize::new(0));
    let c_hits = canary_hits.clone();
    let canary_app = Router::new().route(
        "/ics-ssrf-canary",
        get(move || {
            let h = c_hits.clone();
            async move {
                h.fetch_add(1, Ordering::SeqCst);
                "BEGIN:VCALENDAR\r\nEND:VCALENDAR\r\n"
            }
        }),
    );
    let canary_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let canary_port = canary_listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(canary_listener, canary_app).await.unwrap() });

    let d = day(0);
    let ok_ics = ics_for(d, 14, "Dopo Redirect");
    let loop_hits = Arc::new(AtomicUsize::new(0));
    let l_hits = loop_hits.clone();
    let redir = |loc: String| {
        move || {
            let loc = loc.clone();
            async move { (StatusCode::FOUND, [(axum::http::header::LOCATION, loc)]).into_response() }
        }
    };

    let redir_app = Router::new()
        .route("/to-loopback", get(redir(format!("http://127.0.0.1:{canary_port}/ics-ssrf-canary"))))
        .route("/to-v6-loopback", get(redir(format!("http://[::1]:{canary_port}/ics-ssrf-canary"))))
        .route("/to-localhost", get(redir(format!("http://localhost:{canary_port}/ics-ssrf-canary"))))
        .route("/to-metadata", get(redir("http://169.254.169.254/latest/meta-data/".into())))
        .route("/to-private", get(redir("http://192.168.1.10/secret.ics".into())))
        .route("/to-file", get(redir("file:///etc/passwd".into())))
        .route("/relative", get(redir("/final.ics".into())))
        .route(
            "/final.ics",
            get(move || {
                let body = ok_ics.clone();
                async move { body }
            }),
        )
        .route(
            "/loop",
            get(move || {
                let h = l_hits.clone();
                async move {
                    h.fetch_add(1, Ordering::SeqCst);
                    (StatusCode::FOUND, [(axum::http::header::LOCATION, "/loop")]).into_response()
                }
            }),
        );

    let redir_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let redir_addr = redir_listener.local_addr().unwrap();
    let redir_port = redir_addr.port();
    tokio::spawn(async move { axum::serve(redir_listener, redir_app).await.unwrap() });

    let shared = ConnectorSettings::with_ics_vet(
        Config { calendar_enabled: true, ..Default::default() },
        stand_in_vet("public.example", redir_addr),
    );
    let base = format!("http://public.example:{redir_port}");

    for path in ["/to-loopback", "/to-v6-loopback", "/to-localhost", "/to-metadata", "/to-private", "/to-file"] {
        let err = shared.fetch_ics(&format!("{base}{path}")).await.expect_err(&format!("{path} redirect must be blocked"));
        assert!(err.contains("non riesco a scaricare il calendario"), "{path}: {err}");
    }
    assert_eq!(canary_hits.load(Ordering::SeqCst), 0, "canary must never receive a redirected request");

    // Redirect loops are capped at 5 hops (6 requests total).
    let loop_err = shared.fetch_ics(&format!("{base}/loop")).await.expect_err("redirect loop must fail");
    assert!(loop_err.contains("troppi reindirizzamenti"), "{loop_err}");
    assert_eq!(loop_hits.load(Ordering::SeqCst), 6);

    // Valid relative redirect to an allowed host succeeds.
    let body = shared.fetch_ics(&format!("{base}/relative")).await.unwrap();
    assert!(body.contains("Dopo Redirect"), "{body}");
}

#[tokio::test]
async fn fetch_ics_enforces_size_cap_and_preserves_stale_cache_fallback() {
    use axum::{http::StatusCode, routing::get, Router};
    use std::sync::atomic::{AtomicBool, Ordering};

    let d = day(0);
    let good_ics = ics_for(d, 15, "Cached Event");
    let fail_next = Arc::new(AtomicBool::new(false));
    let fail_flag = fail_next.clone();

    let app = Router::new().route("/huge.ics", get(|| async { "A".repeat(MAX_ICS_BYTES + 1024) })).route(
        "/flaky.ics",
        get(move || {
            let good = good_ics.clone();
            let flag = fail_flag.clone();
            async move {
                if flag.load(Ordering::SeqCst) {
                    (StatusCode::SERVICE_UNAVAILABLE, String::new())
                } else {
                    (StatusCode::OK, good)
                }
            }
        }),
    );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let port = addr.port();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let shared =
        ConnectorSettings::with_ics_vet(Config { calendar_enabled: true, ..Default::default() }, stand_in_vet("cal.example", addr));

    let err = shared.fetch_ics(&format!("http://cal.example:{port}/huge.ics")).await.expect_err("oversized ICS must fail");
    assert!(err.contains("troppo grande"), "{err}");

    let url = format!("http://cal.example:{port}/flaky.ics");
    let first = shared.fetch_ics(&url).await.unwrap();
    assert!(first.contains("Cached Event"));

    // Expire cache entry and fail upstream: stale copy must still be returned.
    fail_next.store(true, Ordering::SeqCst);
    {
        let mut cache = shared.cache.lock().unwrap();
        let entry = cache.get_mut(&url).unwrap();
        entry.0 = Instant::now() - std::time::Duration::from_secs(CACHE_TTL_S + 10);
    }
    let stale = shared.fetch_ics(&url).await.unwrap();
    assert!(stale.contains("Cached Event"));
}
