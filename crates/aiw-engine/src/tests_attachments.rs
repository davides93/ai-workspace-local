//! Attachments of the user messages: kinds, limits, storage, what the model receives and the history rule.

use super::attachments::*;
use super::tests::{engine, wait_finished};
use super::*;
use aiw_core::api::{Attachment, AttachmentKind, AttachmentUpload};
use aiw_runtimes::{ContentPart, MsgContent, ScriptedBackend};
use base64::Engine as _;

const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 0];

fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn upload(name: &str, mime: &str, bytes: &[u8]) -> AttachmentUpload {
    AttachmentUpload { name: name.into(), mime: mime.into(), data: b64(bytes) }
}

/// A one-page PDF with a line of text, with correct cross-reference offsets.
pub(crate) fn tiny_pdf(text: &str) -> Vec<u8> {
    let stream = format!("BT /F1 18 Tf 72 700 Td ({text}) Tj ET");
    let objs = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>".to_string(),
        format!("<< /Length {} >>\nstream\n{stream}\nendstream", stream.len()),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
    ];
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = vec![];
    for (i, o) in objs.iter().enumerate() {
        offsets.push(out.len());
        out.extend(format!("{} 0 obj\n{o}\nendobj\n", i + 1).bytes());
    }
    let xref = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).bytes());
    for off in offsets {
        out.extend(format!("{off:010} 00000 n \n").bytes());
    }
    out.extend(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objs.len() + 1).bytes());
    out
}

fn att(id: &str, name: &str, mime: &str, size: u64, kind: AttachmentKind) -> Attachment {
    Attachment { id: id.into(), name: name.into(), mime: mime.into(), size, kind }
}

fn file(a: Attachment, text: Option<&str>, image: bool) -> AttFile {
    let path = PathBuf::from(format!("/data/attachments/s/{}-{}", a.id, a.name));
    let image = image.then(|| format!("data:{};base64,AAAA", a.mime));
    AttFile { att: a, readable_path: Some(path.clone()), path: Some(path), text: text.map(String::from), image }
}

fn user(content: &str, atts: Vec<Attachment>) -> ChatMessage {
    ChatMessage {
        id: new_id("msg"),
        role: "user".into(),
        content: content.into(),
        reasoning: None,
        tool_calls: None,
        tool_call_id: None,
        name: None,
        attachments: (!atts.is_empty()).then_some(atts),
        error_code: None,
        error_params: None,
        created_at: now_rfc3339(),
    }
}

// ------------------------------------------------------------------ pure code

#[test]
fn names_are_made_safe_and_keep_their_extension() {
    assert_eq!(sanitize_name("../../etc/passwd"), "passwd");
    assert_eq!(sanitize_name("C:\\Users\\me\\nota.txt"), "nota.txt");
    assert_eq!(sanitize_name(".hidden"), "hidden");
    assert_eq!(sanitize_name("a\u{0}b\nc.txt"), "abc.txt");
    assert_eq!(sanitize_name(""), "allegato");
    assert_eq!(sanitize_name("../"), "allegato");
    let long = format!("{}.pdf", "è".repeat(300));
    let n = sanitize_name(&long);
    assert!(n.len() <= 120 && n.ends_with(".pdf"), "{n}");
}

#[test]
fn kinds_come_from_the_content_before_the_declared_type() {
    assert_eq!(detect("foto.bin", "application/octet-stream", PNG), (AttachmentKind::Image, "image/png".into()));
    assert_eq!(detect("x.png", "image/png", b"\xFF\xD8\xFFrest").0, AttachmentKind::Image);
    assert_eq!(detect("x", "", b"GIF89a....").1, "image/gif");
    assert_eq!(detect("x", "", b"RIFF\0\0\0\0WEBPVP8 ").1, "image/webp");
    assert_eq!(detect("n.md", "", "# Ciao\nè".as_bytes()), (AttachmentKind::Text, "text/markdown".into()));
    assert_eq!(detect("dati.csv", "text/csv", b"a,b\n1,2").0, AttachmentKind::Text);
    assert_eq!(detect("senza", "", b"solo testo").1, "text/plain");
    assert_eq!(detect("r.pdf", "", b"%PDF-1.7 ...").0, AttachmentKind::Document);
    // binary, NUL bytes, invalid UTF-8, empty, unsupported image formats: plain files
    assert_eq!(detect("a.bin", "", &[0, 1, 2, 3]).0, AttachmentKind::File);
    assert_eq!(detect("a.txt", "", &[0xFF, 0xFE, 0x41]).0, AttachmentKind::File);
    assert_eq!(detect("vuoto.txt", "text/plain", b"").0, AttachmentKind::File);
    assert_eq!(detect("logo.svg", "image/svg+xml", b"<svg/>").0, AttachmentKind::File);
    assert_eq!(detect("a.zip", "application/zip", b"PK\x03\x04\0").0, AttachmentKind::File);
    // an invented mime type is not trusted blindly
    assert_eq!(detect("a.bin", "text/<script>", &[0, 1]).1, "application/octet-stream");
}

#[test]
fn limits_are_checked_with_italian_messages() {
    let err = |u: Vec<AttachmentUpload>| match prepare(u) {
        Err(e) => e.to_string(),
        Ok(_) => panic!("accepted"),
    };
    let nine: Vec<_> = (0..9).map(|i| upload(&format!("{i}.txt"), "", b"x")).collect();
    assert!(err(nine).contains("al massimo 8 file"));
    let big = vec![b'a'; (10 << 20) + 1];
    assert!(err(vec![upload("grande.txt", "", &big)]).contains("«grande.txt» è troppo grande"));
    let nine_mb = vec![b'a'; 9 << 20];
    let total: Vec<_> = (0..3).map(|i| upload(&format!("{i}.txt"), "", &nine_mb)).collect();
    assert!(err(total).contains("in totale al massimo 25 MB"));
    assert!(err(vec![AttachmentUpload { name: "x".into(), mime: String::new(), data: "!!!".into() }]).contains("non è leggibile"));
    let ok = prepare(vec![upload("../a.txt", "", b"ciao"), upload("b.png", "", PNG)]).unwrap();
    assert_eq!((ok[0].name.as_str(), ok[0].kind), ("a.txt", AttachmentKind::Text));
    assert_eq!(ok[1].kind, AttachmentKind::Image);
}

#[test]
fn text_and_documents_are_inlined_in_blocks() {
    let files = vec![
        file(att("att_1", "nota.txt", "text/plain", 5, AttachmentKind::Text), Some("ciao"), false),
        file(att("att_2", "r.pdf", "application/pdf", 900, AttachmentKind::Document), Some("testo del pdf"), false),
    ];
    let r = render_attachments(&files, true, true);
    assert_eq!(r.text, "\n\n[Allegato: nota.txt]\nciao\n[Fine allegato]\n\n[Allegato: r.pdf]\ntesto del pdf\n[Fine allegato]");
    assert!(r.images.is_empty() && !r.vision_blocked);
}

#[test]
fn a_long_text_is_clipped_and_names_where_to_read_it() {
    let long = "Q".repeat(TEXT_BUDGET + 500);
    let files = vec![file(att("att_1", "grande.txt", "text/plain", long.len() as u64, AttachmentKind::Text), Some(&long), false)];
    let r = render_attachments(&files, true, true);
    assert_eq!(r.text.matches('Q').count(), TEXT_BUDGET);
    assert!(r.text.contains("troncato") && r.text.contains("/data/attachments/s/att_1-grande.txt"), "{}", r.text);
    assert!(r.text.ends_with("[Fine allegato]"));
}

#[test]
fn the_total_budget_of_a_message_is_shared_and_the_rest_becomes_a_note() {
    let chunk = "y".repeat(TEXT_BUDGET);
    let files: Vec<AttFile> = (0..5)
        .map(|i| file(att(&format!("att_{i}"), &format!("f{i}.txt"), "text/plain", 100, AttachmentKind::Text), Some(&chunk), false))
        .collect();
    let r = render_attachments(&files, true, true);
    assert_eq!(r.text.matches('y').count(), TOTAL_TEXT_BUDGET);
    assert!(r.text.contains("[Allegato: f3.txt] Contenuto non incluso"), "{}", r.text);
    assert!(r.text.contains("/data/attachments/s/att_4-f4.txt"));
}

#[test]
fn other_files_are_only_described_with_their_path() {
    let files = vec![
        file(att("att_1", "dati.zip", "application/zip", 2048, AttachmentKind::File), None, false),
        file(att("att_2", "scan.pdf", "application/pdf", 1_500_000, AttachmentKind::File), None, false),
    ];
    let r = render_attachments(&files, true, true);
    assert!(r.text.contains("[Allegato: dati.zip] File allegato (application/zip, 2,0 KB), non incluso nel messaggio."), "{}", r.text);
    assert!(r.text.contains("/data/attachments/s/att_1-dati.zip"));
    assert!(r.text.contains("scansione") && r.text.contains("1,4 MB"));
}

#[test]
fn images_become_parts_unless_the_model_cannot_see_them() {
    let files = vec![file(att("att_1", "foto.png", "image/png", 10, AttachmentKind::Image), None, true)];
    let r = render_attachments(&files, true, true);
    assert_eq!(r.images, vec!["data:image/png;base64,AAAA".to_string()]);
    assert_eq!(r.text, "\n\n[Immagine allegata: foto.png]");
    let blind = render_attachments(&files, true, false);
    assert!(blind.images.is_empty() && blind.vision_blocked);
    assert!(blind.text.contains("non può vedere le immagini"));
}

#[test]
fn a_missing_file_is_a_note_and_never_an_error() {
    let mut f = file(att("att_1", "sparito.txt", "text/plain", 5, AttachmentKind::Text), None, false);
    f.path = None;
    let r = render_attachments(&[f], true, true);
    assert_eq!(r.text, "\n\n[Allegato: sparito.txt] Il file non è più disponibile.");
}

#[test]
fn history_keeps_the_text_of_every_attachment_and_the_images_of_the_last_two_messages() {
    let img = |i: usize| att(&format!("att_{i}"), &format!("foto{i}.png"), "image/png", 10, AttachmentKind::Image);
    let stored = vec![
        user("uno", vec![img(1)]),
        user("due", vec![img(2)]),
        user("tre", vec![img(3)]),
        user("quattro", vec![att("att_9", "n.txt", "text/plain", 3, AttachmentKind::Text)]),
        user("solo testo", vec![]),
    ];
    let mut asked = vec![];
    let msgs = build_history(&stored, true, &mut |m, want| {
        asked.push((m.content.clone(), want));
        m.attachments
            .as_ref()
            .unwrap()
            .iter()
            .map(|a| file(a.clone(), (a.kind == AttachmentKind::Text).then_some("contenuto"), want && a.kind == AttachmentKind::Image))
            .collect()
    });
    assert_eq!(msgs.len(), 5);
    assert_eq!(asked.iter().map(|(_, w)| *w).collect::<Vec<_>>(), vec![false, true, true, false]);
    // the oldest image is a note, the recent ones are parts
    assert!(matches!(&msgs[0].content, Some(MsgContent::Text(t)) if t.contains("Non è più mostrata") && t.starts_with("uno")));
    assert!(matches!(&msgs[1].content, Some(MsgContent::Parts(p)) if p.len() == 2));
    assert!(matches!(&msgs[2].content, Some(MsgContent::Parts(p)) if p.len() == 2));
    assert!(matches!(&msgs[3].content, Some(MsgContent::Text(t)) if t.contains("[Allegato: n.txt]\ncontenuto\n[Fine allegato]")));
    assert_eq!(msgs[4].text(), "solo testo");
}

#[test]
fn history_skips_blocked_prompts_and_notes() {
    let mut blocked = user("vietato", vec![att("att_1", "a.png", "image/png", 1, AttachmentKind::Image)]);
    blocked.name = Some(BLOCKED_PROMPT_MESSAGE.into());
    let msgs = build_history(&[blocked, user("ok", vec![])], true, &mut |_, _| panic!("must not be loaded"));
    assert_eq!(msgs.len(), 1);
}

// ------------------------------------------------------------------ engine

async fn attach_engine(caps: Option<Vec<&str>>) -> (Engine, ScriptedBackend, tempfile::TempDir, tempfile::TempDir) {
    let (e, d, w) = engine(vec![]).await;
    let backend = ScriptedBackend::new(vec![ScriptedBackend::text_turn("visto"), ScriptedBackend::text_turn("ancora")]);
    e.register_native_runtime("llama-server", Arc::new(backend.clone()));
    let mut p = e.profile("default").unwrap();
    p.runtime_id = "llama-server".into();
    e.save_profile(p).unwrap();
    if let Some(caps) = caps {
        *e.0.models.write().unwrap() = vec![LocalModel {
            id: "scripted".into(),
            name: "Scripted".into(),
            capabilities: caps.into_iter().map(String::from).collect(),
            ..Default::default()
        }];
    }
    (e, backend, d, w)
}

/// The messages of the `n`-th request the backend received (the lock is not kept).
fn request_messages(b: &ScriptedBackend, n: usize) -> Vec<aiw_runtimes::Msg> {
    b.requests.lock().unwrap()[n].messages.clone()
}

fn custom(e: &Engine, run: &str, name: &str) -> Vec<Value> {
    e.run_events(run)
        .iter()
        .filter_map(|s| match serde_json::to_value(&s.event.event).unwrap() {
            v if v["type"] == "CUSTOM" && v["name"] == name => Some(v["value"].clone()),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn a_run_stores_the_attachments_and_the_model_receives_them() {
    let (e, backend, d, _w) = attach_engine(None).await;
    let s = e.create_session("operator", None).unwrap();
    let run = e
        .start_run_attach(
            &s.id,
            "Che cosa dice?".into(),
            None,
            None,
            vec![upload("../nota.txt", "text/plain", "Il gatto è sul tavolo".as_bytes()), upload("foto.png", "", PNG)],
        )
        .await
        .unwrap();
    wait_finished(&e, &run).await;
    let msgs = e.messages(&s.id).unwrap();
    assert_eq!(msgs[0].content, "Che cosa dice?", "the stored text is what was typed");
    let atts = msgs[0].attachments.clone().unwrap();
    assert_eq!(atts.len(), 2);
    assert_eq!((atts[0].name.as_str(), atts[0].kind, atts[0].size), ("nota.txt", AttachmentKind::Text, 22));
    assert_eq!((atts[1].mime.as_str(), atts[1].kind), ("image/png", AttachmentKind::Image));
    let json = serde_json::to_string(&msgs[0]).unwrap();
    assert!(!json.contains(d.path().to_str().unwrap()), "no absolute path in the message: {json}");
    // on disk
    let dir = d.path().join("attachments").join(&s.id);
    assert!(dir.join(format!("{}-nota.txt", atts[0].id)).is_file());
    // what the model got
    let sent = request_messages(&backend, 0);
    let last = sent.last().unwrap();
    let Some(MsgContent::Parts(parts)) = &last.content else { panic!("{:?}", last.content) };
    let ContentPart::Text { text } = &parts[0] else { panic!() };
    assert!(text.starts_with("Che cosa dice?\n\n[Allegato: nota.txt]\nIl gatto è sul tavolo\n[Fine allegato]"), "{text}");
    assert!(text.contains("[Immagine allegata: foto.png]"));
    assert!(matches!(&parts[1], ContentPart::ImageUrl { image_url } if image_url.url.starts_with("data:image/png;base64,")));
    // the agent may read the folder (and only that) next to the workspace
    let input = e.build_input_at(
        "r",
        &s.id,
        e.agent("operator").unwrap(),
        e.profile("default").unwrap(),
        vec![],
        String::new(),
        CancellationToken::new(),
        0,
        Default::default(),
        None,
    );
    assert!(input.tool_ctx.read_roots.contains(&dir));
    // the data comes back for the UI
    let data = e.attachment_data(&s.id, &atts[0].id).unwrap();
    assert_eq!((data.name.as_str(), data.mime.as_str()), ("nota.txt", "text/plain"));
    assert_eq!(base64::engine::general_purpose::STANDARD.decode(data.data).unwrap(), "Il gatto è sul tavolo".as_bytes());
    assert!(matches!(e.attachment_data(&s.id, "att_nope"), Err(Error::NotFound(_))));
    assert!(matches!(e.attachment_data(&s.id, "../../x"), Err(Error::NotFound(_))));
    // a follow-up keeps the text of the file in the history
    let run2 = e.start_run(&s.id, "E poi?".into()).await.unwrap();
    wait_finished(&e, &run2).await;
    let hist: Vec<String> = request_messages(&backend, 1).iter().map(|m| m.text()).collect();
    assert!(hist.iter().any(|t| t.contains("Il gatto è sul tavolo")), "{hist:?}");
}

#[tokio::test]
async fn an_attachment_alone_is_a_message_and_names_the_session() {
    let (e, backend, _d, _w) = attach_engine(None).await;
    let s = e.create_session("operator", None).unwrap();
    let run = e.start_run_attach(&s.id, "  ".into(), None, None, vec![upload("bilancio.csv", "", b"a;b\n1;2")]).await.unwrap();
    wait_finished(&e, &run).await;
    assert_eq!(e.session(&s.id).unwrap().title, "bilancio.csv");
    assert!(request_messages(&backend, 0).last().unwrap().text().contains("[Allegato: bilancio.csv]"));
    // neither text nor files is still empty
    let err = e.start_run_attach(&s.id, "".into(), None, None, vec![]).await.unwrap_err();
    assert!(matches!(err, Error::Invalid(_)));
}

#[tokio::test]
async fn a_model_without_vision_gets_a_note_and_a_warning_event() {
    let (e, backend, _d, _w) = attach_engine(Some(vec!["chat"])).await;
    let s = e.create_session("operator", None).unwrap();
    let run = e.start_run_attach(&s.id, "Guarda".into(), None, None, vec![upload("foto.png", "", PNG)]).await.unwrap();
    wait_finished(&e, &run).await;
    let sent = request_messages(&backend, 0);
    let last = sent.last().unwrap();
    assert!(matches!(&last.content, Some(MsgContent::Text(t)) if t.contains("non può vedere le immagini")), "{:?}", last.content);
    let ev = custom(&e, &run, "aiw.attachments");
    assert_eq!(ev.len(), 1);
    assert_eq!(ev[0]["warning"], NO_VISION_WARNING);
    // a model with vision gets the image and no warning
    let (e, backend, _d, _w) = attach_engine(Some(vec!["chat", "vision"])).await;
    let s = e.create_session("operator", None).unwrap();
    let run = e.start_run_attach(&s.id, "Guarda".into(), None, None, vec![upload("foto.png", "", PNG)]).await.unwrap();
    wait_finished(&e, &run).await;
    assert!(matches!(&request_messages(&backend, 0).last().unwrap().content, Some(MsgContent::Parts(_))));
    assert!(custom(&e, &run, "aiw.attachments").is_empty());
}

#[tokio::test]
async fn too_many_or_too_large_attachments_are_refused_before_anything_is_stored() {
    let (e, _b, d, _w) = attach_engine(None).await;
    let s = e.create_session("operator", None).unwrap();
    let nine: Vec<_> = (0..9).map(|i| upload(&format!("{i}.txt"), "", b"x")).collect();
    assert!(matches!(e.start_run_attach(&s.id, "ciao".into(), None, None, nine).await, Err(Error::Invalid(_))));
    assert!(e.messages(&s.id).unwrap().is_empty());
    assert!(!d.path().join("attachments").join(&s.id).exists());
}

#[tokio::test]
async fn deleting_the_session_deletes_its_attachments() {
    let (e, _b, d, _w) = attach_engine(None).await;
    let s = e.create_session("operator", None).unwrap();
    let run = e.start_run_attach(&s.id, "ciao".into(), None, None, vec![upload("a.txt", "", b"uno")]).await.unwrap();
    wait_finished(&e, &run).await;
    let dir = d.path().join("attachments").join(&s.id);
    assert!(dir.is_dir());
    e.delete_session(&s.id).unwrap();
    assert!(!dir.exists());
}

#[tokio::test]
async fn a_deleted_file_is_a_note_in_the_next_turn() {
    let (e, backend, d, _w) = attach_engine(None).await;
    let s = e.create_session("operator", None).unwrap();
    let run = e.start_run_attach(&s.id, "ciao".into(), None, None, vec![upload("a.txt", "", b"uno")]).await.unwrap();
    wait_finished(&e, &run).await;
    std::fs::remove_dir_all(d.path().join("attachments")).unwrap();
    let run2 = e.start_run(&s.id, "ancora".into()).await.unwrap();
    wait_finished(&e, &run2).await;
    assert!(request_messages(&backend, 1).iter().any(|m| m.text().contains("[Allegato: a.txt] Il file non è più disponibile.")));
}

#[tokio::test]
async fn a_pdf_keeps_its_text_next_to_the_original() {
    let (e, backend, d, _w) = attach_engine(None).await;
    let s = e.create_session("operator", None).unwrap();
    let run = e
        .start_run_attach(
            &s.id,
            "Riassumi".into(),
            None,
            None,
            vec![upload("contratto.pdf", "application/pdf", &tiny_pdf("Canone mensile 500 euro"))],
        )
        .await
        .unwrap();
    wait_finished(&e, &run).await;
    let a = e.messages(&s.id).unwrap()[0].attachments.clone().unwrap().remove(0);
    assert_eq!(a.kind, AttachmentKind::Document, "text could be extracted");
    let side = d.path().join("attachments").join(&s.id).join(format!("{}.extracted.txt", a.id));
    assert!(std::fs::read_to_string(side).unwrap().contains("Canone mensile 500 euro"));
    assert!(request_messages(&backend, 0).last().unwrap().text().contains("Canone mensile 500 euro"));
}

#[tokio::test]
async fn a_pdf_without_text_or_a_damaged_one_is_a_plain_file() {
    let (e, backend, _d, _w) = attach_engine(None).await;
    let s = e.create_session("operator", None).unwrap();
    let uploads = vec![upload("scan.pdf", "", &tiny_pdf("")), upload("rotto.pdf", "", b"%PDF-1.4 non e' un pdf")];
    let run = e.start_run_attach(&s.id, "ciao".into(), None, None, uploads).await.unwrap();
    wait_finished(&e, &run).await;
    let atts = e.messages(&s.id).unwrap()[0].attachments.clone().unwrap();
    assert!(atts.iter().all(|a| a.kind == AttachmentKind::File), "{atts:?}");
    let text = request_messages(&backend, 0).last().unwrap().text();
    assert!(text.contains("PDF senza testo leggibile"), "{text}");
}

#[tokio::test]
async fn save_attachments_matches_disk_loading_for_all_kinds_and_truncation() {
    let (e, _b, _d, _w) = attach_engine(None).await;
    let s = e.create_session("operator", None).unwrap();
    let long_text = format!("{}{}", "x".repeat(160_000), "è".repeat(100));
    let uploads = vec![
        upload("foto.png", "", PNG),
        upload("nota.txt", "text/plain", "Il gatto è sul tavolo".as_bytes()),
        upload("lungo.txt", "text/plain", long_text.as_bytes()),
        upload("contratto.pdf", "application/pdf", &tiny_pdf("Canone mensile 500 euro")),
        upload("scan.pdf", "application/pdf", &tiny_pdf("")),
        upload("dati.bin", "application/octet-stream", &[0, 1, 2, 3, 4]),
    ];
    let prepared = prepare(uploads).unwrap();
    let (atts, mem_files) = e.save_attachments(&s.id, prepared, true).await.unwrap();
    let disk_files = e.load_attachment_files(&s.id, &atts, true);
    assert_eq!(mem_files.len(), disk_files.len());
    for (m, d) in mem_files.iter().zip(disk_files.iter()) {
        assert_eq!(m.att.id, d.att.id);
        assert_eq!(m.att.name, d.att.name);
        assert_eq!(m.att.mime, d.att.mime);
        assert_eq!(m.att.size, d.att.size);
        assert_eq!(m.att.kind, d.att.kind);
        assert_eq!(m.path, d.path);
        assert_eq!(m.readable_path, d.readable_path);
        assert_eq!(m.text, d.text);
        assert_eq!(m.image, d.image);
    }
    assert_eq!(render_attachments(&mem_files, true, true), render_attachments(&disk_files, true, true));

    // When want_images is false, save_attachments skips image encoding just like disk loading.
    let prepared_no_img = prepare(vec![upload("foto2.png", "", PNG)]).unwrap();
    let (atts_no_img, mem_no_img) = e.save_attachments(&s.id, prepared_no_img, false).await.unwrap();
    let disk_no_img = e.load_attachment_files(&s.id, &atts_no_img, false);
    assert_eq!(mem_no_img[0].image, None);
    assert_eq!(mem_no_img[0].image, disk_no_img[0].image);
    assert_eq!(mem_no_img[0].path, disk_no_img[0].path);
}

#[tokio::test]
async fn save_attachments_cleans_up_all_written_files_on_write_error() {
    let (e, _b, d, _w) = attach_engine(None).await;
    let s = e.create_session("operator", None).unwrap();
    let files = vec![
        Prepared { name: "primo.txt".into(), mime: "text/plain".into(), bytes: b"ciao".to_vec(), kind: AttachmentKind::Text },
        Prepared {
            name: "contratto.pdf".into(),
            mime: "application/pdf".into(),
            bytes: tiny_pdf("Testo estratto"),
            kind: AttachmentKind::Document,
        },
        // Non-existent nested directory forces std::fs::write to fail cross-platform after earlier files were written.
        Prepared {
            name: "missing_subdir/boom.txt".into(),
            mime: "text/plain".into(),
            bytes: b"fallisce".to_vec(),
            kind: AttachmentKind::Text,
        },
    ];
    let err = e.save_attachments(&s.id, files, true).await.unwrap_err();
    assert!(matches!(err, Error::Other(ref msg) if msg.contains("Non riesco a salvare l'allegato")), "{err:?}");
    let dir = d.path().join("attachments").join(&s.id);
    let remaining: Vec<_> = std::fs::read_dir(&dir).unwrap().filter_map(|entry| entry.ok()).collect();
    assert!(remaining.is_empty(), "expected cleanup to remove all written files, found: {remaining:?}");
}

#[test]
fn history_replay_window_and_vision_blocked_track_recent_images() {
    let img = |i: usize| att(&format!("att_{i}"), &format!("foto{i}.png"), "image/png", 10, AttachmentKind::Image);
    let mut blocked = user("vietato", vec![img(99)]);
    blocked.name = Some(BLOCKED_PROMPT_MESSAGE.into());

    // Blocked prompts and text-only messages do not force vision.
    let no_replay = vec![(1, blocked), (2, user("solo testo", vec![]))];
    assert!(!history_has_replayable_images(&no_replay));

    // Only the last HISTORY_IMAGE_MESSAGES user image messages stay in the replay window.
    let stored = vec![(1, user("uno", vec![img(1)])), (2, user("due", vec![img(2)])), (3, user("tre", vec![img(3)]))];
    assert!(history_has_replayable_images(&stored));
    assert_eq!(recent_image_message_indices(&stored), vec![2, 1]);

    // When vision is false, build_history_with_seqs reports vision_blocked = true.
    let (_, _, vision_blocked) = build_history_with_seqs(&stored, false, &mut |m, want| {
        assert!(!want, "images must not be loaded when vision is false");
        m.attachments.as_ref().unwrap().iter().map(|a| file(a.clone(), None, false)).collect()
    });
    assert!(vision_blocked, "stripping replayable history images must set vision_blocked");

    // When vision is true, build_history_with_seqs reports vision_blocked = false.
    let (_, _, vision_blocked_ok) = build_history_with_seqs(&stored, true, &mut |m, want| {
        m.attachments.as_ref().unwrap().iter().map(|a| file(a.clone(), None, want)).collect()
    });
    assert!(!vision_blocked_ok);
}

#[tokio::test]
async fn text_only_model_emits_no_vision_warning_once_on_history_followup_and_combined_turn() {
    let (e, _backend, _d, _w) = attach_engine(Some(vec!["chat", "vision"])).await;
    // Provide three scripted turns on llama-server.
    let backend = ScriptedBackend::new(vec![
        ScriptedBackend::text_turn("turn1-vision"),
        ScriptedBackend::text_turn("turn2-text-only"),
        ScriptedBackend::text_turn("turn3-both-blocked"),
    ]);
    e.register_native_runtime("llama-server", Arc::new(backend.clone()));

    let s = e.create_session("operator", None).unwrap();

    // Turn 1: upload an image while the model supports vision -> no warning.
    let run1 = e.start_run_attach(&s.id, "Guarda".into(), None, None, vec![upload("foto1.png", "", PNG)]).await.unwrap();
    wait_finished(&e, &run1).await;
    assert!(custom(&e, &run1, ATTACHMENTS_EVENT).is_empty());

    // Switch the active model to text-only (no "vision" capability).
    *e.0.models.write().unwrap() = vec![LocalModel {
        id: "scripted".into(),
        name: "Scripted Text Only".into(),
        capabilities: vec!["chat".into()],
        ..Default::default()
    }];

    // Turn 2: text-only follow-up strips prior history image and emits NO_VISION_WARNING once.
    let run2 = e.start_run(&s.id, "Cosa c'era nella foto?".into()).await.unwrap();
    wait_finished(&e, &run2).await;
    let ev2 = custom(&e, &run2, ATTACHMENTS_EVENT);
    assert_eq!(ev2.len(), 1, "expected exactly one NO_VISION_WARNING event on text-only follow-up: {ev2:?}");
    assert_eq!(ev2[0]["warning"], NO_VISION_WARNING);
    assert!(
        request_messages(&backend, 1).iter().all(
            |m| !matches!(&m.content, Some(MsgContent::Parts(parts)) if parts.iter().any(|p| matches!(p, ContentPart::ImageUrl { .. })))
        ),
        "text-only model must not receive image parts from history"
    );

    // Turn 3: both history image AND current-turn image are blocked -> still only ONE warning event.
    let run3 = e.start_run_attach(&s.id, "E questa?".into(), None, None, vec![upload("foto2.png", "", PNG)]).await.unwrap();
    wait_finished(&e, &run3).await;
    let ev3 = custom(&e, &run3, ATTACHMENTS_EVENT);
    assert_eq!(ev3.len(), 1, "must not emit duplicate NO_VISION_WARNING events: {ev3:?}");
    assert_eq!(ev3[0]["warning"], NO_VISION_WARNING);
}

#[tokio::test]
async fn replay_reloads_text_pdf_and_image_attachments_and_handles_missing_files() {
    let (e, _b, d, _w) = attach_engine(Some(vec!["chat", "vision"])).await;
    let backend = ScriptedBackend::new((0..5).map(|i| ScriptedBackend::text_turn(&format!("ok {i}"))).collect());
    e.register_native_runtime("llama-server", Arc::new(backend.clone()));
    let s = e.create_session("operator", None).unwrap();
    let uploads = vec![
        upload("nota.txt", "text/plain", b"Appunti importanti del turno"),
        upload("contratto.pdf", "application/pdf", &tiny_pdf("Canone mensile 500 euro")),
        upload("foto.png", "image/png", PNG),
    ];
    let run1 = e.start_run_attach(&s.id, "Analizza tutto".into(), None, None, uploads).await.unwrap();
    wait_finished(&e, &run1).await;

    let msgs = e.messages(&s.id).unwrap();
    let user_id = msgs.iter().find(|m| m.role == "user").unwrap().id.clone();

    let assert_user_turn_has_all_attachments = |req_idx: usize, expected_text: &str| {
        let sent = request_messages(&backend, req_idx);
        let last = sent.last().expect("expected user message in backend request");
        assert_eq!(last.role, "user");
        let text = last.text();
        assert!(text.contains(expected_text), "req {req_idx} missing prompt text: {text}");
        assert!(text.contains("Appunti importanti del turno"), "req {req_idx} missing text attachment: {text}");
        assert!(text.contains("Canone mensile 500 euro"), "req {req_idx} missing PDF attachment: {text}");
        let has_img = matches!(
            &last.content,
            Some(MsgContent::Parts(parts)) if parts.iter().any(|p| matches!(p, ContentPart::ImageUrl { image_url } if image_url.url.starts_with("data:image/png;base64,")))
        );
        assert!(has_img, "req {req_idx} missing reloaded image part: {:?}", last.content);
    };

    // 1) Initial run has all three attachments.
    assert_user_turn_has_all_attachments(0, "Analizza tutto");

    // 2) Edit with empty text (attachment-only edit) reloads all three attachments into user_extra.
    let run2 = e.edit_message(&s.id, &user_id, String::new(), None, None, vec![], None).await.unwrap();
    wait_finished(&e, &run2).await;
    assert_user_turn_has_all_attachments(1, "[Allegato: nota.txt]");

    // 3) Regenerate assistant reply reloads all three attachments.
    let asst_id = e.messages(&s.id).unwrap().iter().rev().find(|m| m.role == "assistant").unwrap().id.clone();
    let run3 = e.regenerate_message(&s.id, &asst_id, None, None, vec![], None).await.unwrap();
    wait_finished(&e, &run3).await;
    assert_user_turn_has_all_attachments(2, "[Allegato: nota.txt]");

    // 4) Retry run reloads all three attachments.
    let run4 = e.retry_run(&s.id, None, None, vec![], None).await.unwrap();
    wait_finished(&e, &run4).await;
    assert_user_turn_has_all_attachments(3, "[Allegato: nota.txt]");

    // 5) Missing attachment files on disk fall back gracefully without failing the run.
    std::fs::remove_dir_all(d.path().join("attachments")).unwrap();
    let run5 = e.retry_run(&s.id, None, None, vec![], None).await.unwrap();
    wait_finished(&e, &run5).await;
    let last_missing = request_messages(&backend, 4).pop().unwrap().text();
    assert!(last_missing.contains("[Allegato: nota.txt] Il file non è più disponibile."), "{last_missing}");
}

#[tokio::test]
async fn replay_with_image_attachment_emits_no_vision_warning_when_model_lacks_vision() {
    let (e, backend, _d, _w) = attach_engine(Some(vec!["chat"])).await;
    let s = e.create_session("operator", None).unwrap();
    let run1 = e.start_run_attach(&s.id, "Guarda".into(), None, None, vec![upload("foto.png", "image/png", PNG)]).await.unwrap();
    wait_finished(&e, &run1).await;

    let asst_id = e.messages(&s.id).unwrap().iter().rev().find(|m| m.role == "assistant").unwrap().id.clone();
    let run2 = e.regenerate_message(&s.id, &asst_id, None, None, vec![], None).await.unwrap();
    wait_finished(&e, &run2).await;

    let sent = request_messages(&backend, 1);
    let last = sent.last().unwrap();
    assert!(matches!(&last.content, Some(MsgContent::Text(t)) if t.contains("non può vedere le immagini")), "{:?}", last.content);
    let ev = custom(&e, &run2, "aiw.attachments");
    assert_eq!(ev.len(), 1);
    assert_eq!(ev[0]["warning"], NO_VISION_WARNING);
}

#[tokio::test]
async fn replay_preserves_and_overrides_web_search_and_knowledge_collections() {
    let (e, _b, _d, _w) = attach_engine(None).await;
    let backend = ScriptedBackend::new((0..4).map(|i| ScriptedBackend::text_turn(&format!("ok {i}"))).collect());
    e.register_native_runtime("llama-server", Arc::new(backend.clone()));
    e.set_config("global", "search.provider", json!("duckduckgo")).unwrap();
    e.set_config("global", "routing.mode", json!("hybrid_ask")).unwrap();
    let col_a = e.kb_create_collection(aiw_core::api::KbCollectionCreate { name: "raccolta_alpha".into(), ..Default::default() }).unwrap();
    let col_b = e.kb_create_collection(aiw_core::api::KbCollectionCreate { name: "raccolta_beta".into(), ..Default::default() }).unwrap();

    let s = e.create_session("operator", None).unwrap();
    let run1 = e
        .start_run_scoped(&s.id, "Controlla i documenti".into(), None, None, Some(WebSearchMode::Off), vec![], None, vec![col_a.id.clone()])
        .await
        .unwrap();
    wait_finished(&e, &run1).await;

    let msgs = e.messages(&s.id).unwrap();
    let user_id = msgs.iter().find(|m| m.role == "user").unwrap().id.clone();
    let asst_id = msgs.iter().rev().find(|m| m.role == "assistant").unwrap().id.clone();

    // 1) Regenerate omitting web_search & knowledge_collections preserves Off and col_a.
    let run2 = e.regenerate_message(&s.id, &asst_id, None, None, vec![], None).await.unwrap();
    wait_finished(&e, &run2).await;

    // 2) Edit with explicit overrides switches to On and col_b.
    let run3 = e
        .edit_message(&s.id, &user_id, "Controlla anche online".into(), None, Some(WebSearchMode::On), vec![col_b.id.clone()], None)
        .await
        .unwrap();
    wait_finished(&e, &run3).await;

    // 3) Retry omitting both preserves the updated On and col_b.
    let run4 = e.retry_run(&s.id, None, None, vec![], None).await.unwrap();
    wait_finished(&e, &run4).await;

    let reqs = backend.requests.lock().unwrap();
    assert_eq!(reqs.len(), 4);

    // Initial + regenerate: web_search off, scoped to raccolta_alpha.
    for idx in [0, 1] {
        assert!(!reqs[idx].tools.iter().any(|t| t.function.name == "web_search"), "req {idx} must keep web_search off");
        let sys = reqs[idx].messages[0].text();
        assert!(sys.contains("«raccolta_alpha»"), "req {idx} missing col_a scope: {sys}");
        assert!(!sys.contains("«raccolta_beta»"), "req {idx} must not contain col_b: {sys}");
    }
    // Edit + retry: web_search on, scoped to raccolta_beta.
    for idx in [2, 3] {
        assert!(reqs[idx].tools.iter().any(|t| t.function.name == "web_search"), "req {idx} must expose web_search when on");
        let sys = reqs[idx].messages[0].text();
        assert!(sys.contains("«raccolta_beta»"), "req {idx} missing col_b scope: {sys}");
        assert!(!sys.contains("«raccolta_alpha»"), "req {idx} must not contain col_a: {sys}");
    }
}

#[tokio::test]
async fn replay_triggers_vision_routing_for_stored_image_attachments() {
    let (e, _d, _w) = engine(vec![]).await;
    let embedded = ScriptedBackend::new((0..4).map(|_| ScriptedBackend::text_turn("embedded")).collect());
    let server = ScriptedBackend::new((0..4).map(|_| ScriptedBackend::text_turn("server")).collect());
    e.register_native_runtime("llama-embedded", Arc::new(embedded.clone()));
    e.register_native_runtime("llama-server", Arc::new(server.clone()));
    *e.0.models.write().unwrap() = vec![LocalModel {
        id: "scripted".into(),
        name: "Scripted".into(),
        format: "gguf".into(),
        capabilities: vec!["chat".into(), "vision".into()],
        ..Default::default()
    }];
    let mut prof = e.profile("default").unwrap();
    prof.runtime_id = "auto".into();
    e.save_profile(prof).unwrap();

    let s = e.create_session("operator", None).unwrap();
    let run1 = e.start_run_attach(&s.id, "Cosa vedi?".into(), None, None, vec![upload("foto.png", "image/png", PNG)]).await.unwrap();
    wait_finished(&e, &run1).await;

    let asst_id = e.messages(&s.id).unwrap().iter().rev().find(|m| m.role == "assistant").unwrap().id.clone();
    let run2 = e.regenerate_message(&s.id, &asst_id, None, None, vec![], None).await.unwrap();
    wait_finished(&e, &run2).await;

    assert_eq!(embedded.requests.lock().unwrap().len(), 0, "vision turns must not route to non-vision llama-embedded");
    assert_eq!(server.requests.lock().unwrap().len(), 2, "both initial and replayed image turns must route to vision-capable llama-server");
}
