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

#[tokio::test]
async fn calendar_remote_urls_and_local_files_are_fetched_concurrently() {
    use axum::{routing::get, Router};

    let d = day(0);
    let body1 = ics_for(d, 10, "Remoto Beta");
    let body2 = ics_for(d, 9, "Remoto Alfa");
    let body3 = ics_for(d, 11, "Remoto Gamma");
    let delay = std::time::Duration::from_millis(250);

    let app = Router::new()
        .route(
            "/cal1.ics",
            get(move || {
                let b = body1.clone();
                async move {
                    tokio::time::sleep(delay).await;
                    b
                }
            }),
        )
        .route(
            "/cal2.ics",
            get(move || {
                let b = body2.clone();
                async move {
                    tokio::time::sleep(delay).await;
                    b
                }
            }),
        )
        .route(
            "/cal3.ics",
            get(move || {
                let b = body3.clone();
                async move {
                    tokio::time::sleep(delay).await;
                    b
                }
            }),
        );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let dir = tempfile::tempdir().unwrap();
    let local_ics = dir.path().join("locale.ics");
    std::fs::write(&local_ics, ics_for(d, 8, "Locale Zero")).unwrap();

    let shared = ConnectorSettings::new(Config {
        calendar_enabled: true,
        calendar_sources: vec![
            format!("http://{addr}/cal1.ics"),
            format!("http://{addr}/cal2.ics"),
            format!("http://{addr}/cal3.ics"),
            local_ics.display().to_string(),
        ],
        ..Default::default()
    });

    let start_day = midnight(&Zoned::now());
    let t0 = std::time::Instant::now();
    let (events, notes) = shared.calendar_events(&start_day, &(&start_day + SignedDuration::from_hours(24))).await;
    let elapsed = t0.elapsed();

    assert!(notes.is_empty(), "{notes:?}");
    let summaries: Vec<&str> = events.iter().map(|e| e.summary.as_str()).collect();
    assert_eq!(summaries, vec!["Locale Zero", "Remoto Alfa", "Remoto Beta", "Remoto Gamma"]);
    assert!(elapsed < std::time::Duration::from_millis(650), "expected concurrent ICS fetch (~250ms), got {elapsed:?}");
}
