//! Tests for pure-Rust Office & EPUB extraction, ZIP-bomb / corruption safety, and PDF OCR fallback
//! across both chat attachments (`save_attachments` / `render_attachments`) and Knowledge Base
//! (`walk_with` / `kb_add` / `kb_search`).

use super::attachments::detect;
use super::extract::{extract_document_with_ocr, NativeOcr, OcrConfig, OcrMode, MAX_ZIP_ENTRIES};
use super::kb::walk_with;
use super::memory::Embedder;
use super::tests::{engine, wait_finished};
use super::tests_attachments::tiny_pdf;
use aiw_core::api::{AttachmentKind, AttachmentUpload, KbAddBody, KbCollectionCreate};
use aiw_runtimes::ScriptedBackend;
use base64::Engine as _;
use std::io::{Cursor, Write};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn upload(name: &str, bytes: &[u8]) -> AttachmentUpload {
    AttachmentUpload { name: name.into(), mime: String::new(), data: b64(bytes) }
}

fn make_zip(entries: &[(&str, &[u8])], method: CompressionMethod) -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut zw = ZipWriter::new(&mut cursor);
        let opts = SimpleFileOptions::default().compression_method(method);
        for (name, data) in entries {
            zw.start_file(*name, opts).unwrap();
            zw.write_all(data).unwrap();
        }
        zw.finish().unwrap();
    }
    cursor.into_inner()
}

fn fixture_docx() -> Vec<u8> {
    let doc_xml = br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p>
      <w:pPr><w:pStyle w:val="Title"/></w:pPr>
      <w:r><w:t>Contratto di Fornitura</w:t></w:r>
    </w:p>
    <w:p>
      <w:pPr><w:pStyle w:val="Heading2"/></w:pPr>
      <w:r><w:t>Clausola Principale</w:t></w:r>
    </w:p>
    <w:p>
      <w:r><w:t>Alfa &amp; Beta concordano il termine docxfixture99.</w:t></w:r>
    </w:p>
    <w:tbl>
      <w:tr>
        <w:tc><w:p><w:r><w:t>Voce</w:t></w:r></w:p></w:tc>
        <w:tc><w:p><w:r><w:t>Importo</w:t></w:r></w:p></w:tc>
      </w:tr>
      <w:tr>
        <w:tc><w:p><w:r><w:t>Licenza</w:t></w:r></w:p></w:tc>
        <w:tc><w:p><w:r><w:t>450</w:t></w:r></w:p></w:tc>
      </w:tr>
    </w:tbl>
  </w:body>
</w:document>"#;
    make_zip(&[("word/document.xml", doc_xml)], CompressionMethod::Deflated)
}

fn fixture_xlsx() -> Vec<u8> {
    let content_types = br#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>
  <Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
  <Override PartName="/xl/worksheets/sheet2.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
  <Override PartName="/xl/sharedStrings.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml"/>
</Types>"#;
    let rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>
</Relationships>"#;
    let workbook = br#"<?xml version="1.0" encoding="UTF-8"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheets>
    <sheet name="Budget" sheetId="1" r:id="rId1"/>
    <sheet name="Note" sheetId="2" r:id="rId2"/>
  </sheets>
</workbook>"#;
    let wb_rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet2.xml"/>
  <Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/sharedStrings" Target="sharedStrings.xml"/>
</Relationships>"#;
    let shared_strings = br#"<?xml version="1.0" encoding="UTF-8"?>
<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" count="4" uniqueCount="4">
  <si><t>Voce</t></si>
  <si><t>Euro</t></si>
  <si><t>Server</t></si>
  <si><t>xlsxfixture77</t></si>
</sst>"#;
    let sheet1 = br#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <sheetData>
    <row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="s"><v>1</v></c></row>
    <row r="2"><c r="A2" t="s"><v>2</v></c><c r="B2"><v>1200</v></c></row>
  </sheetData>
</worksheet>"#;
    let sheet2 = br#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <sheetData>
    <row r="1"><c r="A1" t="s"><v>3</v></c></row>
  </sheetData>
</worksheet>"#;
    make_zip(
        &[
            ("[Content_Types].xml", content_types),
            ("_rels/.rels", rels),
            ("xl/workbook.xml", workbook),
            ("xl/_rels/workbook.xml.rels", wb_rels),
            ("xl/sharedStrings.xml", shared_strings),
            ("xl/worksheets/sheet1.xml", sheet1),
            ("xl/worksheets/sheet2.xml", sheet2),
        ],
        CompressionMethod::Deflated,
    )
}

fn fixture_pptx() -> Vec<u8> {
    let pres =
        br#"<?xml version="1.0" encoding="UTF-8"?><p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"/>"#;
    let slide1 = br#"<?xml version="1.0" encoding="UTF-8"?>
<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
  <p:cSld><p:spTree><p:sp><p:txBody>
    <a:p><a:r><a:t>Introduzione Piano Q4</a:t></a:r></a:p>
    <a:p><a:r><a:t>Obiettivo pptxfixture55</a:t></a:r></a:p>
  </p:txBody></p:sp></p:spTree></p:cSld>
</p:sld>"#;
    let slide1_rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/notesSlide" Target="../notesSlides/notesSlide1.xml"/>
</Relationships>"#;
    let notes1 = br#"<?xml version="1.0" encoding="UTF-8"?>
<p:notes xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
  <p:cSld><p:spTree><p:sp><p:txBody>
    <a:p><a:r><a:t>Ricordare di citare il margine operativo.</a:t></a:r></a:p>
  </p:txBody></p:sp></p:spTree></p:cSld>
</p:notes>"#;
    let slide2 = br#"<?xml version="1.0" encoding="UTF-8"?>
<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
  <p:cSld><p:spTree><p:sp><p:txBody>
    <a:p><a:r><a:t>Seconda diapositiva</a:t></a:r></a:p>
  </p:txBody></p:sp></p:spTree></p:cSld>
</p:sld>"#;
    let slide10 = br#"<?xml version="1.0" encoding="UTF-8"?>
<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
  <p:cSld><p:spTree><p:sp><p:txBody>
    <a:p><a:r><a:t>Decima diapositiva finale</a:t></a:r></a:p>
  </p:txBody></p:sp></p:spTree></p:cSld>
</p:sld>"#;
    make_zip(
        &[
            ("ppt/presentation.xml", pres),
            ("ppt/slides/slide10.xml", slide10),
            ("ppt/slides/slide2.xml", slide2),
            ("ppt/slides/slide1.xml", slide1),
            ("ppt/slides/_rels/slide1.xml.rels", slide1_rels),
            ("ppt/notesSlides/notesSlide1.xml", notes1),
        ],
        CompressionMethod::Deflated,
    )
}

fn fixture_odt() -> Vec<u8> {
    let content = br#"<?xml version="1.0" encoding="UTF-8"?>
<office:document-content
  xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0"
  xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0"
  xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0">
  <office:body>
    <office:text>
      <text:h text:outline-level="1">Relazione Tecnica</text:h>
      <text:p>Contenuto principale odtfixture33 con<text:s text:c="1"/>spazio.</text:p>
      <table:table>
        <table:table-row>
          <table:table-cell><text:p>Chiave</text:p></table:table-cell>
          <table:table-cell><text:p>Valore</text:p></table:table-cell>
        </table:table-row>
      </table:table>
    </office:text>
  </office:body>
</office:document-content>"#;
    make_zip(&[("mimetype", b"application/vnd.oasis.opendocument.text"), ("content.xml", content)], CompressionMethod::Deflated)
}

fn fixture_ods() -> Vec<u8> {
    let manifest = br#"<?xml version="1.0" encoding="UTF-8"?>
<manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0">
  <manifest:file-entry manifest:full-path="/" manifest:media-type="application/vnd.oasis.opendocument.spreadsheet"/>
  <manifest:file-entry manifest:full-path="content.xml" manifest:media-type="text/xml"/>
</manifest:manifest>"#;
    let content = concat!(
        r#"<?xml version="1.0" encoding="UTF-8"?>"#,
        r#"<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" "#,
        r#"xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" "#,
        r#"xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0">"#,
        r#"<office:body><office:spreadsheet>"#,
        r#"<table:table table:name="Entrate">"#,
        r#"<table:table-row>"#,
        r#"<table:table-cell office:value-type="string"><text:p>Mese</text:p></table:table-cell>"#,
        r#"<table:table-cell office:value-type="string"><text:p>Totale</text:p></table:table-cell>"#,
        r#"</table:table-row>"#,
        r#"<table:table-row>"#,
        r#"<table:table-cell office:value-type="string"><text:p>Gennaio odsfixture44</text:p></table:table-cell>"#,
        r#"<table:table-cell office:value-type="float" office:value="980"><text:p>980</text:p></table:table-cell>"#,
        r#"</table:table-row>"#,
        r#"</table:table>"#,
        r#"</office:spreadsheet></office:body></office:document-content>"#,
    )
    .as_bytes();
    make_zip(
        &[("mimetype", b"application/vnd.oasis.opendocument.spreadsheet"), ("META-INF/manifest.xml", manifest), ("content.xml", content)],
        CompressionMethod::Deflated,
    )
}

fn fixture_epub() -> Vec<u8> {
    let container = br#"<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>"#;
    // Spine intentionally lists ch2 before ch1 to verify spine ordering.
    let opf = br#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:title>Manuale Locale</dc:title>
  </metadata>
  <manifest>
    <item id="ch1" href="text/ch1.xhtml" media-type="application/xhtml+xml"/>
    <item id="ch2" href="text/ch2.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine>
    <itemref idref="ch2"/>
    <itemref idref="ch1"/>
  </spine>
</package>"#;
    let ch2 = br#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml">
  <head><title>Prologo</title><style>body { color: black; }</style></head>
  <body>
    <h2>Prologo Ordinato</h2>
    <p>Primo nello spine epubfixture88.</p>
    <script>console.log("ignore_me_script");</script>
  </body>
</html>"#;
    let ch1 = br#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml">
  <body>
    <h2>Capitolo Finale</h2>
    <p>Secondo nello spine.</p>
  </body>
</html>"#;
    make_zip(
        &[
            ("mimetype", b"application/epub+zip"),
            ("META-INF/container.xml", container),
            ("OEBPS/content.opf", opf),
            ("OEBPS/text/ch1.xhtml", ch1),
            ("OEBPS/text/ch2.xhtml", ch2),
        ],
        CompressionMethod::Deflated,
    )
}

fn fixture_zip_bomb_docx() -> Vec<u8> {
    // 52 MB of repeated spaces/XML compresses to ~55 KB with deflate, triggering the 50 MB cap.
    let payload = vec![b'A'; 52 << 20];
    make_zip(&[("word/document.xml", &payload)], CompressionMethod::Deflated)
}

struct FakeNativeOcr {
    calls: AtomicUsize,
    last_language: Mutex<Option<String>>,
    response: String,
}

impl FakeNativeOcr {
    fn new(response: &str) -> Self {
        Self { calls: AtomicUsize::new(0), last_language: Mutex::new(None), response: response.into() }
    }
}

impl NativeOcr for FakeNativeOcr {
    fn ocr_pdf(&self, _pdf: &[u8], language: Option<&str>) -> aiw_core::Result<String> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        *self.last_language.lock().unwrap() = language.map(String::from);
        Ok(self.response.clone())
    }
}

// ------------------------------------------------------------------ detection & extraction

#[test]
fn detect_identifies_office_and_epub_by_magic_and_markers() {
    assert_eq!(
        detect("contratto.docx", "", &fixture_docx()),
        (AttachmentKind::Document, "application/vnd.openxmlformats-officedocument.wordprocessingml.document".into())
    );
    assert_eq!(
        detect("budget.xlsx", "application/octet-stream", &fixture_xlsx()),
        (AttachmentKind::Document, "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet".into())
    );
    assert_eq!(
        detect("deck.pptx", "", &fixture_pptx()),
        (AttachmentKind::Document, "application/vnd.openxmlformats-officedocument.presentationml.presentation".into())
    );
    assert_eq!(detect("relazione.odt", "", &fixture_odt()), (AttachmentKind::Document, "application/vnd.oasis.opendocument.text".into()));
    assert_eq!(
        detect("entrate.ods", "", &fixture_ods()),
        (AttachmentKind::Document, "application/vnd.oasis.opendocument.spreadsheet".into())
    );
    assert_eq!(detect("libro.epub", "", &fixture_epub()), (AttachmentKind::Document, "application/epub+zip".into()));
    // Plain ZIP without Office/EPUB markers stays File.
    let plain_zip = make_zip(&[("hello.txt", b"world")], CompressionMethod::Deflated);
    assert_eq!(detect("archivio.zip", "application/zip", &plain_zip).0, AttachmentKind::File);
    // Legacy binary formats stay File (not falsely treated as extractable).
    let ole2 = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1, 0, 0];
    assert_eq!(detect("vecchio.doc", "", &ole2), (AttachmentKind::File, "application/msword".into()));
    assert_eq!(detect("vecchio.ppt", "", &ole2), (AttachmentKind::File, "application/vnd.ms-powerpoint".into()));
    // XLS OLE2 is supported via calamine.
    assert_eq!(detect("foglio.xls", "", &ole2), (AttachmentKind::Document, "application/vnd.ms-excel".into()));
}

#[tokio::test]
async fn extract_preserves_structure_across_all_office_and_epub_formats() {
    let docx = extract_document_with_ocr("contratto.docx", "", fixture_docx(), OcrConfig::default()).await.unwrap();
    assert!(docx.contains("# Contratto di Fornitura"), "{docx}");
    assert!(docx.contains("## Clausola Principale"), "{docx}");
    assert!(docx.contains("Alfa & Beta concordano il termine docxfixture99."), "{docx}");
    assert!(docx.contains("Voce\tImporto") && docx.contains("Licenza\t450"), "{docx}");

    let xlsx = extract_document_with_ocr("budget.xlsx", "", fixture_xlsx(), OcrConfig::default()).await.unwrap();
    assert!(xlsx.contains("## Budget\nVoce\tEuro\nServer\t1200"), "{xlsx}");
    assert!(xlsx.contains("## Note\nxlsxfixture77"), "{xlsx}");

    let pptx = extract_document_with_ocr("deck.pptx", "", fixture_pptx(), OcrConfig::default()).await.unwrap();
    let p1 = pptx.find("## Slide 1").unwrap();
    let p2 = pptx.find("## Slide 2").unwrap();
    let p10 = pptx.find("## Slide 10").unwrap();
    assert!(p1 < p2 && p2 < p10, "slides must be ordered numerically: {pptx}");
    assert!(pptx.contains("### Notes\nRicordare di citare il margine operativo."), "{pptx}");

    let odt = extract_document_with_ocr("relazione.odt", "", fixture_odt(), OcrConfig::default()).await.unwrap();
    assert!(odt.contains("# Relazione Tecnica"), "{odt}");
    assert!(odt.contains("Contenuto principale odtfixture33 con spazio."), "{odt}");
    assert!(odt.contains("Chiave\tValore"), "{odt}");

    let ods = extract_document_with_ocr("entrate.ods", "", fixture_ods(), OcrConfig::default()).await.unwrap();
    assert!(ods.contains("## Entrate"), "{ods}");
    assert!(ods.contains("Gennaio odsfixture44\t980"), "{ods}");

    let epub = extract_document_with_ocr("libro.epub", "", fixture_epub(), OcrConfig::default()).await.unwrap();
    assert!(epub.starts_with("# Manuale Locale"), "{epub}");
    let first = epub.find("## Prologo Ordinato").unwrap();
    let second = epub.find("## Capitolo Finale").unwrap();
    assert!(first < second, "chapters must follow OPF spine order: {epub}");
    assert!(!epub.contains("ignore_me_script") && !epub.contains("color: black"), "{epub}");
}

#[tokio::test]
async fn corrupted_archives_zip_bombs_encrypted_and_legacy_fail_safely() {
    // 52 MB ZIP bomb fails cleanly under the 50 MB cap.
    let bomb = fixture_zip_bomb_docx();
    assert!(bomb.len() < 512 * 1024, "compressed bomb should be small");
    let err = extract_document_with_ocr("bomb.docx", "", bomb, OcrConfig::default()).await.unwrap_err();
    assert!(err.contains("50 MB"), "{err}");

    // Too many archive entries fails cleanly.
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut zw = ZipWriter::new(&mut cursor);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        zw.start_file("word/document.xml", opts).unwrap();
        zw.write_all(b"<w:document/>").unwrap();
        for i in 0..(MAX_ZIP_ENTRIES + 5) {
            zw.start_file(format!("extra/{i}.txt"), opts).unwrap();
            zw.write_all(b"x").unwrap();
        }
        zw.finish().unwrap();
    }
    let err = extract_document_with_ocr("many.docx", "", cursor.into_inner(), OcrConfig::default()).await.unwrap_err();
    assert!(err.contains("troppi file"), "{err}");

    // Corrupted ZIP bytes.
    let err = extract_document_with_ocr("rotto.docx", "", b"PK\x03\x04not-a-valid-zip".to_vec(), OcrConfig::default()).await.unwrap_err();
    assert!(!err.is_empty());

    // Invalid XML inside DOCX.
    let bad_xml = make_zip(&[("word/document.xml", b"<w:document><w:body><w:p>")], CompressionMethod::Deflated);
    let err = extract_document_with_ocr("badxml.docx", "", bad_xml, OcrConfig::default()).await.unwrap_err();
    assert!(!err.is_empty());

    // Encrypted OOXML (OLE2 wrapper with .docx extension).
    let ole2 = vec![0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1, 0, 0, 0, 0];
    let err = extract_document_with_ocr("secret.docx", "", ole2.clone(), OcrConfig::default()).await.unwrap_err();
    assert!(err.contains("password") || err.contains("cifrato"), "{err}");

    // Legacy binary .doc / .ppt return clear errors.
    let err = extract_document_with_ocr("legacy.doc", "", ole2.clone(), OcrConfig::default()).await.unwrap_err();
    assert!(err.contains(".doc") && err.contains(".docx"), "{err}");
    let err = extract_document_with_ocr("legacy.ppt", "", ole2, OcrConfig::default()).await.unwrap_err();
    assert!(err.contains(".ppt") && err.contains(".pptx"), "{err}");
}

// ------------------------------------------------------------------ chat attachments & KB

#[tokio::test]
async fn chat_attachments_extract_office_and_epub_into_sidecar_and_prompt() {
    let (e, d, _w) = engine(vec![]).await;
    let backend = ScriptedBackend::new(vec![ScriptedBackend::text_turn("riassunto pronto")]);
    e.register_native_runtime("llama-embedded", Arc::new(backend.clone()));
    let s = e.create_session("operator", None).unwrap();

    let run = e
        .start_run_attach(
            &s.id,
            "Riassumi questi documenti".into(),
            None,
            None,
            vec![
                upload("contratto.docx", &fixture_docx()),
                upload("budget.xlsx", &fixture_xlsx()),
                upload("deck.pptx", &fixture_pptx()),
                upload("relazione.odt", &fixture_odt()),
                upload("manuale.epub", &fixture_epub()),
            ],
        )
        .await
        .unwrap();
    wait_finished(&e, &run).await;

    let atts = e.messages(&s.id).unwrap()[0].attachments.clone().unwrap();
    assert_eq!(atts.len(), 5);
    assert!(atts.iter().all(|a| a.kind == AttachmentKind::Document), "{atts:?}");

    let att_dir = d.path().join("attachments").join(&s.id);
    for a in &atts {
        let side = att_dir.join(format!("{}.extracted.txt", a.id));
        assert!(side.is_file(), "missing sidecar for {}", a.name);
        assert!(!std::fs::read_to_string(&side).unwrap().trim().is_empty());
    }

    let prompt = backend.requests.lock().unwrap()[0].messages.last().unwrap().text();
    assert!(prompt.contains("docxfixture99"), "{prompt}");
    assert!(prompt.contains("xlsxfixture77"), "{prompt}");
    assert!(prompt.contains("pptxfixture55"), "{prompt}");
    assert!(prompt.contains("odtfixture33"), "{prompt}");
    assert!(prompt.contains("epubfixture88"), "{prompt}");
}

#[tokio::test]
async fn kb_ingestion_and_search_cover_office_epub_and_walk_with() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::write(root.join("contratto.docx"), fixture_docx()).unwrap();
    std::fs::write(root.join("budget.xlsx"), fixture_xlsx()).unwrap();
    std::fs::write(root.join("deck.pptx"), fixture_pptx()).unwrap();
    std::fs::write(root.join("relazione.odt"), fixture_odt()).unwrap();
    std::fs::write(root.join("entrate.ods"), fixture_ods()).unwrap();
    std::fs::write(root.join("manuale.epub"), fixture_epub()).unwrap();
    std::fs::write(root.join("foto.png"), [0x89, b'P', b'N', b'G', 0, 0, 0, 0]).unwrap();

    // walk_with must include all new Office & EPUB extensions.
    let (files, skipped, total) = walk_with(root, 100);
    let walked_names: Vec<&str> = files.iter().map(|(_, n)| n.as_str()).collect();
    for expected in ["contratto.docx", "budget.xlsx", "deck.pptx", "relazione.odt", "entrate.ods", "manuale.epub"] {
        assert!(walked_names.contains(&expected), "missing {expected} in {walked_names:?}");
    }
    assert_eq!((skipped.len(), total), (1, 1));
    assert_eq!(skipped[0].name, "foto.png");
    assert!(skipped[0].reason.contains("Office") && skipped[0].reason.contains("EPUB"), "{:?}", skipped[0].reason);

    // Index the folder into KB and search every format.
    let (e, _d, _w) = engine(vec![]).await;
    let col = e.kb_create_collection(KbCollectionCreate { name: "Azienda".into(), description: None }).unwrap();
    let add = e.kb_add(&col.id, KbAddBody { files: None, path: Some(root.to_string_lossy().into_owned()) }, true).await.unwrap();
    e.kb_wait_idle().await;
    let job = e.kb_job(&add.job.id).unwrap();
    assert_eq!((job.state.as_str(), job.added, job.failed), ("done", 6, 0), "{job:?}");

    for (query, doc_name) in [
        ("docxfixture99", "contratto.docx"),
        ("xlsxfixture77", "budget.xlsx"),
        ("pptxfixture55", "deck.pptx"),
        ("odtfixture33", "relazione.odt"),
        ("odsfixture44", "entrate.ods"),
        ("epubfixture88", "manuale.epub"),
    ] {
        let res = e.kb_search_scoped(query, Some(&col.id), 5, &[], Embedder::Off).await.unwrap();
        assert!(!res.hits.is_empty(), "expected KB hit for {query}");
        assert_eq!(res.hits[0].document_name, doc_name, "wrong doc for {query}: {:?}", res.hits);
    }
}

// ------------------------------------------------------------------ OCR fallback

#[tokio::test]
async fn scanned_pdf_ocr_modes_native_hook_and_sandboxed_guardrail() {
    let (e, d, _w) = engine(vec![]).await;
    let backend = ScriptedBackend::new(vec![ScriptedBackend::text_turn("ok"), ScriptedBackend::text_turn("ok2")]);
    e.register_native_runtime("llama-embedded", Arc::new(backend.clone()));

    let ocr = Arc::new(FakeNativeOcr::new("Fattura scansionata numero 42 totale 120 euro"));
    e.register_native_ocr(ocr.clone());
    e.set_config("global", "kb.ocr.mode", serde_json::json!("auto")).unwrap();
    e.set_config("global", "kb.ocr.language", serde_json::json!("it")).unwrap();

    // 1. Chat attachment with scanned PDF uses NativeOcr and creates .extracted.txt.
    let s = e.create_session("operator", None).unwrap();
    let run = e.start_run_attach(&s.id, "Leggi la fattura".into(), None, None, vec![upload("fattura.pdf", &tiny_pdf(""))]).await.unwrap();
    wait_finished(&e, &run).await;
    let att = e.messages(&s.id).unwrap()[0].attachments.clone().unwrap().remove(0);
    assert_eq!(att.kind, AttachmentKind::Document);
    let side = d.path().join("attachments").join(&s.id).join(format!("{}.extracted.txt", att.id));
    assert!(std::fs::read_to_string(&side).unwrap().contains("Fattura scansionata numero 42"));
    assert_eq!(ocr.calls.load(Ordering::SeqCst), 1);
    assert_eq!(ocr.last_language.lock().unwrap().as_deref(), Some("it"));
    assert!(backend.requests.lock().unwrap()[0].messages.last().unwrap().text().contains("Fattura scansionata numero 42"));

    // 2. KB ingestion with kb.ocr.mode = "local" also uses NativeOcr and indexes the text.
    e.set_config("global", "kb.ocr.mode", serde_json::json!("local")).unwrap();
    let col = e.kb_create_collection(KbCollectionCreate { name: "Fatture".into(), description: None }).unwrap();
    let r = e.kb_add(&col.id, KbAddBody { files: Some(vec![upload("scan.pdf", &tiny_pdf(""))]), path: None }, true).await.unwrap();
    e.kb_wait_idle().await;
    let job = e.kb_job(&r.job.id).unwrap();
    assert_eq!((job.added, job.failed), (1, 0), "{job:?}");
    let found = e.kb_search_scoped("Fattura scansionata", Some(&col.id), 5, &[], Embedder::Off).await.unwrap();
    assert_eq!(found.hits.len(), 1);
    assert_eq!(ocr.calls.load(Ordering::SeqCst), 2);

    // 3. kb.ocr.mode = "off" skips OCR and returns an actionable error.
    e.set_config("global", "kb.ocr.mode", serde_json::json!("off")).unwrap();
    let col_off = e.kb_create_collection(KbCollectionCreate { name: "Off".into(), description: None }).unwrap();
    let r_off = e.kb_add(&col_off.id, KbAddBody { files: Some(vec![upload("scan.pdf", &tiny_pdf(""))]), path: None }, true).await.unwrap();
    e.kb_wait_idle().await;
    let job_off = e.kb_job(&r_off.job.id).unwrap();
    assert_eq!((job_off.added, job_off.failed), (0, 1), "{job_off:?}");
    assert_eq!(ocr.calls.load(Ordering::SeqCst), 2, "OCR must not be invoked when kb.ocr.mode = off");
    let doc_off = &e.kb_documents(&col_off.id).unwrap()[0];
    assert!(doc_off.error.as_deref().unwrap_or("").contains("kb.ocr.mode"), "{doc_off:?}");

    // 4. Sandboxed builds never spawn external OCR subprocesses: fail explicitly without NativeOcr,
    //    succeed when NativeOcr is registered.
    let err_sandboxed = extract_document_with_ocr(
        "scan.pdf",
        "application/pdf",
        tiny_pdf(""),
        OcrConfig { mode: OcrMode::Auto, language: None, sandboxed: true, native_ocr: None },
    )
    .await
    .unwrap_err();
    assert!(err_sandboxed.contains("sandboxed"), "{err_sandboxed}");

    let ok_sandboxed = extract_document_with_ocr(
        "scan.pdf",
        "application/pdf",
        tiny_pdf(""),
        OcrConfig { mode: OcrMode::Auto, language: Some("en".into()), sandboxed: true, native_ocr: Some(ocr.clone()) },
    )
    .await
    .unwrap();
    assert!(ok_sandboxed.contains("Fattura scansionata numero 42"), "{ok_sandboxed}");
}
