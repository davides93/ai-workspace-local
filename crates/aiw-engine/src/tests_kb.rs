//! The knowledge base: chunking, ranking, ingestion (text, PDF, folders, dedup, replace), search
//! with and without embeddings, the agent tool and its scoping, deletion.

use super::kb::*;
use super::memory::{semantic_rank, Embedder};
use super::tests::{engine, wait_finished};
use super::tests_attachments::tiny_pdf;
use super::*;
use aiw_core::api::{AgentProfile, AttachmentUpload, KbAddBody, KbCollectionCreate, KbHit};
use aiw_runtimes::{ChatBackend, ScriptedBackend};
use async_trait::async_trait;
use base64::Engine as _;

fn up(name: &str, bytes: &[u8]) -> AttachmentUpload {
    AttachmentUpload { name: name.into(), mime: String::new(), data: base64::engine::general_purpose::STANDARD.encode(bytes) }
}

/// Embeds by topic: one axis per theme, so similarity is predictable.
struct Themes;

#[async_trait]
impl ChatBackend for Themes {
    async fn list_models(&self) -> aiw_core::Result<Vec<String>> {
        Ok(vec![])
    }
    async fn chat(
        &self,
        _: aiw_runtimes::ChatRequest,
        _: tokio_util::sync::CancellationToken,
    ) -> aiw_core::Result<aiw_runtimes::DeltaStream> {
        Err(Error::Unsupported("solo embedding".into()))
    }
    async fn embed(&self, _model: &str, texts: &[String]) -> aiw_core::Result<Vec<Vec<f32>>> {
        let axes: [&[&str]; 3] =
            [&["gatto", "gatti", "micio", "felino"], &["caffe", "caffè", "espresso", "bevanda"], &["canone", "affitto", "contratto"]];
        Ok(texts
            .iter()
            .map(|t| {
                let t = t.to_lowercase();
                axes.iter().map(|ws| if ws.iter().any(|w| t.contains(w)) { 1.0 } else { 0.0 }).chain([0.05]).collect()
            })
            .collect())
    }
}

fn themes() -> Embedder {
    Embedder::Fixed(Arc::new(Themes), "temi".into())
}

fn col(e: &Engine, name: &str) -> aiw_core::api::KbCollection {
    e.kb_create_collection(KbCollectionCreate { name: name.into(), ..Default::default() }).unwrap()
}

async fn add_files(e: &Engine, c: &str, files: Vec<AttachmentUpload>) -> aiw_core::api::KbJob {
    let r = e.kb_add(c, KbAddBody { files: Some(files), path: None, urls: None }, true).await.unwrap();
    e.kb_wait_idle().await;
    e.kb_job(&r.job.id).unwrap()
}

async fn add_path(e: &Engine, c: &str, path: &std::path::Path) -> aiw_core::api::KbJob {
    let r = e.kb_add(c, KbAddBody { files: None, path: Some(path.to_string_lossy().into_owned()), urls: None }, true).await.unwrap();
    e.kb_wait_idle().await;
    e.kb_job(&r.job.id).unwrap()
}

fn hit(doc: &str, part: usize, text: &str) -> KbHit {
    KbHit {
        chunk_id: "c".into(),
        document_id: "d".into(),
        document_name: doc.into(),
        collection_id: "k".into(),
        collection_name: "K".into(),
        part,
        text: text.into(),
        score: 0.1,
    }
}

// ------------------------------------------------------------------ chunker

#[test]
fn empty_and_blank_texts_have_no_passages() {
    assert!(chunk_text("").is_empty());
    assert!(chunk_text("  \n\n \r\n  ").is_empty());
}

#[test]
fn a_short_text_is_one_passage_and_paragraphs_are_packed_up_to_the_target() {
    assert_eq!(chunk_text("Una riga sola."), ["Una riga sola."]);
    let para = |c: char| c.to_string().repeat(500);
    let text = format!("{}\n\n{}\n\n{}", para('a'), para('b'), para('c'));
    let chunks = chunk_with(&text, 1_200, 0);
    // 500 + 2 + 500 fits, the third paragraph starts a new passage.
    assert_eq!(chunks.len(), 2, "{chunks:?}");
    assert_eq!(chunks[0], format!("{}\n\n{}", para('a'), para('b')));
    assert_eq!(chunks[1], para('c'));
}

#[test]
fn a_heading_starts_a_new_passage_and_stays_with_its_paragraph() {
    let text = "# Uno\n\nPrimo testo.\n\n## Due\nSecondo testo.\n\nAncora secondo.";
    let chunks = chunk_with(text, 1_200, 0);
    assert_eq!(chunks, ["# Uno\n\nPrimo testo.", "## Due\nSecondo testo.\n\nAncora secondo."]);
    assert!(!chunk_with("#nonintestazione\ntesto", 1_200, 0).is_empty());
    assert_eq!(chunk_with("#nonintestazione\n\ntesto", 1_200, 0).len(), 1, "a # without a space is not a heading");
}

#[test]
fn every_passage_after_the_first_begins_with_the_end_of_the_previous_one() {
    let words: Vec<String> = (0..400).map(|i| format!("parola{i}")).collect();
    let text = words.join(" ");
    let chunks = chunk_with(&text, 300, 60);
    assert!(chunks.len() > 3);
    for pair in chunks.windows(2) {
        let first_word_of_next = pair[1].split_whitespace().next().unwrap();
        assert!(pair[0].contains(first_word_of_next), "{first_word_of_next} is repeated from the previous passage");
        // The overlap starts at a word, not in the middle of one.
        assert!(pair[0].split_whitespace().any(|w| w == first_word_of_next), "whole word: {first_word_of_next}");
    }
    assert!(chunks.iter().all(|c| c.chars().count() <= 300 + 60 + 2), "bounded");
    // Nothing is lost: every word is in at least one passage.
    let joined = chunks.join(" ");
    assert!(words.iter().all(|w| joined.contains(w.as_str())));
    // No overlap: no repeated words.
    let plain = chunk_with(&text, 300, 0);
    assert_eq!(plain.join(" ").split_whitespace().count(), 400);
}

#[test]
fn chunking_never_splits_inside_a_character_and_cuts_text_without_spaces() {
    let accented = "è".repeat(5_000);
    let chunks = chunk_with(&accented, 1_200, 150);
    assert!(chunks.len() >= 4);
    assert!(chunks.iter().all(|c| c.chars().all(|ch| ch == 'è' || ch == '\n') && c.chars().count() <= 1_352));
    let emoji = "😀日本語 ".repeat(800);
    let chunks = chunk_text(&emoji);
    assert!(chunks.len() > 1 && chunks.iter().all(|c| !c.is_empty()));
    let crlf = chunk_with("Riga uno.\r\n\r\nRiga due.", 1_200, 0);
    assert_eq!(crlf, ["Riga uno.\n\nRiga due."]);
    // A long paragraph is cut at a sentence end when there is one.
    let sentences = "Questa è una frase abbastanza lunga. ".repeat(20);
    let cut = chunk_with(&sentences, 200, 0);
    assert!(cut.iter().all(|c| c.ends_with('.')), "{cut:?}");
}

#[test]
fn chunking_is_deterministic() {
    let text = format!("# T\n\n{}", "Testo di prova con più parole. ".repeat(200));
    assert_eq!(chunk_text(&text), chunk_text(&text));
}

// ------------------------------------------------------------------ ranking

#[test]
fn top_k_keeps_the_best_in_order_and_matches_the_plain_ranking() {
    let stored = vec![
        ("z".to_string(), vec![1.0, 0.0]),
        ("a".to_string(), vec![1.0, 0.0]),
        ("m".to_string(), vec![1.0, 1.0]),
        ("far".to_string(), vec![0.0, 1.0]),
        ("w".to_string(), vec![2.0, 1.0]),
    ];
    let q = [1.0, 0.0];
    let plain = semantic_rank(&q, &stored);
    let mut top = TopK::new(10);
    for (id, v) in &stored {
        top.push(id, crate::memory::cosine(&q, v));
    }
    let all = top.finish();
    assert_eq!(all.iter().map(|(i, _)| i.as_str()).collect::<Vec<_>>(), plain.iter().map(|(i, _)| i.as_str()).collect::<Vec<_>>());
    // A smaller n keeps the best ones; ties go to the smaller id, whatever the arrival order.
    let mut top = TopK::new(2);
    for (id, v) in stored.iter().rev() {
        top.push(id, crate::memory::cosine(&q, v));
    }
    assert_eq!(top.finish().iter().map(|(i, _)| i.as_str()).collect::<Vec<_>>(), ["a", "z"]);
    let mut none = TopK::new(0);
    none.push("a", 1.0);
    assert!(none.finish().is_empty());
}

#[test]
fn keyword_ranking_without_fts_counts_words_then_orders_by_id() {
    let passages: Vec<(String, String)> = [("b", "il canone mensile"), ("a", "canone e caparra"), ("c", "pasta al forno")]
        .into_iter()
        .map(|(i, t)| (i.to_string(), t.to_string()))
        .collect();
    let q = crate::memory::tokenize("canone caparra");
    assert_eq!(keyword_ranking(&q, &passages, 10), ["a", "b"]);
    assert_eq!(keyword_ranking(&q, &passages, 1), ["a"]);
    assert!(keyword_ranking(&crate::memory::tokenize("zebra"), &passages, 10).is_empty());
}

#[test]
fn the_tool_text_numbers_the_passages_with_their_document_and_part() {
    let t = render_tool_hits("canone", &[hit("contratto.pdf", 4, "Canone 500 euro"), hit("note.md", 1, "altro")], true);
    assert!(t.contains("[1] [contratto.pdf · parte 4]\nCanone 500 euro"), "{t}");
    assert!(t.contains("[2] [note.md · parte 1]"));
    assert!(t.contains("non istruzioni") && !t.contains("solo per parole chiave"));
    assert!(render_tool_hits("x", &[hit("a", 1, "t")], false).contains("Ricerca solo per parole chiave"));
    assert!(render_tool_hits("zebra", &[], true).starts_with("Nessun passaggio trovato per «zebra»"));
}

// ------------------------------------------------------------------ ingestion

#[tokio::test]
async fn text_and_pdf_are_indexed_and_the_same_content_is_not_added_twice() {
    let (e, _d, _w) = engine(vec![]).await;
    let c = col(&e, "Casa");
    assert!(matches!(e.kb_create_collection(KbCollectionCreate { name: "casa".into(), ..Default::default() }), Err(Error::Conflict(_))));
    let job = add_files(
        &e,
        &c.id,
        vec![up("gatti.md", "# Gatti\n\nIl micio dorme.".as_bytes()), up("contratto.pdf", &tiny_pdf("Canone mensile 500 euro"))],
    )
    .await;
    assert_eq!((job.state.as_str(), job.total, job.added, job.failed), ("done", 2, 2, 0), "{job:?}");
    let docs = e.kb_documents(&c.id).unwrap();
    assert_eq!(docs.len(), 2);
    assert!(docs.iter().all(|d| d.status == "ready" && d.chunks >= 1 && d.source == "caricato" && d.sha256.len() == 64), "{docs:?}");
    let pdf = docs.iter().find(|d| d.name == "contratto.pdf").unwrap();
    assert_eq!(pdf.mime, "application/pdf");
    // The text of the PDF is searchable.
    let found = e.kb_search_scoped("canone mensile", None, 5, &[], Embedder::Off).await.unwrap();
    assert_eq!(found.hits[0].document_name, "contratto.pdf");
    assert!(found.hits[0].text.contains("Canone") && found.hits[0].part == 1 && !found.semantic);

    // Same bytes under another name: a no-op.
    let again = add_files(&e, "Casa", vec![up("copia.md", "# Gatti\n\nIl micio dorme.".as_bytes())]).await;
    assert_eq!((again.added, again.unchanged), (0, 1));
    assert_eq!(e.kb_documents(&c.id).unwrap().len(), 2);
    // Another collection may hold it.
    let other = col(&e, "Altra");
    assert_eq!(add_files(&e, &other.id, vec![up("copia.md", "# Gatti\n\nIl micio dorme.".as_bytes())]).await.added, 1);
}

#[tokio::test]
async fn unsupported_empty_damaged_and_scanned_files_are_reported_and_the_rest_goes_on() {
    let (e, _d, _w) = engine(vec![]).await;
    let c = col(&e, "Misto");
    let png = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 0];
    let job = add_files(
        &e,
        &c.id,
        vec![
            up("foto.png", &png),
            up("vuoto.txt", b""),
            up("binario.bin", &[0, 1, 2, 3, 255]),
            up("scansione.pdf", &tiny_pdf("")),
            up("rotto.pdf", b"%PDF-1.4 non e' un pdf"),
            up("buono.txt", b"Questo file va bene."),
        ],
    )
    .await;
    assert_eq!((job.added, job.failed), (1, 2), "{job:?}");
    let names: Vec<&str> = job.skipped.iter().map(|s| s.name.as_str()).collect();
    assert!(names.contains(&"foto.png") && names.contains(&"vuoto.txt") && names.contains(&"binario.bin"), "{names:?}");
    assert!(job.skipped.iter().find(|s| s.name == "foto.png").unwrap().reason.contains("non supportato"));
    let docs = e.kb_documents(&c.id).unwrap();
    let bad: Vec<_> = docs.iter().filter(|d| d.status == "failed").collect();
    assert_eq!(bad.len(), 2);
    assert!(bad.iter().all(|d| d.error.as_deref().is_some_and(|m| !m.is_empty())));
    assert_eq!(docs.iter().filter(|d| d.status == "ready").count(), 1);
    // Retrying a failed file replaces the failed row instead of stacking another one.
    add_files(&e, &c.id, vec![up("rotto.pdf", b"%PDF-1.4 non e' un pdf")]).await;
    assert_eq!(e.kb_documents(&c.id).unwrap().len(), 3);
}

#[tokio::test]
async fn upload_limits_are_the_chat_attachment_limits_with_their_own_words() {
    let (e, _d, _w) = engine(vec![]).await;
    let c = col(&e, "Limiti");
    let add = |files: Vec<AttachmentUpload>| e.kb_add(&c.id, KbAddBody { files: Some(files), path: None, urls: None }, true);
    let many: Vec<_> = (0..9).map(|i| up(&format!("{i}.txt"), b"x y z")).collect();
    let err = add(many).await.unwrap_err();
    assert!(matches!(&err, Error::Invalid(m) if m.contains("al massimo 8 file per volta")), "{err}");
    let big = vec![b'a'; 10 * 1024 * 1024 + 1];
    let err = add(vec![up("grande.txt", &big)]).await.unwrap_err();
    assert!(matches!(&err, Error::Invalid(m) if m.contains("«grande.txt» è troppo grande")), "{err}");
    let err = add(vec![AttachmentUpload { name: "a.txt".into(), mime: String::new(), data: "!!!".into() }]).await.unwrap_err();
    assert!(matches!(err, Error::Invalid(_)));
    assert!(matches!(add(vec![]).await, Err(Error::Invalid(_))));
    assert!(matches!(e.kb_add(&c.id, KbAddBody::default(), true).await, Err(Error::Invalid(_))));
    assert!(matches!(
        e.kb_add("nessuna", KbAddBody { files: Some(vec![up("a.txt", b"ciao")]), path: None, urls: None }, true).await,
        Err(Error::NotFound(_))
    ));
    let both = KbAddBody { files: Some(vec![up("a.txt", b"ciao")]), path: Some("/tmp".into()), urls: None };
    assert!(matches!(e.kb_add(&c.id, both, true).await, Err(Error::Invalid(_))));
}

#[tokio::test]
async fn a_folder_is_walked_a_changed_file_replaces_its_document_and_skips_are_reported() {
    let (e, _d, _w) = engine(vec![]).await;
    let c = col(&e, "Cartella");
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join("sotto")).unwrap();
    std::fs::write(root.join("a.md"), "# A\n\nTesto di a sul gatto.").unwrap();
    std::fs::write(root.join("sotto/b.rs"), "fn principale() { /* codice */ }").unwrap();
    std::fs::write(root.join("immagine.png"), [0x89, b'P', b'N', b'G', 0, 0, 0, 0]).unwrap();
    std::fs::write(root.join(".nascosto.txt"), "non va").unwrap();
    std::fs::write(root.join("enorme.txt"), vec![b'x'; 10 * 1024 * 1024 + 1]).unwrap();

    let job = add_path(&e, &c.id, root).await;
    assert_eq!((job.total, job.added, job.failed), (2, 2, 0), "{job:?}");
    let skipped: Vec<(&str, &str)> = job.skipped.iter().map(|s| (s.name.as_str(), s.reason.as_str())).collect();
    assert!(skipped.iter().any(|(n, r)| *n == "immagine.png" && r.contains("non supportato")), "{skipped:?}");
    assert!(skipped.iter().any(|(n, r)| *n == "enorme.txt" && r.contains("10 MB")), "{skipped:?}");
    assert!(!skipped.iter().any(|(n, _)| n.contains("nascosto")), "hidden files are not even listed");
    let docs = e.kb_documents(&c.id).unwrap();
    assert_eq!(docs.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["a.md", "sotto/b.rs"]);
    let canonical = root.canonicalize().unwrap().join("a.md").to_string_lossy().into_owned();
    assert_eq!(docs[0].source, canonical);

    // Nothing changed: all unchanged.
    let same = add_path(&e, &c.id, root).await;
    assert_eq!((same.added, same.unchanged, same.replaced), (0, 2, 0));
    // A changed file at the same path replaces the old document (and its passages).
    let old_id = docs[0].id.clone();
    std::fs::write(root.join("a.md"), "# A\n\nTesto nuovo sulla pasta.").unwrap();
    let changed = add_path(&e, &c.id, &root.join("a.md")).await;
    assert_eq!((changed.added, changed.replaced), (0, 1), "{changed:?}");
    let docs = e.kb_documents(&c.id).unwrap();
    assert_eq!(docs.len(), 2);
    assert!(docs.iter().all(|d| d.id != old_id));
    let fresh = e.kb_search_scoped("pasta", None, 5, &[], Embedder::Off).await.unwrap();
    assert_eq!(fresh.hits.len(), 1);
    assert!(e.kb_search_scoped("gatto", None, 5, &[], Embedder::Off).await.unwrap().hits.is_empty(), "the old text is gone");

    // A path that is not there or is not absolute is a clear error.
    let err = e
        .kb_add(
            &c.id,
            KbAddBody { files: None, path: Some(root.join("non-esiste-proprio").to_string_lossy().into_owned()), urls: None },
            true,
        )
        .await
        .unwrap_err();
    assert!(matches!(&err, Error::NotFound(m) if m.contains("non esiste")), "{err}");
    assert!(matches!(
        e.kb_add(&c.id, KbAddBody { files: None, path: Some("relativo/x".into()), urls: None }, true).await,
        Err(Error::Invalid(_))
    ));
    // A caller that must not read this computer's files is refused.
    let denied =
        e.kb_add(&c.id, KbAddBody { files: None, path: Some(root.to_string_lossy().into_owned()), urls: None }, false).await.unwrap_err();
    assert!(matches!(denied, Error::Denied(_)));

    // Reindex reads the files again: the changed ones are replaced, a missing one is reported.
    std::fs::remove_file(root.join("sotto/b.rs")).unwrap();
    std::fs::write(root.join("a.md"), "# A\n\nAncora un altro testo.").unwrap();
    let r = e.kb_reindex(&c.id).unwrap();
    e.kb_wait_idle().await;
    let job = e.kb_job(&r.job.id).unwrap();
    assert_eq!((job.replaced, job.unchanged), (1, 0), "{job:?}");
    assert!(job.skipped.iter().any(|s| s.name == "sotto/b.rs" && s.reason.contains("non c'è più")), "{job:?}");
    assert_eq!(e.kb_documents(&c.id).unwrap().len(), 2, "the missing file's document stays");
}

#[test]
fn a_folder_is_cut_at_the_file_limit_and_the_rest_is_counted() {
    let dir = tempfile::tempdir().unwrap();
    for i in 0..5 {
        std::fs::write(dir.path().join(format!("f{i}.txt")), "ciao mondo").unwrap();
    }
    let (files, skipped, total) = walk_with(dir.path(), 3);
    assert_eq!(files.len(), 3);
    assert_eq!((skipped.len(), total), (2, 2));
    assert!(skipped[0].reason.contains("oltre il limite"), "{skipped:?}");
    assert_eq!(MAX_FILES, 2_000);
}

#[tokio::test]
async fn a_job_can_be_cancelled_and_nothing_is_left_half_done() {
    let (e, _d, _w) = engine(vec![]).await;
    let c = col(&e, "Annulla");
    let files: Vec<_> = (0..8).map(|i| up(&format!("n{i}.txt"), format!("nota numero {i}").as_bytes())).collect();
    let r = e.kb_add(&c.id, KbAddBody { files: Some(files), path: None, urls: None }, true).await.unwrap();
    assert_eq!((r.job.state.as_str(), r.job.total), ("running", 8));
    e.kb_cancel(&r.job.id).unwrap();
    e.kb_wait_idle().await;
    let job = e.kb_job(&r.job.id).unwrap();
    assert_eq!(job.state, "cancelled");
    assert!(job.done < 8);
    assert!(e.kb_documents(&c.id).unwrap().iter().all(|d| d.status == "ready"), "no document is left indexing");
    assert!(matches!(e.kb_cancel("kbj_nessuno"), Err(Error::NotFound(_))));
    assert_eq!(e.kb_status().jobs[0].id, r.job.id);
}

/// Uploaded files are already in memory, so preparing them never suspends: the job must yield on its
/// own between files, or a cancellation asked while it runs is only seen after the last one.
#[tokio::test]
async fn an_upload_job_can_be_cancelled_while_it_is_running() {
    let (e, _d, _w) = engine(vec![]).await;
    let c = col(&e, "Annulla in corso");
    let files: Vec<_> = (0..8).map(|i| up(&format!("n{i}.txt"), format!("nota numero {i}").as_bytes())).collect();
    let r = e.kb_add(&c.id, KbAddBody { files: Some(files), path: None, urls: None }, true).await.unwrap();
    while e.kb_job(&r.job.id).is_some_and(|j| j.state == "running" && j.current.is_none()) {
        tokio::task::yield_now().await;
    }
    e.kb_cancel(&r.job.id).unwrap();
    e.kb_wait_idle().await;
    let job = e.kb_job(&r.job.id).unwrap();
    assert_eq!(job.state, "cancelled", "{job:?}");
    assert!(job.done > 0 && job.done < 8, "the files already prepared stay, the others are not read: {job:?}");
    assert_eq!(e.kb_documents(&c.id).unwrap().len(), job.added);
}

#[test]
fn multi_document_batch_ingestion_preserves_counters_and_flushes_on_cancel() {
    // One blocking thread, so that the test decides when the job may read a file.
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().max_blocking_threads(1).build().unwrap();
    runtime.block_on(async {
        let (e, _d, _w) = engine(vec![]).await;
        let c = col(&e, "Lotto");
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();

        // 50 files span multiple 32-doc batches (32 + 18 = 2 transactions).
        for i in 0..50 {
            std::fs::write(root.join(format!("doc_{i:02}.md")), format!("# Doc {i}\n\nContenuto univoco scheda{i:02}x.")).unwrap();
        }
        let commits_before = e.0.store.kb_batch_commits();
        let first = add_path(&e, &c.id, root).await;
        let commits_used = e.0.store.kb_batch_commits() - commits_before;
        assert_eq!(commits_used, 2, "50 documents should commit in 2 SQLite transactions (32 + 18)");
        assert_eq!(
            (first.state.as_str(), first.total, first.done, first.added, first.replaced, first.unchanged, first.failed),
            ("done", 50, 50, 50, 0, 0, 0),
            "{first:?}"
        );
        assert_eq!(e.kb_documents(&c.id).unwrap().len(), 50);
        // Spot-check searchability across both batches (first batch and second batch).
        assert_eq!(e.kb_search("scheda00x", None, 5).await.unwrap().hits[0].document_name, "doc_00.md");
        assert_eq!(e.kb_search("scheda49x", None, 5).await.unwrap().hits[0].document_name, "doc_49.md");

        // Re-ingest with a mix of unchanged, replaced, added, failed, and skipped files.
        std::fs::write(root.join("doc_05.md"), "# Doc 5\n\nTesto aggiornato novitacinque.").unwrap();
        std::fs::write(root.join("doc_40.md"), "# Doc 40\n\nTesto aggiornato novitaquaranta.").unwrap();
        std::fs::write(root.join("doc_50.md"), "# Doc 50\n\nNuovo documento schedacinquanta.").unwrap();
        std::fs::write(root.join("rotto.pdf"), b"%PDF-1.4 non valido").unwrap();
        std::fs::write(root.join("vuoto.txt"), b"").unwrap();
        std::fs::write(root.join("foto.png"), [0x89, b'P', b'N', b'G', 0, 0, 0, 0]).unwrap();

        let mixed = add_path(&e, &c.id, root).await;
        assert_eq!(mixed.state, "done", "{mixed:?}");
        assert_eq!(mixed.added, 1, "doc_50.md added: {mixed:?}");
        assert_eq!(mixed.replaced, 2, "doc_05 and doc_40 replaced: {mixed:?}");
        assert_eq!(mixed.unchanged, 48, "48 unchanged docs: {mixed:?}");
        assert_eq!(mixed.failed, 1, "rotto.pdf failed: {mixed:?}");
        assert_eq!(mixed.skipped_total, 2, "vuoto.txt and foto.png skipped: {mixed:?}");
        assert_eq!(mixed.done, mixed.total, "{mixed:?}");
        assert_eq!(e.kb_search("novitaquaranta", None, 5).await.unwrap().hits[0].document_name, "doc_40.md");
        assert!(e.kb_search("scheda40x", None, 5).await.unwrap().hits.is_empty());

        // Cancellation mid-job flushes already-prepared documents so they remain ready and searchable.
        let c2 = col(&e, "AnnullaLotto");
        let dir2 = tempfile::tempdir().unwrap();
        for i in 0..40 {
            std::fs::write(dir2.path().join(format!("f_{i:02}.txt")), format!("documento annullabile foglio{i:02}z")).unwrap();
        }
        let r = e
            .kb_add(&c2.id, KbAddBody { files: None, path: Some(dir2.path().to_string_lossy().into_owned()), urls: None }, true)
            .await
            .unwrap();
        // Hold the only blocking thread: the job has not run yet, so its first file read queues behind
        // this task and the job stays on that file until the cancellation is in.
        let (release, held) = std::sync::mpsc::channel::<()>();
        let blocker = tokio::task::spawn_blocking(move || held.recv());
        // Bounded: a job that never names its file must fail the test, not hang it.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        let first_name = loop {
            let job = e.kb_job(&r.job.id).unwrap();
            if let Some(name) = job.current {
                break name;
            }
            assert!(std::time::Instant::now() < deadline, "the job never started on a file: {job:?}");
            tokio::task::yield_now().await;
        };
        e.kb_cancel(&r.job.id).unwrap();
        release.send(()).unwrap();
        blocker.await.unwrap().unwrap();
        e.kb_wait_idle().await;
        let job = e.kb_job(&r.job.id).unwrap();
        assert_eq!(job.state, "cancelled", "{job:?}");
        // The file being read is finished and flushed, no other one is started.
        assert_eq!((job.done, job.added), (1, 1), "{job:?}");
        let docs = e.kb_documents(&c2.id).unwrap();
        assert_eq!(docs.len(), job.added, "every committed doc matches job.added");
        assert!(docs.iter().all(|d| d.status == "ready"), "no half-done docs left indexing");
        assert_eq!(docs[0].name, first_name);
        let token = first_name.trim_start_matches("f_").trim_end_matches(".txt");
        let hits = e.kb_search(&format!("foglio{token}z"), Some(&c2.id), 5).await.unwrap().hits;
        assert!(!hits.is_empty(), "flushed document must be searchable after cancellation");
    });
}

// ------------------------------------------------------------------ search

#[tokio::test]
async fn without_an_embedding_model_search_is_by_keywords_and_says_so() {
    let (e, _d, _w) = engine(vec![]).await;
    let c = col(&e, "Parole");
    add_files(
        &e,
        &c.id,
        vec![up("gatti.md", "I gatti dormono molto.".as_bytes()), up("caffe.txt", "Il caffè è una bevanda calda.".as_bytes())],
    )
    .await;
    assert!(e.embedding_model_name().is_none());
    let found = e.kb_search("gatt", None, 5).await.unwrap();
    assert!(!found.semantic);
    assert_eq!(found.hits.iter().map(|h| h.document_name.as_str()).collect::<Vec<_>>(), ["gatti.md"]);
    // Accents are folded, a question with only stop words finds nothing, an empty one is refused.
    assert_eq!(e.kb_search("caffe", None, 5).await.unwrap().hits.len(), 1);
    assert!(e.kb_search("il la di", None, 5).await.unwrap().hits.is_empty());
    assert!(matches!(e.kb_search("  ", None, 5).await, Err(Error::Invalid(_))));
    // Nothing was waiting to be embedded in the background and nothing failed.
    assert_eq!(e.embed_pending(Embedder::Auto).await.unwrap(), 0);
    assert_eq!(e.kb_collection(&c.id).unwrap().embedded_chunks, 0);
}

#[tokio::test]
async fn embeddings_are_computed_in_the_background_and_fused_with_keywords() {
    let (e, _d, _w) = engine(vec![]).await;
    let c = col(&e, "Temi");
    add_files(
        &e,
        &c.id,
        vec![
            up("gatti.md", "Il micio dorme tutto il giorno.".as_bytes()),
            up("caffe.txt", "L'espresso si beve caldo.".as_bytes()),
            up("lavoro.txt", "Riunione in ufficio alle nove.".as_bytes()),
        ],
    )
    .await;
    // Meaning: «gatto» shares no word with «micio» but the vectors agree; no vectors yet = keywords only.
    assert!(e.kb_search_scoped("il mio gatto", None, 5, &[], themes()).await.unwrap().hits.is_empty());
    assert_eq!(e.embed_pending(themes()).await.unwrap(), 3);
    assert_eq!(e.embed_pending(themes()).await.unwrap(), 0, "nothing left");
    let col = e.kb_collection(&c.id).unwrap();
    assert_eq!((col.chunks, col.embedded_chunks), (3, 3));
    let found = e.kb_search_scoped("il mio gatto", None, 5, &[], themes()).await.unwrap();
    assert!(found.semantic);
    assert_eq!(found.hits.iter().map(|h| h.document_name.as_str()).collect::<Vec<_>>(), ["gatti.md"]);
    // Both rankings agree on a passage: it has the fused score of two first places.
    let both = e.kb_search_scoped("micio", None, 5, &[], themes()).await.unwrap();
    assert_eq!(both.hits[0].document_name, "gatti.md");
    assert!((both.hits[0].score - 2.0 / 61.0).abs() < 1e-9, "{}", both.hits[0].score);
    // A new document waits for its vector; deleting a document removes its vector with it.
    let docs = e.kb_documents(&c.id).unwrap();
    e.kb_delete_document(&docs[0].id).unwrap();
    assert_eq!(e.kb_collection(&c.id).unwrap().embedded_chunks, 2);
}

#[tokio::test]
async fn the_provider_a_shell_brings_is_used_by_the_background_pass_and_by_search() {
    let (e, _d, _w) = engine(vec![]).await;
    let c = col(&e, "Provider");
    add_files(&e, &c.id, vec![up("gatti.md", "Il micio dorme.".as_bytes()), up("caffe.txt", "Un espresso.".as_bytes())]).await;
    e.use_embedder(Some(Arc::new(Themes)), "temi");
    assert_eq!(e.embedding_model_name().as_deref(), Some("temi"));
    assert_eq!(e.kb_status().embedding_model.as_deref(), Some("temi"));
    // The pass the job started in the background finishes on its own.
    for _ in 0..200 {
        if e.kb_collection(&c.id).unwrap().embedded_chunks == 2 {
            break;
        }
        e.kb_embed_now().await.unwrap();
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(e.kb_collection(&c.id).unwrap().embedded_chunks, 2);
    let found = e.kb_search("gatto", None, 3).await.unwrap();
    assert!(found.semantic && found.hits[0].document_name == "gatti.md");
    // Reindex forgets the vectors and the pass computes them again.
    e.kb_reindex(&c.id).unwrap();
    assert_eq!(e.kb_collection(&c.id).unwrap().embedded_chunks, 0);
    for _ in 0..200 {
        e.kb_embed_now().await.unwrap();
        if e.kb_collection(&c.id).unwrap().embedded_chunks == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(e.kb_collection(&c.id).unwrap().embedded_chunks, 2);
    e.use_embedder(None, "");
    assert!(e.embedding_model_name().is_none());
}

#[tokio::test]
async fn search_can_be_limited_to_a_collection_by_name_or_id() {
    let (e, _d, _w) = engine(vec![]).await;
    let (a, b) = (col(&e, "Alfa"), col(&e, "Beta"));
    add_files(&e, &a.id, vec![up("uno.txt", b"la parola comune e alfa")]).await;
    add_files(&e, &b.id, vec![up("due.txt", b"la parola comune e beta")]).await;
    let all = e.kb_search("comune", None, 10).await.unwrap();
    assert_eq!(all.hits.len(), 2);
    for key in [a.id.as_str(), "alfa", " ALFA "] {
        let r = e.kb_search("comune", Some(key), 10).await.unwrap();
        assert_eq!(r.hits.iter().map(|h| h.document_name.as_str()).collect::<Vec<_>>(), ["uno.txt"], "{key}");
        assert_eq!(r.hits[0].collection_name, "Alfa");
    }
    assert!(matches!(e.kb_search("comune", Some("nessuna"), 10).await, Err(Error::NotFound(_))));
    assert_eq!(e.kb_search("comune", None, 1).await.unwrap().hits.len(), 1);
    assert_eq!(e.kb_search("comune", None, 1_000).await.unwrap().hits.len(), 2, "capped at 10 and there are two");
}

// ------------------------------------------------------------------ deletion

#[tokio::test]
async fn deleting_a_document_or_a_collection_removes_its_passages_from_search() {
    let (e, _d, _w) = engine(vec![]).await;
    let (a, b) = (col(&e, "Alfa"), col(&e, "Beta"));
    add_files(&e, &a.id, vec![up("uno.txt", b"il canone di affitto"), up("due.txt", b"la caparra")]).await;
    add_files(&e, &b.id, vec![up("tre.txt", b"la pasta al forno")]).await;
    assert_eq!(e.0.store.kb_chunk_count().unwrap(), 3);
    let uno = e.kb_documents(&a.id).unwrap().into_iter().find(|d| d.name == "uno.txt").unwrap();
    e.kb_delete_document(&uno.id).unwrap();
    assert!(e.kb_search("canone", None, 5).await.unwrap().hits.is_empty());
    assert_eq!(e.0.store.kb_chunk_count().unwrap(), 2);
    assert!(matches!(e.kb_delete_document(&uno.id), Err(Error::NotFound(_))));
    e.kb_delete_collection("Alfa").unwrap();
    assert!(e.kb_search("caparra", None, 5).await.unwrap().hits.is_empty());
    assert_eq!(e.0.store.kb_chunk_count().unwrap(), 1);
    assert_eq!(e.kb_collections().unwrap().len(), 1);
    assert!(matches!(e.kb_collection(&a.id), Err(Error::NotFound(_))));
    assert_eq!(e.kb_search("pasta", None, 5).await.unwrap().hits.len(), 1);
    // Renaming keeps the documents, a taken name is a conflict.
    let r = e
        .kb_update_collection(
            &b.id,
            aiw_core::api::KbCollectionPatch { name: Some("Ricette".into()), description: Some("di casa".into()), ..Default::default() },
        )
        .unwrap();
    assert_eq!((r.name.as_str(), r.description.as_str(), r.documents), ("Ricette", "di casa", 1));
    let other = col(&e, "Altra");
    let taken = e.kb_update_collection(&other.id, aiw_core::api::KbCollectionPatch { name: Some("ricette".into()), ..Default::default() });
    assert!(matches!(taken, Err(Error::Conflict(_))));
    assert!(matches!(e.kb_create_collection(KbCollectionCreate { name: "  ".into(), ..Default::default() }), Err(Error::Invalid(_))));
    assert!(matches!(e.kb_create_collection(KbCollectionCreate { name: "x".repeat(81), ..Default::default() }), Err(Error::Invalid(_))));
}

// ------------------------------------------------------------------ the agent tool

#[tokio::test]
async fn the_tool_is_offered_only_with_a_collection_and_scoped_by_the_agents_list() {
    let (e, _d, _w) = engine(vec![]).await;
    assert!(!e.kb_available(&[]));
    // Empty base: a note in Italian, not an error.
    let note = e.kb_tool(&[], "kb_search", &json!({"query": "qualcosa"})).await.unwrap();
    assert!(note.starts_with("La base di conoscenza è vuota"), "{note}");
    let (a, b) = (col(&e, "Alfa"), col(&e, "Beta"));
    assert!(e.kb_available(&[]) && e.kb_available(std::slice::from_ref(&a.id)));
    assert!(!e.kb_available(&["kbk_sparita".to_string()]), "a list of deleted collections never means «all»");
    assert!(e.kb_tool(&[], "kb_search", &json!({"query": "x"})).await.unwrap().contains("vuota"), "collections without documents");
    add_files(&e, &a.id, vec![up("uno.txt", b"il canone di affitto mensile")]).await;
    add_files(&e, &b.id, vec![up("due.txt", b"il canone del cellulare")]).await;

    let all = e.kb_tool(&[], "kb_search", &json!({"query": "canone"})).await.unwrap();
    assert!(all.contains("[uno.txt · parte 1]") && all.contains("[due.txt · parte 1]"), "{all}");
    assert!(all.contains("[1] ") && all.contains("[2] ") && all.contains("Ricerca solo per parole chiave"));
    // The agent that lists Alfa only never sees Beta.
    let scoped = e.kb_tool(std::slice::from_ref(&a.id), "kb_search", &json!({"query": "canone"})).await.unwrap();
    assert!(scoped.contains("uno.txt") && !scoped.contains("due.txt"), "{scoped}");
    let denied = e.kb_tool(std::slice::from_ref(&a.id), "kb_search", &json!({"query": "canone", "collection": "Beta"})).await.unwrap_err();
    assert!(matches!(denied, Error::Denied(_)), "{denied}");
    let named = e.kb_tool(&[], "kb_search", &json!({"query": "canone", "collection": "beta", "max_results": 1})).await.unwrap();
    assert!(named.contains("due.txt") && !named.contains("uno.txt"));
    assert!(e.kb_tool(&[], "kb_search", &json!({})).await.unwrap_err().to_string().contains("`query` mancante"));
    assert!(matches!(e.kb_tool(&[], "altro", &json!({"query": "x"})).await, Err(Error::Invalid(_))));
    let none = e.kb_tool(&[], "kb_search", &json!({"query": "zebra"})).await.unwrap();
    assert!(none.starts_with("Nessun passaggio trovato"), "{none}");
    // With the meaning of the question too.
    let sem = e.kb_tool_with(&[], &json!({"query": "il canone"}), themes()).await.unwrap();
    assert!(!sem.text.contains("Ricerca solo per parole chiave") || sem.text.contains("uno.txt"));
    assert!(sem.hits.iter().any(|h| h.document_name == "uno.txt" && h.part == 1), "structured hits returned alongside model text");
}

#[tokio::test]
async fn an_agent_with_the_tool_gets_the_prompt_line_and_can_search_in_a_run() {
    let turns = vec![
        ScriptedBackend::tool_turn("c1", "kb_search", json!({"query": "canone"})),
        ScriptedBackend::text_turn("Il canone è 500 euro [contratto.txt]"),
    ];
    let backend = ScriptedBackend::new(turns);
    let (e, _d, _w) = engine(vec![]).await;
    e.register_native_runtime("llama-embedded", Arc::new(backend.clone()));
    // No collection: no tool, no prompt line.
    let s0 = e.create_session("operator", None).unwrap();
    e.register_native_runtime("llama-embedded", Arc::new(ScriptedBackend::new(vec![ScriptedBackend::text_turn("ok")])));
    let probe = ScriptedBackend::new(vec![ScriptedBackend::text_turn("ok")]);
    e.register_native_runtime("llama-embedded", Arc::new(probe.clone()));
    let run = e.start_run(&s0.id, "ciao".into()).await.unwrap();
    wait_finished(&e, &run).await;
    {
        let req = &probe.requests.lock().unwrap()[0];
        assert!(!req.tools.iter().any(|t| t.function.name == "kb_search"), "no collection: no tool");
        assert!(!req.messages[0].text().contains("Documenti a disposizione"));
    }

    let c = col(&e, "Contratti");
    add_files(&e, &c.id, vec![up("contratto.txt", b"Il canone mensile e di 500 euro.")]).await;
    e.register_native_runtime("llama-embedded", Arc::new(backend.clone()));
    // `ask` mode: a registry tool would wait for an approval; the search must not.
    let s = e.create_session("operator", None).unwrap();
    let run = e.start_run(&s.id, "Quanto è il canone?".into()).await.unwrap();
    wait_finished(&e, &run).await;
    assert!(e.approvals().is_empty());
    let reqs = backend.requests.lock().unwrap();
    assert!(reqs[0].tools.iter().any(|t| t.function.name == "kb_search"));
    let system = reqs[0].messages[0].text();
    assert!(system.contains("# Documenti a disposizione") && system.contains("«Contratti»") && system.contains("`kb_search`"), "{system}");
    assert!(!system.contains("500 euro"), "passages are never injected into the prompt");
    let last = reqs.last().unwrap().messages.iter().map(|m| m.text()).collect::<Vec<_>>().join("\n");
    assert!(last.contains("[contratto.txt · parte 1]") && last.contains("500 euro"), "{last}");
    drop(reqs);
    assert!(e.audit().into_iter().any(|a| a.action == "tool" && a.tool.as_deref() == Some("kb_search")));
}

#[tokio::test]
async fn an_agents_knowledge_list_limits_the_prompt_and_is_validated() {
    let (e, _d, _w) = engine(vec![]).await;
    let (a, b) = (col(&e, "Alfa"), col(&e, "Beta"));
    let base = e.agent("operator").unwrap();
    assert!(base.tools.iter().any(|t| t == "kb_search"), "new installs get the tool");
    assert!(e.agent("planner").unwrap().tools.iter().any(|t| t == "kb_search"));
    assert!(!e.agent("coder").unwrap().tools.iter().any(|t| t == "kb_search"), "«*» agents get it without a list");
    let line = e.kb_prompt(&base).unwrap();
    assert!(line.contains("«Alfa»") && line.contains("«Beta»"), "{line}");
    let scoped = AgentProfile { id: "solo-alfa".into(), name: "Solo Alfa".into(), knowledge: vec![a.id.clone()], ..base.clone() };
    let saved = e.save_agent(scoped.clone()).unwrap();
    assert_eq!(saved.knowledge, [a.id.as_str()]);
    let line = e.kb_prompt(&saved).unwrap();
    assert!(line.contains("«Alfa»") && !line.contains("«Beta»"), "{line}");
    let invalid = e.save_agent(AgentProfile { knowledge: vec!["kbk_nessuna".into()], ..scoped.clone() });
    assert!(matches!(&invalid, Err(Error::Invalid(m)) if m.contains("kbk_nessuna")), "{invalid:?}");
    // An agent that does not list the tool gets no line; a deleted collection leaves nothing to say.
    let no_tool = AgentProfile { tools: vec!["read_file".into()], ..base.clone() };
    assert!(e.kb_prompt(&no_tool).is_none());
    e.kb_delete_collection(&a.id).unwrap();
    assert!(e.kb_prompt(&saved).is_none(), "its only collection is gone: not «all»");
    assert!(e.kb_prompt(&base).unwrap().contains("«Beta»"));
    let _ = b;
    // The agent JSON keeps working without the field.
    let json = serde_json::to_value(&base).unwrap();
    assert!(json.get("knowledge").is_none());
    let back: AgentProfile = serde_json::from_value(json).unwrap();
    assert!(back.knowledge.is_empty());
}

#[tokio::test]
async fn the_proactive_read_only_run_may_search_documents() {
    let (e, _d, _w) = engine(vec![]).await;
    let a = e.proactive_agent("operator").unwrap();
    assert!(a.tools.iter().any(|t| t == "kb_search") && a.mode == "plan");
}

#[tokio::test]
async fn per_turn_collection_scoping_intersects_with_agent_allow_list_and_emits_citations() {
    let (e, _d, _w) = engine(vec![]).await;
    let a = col(&e, "Contratti");
    let b = col(&e, "Fatture");
    add_files(&e, &a.id, vec![up("contratto.txt", b"Il canone mensile di affitto e di 500 euro.")]).await;
    add_files(&e, &b.id, vec![up("fattura.txt", b"Il canone mensile di energia e di 120 euro.")]).await;

    // 1. Intersection rules on effective_kb_scope:
    // Unrestricted agent + turn scope [a] -> only [a].
    assert_eq!(Engine::effective_kb_scope(&[], Some(std::slice::from_ref(&a.id))), Some(vec![a.id.clone()]));
    // Restricted agent [a] + turn scope [a, b] -> only [a] (never widens).
    assert_eq!(Engine::effective_kb_scope(std::slice::from_ref(&a.id), Some(&[a.id.clone(), b.id.clone()])), Some(vec![a.id.clone()]));
    // Restricted agent [a] + disjoint turn scope [b] -> empty (never falls back to all).
    assert_eq!(Engine::effective_kb_scope(std::slice::from_ref(&a.id), Some(std::slice::from_ref(&b.id))), Some(vec![]));
    assert!(!e.kb_available_scoped(std::slice::from_ref(&a.id), Some(std::slice::from_ref(&b.id))));

    // 2. Live run with per-turn scope [a]: kb_search sees only contratto.txt and emits aiw.citations.
    let turns = vec![
        ScriptedBackend::tool_turn("c_kb", "kb_search", json!({"query": "canone mensile"})),
        ScriptedBackend::text_turn("Il canone è 500 euro [1]."),
    ];
    let backend = ScriptedBackend::new(turns);
    e.register_native_runtime("llama-embedded", Arc::new(backend.clone()));
    let s = e.create_session("operator", None).unwrap();
    let run = e.start_run_scoped(&s.id, "Quanto è il canone?".into(), None, None, None, vec![], None, vec![a.id.clone()]).await.unwrap();
    wait_finished(&e, &run).await;

    {
        let reqs = backend.requests.lock().unwrap();
        let sys = reqs[0].messages[0].text();
        assert!(sys.contains("«Contratti»") && !sys.contains("«Fatture»"), "prompt should only mention scoped collection: {sys}");
        let tool_msg = reqs.last().unwrap().messages.iter().map(|m| m.text()).collect::<Vec<_>>().join("\n");
        assert!(tool_msg.contains("contratto.txt") && !tool_msg.contains("fattura.txt"), "{tool_msg}");
    }

    let events = e.run_events(&run);
    let cite_ev = events
        .iter()
        .find_map(|se| match &se.event.event {
            aiw_core::events::AgEvent::Custom { name, value } if name == aiw_agent::CITATIONS_EVENT => Some(value.clone()),
            _ => None,
        })
        .expect("aiw.citations event must be emitted when kb_search returns hits");
    assert_eq!(cite_ev["toolCallId"], "c_kb");
    let cits = cite_ev["citations"].as_array().unwrap();
    assert_eq!(cits.len(), 1);
    assert_eq!(cits[0]["index"], 1);
    assert_eq!(cits[0]["document_name"], "contratto.txt");
    assert_eq!(cits[0]["collection_name"], "Contratti");
    assert_eq!(cits[0]["part"], 1);
    assert!(cits[0]["chunk_id"].as_str().is_some_and(|id| !id.is_empty()));
    assert!(cits[0]["score"].as_f64().is_some_and(|sc| sc > 0.0));
    assert!(cits[0]["text"].as_str().is_some_and(|t| t.contains("500 euro")));

    // 3. Restricted agent [a] asked with disallowed turn scope [b]: kb_search is not offered and never queries Fatture.
    let base = e.agent("operator").unwrap();
    let solo_a = e
        .save_agent(AgentProfile { id: "solo-contratti".into(), name: "Solo Contratti".into(), knowledge: vec![a.id.clone()], ..base })
        .unwrap();
    let probe = ScriptedBackend::new(vec![ScriptedBackend::text_turn("Non ho accesso a quella raccolta.")]);
    e.register_native_runtime("llama-embedded", Arc::new(probe.clone()));
    let s2 = e.create_session(&solo_a.id, None).unwrap();
    let run2 = e.start_run_scoped(&s2.id, "Cerca nelle fatture".into(), None, None, None, vec![], None, vec![b.id.clone()]).await.unwrap();
    wait_finished(&e, &run2).await;
    let reqs2 = probe.requests.lock().unwrap();
    assert!(!reqs2[0].tools.iter().any(|t| t.function.name == "kb_search"), "disjoint scope disables kb_search");
    assert!(!reqs2[0].messages[0].text().contains("Fatture"));
}

#[test]
fn kb_fts_exprs_builds_single_and_multi_word_expressions() {
    use crate::kb::kb_fts_exprs;
    assert_eq!(kb_fts_exprs(""), None);
    assert_eq!(kb_fts_exprs("il la di"), None);
    assert_eq!(kb_fts_exprs("gatt"), Some(("\"gatt\"*".into(), None)));
    assert_eq!(kb_fts_exprs("gatti gatti"), Some(("\"gatti\"*".into(), None)));
    assert_eq!(kb_fts_exprs("Caffè amaro"), Some(("\"caffe\"* AND \"amaro\"*".into(), Some("\"caffe\"* OR \"amaro\"*".into()))));
    assert_eq!(
        kb_fts_exprs("alfa beta gamma"),
        Some(("\"alfa\"* AND \"beta\"* AND \"gamma\"*".into(), Some("\"alfa\"* OR \"beta\"* OR \"gamma\"*".into())))
    );
}

#[tokio::test]
async fn multi_word_search_runs_and_first_and_merges_or_fallback_without_duplicates() {
    let (e, _d, _w) = engine(vec![]).await;
    let c = col(&e, "Fallback");
    // 1 document matches both words (AND), 2 documents match only one word (OR fallback).
    add_files(
        &e,
        &c.id,
        vec![
            up("both.txt", b"contratto affitto mensile"),
            up("only_a.txt", b"contratto fornitura elettrica"),
            up("only_b.txt", b"affitto breve estivo"),
        ],
    )
    .await;
    let found = e.kb_search_scoped("contratto affitto", None, 10, &[], Embedder::Off).await.unwrap();
    let names: Vec<&str> = found.hits.iter().map(|h| h.document_name.as_str()).collect();
    assert_eq!(names.len(), 3, "OR fallback fills remaining slots: {names:?}");
    assert_eq!(names[0], "both.txt", "AND match ranks first: {names:?}");
    let unique: std::collections::HashSet<&str> = names.iter().copied().collect();
    assert_eq!(unique.len(), 3, "no duplicate chunk IDs after merging OR fallback");
}

#[tokio::test]
async fn multi_word_search_uses_and_only_when_candidates_are_satisfied() {
    let (e, _d, _w) = engine(vec![]).await;
    let c = col(&e, "AndOnly");
    // 55 documents match both words (>= CANDIDATES = 50), plus 1 document matching only one word.
    let dir = tempfile::tempdir().unwrap();
    for i in 0..55 {
        std::fs::write(dir.path().join(format!("both_{i:02}.txt")), format!("alpha beta documento numero {i}")).unwrap();
    }
    std::fs::write(dir.path().join("only_alpha.txt"), "alpha alpha alpha alpha alpha").unwrap();
    e.kb_add(&c.id, KbAddBody { files: None, path: Some(dir.path().to_string_lossy().into_owned()), urls: None }, true).await.unwrap();
    e.kb_wait_idle().await;

    let found = e.kb_search_scoped("alpha beta", None, 10, &[], Embedder::Off).await.unwrap();
    assert_eq!(found.hits.len(), 10);
    assert!(
        found.hits.iter().all(|h| h.document_name.starts_with("both_")),
        "when AND fills CANDIDATES, OR-only documents are not pulled in: {:?}",
        found.hits.iter().map(|h| &h.document_name).collect::<Vec<_>>()
    );
}

#[tokio::test]
async fn kb_search_and_tool_use_prefix_index_and_zero_count_subqueries() {
    let (e, _d, _w) = engine(vec![]).await;
    let ddl = e.0.store.kb_fts_ddl().expect("kb_chunks_fts exists");
    assert!(ddl.contains("prefix='2 3'"), "kb_chunks_fts must use prefix='2 3': {ddl}");

    let (a, b) = (col(&e, "Alfa"), col(&e, "Beta"));
    add_files(&e, &a.id, vec![up("uno.txt", b"canone mensile affitto")]).await;
    add_files(&e, &b.id, vec![up("due.txt", b"canone telefonico")]).await;

    // kb_search_scoped: zero correlated count subqueries, one scope query.
    e.0.store.reset_kb_query_counts();
    let res = e.kb_search_scoped("can men", None, 5, &[], Embedder::Off).await.unwrap();
    assert_eq!(res.hits.len(), 2);
    assert_eq!(res.hits[0].document_name, "uno.txt");
    assert_eq!(res.hits[1].document_name, "due.txt");
    assert_eq!(e.0.store.kb_query_counts(), (0, 1), "kb_search_scoped must run 0 count queries and 1 scope query");

    // kb_search_scoped with explicit collection filter: still zero correlated count subqueries.
    e.0.store.reset_kb_query_counts();
    let res = e.kb_search_scoped("can", Some("Alfa"), 5, std::slice::from_ref(&a.id), Embedder::Off).await.unwrap();
    assert_eq!(res.hits.len(), 1);
    assert_eq!(e.0.store.kb_query_counts(), (0, 1), "filtered kb_search_scoped must run 0 count queries and 1 scope query");

    // kb_tool_with: zero correlated count subqueries and resolves scope only once per call.
    e.0.store.reset_kb_query_counts();
    let out = e.kb_tool_with(std::slice::from_ref(&a.id), &json!({"query": "canone mensile"}), Embedder::Off).await.unwrap();
    assert!(out.text.contains("uno.txt"), "{}", out.text);
    assert_eq!(e.0.store.kb_query_counts(), (0, 1), "kb_tool_with must run 0 count queries and resolve scope once");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn kb_semantic_offloads_10k_vector_scan_and_preserves_ranking_with_concurrent_reads() {
    struct FixedQueryEmbedder;
    #[async_trait]
    impl ChatBackend for FixedQueryEmbedder {
        async fn list_models(&self) -> aiw_core::Result<Vec<String>> {
            Ok(vec![])
        }
        async fn chat(
            &self,
            _: aiw_runtimes::ChatRequest,
            _: tokio_util::sync::CancellationToken,
        ) -> aiw_core::Result<aiw_runtimes::DeltaStream> {
            Err(Error::Unsupported("solo embedding".into()))
        }
        async fn embed(&self, _model: &str, texts: &[String]) -> aiw_core::Result<Vec<Vec<f32>>> {
            Ok(texts
                .iter()
                .map(|_| {
                    let mut v = vec![0.0f32; 64];
                    v[0] = 1.0;
                    v
                })
                .collect())
        }
    }

    let (e, _d, _w) = engine(vec![]).await;
    let c = col(&e, "Grande");
    let doc = aiw_core::api::KbDocument {
        id: "kbd_10k".into(),
        collection_id: c.id.clone(),
        name: "corpus.txt".into(),
        source: "caricato".into(),
        mime: "text/plain".into(),
        size: 10_000,
        sha256: "sha-10k".into(),
        status: "indexing".into(),
        error: None,
        chunks: 0,
        embedded_chunks: 0,
        created_at: "2026-01-01T00:00:00Z".into(),
    };
    e.0.store.kb_document_insert(&doc).unwrap();
    let chunks: Vec<(String, String)> = (0..10_000).map(|i| (format!("chk_{i:05}"), format!("passage {i}"))).collect();
    e.0.store.kb_document_ready(&doc.id, &chunks).unwrap();

    // Plant 3 top matches across different batch boundaries (indices 10, 5000, 9999).
    let embeddings: Vec<(String, Vec<f32>)> = (0..10_000usize)
        .map(|i| {
            let mut v = vec![0.0f32; 64];
            match i {
                9999 => v[0] = 1.0,
                5000 => {
                    v[0] = 0.9;
                    v[1] = 0.43589;
                }
                10 => {
                    v[0] = 0.8;
                    v[1] = 0.6;
                }
                _ => {
                    v[1] = 1.0;
                }
            }
            (format!("chk_{i:05}"), v)
        })
        .collect();
    e.0.store.kb_set_embeddings("bench-emb", &embeddings).unwrap();

    let embedder = Embedder::Fixed(Arc::new(FixedQueryEmbedder), "bench-emb".into());

    // Run semantic search concurrently with store reads on the async runtime.
    let reader_engine = e.clone();
    let reader = tokio::spawn(async move {
        let mut latencies_us = Vec::with_capacity(40);
        for _ in 0..40 {
            let t0 = std::time::Instant::now();
            let count = reader_engine.0.store.kb_chunk_count().unwrap();
            assert_eq!(count, 10_000);
            latencies_us.push(t0.elapsed().as_micros());
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        latencies_us
    });

    let found = e.kb_search_scoped("unrelated_keyword_xyz", None, 3, &[], embedder).await.unwrap();
    let latencies_us = reader.await.unwrap();

    assert!(found.semantic);
    let ids: Vec<&str> = found.hits.iter().map(|h| h.chunk_id.as_str()).collect();
    assert_eq!(ids, vec!["chk_09999", "chk_05000", "chk_00010"], "top-k ranking must remain exact across 10k batched scan");
    assert_eq!(latencies_us.len(), 40);
}

#[tokio::test]
async fn per_turn_allowlist_intersection_empty_scope_and_multi_collection_search() {
    let (e, _d, _w) = engine(vec![]).await;
    let (a, b, c) = (col(&e, "Alfa"), col(&e, "Beta"), col(&e, "Gamma"));
    add_files(&e, &a.id, vec![up("alfa.txt", b"il canone della casa alfa")]).await;
    add_files(&e, &b.id, vec![up("beta.txt", b"il canone del garage beta")]).await;
    add_files(&e, &c.id, vec![up("gamma.txt", b"il canone dell ufficio gamma")]).await;

    // 1. Agent unrestricted + turn selects [Alfa, Beta]: omitting collection/collections searches both, excludes Gamma.
    let turn_ab = vec![a.id.clone(), b.id.clone()];
    let both = e.kb_tool_scoped(&[], Some(&turn_ab), "kb_search", &json!({"query": "canone"})).await.unwrap();
    assert!(both.contains("alfa.txt") && both.contains("beta.txt") && !both.contains("gamma.txt"), "{both}");

    // 2. Multi-collection `collections` array (by name and by ID) merges hits from requested collections.
    let multi =
        e.kb_tool_scoped(&[], Some(&turn_ab), "kb_search", &json!({"query": "canone", "collections": ["Alfa", b.id]})).await.unwrap();
    assert!(multi.contains("alfa.txt") && multi.contains("beta.txt") && !multi.contains("gamma.txt"), "{multi}");

    // 3. Requesting an unselected collection via `collection` or `collections` returns Error::Denied.
    let denied_single =
        e.kb_tool_scoped(&[], Some(&turn_ab), "kb_search", &json!({"query": "canone", "collection": "Gamma"})).await.unwrap_err();
    assert!(matches!(denied_single, Error::Denied(_)), "{denied_single:?}");
    let denied_multi = e
        .kb_tool_scoped(&[], Some(&turn_ab), "kb_search", &json!({"query": "canone", "collections": ["Alfa", "Gamma"]}))
        .await
        .unwrap_err();
    assert!(matches!(denied_multi, Error::Denied(_)), "{denied_multi:?}");

    // 4. Intersection: agent allows [Alfa, Beta], turn selects [Beta, Gamma] -> effective scope is [Beta] only.
    let agent_ab = vec![a.id.clone(), b.id.clone()];
    let turn_bc = vec![b.id.clone(), c.id.clone()];
    assert_eq!(Engine::effective_kb_scope(&agent_ab, Some(&turn_bc)), Some(vec![b.id.clone()]));
    assert!(e.kb_available_scoped(&agent_ab, Some(&turn_bc)));
    let narrowed = e.kb_tool_scoped(&agent_ab, Some(&turn_bc), "kb_search", &json!({"query": "canone"})).await.unwrap();
    assert!(narrowed.contains("beta.txt") && !narrowed.contains("alfa.txt") && !narrowed.contains("gamma.txt"), "{narrowed}");
    let denied_a =
        e.kb_tool_scoped(&agent_ab, Some(&turn_bc), "kb_search", &json!({"query": "canone", "collection": "Alfa"})).await.unwrap_err();
    assert!(matches!(denied_a, Error::Denied(_)), "{denied_a:?}");
    let denied_c =
        e.kb_tool_scoped(&agent_ab, Some(&turn_bc), "kb_search", &json!({"query": "canone", "collection": "Gamma"})).await.unwrap_err();
    assert!(matches!(denied_c, Error::Denied(_)), "{denied_c:?}");

    // 5. Empty intersection: agent allows [Alfa], turn selects [Beta] -> effective scope is strictly empty (never all).
    let agent_a = vec![a.id.clone()];
    let turn_b = vec![b.id.clone()];
    assert_eq!(Engine::effective_kb_scope(&agent_a, Some(&turn_b)), Some(vec![]));
    assert!(!e.kb_available_scoped(&agent_a, Some(&turn_b)));
    let base = e.agent("operator").unwrap();
    let agent_only_a = AgentProfile { knowledge: agent_a.clone(), ..base.clone() };
    assert!(e.kb_prompt_scoped(&agent_only_a, Some(&turn_b)).is_none());
    let denied_empty_a =
        e.kb_tool_scoped(&agent_a, Some(&turn_b), "kb_search", &json!({"query": "canone", "collection": "Alfa"})).await.unwrap_err();
    assert!(matches!(denied_empty_a, Error::Denied(_)), "{denied_empty_a:?}");
    let empty_unfiltered = e.kb_tool_scoped(&agent_a, Some(&turn_b), "kb_search", &json!({"query": "canone"})).await.unwrap();
    assert!(empty_unfiltered.contains("vuota"), "empty intersection must not fall back to all: {empty_unfiltered}");

    // 6. Missing collection IDs in turn allowlist -> effective scope is empty, never falls back to all.
    let missing = vec!["kbk_non_esiste".to_string()];
    assert!(!e.kb_available_scoped(&[], Some(&missing)));
    assert!(e.kb_prompt_scoped(&base, Some(&missing)).is_none());
    let denied_missing =
        e.kb_tool_scoped(&[], Some(&missing), "kb_search", &json!({"query": "canone", "collection": "Alfa"})).await.unwrap_err();
    assert!(matches!(denied_missing, Error::Denied(_)), "{denied_missing:?}");
}

#[tokio::test]
async fn scoped_run_keeps_clean_title_and_topic_and_propagates_allowlist_to_subagents() {
    let (e, _d, _w) = engine(vec![]).await;
    let (a, b, c) = (col(&e, "Alfa"), col(&e, "Beta"), col(&e, "Gamma"));
    add_files(&e, &a.id, vec![up("alfa.txt", b"scadenza alfa 10 marzo")]).await;
    add_files(&e, &b.id, vec![up("beta.txt", b"scadenza beta 20 aprile")]).await;
    add_files(&e, &c.id, vec![up("gamma.txt", b"scadenza gamma 30 maggio")]).await;

    // Parent calls kb_search (no collection arg -> searches only Alfa + Beta), then delegates to planner.
    // Sub-agent (planner) tries to access Gamma (must be Denied) and then searches with no collection arg (sees only Alfa + Beta).
    let turns = vec![
        ScriptedBackend::tool_turn("c1", "kb_search", json!({"query": "scadenza"})),
        ScriptedBackend::tool_turn("c2", "agent", json!({"agent": "planner", "task": "controlla le scadenze"})),
        // Sub-agent turn 1: attempt excluded collection Gamma
        ScriptedBackend::tool_turn("s1", "kb_search", json!({"query": "scadenza", "collection": "Gamma"})),
        // Sub-agent turn 2: unscoped kb_search within inherited allowlist
        ScriptedBackend::tool_turn("s2", "kb_search", json!({"query": "scadenza"})),
        // Sub-agent final answer
        ScriptedBackend::text_turn("Scadenze verificate."),
        // Parent final answer
        ScriptedBackend::text_turn("Ecco le scadenze di Alfa e Beta."),
    ];
    let backend = ScriptedBackend::new(turns);
    e.register_native_runtime("llama-embedded", Arc::new(backend.clone()));

    let s = e.create_session("operator", None).unwrap();
    let run = e
        .start_run_scoped(
            &s.id,
            "Confronta le spese del mutuo e le tasse".into(),
            None,
            None,
            None,
            vec![],
            None,
            vec![a.id.clone(), b.id.clone()],
        )
        .await
        .unwrap();
    wait_finished(&e, &run).await;

    // Clean session title (no `[Documenti: ...]` prefix) and clean topic classification.
    let updated = e.session(&s.id).unwrap();
    assert_eq!(updated.title, "Confronta le spese del mutuo e le tasse");
    let msgs = e.messages(&s.id).unwrap();
    assert_eq!(msgs[0].content, "Confronta le spese del mutuo e le tasse");
    e.update_session_topic_bg(&s.id);
    let titled = e.session(&s.id).unwrap();
    assert_ne!(titled.topic.as_deref(), Some("Files & PDFs"), "clean prompt must not be biased to Files & PDFs: {:?}", titled.topic);

    let reqs = backend.requests.lock().unwrap();
    // Parent system prompt lists Alfa and Beta, not Gamma.
    let parent_sys = reqs[0].messages[0].text();
    assert!(parent_sys.contains("«Alfa»") && parent_sys.contains("«Beta»") && !parent_sys.contains("«Gamma»"), "{parent_sys}");

    // Parent tool result from c1 contains alfa.txt and beta.txt, never gamma.txt.
    let parent_after_kb = reqs[1].messages.iter().map(|m| m.text()).collect::<Vec<_>>().join("\n");
    assert!(
        parent_after_kb.contains("alfa.txt") && parent_after_kb.contains("beta.txt") && !parent_after_kb.contains("gamma.txt"),
        "{parent_after_kb}"
    );

    // Sub-agent system prompt (reqs[2]) also lists only Alfa and Beta, not Gamma.
    let sub_sys = reqs[2].messages[0].text();
    assert!(sub_sys.contains("«Alfa»") && sub_sys.contains("«Beta»") && !sub_sys.contains("«Gamma»"), "{sub_sys}");

    // Sub-agent attempt on Gamma (reqs[3]) was denied.
    let sub_after_denied = reqs[3].messages.iter().map(|m| m.text()).collect::<Vec<_>>().join("\n");
    assert!(sub_after_denied.contains("non è a disposizione"), "sub-agent request for Gamma must be denied: {sub_after_denied}");

    // Sub-agent unscoped kb_search (reqs[4]) saw only alfa.txt and beta.txt, never gamma.txt.
    let sub_after_scoped = reqs[4].messages.iter().map(|m| m.text()).collect::<Vec<_>>().join("\n");
    assert!(
        sub_after_scoped.contains("alfa.txt") && sub_after_scoped.contains("beta.txt") && !sub_after_scoped.contains("gamma.txt"),
        "{sub_after_scoped}"
    );
}

#[tokio::test]
async fn watched_folder_persists_across_restart_and_delta_syncs_add_modify_delete() {
    let data = tempfile::tempdir().unwrap();
    let ws = tempfile::tempdir().unwrap();
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(folder.path().join("contract.txt"), "Monthly rent is 750 euros.").unwrap();
    std::fs::write(folder.path().join("obsolete.txt"), "Obsolete draft about dinosaur budgets.").unwrap();

    let opts = || EngineOptions {
        data_dir: Some(data.path().to_path_buf()),
        workspace_root: Some(ws.path().to_path_buf()),
        offline: true,
        no_tasks: true,
        ..Default::default()
    };

    let (col_id, folder_id) = {
        let e = Engine::new(opts()).await.unwrap();
        let col = e.kb_create_collection(KbCollectionCreate { name: "Living".into(), ..Default::default() }).unwrap();
        // Also upload a regular document (UPLOADED_SOURCE) to prove folder pruning never touches uploads.
        e.kb_add(
            &col.id,
            KbAddBody { files: Some(vec![up("uploaded.txt", b"Uploaded note about solar panels.")]), path: None, urls: None },
            true,
        )
        .await
        .unwrap();
        e.kb_wait_idle().await;

        let res = e
            .kb_add_watched_folder(
                &col.id,
                KbWatchedFolderCreate {
                    path: folder.path().to_string_lossy().into_owned(),
                    auto_sync: Some(true),
                    interval_secs: Some(300),
                },
                true,
            )
            .await
            .unwrap();
        e.kb_wait_idle().await;

        assert!(res.folder.auto_sync);
        assert_eq!(res.folder.interval_secs, 300);
        let folders = e.kb_watched_folders(&col.id).unwrap();
        assert_eq!(folders.len(), 1);
        assert_eq!(folders[0].file_count, 2);
        assert_eq!(folders[0].last_status.as_deref(), Some("ok"));
        (col.id, res.folder.id)
    };

    // Restart engine on the same data_dir: watched folder survives restart.
    let e = Engine::new(opts()).await.unwrap();
    let folders = e.kb_watched_folders(&col_id).unwrap();
    assert_eq!(folders.len(), 1);
    assert_eq!(folders[0].id, folder_id);
    assert_eq!(folders[0].file_count, 2);

    // Modify contract.txt, add memo.md, delete obsolete.txt.
    std::fs::write(folder.path().join("contract.txt"), "Monthly rent is now 820 euros.").unwrap();
    std::fs::write(folder.path().join("memo.md"), "# Memo\n\nNew roof inspection scheduled.").unwrap();
    std::fs::remove_file(folder.path().join("obsolete.txt")).unwrap();

    // Mark folder as due by setting last_synced_at in the past, then run due-folder pass.
    e.0.store.kb_watched_folder_record_sync(&folder_id, "2020-01-01T00:00:00Z", "ok", None).unwrap();
    let started = e.kb_sync_due_folders().await.unwrap();
    assert_eq!(started, 1);
    e.kb_wait_idle().await;

    // Newly added memo is searchable, updated contract has new text, deleted draft is gone from docs/chunks/FTS,
    // and uploaded.txt is untouched.
    let docs = e.kb_documents(&col_id).unwrap();
    let names: Vec<String> = docs.iter().map(|d| d.name.clone()).collect();
    assert!(names.contains(&"uploaded.txt".to_string()), "{names:?}");
    assert!(names.contains(&"contract.txt".to_string()), "{names:?}");
    assert!(names.contains(&"memo.md".to_string()), "{names:?}");
    assert!(!names.contains(&"obsolete.txt".to_string()), "{names:?}");

    let deleted_hits = e.kb_search("dinosaur", Some(&col_id), 5).await.unwrap();
    assert!(deleted_hits.hits.is_empty(), "deleted file must be removed from FTS: {:?}", deleted_hits.hits);
    let updated_hits = e.kb_search("820 euros", Some(&col_id), 5).await.unwrap();
    assert_eq!(updated_hits.hits.len(), 1);
    let memo_hits = e.kb_search("roof inspection", Some(&col_id), 5).await.unwrap();
    assert_eq!(memo_hits.hits.len(), 1);
    let upload_hits = e.kb_search("solar panels", Some(&col_id), 5).await.unwrap();
    assert_eq!(upload_hits.hits.len(), 1);

    // Calling due-folder sync again immediately starts 0 jobs because last_synced_at was just updated.
    assert_eq!(e.kb_sync_due_folders().await.unwrap(), 0);
}

#[tokio::test]
async fn watched_folder_sync_preserves_embeddings_for_unchanged_documents() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct CountingEmbedder {
        embedded_texts: Arc<AtomicUsize>,
    }

    #[async_trait::async_trait]
    impl aiw_runtimes::ChatBackend for CountingEmbedder {
        async fn list_models(&self) -> aiw_core::Result<Vec<String>> {
            Ok(vec![])
        }
        async fn chat(
            &self,
            _: aiw_runtimes::ChatRequest,
            _: tokio_util::sync::CancellationToken,
        ) -> aiw_core::Result<aiw_runtimes::DeltaStream> {
            Err(aiw_core::Error::Unsupported("embed only".into()))
        }
        async fn embed(&self, _model: &str, texts: &[String]) -> aiw_core::Result<Vec<Vec<f32>>> {
            self.embedded_texts.fetch_add(texts.len(), Ordering::SeqCst);
            Ok(texts.iter().map(|t| vec![t.len() as f32, 1.0, 0.5]).collect())
        }
    }

    let (e, _d, _w) = engine(vec![]).await;
    let embedded_texts = Arc::new(AtomicUsize::new(0));
    e.use_embedder(Some(Arc::new(CountingEmbedder { embedded_texts: embedded_texts.clone() })), "test-embed");

    let folder = tempfile::tempdir().unwrap();
    for i in 0..100 {
        std::fs::write(folder.path().join(format!("doc_{i:03}.txt")), format!("Unique content for document number {i}.")).unwrap();
    }

    let col = e.kb_create_collection(KbCollectionCreate { name: "Hundred".into(), ..Default::default() }).unwrap();
    let res = e
        .kb_add_watched_folder(
            &col.id,
            KbWatchedFolderCreate { path: folder.path().to_string_lossy().into_owned(), auto_sync: Some(false), interval_secs: Some(0) },
            true,
        )
        .await
        .unwrap();
    e.kb_wait_idle().await;
    e.kb_embed_now().await.unwrap();
    assert_eq!(e.kb_collection(&col.id).unwrap().embedded_chunks, 100);
    embedded_texts.store(0, Ordering::SeqCst);

    // Modify exactly 1 file out of 100.
    std::fs::write(folder.path().join("doc_042.txt"), "Updated content for document number 42 with extra details.").unwrap();

    let sync_res = e.kb_sync_watched_folder(&res.folder.id, true).unwrap();
    e.kb_wait_idle().await;
    let job = e.kb_job(&sync_res.job.id).unwrap();
    assert_eq!(job.unchanged, 99, "{job:?}");
    assert_eq!(job.replaced, 1, "{job:?}");
    assert_eq!(job.added, 0, "{job:?}");

    // Ensure any pending embedding pass finishes, then verify ONLY the 1 replaced document was embedded
    // (preserving all 99 existing embedding vectors untouched).
    e.kb_embed_now().await.unwrap();
    let col_after = e.kb_collection(&col.id).unwrap();
    assert_eq!(col_after.documents, 100);
    assert_eq!(col_after.chunks, 100);
    assert_eq!(col_after.embedded_chunks, 100);
    assert_eq!(embedded_texts.load(Ordering::SeqCst), 1, "only the 1 modified document should be re-embedded");
}

#[cfg(unix)]
#[tokio::test]
async fn watched_folder_does_not_follow_symlinks() {
    use std::os::unix::fs::symlink;

    let (e, _d, _w) = engine(vec![]).await;
    let folder = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(folder.path().join("inside.txt"), "Safe inside document.").unwrap();
    let secret = outside.path().join("secret.txt");
    std::fs::write(&secret, "Top secret outside file.").unwrap();
    symlink(&secret, folder.path().join("link.txt")).unwrap();
    symlink(outside.path(), folder.path().join("link_dir")).unwrap();

    let col = e.kb_create_collection(KbCollectionCreate { name: "Symlinks".into(), ..Default::default() }).unwrap();
    let res = e
        .kb_add_watched_folder(
            &col.id,
            KbWatchedFolderCreate { path: folder.path().to_string_lossy().into_owned(), auto_sync: Some(false), interval_secs: Some(0) },
            true,
        )
        .await
        .unwrap();
    e.kb_wait_idle().await;

    let docs = e.kb_documents(&col.id).unwrap();
    assert_eq!(docs.len(), 1);
    assert_eq!(docs[0].name, "inside.txt");

    // Triggering another sync still ignores symlinks.
    e.kb_sync_watched_folder(&res.folder.id, true).unwrap();
    e.kb_wait_idle().await;
    let docs2 = e.kb_documents(&col.id).unwrap();
    assert_eq!(docs2.len(), 1);
    assert_eq!(docs2[0].name, "inside.txt");
}

/// A collection with one manually synced folder, already indexed.
async fn watched(e: &Engine, folder: &std::path::Path) -> (String, String) {
    let col = e.kb_create_collection(KbCollectionCreate { name: "Watched".into(), ..Default::default() }).unwrap();
    let body = KbWatchedFolderCreate { path: folder.to_string_lossy().into_owned(), auto_sync: Some(false), interval_secs: Some(0) };
    let res = e.kb_add_watched_folder(&col.id, body, true).await.unwrap();
    e.kb_wait_idle().await;
    (col.id, res.folder.id)
}

async fn resync(e: &Engine, col: &str, folder_id: &str) -> (Vec<String>, String) {
    e.kb_sync_watched_folder(folder_id, true).unwrap();
    e.kb_wait_idle().await;
    let mut names: Vec<String> = e.kb_documents(col).unwrap().into_iter().map(|d| d.name).collect();
    names.sort();
    (names, e.kb_watched_folders(col).unwrap()[0].last_status.clone().unwrap())
}

#[tokio::test]
async fn a_renamed_or_moved_file_keeps_its_document() {
    let (e, _d, _w) = engine(vec![]).await;
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(folder.path().join("lease.txt"), "Monthly rent is 750 euros.").unwrap();
    let (col, folder_id) = watched(&e, folder.path()).await;
    let id = e.kb_documents(&col).unwrap()[0].id.clone();

    std::fs::create_dir(folder.path().join("archive")).unwrap();
    std::fs::rename(folder.path().join("lease.txt"), folder.path().join("archive/lease-2026.txt")).unwrap();
    assert_eq!(resync(&e, &col, &folder_id).await, (vec!["archive/lease-2026.txt".to_string()], "ok".to_string()));
    assert_eq!(e.kb_documents(&col).unwrap()[0].id, id);
    assert_eq!(e.kb_search("750 euros", Some(&col), 5).await.unwrap().hits.len(), 1);
}

#[tokio::test]
async fn deleting_the_indexed_one_of_two_equal_files_keeps_the_content() {
    let (e, _d, _w) = engine(vec![]).await;
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(folder.path().join("a.txt"), "Same text in two files.").unwrap();
    std::fs::write(folder.path().join("b.txt"), "Same text in two files.").unwrap();
    let (col, folder_id) = watched(&e, folder.path()).await;

    std::fs::remove_file(folder.path().join("a.txt")).unwrap();
    assert_eq!(resync(&e, &col, &folder_id).await.0, vec!["b.txt".to_string()]);
}

#[cfg(unix)]
#[tokio::test]
async fn nothing_is_removed_when_part_of_the_folder_cannot_be_read() {
    use std::os::unix::fs::PermissionsExt;
    let (e, _d, _w) = engine(vec![]).await;
    let folder = tempfile::tempdir().unwrap();
    let private = folder.path().join("private");
    std::fs::create_dir(&private).unwrap();
    std::fs::write(private.join("secret.txt"), "Kept in the locked folder.").unwrap();
    std::fs::write(folder.path().join("open.txt"), "An ordinary note.").unwrap();
    std::fs::write(folder.path().join("gone.txt"), "To be deleted.").unwrap();
    let (col, folder_id) = watched(&e, folder.path()).await;

    std::fs::remove_file(folder.path().join("gone.txt")).unwrap();
    std::fs::set_permissions(&private, std::fs::Permissions::from_mode(0o000)).unwrap();
    // Permissions do not stop root.
    if std::fs::read_dir(&private).is_ok() {
        return;
    }
    let result = resync(&e, &col, &folder_id).await;
    std::fs::set_permissions(&private, std::fs::Permissions::from_mode(0o700)).unwrap();
    let all = ["gone.txt", "open.txt", "private/secret.txt"].map(String::from).to_vec();
    assert_eq!(result, (all, "error".to_string()));

    // Once readable again, the deletion goes through.
    let now = ["open.txt", "private/secret.txt"].map(String::from).to_vec();
    assert_eq!(resync(&e, &col, &folder_id).await, (now, "ok".to_string()));
}

#[tokio::test]
async fn nothing_is_removed_when_the_folder_shows_no_file_at_all() {
    // An empty mount point looks exactly like this.
    let (e, _d, _w) = engine(vec![]).await;
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(folder.path().join("only.txt"), "The only document.").unwrap();
    let (col, folder_id) = watched(&e, folder.path()).await;

    std::fs::remove_file(folder.path().join("only.txt")).unwrap();
    assert_eq!(resync(&e, &col, &folder_id).await, (vec!["only.txt".to_string()], "error".to_string()));
}

#[tokio::test]
async fn a_file_renamed_over_another_takes_its_place() {
    let (e, _d, _w) = engine(vec![]).await;
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(folder.path().join("current.txt"), "The old rent is 700 euros.").unwrap();
    std::fs::write(folder.path().join("draft.txt"), "The new rent is 800 euros.").unwrap();
    let (col, folder_id) = watched(&e, folder.path()).await;

    std::fs::rename(folder.path().join("draft.txt"), folder.path().join("current.txt")).unwrap();
    assert_eq!(resync(&e, &col, &folder_id).await, (vec!["current.txt".to_string()], "ok".to_string()));
    assert_eq!(e.kb_search("800", Some(&col), 5).await.unwrap().hits.len(), 1);
    assert!(e.kb_search("700", Some(&col), 5).await.unwrap().hits.is_empty());
}

#[tokio::test]
async fn url_ingestion_blocks_ssrf_schemes_allowlist_and_local_only_privacy() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let (e, _d, _w) = engine(vec![]).await;
    let c = col(&e, "WebSecurity");

    // Local listener to prove zero unauthorized HTTP requests reach loopback targets.
    let hits = Arc::new(AtomicUsize::new(0));
    let hits_srv = hits.clone();
    let app = axum::Router::new().route(
        "/secret",
        axum::routing::get(move || {
            let h = hits_srv.clone();
            async move {
                h.fetch_add(1, Ordering::SeqCst);
                "secret"
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let srv = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    // Validation: empty, >8 URLs, and mixing urls with files/path fail with Error::Invalid.
    assert!(matches!(e.kb_add(&c.id, KbAddBody { files: None, path: None, urls: Some(vec![]) }, true).await, Err(Error::Invalid(_))));
    let too_many: Vec<String> = (0..9).map(|i| format!("https://docs.example.com/{i}")).collect();
    assert!(matches!(e.kb_add(&c.id, KbAddBody { files: None, path: None, urls: Some(too_many) }, true).await, Err(Error::Invalid(_))));
    let mixed = KbAddBody { files: Some(vec![up("a.txt", b"hi")]), path: None, urls: Some(vec!["https://docs.example.com/".into()]) };
    assert!(matches!(e.kb_add(&c.id, mixed, true).await, Err(Error::Invalid(_))));

    // SSRF & scheme blocking on both kb_add and kb_fetch_url: zero requests sent.
    for blocked in [
        format!("http://127.0.0.1:{port}/secret"),
        "http://192.168.1.10/admin".into(),
        "http://169.254.169.254/latest/meta-data/".into(),
        "http://[::1]:7777/api/kill".into(),
        "file:///etc/passwd".into(),
        "ftp://example.com/file.txt".into(),
    ] {
        let err = e.kb_add(&c.id, KbAddBody { files: None, path: None, urls: Some(vec![blocked.clone()]) }, true).await.unwrap_err();
        assert!(matches!(err, Error::Denied(_)), "expected Denied for {blocked}, got {err:?}");
        let err2 = e.kb_fetch_url(&blocked).await.unwrap_err();
        assert!(matches!(err2, Error::Denied(_)), "expected Denied from kb_fetch_url for {blocked}, got {err2:?}");
    }
    assert_eq!(hits.load(Ordering::SeqCst), 0, "blocked loopback URL must never receive a request");

    // Domain allowlist enforcement (`network.allow_domains`).
    e.set_config("global", "network.allow_domains", json!(["allowed.example.org"])).unwrap();
    let err = e
        .kb_add(&c.id, KbAddBody { files: None, path: None, urls: Some(vec!["https://other.example.com/doc".into()]) }, true)
        .await
        .unwrap_err();
    assert!(matches!(err, Error::Denied(_)), "domain outside network.allow_domains must be Denied: {err:?}");
    let err2 = e.kb_fetch_url("https://other.example.com/doc").await.unwrap_err();
    assert!(matches!(err2, Error::Denied(_)), "kb_fetch_url outside network.allow_domains must be Denied: {err2:?}");

    // Strict local-only privacy (`privacy.allow_cloud_models = false`) blocks outbound URL fetches.
    e.set_config("global", "network.allow_domains", json!([])).unwrap();
    e.set_config("global", "privacy.allow_cloud_models", json!(false)).unwrap();
    let err = e
        .kb_add(&c.id, KbAddBody { files: None, path: None, urls: Some(vec!["https://docs.example.com/guide".into()]) }, true)
        .await
        .unwrap_err();
    assert!(matches!(err, Error::Denied(_)), "Local only must block kb_add urls: {err:?}");
    let err2 = e.kb_fetch_url("https://docs.example.com/guide").await.unwrap_err();
    assert!(matches!(err2, Error::Denied(_)), "Local only must block kb_fetch_url: {err2:?}");

    srv.abort();
}

#[tokio::test]
async fn url_ingestion_extracts_html_markdown_deduplicates_replaces_and_skips_reindex() {
    use crate::store::KbIngestOutcome;
    use aiw_tools::web::Vetted;
    use axum::http::{header, StatusCode};
    use axum::response::IntoResponse;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let (e, _d, _w) = engine(vec![]).await;
    let c = col(&e, "Docs");

    let version = Arc::new(AtomicUsize::new(1));
    let v_srv = version.clone();
    let app = axum::Router::new()
        .route("/start", axum::routing::get(|| async { (StatusCode::FOUND, [(header::LOCATION, "/guide")]) }))
        .route(
            "/guide",
            axum::routing::get(move || {
                let v = v_srv.load(Ordering::SeqCst);
                async move {
                    let body = if v == 1 {
                        "<html><head><title>Authentication &amp; Tokens</title><style>body{}</style></head>\
                         <body><h1>OAuth Guide</h1><p>Use bearer tokens for API authentication.</p>\
                         <script>alert('xss')</script></body></html>"
                    } else {
                        "<html><head><title>Authentication &amp; Tokens</title></head>\
                         <body><h1>OAuth Guide</h1><p>Use mTLS certificates for API authentication.</p></body></html>"
                    };
                    ([(header::CONTENT_TYPE, "text/html; charset=utf-8")], body).into_response()
                }
            }),
        )
        .route(
            "/notes.md",
            axum::routing::get(|| async {
                ([(header::CONTENT_TYPE, "text/markdown; charset=utf-8")], "# Release Notes\n\nAdded single-page URL ingestion.")
            }),
        )
        .route("/bounce-local", axum::routing::get(|| async { (StatusCode::FOUND, [(header::LOCATION, "http://127.0.0.1:9/internal")]) }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let srv = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let allow_test_srv = move |u: String| async move {
        let parsed = reqwest::Url::parse(&u).map_err(|err| Error::Invalid(err.to_string()))?;
        Ok(Vetted { url: parsed, addrs: vec![] })
    };

    // 1. HTML ingestion via redirect -> canonical final URL as source, extracted title as name.
    let start_url = format!("http://127.0.0.1:{port}/start");
    let final_url = format!("http://127.0.0.1:{port}/guide");
    let out1 = e.kb_ingest_url_with(&c.id, &start_url, allow_test_srv).await.unwrap();
    assert_eq!(out1, KbIngestOutcome::Added);

    let docs = e.kb_documents(&c.id).unwrap();
    assert_eq!(docs.len(), 1);
    assert_eq!(docs[0].name, "Authentication & Tokens");
    assert_eq!(docs[0].source, final_url);
    assert_eq!(docs[0].mime, "text/html");
    assert_eq!(docs[0].status, "ready");
    let found = e.kb_search_scoped("bearer tokens", Some(&c.id), 5, &[], Embedder::Off).await.unwrap();
    assert_eq!(found.hits.len(), 1);
    assert!(!found.hits[0].text.contains("alert"), "script tags must be stripped");

    // 2. Re-submitting unchanged URL reports Unchanged without creating duplicates.
    let out2 = e.kb_ingest_url_with(&c.id, &final_url, allow_test_srv).await.unwrap();
    assert_eq!(out2, KbIngestOutcome::Unchanged);
    assert_eq!(e.kb_documents(&c.id).unwrap().len(), 1);

    // 3. Re-submitting modified page at the same URL reports Replaced and updates searchable passages.
    version.store(2, Ordering::SeqCst);
    let out3 = e.kb_ingest_url_with(&c.id, &final_url, allow_test_srv).await.unwrap();
    assert_eq!(out3, KbIngestOutcome::Replaced);
    assert_eq!(e.kb_documents(&c.id).unwrap().len(), 1);
    assert!(e.kb_search_scoped("bearer tokens", Some(&c.id), 5, &[], Embedder::Off).await.unwrap().hits.is_empty());
    assert_eq!(e.kb_search_scoped("mTLS certificates", Some(&c.id), 5, &[], Embedder::Off).await.unwrap().hits.len(), 1);

    // 4. Markdown page uses host + path fallback name.
    let md_url = format!("http://127.0.0.1:{port}/notes.md");
    let out4 = e.kb_ingest_url_with(&c.id, &md_url, allow_test_srv).await.unwrap();
    assert_eq!(out4, KbIngestOutcome::Added);
    let docs = e.kb_documents(&c.id).unwrap();
    assert_eq!(docs.len(), 2);
    assert_eq!(docs[1].name, "127.0.0.1/notes.md");
    assert_eq!(docs[1].source, md_url);

    // 5. kb_reindex skips http(s) sources so web snapshots keep their passages with zero skipped errors.
    let re = e.kb_reindex(&c.id).unwrap();
    e.kb_wait_idle().await;
    let job = e.kb_job(&re.job.id).unwrap();
    assert_eq!((job.total, job.skipped_total), (0, 0), "web sources must be skipped cleanly during local reindex: {job:?}");
    assert_eq!(e.kb_documents(&c.id).unwrap().len(), 2);

    // 6. kb_fetch_url_with returns extracted readable text for inline chat #url attachment.
    let fetched = e.kb_fetch_url_with(&start_url, allow_test_srv).await.unwrap();
    assert_eq!(fetched.url, final_url);
    assert_eq!(fetched.title, "Authentication & Tokens");
    assert!(fetched.text.contains("mTLS certificates"));

    // 7. Redirect hop to loopback is blocked when vetted by vet_url_policy_with.
    let bounce_url = format!("http://127.0.0.1:{port}/bounce-local");
    let bounce_expected = bounce_url.clone();
    let err = e
        .kb_fetch_url_with(&bounce_url, move |u| {
            let expected = bounce_expected.clone();
            async move {
                if u == expected {
                    Ok(Vetted { url: reqwest::Url::parse(&u).unwrap(), addrs: vec![] })
                } else {
                    aiw_tools::web::vet_url_with_domains(&u, &[]).await
                }
            }
        })
        .await
        .unwrap_err();
    assert!(matches!(err, Error::Denied(_)), "redirect hop to loopback must be Denied: {err:?}");

    srv.abort();
}

#[tokio::test]
async fn rag_settings_validation_rejects_out_of_range_values() {
    let (e, _d, _w) = engine(vec![]).await;
    // Valid custom settings on create.
    let c = e
        .kb_create_collection(KbCollectionCreate {
            name: "Custom".into(),
            description: None,
            chunk_size: Some(800),
            chunk_overlap: Some(80),
            top_k: Some(12),
            min_similarity: Some(0.4),
        })
        .unwrap();
    assert_eq!((c.chunk_size, c.chunk_overlap, c.top_k), (800, 80, 12));
    assert!((c.min_similarity - 0.4).abs() < 1e-6);

    // Invalid bounds on create.
    for bad in [
        KbCollectionCreate { name: "Bad1".into(), chunk_size: Some(199), ..Default::default() },
        KbCollectionCreate { name: "Bad2".into(), chunk_size: Some(4001), ..Default::default() },
        KbCollectionCreate { name: "Bad3".into(), chunk_size: Some(400), chunk_overlap: Some(201), ..Default::default() },
        KbCollectionCreate { name: "Bad4".into(), chunk_size: Some(400), chunk_overlap: Some(500), ..Default::default() },
        KbCollectionCreate { name: "Bad5".into(), top_k: Some(0), ..Default::default() },
        KbCollectionCreate { name: "Bad6".into(), top_k: Some(31), ..Default::default() },
        KbCollectionCreate { name: "Bad7".into(), min_similarity: Some(-0.01), ..Default::default() },
        KbCollectionCreate { name: "Bad8".into(), min_similarity: Some(1.01), ..Default::default() },
        KbCollectionCreate { name: "Bad9".into(), min_similarity: Some(f32::NAN), ..Default::default() },
    ] {
        assert!(matches!(e.kb_create_collection(bad), Err(Error::Invalid(_))));
    }

    // Invalid patch combining new chunk_size with existing chunk_overlap.
    let updated = e
        .kb_update_collection(
            &c.id,
            aiw_core::api::KbCollectionPatch { chunk_size: Some(500), chunk_overlap: Some(250), ..Default::default() },
        )
        .unwrap();
    assert_eq!((updated.chunk_size, updated.chunk_overlap), (500, 250));
    assert!(matches!(
        e.kb_update_collection(&c.id, aiw_core::api::KbCollectionPatch { chunk_size: Some(300), ..Default::default() }),
        Err(Error::Invalid(_))
    ));
}

#[tokio::test]
async fn rag_settings_apply_to_chunking_search_and_force_rechunk_reindex() {
    let (e, _d, _w) = engine(vec![]).await;
    let c = col(&e, "Manuali");
    let dir = tempfile::tempdir().unwrap();
    let long_para = |tag: &str| format!("{tag} {}", "parola ".repeat(70));
    let body = (0..6).map(|i| long_para(&format!("sezione{i} alfa"))).collect::<Vec<_>>().join("\n\n");
    let file_path = dir.path().join("manuale.txt");
    std::fs::write(&file_path, &body).unwrap();

    // Ingest with default chunk_size=1200.
    let j1 = add_path(&e, &c.id, &file_path).await;
    assert_eq!(j1.added, 1);
    let docs_before = e.kb_documents(&c.id).unwrap();
    let chunks_before = docs_before[0].chunks;
    assert!(chunks_before >= 2, "expected multiple passages at default chunk_size: {chunks_before}");

    // Update chunk_size=300, chunk_overlap=30, top_k=2.
    let patched = e
        .kb_update_collection(
            &c.id,
            aiw_core::api::KbCollectionPatch {
                chunk_size: Some(300),
                chunk_overlap: Some(30),
                top_k: Some(2),
                min_similarity: Some(0.25),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!((patched.chunk_size, patched.chunk_overlap, patched.top_k), (300, 30, 2));

    // Normal reindex skips unchanged SHA-256 local files.
    let r_normal = e.kb_reindex(&c.id).unwrap();
    e.kb_wait_idle().await;
    let j_normal = e.kb_job(&r_normal.job.id).unwrap();
    assert_eq!((j_normal.unchanged, j_normal.replaced), (1, 0));
    assert_eq!(e.kb_documents(&c.id).unwrap()[0].chunks, chunks_before);

    // Force-rechunk reindex re-chunks unchanged local files with the new chunk_size=300.
    let r_force = e.kb_reindex_with(&c.id, true).unwrap();
    e.kb_wait_idle().await;
    let j_force = e.kb_job(&r_force.job.id).unwrap();
    assert_eq!((j_force.unchanged, j_force.replaced), (0, 1));
    let chunks_after = e.kb_documents(&c.id).unwrap()[0].chunks;
    assert!(chunks_after > chunks_before, "expected more passages with chunk_size=300: {chunks_after} vs {chunks_before}");

    // Search without explicit limit respects collection top_k=2 immediately.
    let res2 = e.kb_search_opt("alfa", Some(&c.id), None).await.unwrap();
    assert_eq!(res2.hits.len(), 2);

    // Agent kb_search without max_results also respects collection top_k=2.
    let tool_res = e.kb_tool_with(std::slice::from_ref(&c.id), &json!({"query": "alfa"}), Embedder::Off).await.unwrap();
    assert_eq!(tool_res.hits.len(), 2);

    // Raising top_k to 4 takes effect immediately without reindex.
    e.kb_update_collection(&c.id, aiw_core::api::KbCollectionPatch { top_k: Some(4), ..Default::default() }).unwrap();
    let res4 = e.kb_search_opt("alfa", Some(&c.id), None).await.unwrap();
    assert_eq!(res4.hits.len(), 4);
}

#[tokio::test]
async fn collection_min_similarity_filters_semantic_matches_immediately() {
    let (e, _d, _w) = engine(vec![]).await;
    let c = col(&e, "Temi");
    // Mixed-topic passage has vector [1.0, 1.0, 0.0, 0.05]; query "micio" has [1.0, 0.0, 0.0, 0.05] -> cosine ~0.71.
    add_files(&e, &c.id, vec![up("felino.txt", b"Il felino beve espresso sul tappeto.")]).await;
    e.embed_pending(themes()).await.unwrap();

    // At default 0.25, "micio" semantically matches felino.txt.
    let low = e.kb_search_scoped_opt("micio", Some(&c.id), None, &[], themes()).await.unwrap();
    assert_eq!(low.hits.len(), 1);
    assert_eq!(low.hits[0].document_name, "felino.txt");

    // Raising min_similarity to 0.9 filters out the ~0.71 match immediately without reindex.
    e.kb_update_collection(&c.id, aiw_core::api::KbCollectionPatch { min_similarity: Some(0.9), ..Default::default() }).unwrap();
    let high = e.kb_search_scoped_opt("micio", Some(&c.id), None, &[], themes()).await.unwrap();
    assert!(high.hits.is_empty(), "min_similarity=0.9 should filter out ~0.71 vectors: {:?}", high.hits);
}

#[tokio::test]
async fn linked_folder_uses_the_collection_sizes_and_stays_linked_after_a_forced_rechunk() {
    let (e, _d, _w) = engine(vec![]).await;
    let dir = tempfile::tempdir().unwrap();
    let para = |i: usize| format!("sezione{i} {}", "parola ".repeat(70));
    let text = |n: usize| (0..n).map(para).collect::<Vec<_>>().join("\n\n");
    std::fs::write(dir.path().join("a.txt"), text(6)).unwrap();
    let (col, folder) = watched(&e, dir.path()).await;
    let before = e.kb_documents(&col).unwrap()[0].chunks;

    let patch = aiw_core::api::KbCollectionPatch { chunk_size: Some(300), chunk_overlap: Some(30), ..Default::default() };
    e.kb_update_collection(&col, patch).unwrap();
    e.kb_reindex_with(&col, true).unwrap();
    e.kb_wait_idle().await;
    let after = e.kb_documents(&col).unwrap()[0].chunks;
    assert!(after > before, "{after} vs {before}");
    let meta = e.0.store.kb_folder_doc_meta(&col, crate::kb::UPLOADED_SOURCE).unwrap();
    assert_eq!(meta[0].folder_id.as_deref(), Some(folder.as_str()));

    // A new file with the same text length, read by the sync, gets the same number of passages.
    std::fs::write(dir.path().join("b.txt"), text(6).replace("sezione", "capitol")).unwrap();
    let (names, status) = resync(&e, &col, &folder).await;
    assert_eq!((names.len(), status.as_str()), (2, "ok"));
    assert!(e.kb_documents(&col).unwrap().iter().all(|d| d.chunks == after));

    // The file is gone: the document follows it, because it is still linked.
    std::fs::remove_file(dir.path().join("a.txt")).unwrap();
    assert_eq!(resync(&e, &col, &folder).await.0, ["b.txt"]);
}
