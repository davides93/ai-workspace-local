//! Shared pure-Rust document text extractor for Knowledge Base ingestion and chat attachments.
//!
//! Supports:
//! - PDFs (`pdf-extract` text layer, with optional local/native OCR fallback for scanned PDFs)
//! - Word (`.docx`), PowerPoint (`.pptx`), OpenDocument Text (`.odt`), and EPUB (`.epub`) via
//!   `zip` + `quick-xml`
//! - Spreadsheets (`.xlsx`, `.xls`, `.ods`) via `calamine`
//!
//! Every extraction runs on a blocking thread inside [`std::panic::catch_unwind`] with a 30-second
//! timeout ([`EXTRACT_TIMEOUT`]). ZIP-based formats enforce entry count, encryption, and cumulative
//! decompressed byte caps to prevent ZIP bombs.

use crate::attachments::extension;
use crate::Engine;
use aiw_core::Result;
use calamine::{Data, Ods, Reader, Xls, Xlsx};
use quick_xml::events::{BytesRef, Event};
use quick_xml::Reader as XmlReader;
use std::collections::HashMap;
use std::io::{Cursor, Read};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use zip::result::ZipError;
use zip::ZipArchive;

/// Maximum characters kept from any extracted document.
pub(crate) const MAX_EXTRACTED_CHARS: usize = 2_000_000;
/// Maximum time allowed for extracting a single document (same as `PDF_TIMEOUT`).
pub(crate) const EXTRACT_TIMEOUT: Duration = Duration::from_secs(30);
/// Maximum cumulative decompressed bytes allowed when reading a ZIP-based document (50 MB).
pub(crate) const MAX_ZIP_DECOMPRESSED_BYTES: u64 = 50 << 20;
/// Maximum number of entries allowed in a ZIP-based document archive.
pub(crate) const MAX_ZIP_ENTRIES: usize = 2_000;
/// Maximum pages rasterized by local `pdftoppm` + `tesseract` OCR fallback.
const MAX_OCR_PAGES: usize = 50;

/// ZIP local file header magic (`PK\x03\x04`).
const ZIP_MAGIC: &[u8] = b"PK\x03\x04";
/// OLE2 Compound File Binary Format magic (`.xls`, legacy `.doc`/`.ppt`, encrypted OOXML).
const OLE2_MAGIC: &[u8] = &[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];

/// Optical character recognition built into the operating system (e.g. Apple Vision on macOS/iOS,
/// `Windows.Media.Ocr` on Windows), registered by the app shell.
pub trait NativeOcr: Send + Sync + 'static {
    /// Extracts text from a scanned PDF (blocking).
    /// `language` is an optional language hint (e.g. `"it"`, `"en"`); `None` means auto-detect.
    fn ocr_pdf(&self, pdf: &[u8], language: Option<&str>) -> Result<String>;
}

/// OCR mode configured via `kb.ocr.mode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OcrMode {
    /// Try native OCR first, then local Tesseract on non-sandboxed builds.
    Auto,
    /// Use local OCR (native OCR or local Tesseract on non-sandboxed builds).
    Local,
    /// Never invoke OCR on scanned PDFs.
    Off,
}

impl OcrMode {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "local" => Self::Local,
            "off" => Self::Off,
            _ => Self::Auto,
        }
    }
}

/// Runtime configuration for optional PDF OCR fallback.
#[derive(Clone)]
pub struct OcrConfig {
    pub mode: OcrMode,
    pub language: Option<String>,
    pub sandboxed: bool,
    pub native_ocr: Option<Arc<dyn NativeOcr>>,
}

impl Default for OcrConfig {
    fn default() -> Self {
        Self { mode: OcrMode::Auto, language: None, sandboxed: false, native_ocr: None }
    }
}

/// Document formats recognized by [`detect_document`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DocFormat {
    Pdf,
    Docx,
    Xlsx,
    Xls,
    Pptx,
    Odt,
    Ods,
    Epub,
    EncryptedOffice,
    LegacyDoc,
    LegacyPpt,
}

impl DocFormat {
    pub(crate) fn mime(self) -> &'static str {
        match self {
            Self::Pdf => "application/pdf",
            Self::Docx => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
            Self::Xlsx => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            Self::Xls => "application/vnd.ms-excel",
            Self::Pptx => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
            Self::Odt => "application/vnd.oasis.opendocument.text",
            Self::Ods => "application/vnd.oasis.opendocument.spreadsheet",
            Self::Epub => "application/epub+zip",
            Self::EncryptedOffice => "application/octet-stream",
            Self::LegacyDoc => "application/msword",
            Self::LegacyPpt => "application/vnd.ms-powerpoint",
        }
    }

    pub(crate) fn is_extractable(self) -> bool {
        !matches!(self, Self::EncryptedOffice | Self::LegacyDoc | Self::LegacyPpt)
    }
}

/// Detects a supported document format from magic bytes and internal archive markers.
/// Plain `.zip` archives without Office/EPUB markers return `None`.
pub(crate) fn detect_document(name: &str, bytes: &[u8]) -> Option<(DocFormat, &'static str)> {
    let ext = extension(name);
    if bytes.starts_with(b"%PDF") {
        return Some((DocFormat::Pdf, DocFormat::Pdf.mime()));
    }
    if bytes.starts_with(OLE2_MAGIC) {
        let fmt = match ext.as_str() {
            "xls" => DocFormat::Xls,
            "doc" => DocFormat::LegacyDoc,
            "ppt" => DocFormat::LegacyPpt,
            // Password-protected OOXML (.docx/.xlsx/.pptx) is wrapped in an OLE2 container.
            "docx" | "xlsx" | "pptx" => DocFormat::EncryptedOffice,
            _ => return None,
        };
        return Some((fmt, fmt.mime()));
    }
    if bytes.starts_with(ZIP_MAGIC) {
        if let Some(fmt) = sniff_zip_format(&ext, bytes) {
            return Some((fmt, fmt.mime()));
        }
    }
    None
}

/// Inspects a ZIP archive's entry names and optional `mimetype` entry to identify Office/EPUB
/// formats. Never decompresses large entries and respects [`MAX_ZIP_ENTRIES`].
fn sniff_zip_format(ext: &str, bytes: &[u8]) -> Option<DocFormat> {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).ok()?;
    if archive.len() > MAX_ZIP_ENTRIES {
        // Still classify known document extensions so extraction returns a clear cap error.
        return match ext {
            "docx" => Some(DocFormat::Docx),
            "xlsx" => Some(DocFormat::Xlsx),
            "pptx" => Some(DocFormat::Pptx),
            "odt" => Some(DocFormat::Odt),
            "ods" => Some(DocFormat::Ods),
            "epub" => Some(DocFormat::Epub),
            _ => None,
        };
    }

    let mut has_word = false;
    let mut has_xl = false;
    let mut has_ppt = false;
    let mut has_container = false;
    let mut has_content_xml = false;
    let mut has_mimetype = false;

    for i in 0..archive.len() {
        let Ok(entry) = archive.by_index_raw(i) else { continue };
        match entry.name() {
            "word/document.xml" => has_word = true,
            "xl/workbook.xml" => has_xl = true,
            "ppt/presentation.xml" => has_ppt = true,
            "META-INF/container.xml" => has_container = true,
            "content.xml" => has_content_xml = true,
            "mimetype" => has_mimetype = true,
            _ => {}
        }
    }

    if has_mimetype {
        if let Ok(f) = archive.by_name("mimetype") {
            let mut buf = Vec::new();
            if f.take(128).read_to_end(&mut buf).is_ok() {
                if let Ok(mt) = std::str::from_utf8(&buf) {
                    match mt.trim() {
                        "application/epub+zip" => return Some(DocFormat::Epub),
                        "application/vnd.oasis.opendocument.text" => return Some(DocFormat::Odt),
                        "application/vnd.oasis.opendocument.spreadsheet" => return Some(DocFormat::Ods),
                        _ => {}
                    }
                }
            }
        }
    }

    if has_word {
        return Some(DocFormat::Docx);
    }
    if has_xl {
        return Some(DocFormat::Xlsx);
    }
    if has_ppt {
        return Some(DocFormat::Pptx);
    }
    if has_container {
        return Some(DocFormat::Epub);
    }
    if has_content_xml {
        return match ext {
            "odt" => Some(DocFormat::Odt),
            "ods" => Some(DocFormat::Ods),
            _ => None,
        };
    }
    None
}

// ------------------------------------------------------------------ Engine integration

impl Engine {
    /// Registers an OS-native OCR backend (Apple Vision, Windows.Media.Ocr, etc.).
    pub fn register_native_ocr(&self, ocr: Arc<dyn NativeOcr>) {
        *self.0.native_ocr.write().unwrap() = Some(ocr);
    }

    /// Reads the current OCR configuration (`kb.ocr.mode`, `kb.ocr.language`, sandboxed flag, and
    /// registered native OCR provider).
    pub(crate) fn ocr_config(&self) -> OcrConfig {
        let cfg = self.0.config.effective();
        let mode = cfg.get("kb.ocr.mode").and_then(|v| v.as_str()).map(OcrMode::parse).unwrap_or(OcrMode::Auto);
        let language = cfg
            .get("kb.ocr.language")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("auto"))
            .map(String::from);
        OcrConfig { mode, language, sandboxed: self.0.runtimes.sandboxed(), native_ocr: self.0.native_ocr.read().unwrap().clone() }
    }

    /// Extracts readable text from a document (PDF, Office, or EPUB) using the engine's current
    /// OCR configuration.
    pub(crate) async fn extract_document(&self, name: &str, mime: &str, bytes: Vec<u8>) -> std::result::Result<String, String> {
        let ocr = self.ocr_config();
        extract_document_with_ocr(name, mime, bytes, ocr).await
    }
}

/// Extracts readable text from `bytes` according to its detected format (or MIME/extension
/// fallback), enforcing [`EXTRACT_TIMEOUT`], [`MAX_EXTRACTED_CHARS`], ZIP-bomb caps, and panic
/// isolation.
pub(crate) async fn extract_document_with_ocr(
    name: &str,
    mime: &str,
    bytes: Vec<u8>,
    ocr: OcrConfig,
) -> std::result::Result<String, String> {
    let format = detect_document(name, &bytes).map(|(f, _)| f).or_else(|| format_from_hint(name, mime));
    let Some(format) = format else {
        return Err("formato del documento non supportato o archivio danneggiato".into());
    };
    match format {
        DocFormat::LegacyDoc | DocFormat::LegacyPpt => {
            return Err("i formati binari legacy (.doc, .ppt) non sono supportati: converti il file in .docx o .pptx".into());
        }
        DocFormat::EncryptedOffice => {
            return Err("il documento è protetto da password o cifrato e non può essere letto".into());
        }
        DocFormat::Pdf => return extract_pdf_with_ocr(bytes, ocr).await,
        _ => {}
    }

    let job = tokio::task::spawn_blocking(move || {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| extract_office_or_epub_sync(format, &bytes)))
    });
    let raw = match tokio::time::timeout(EXTRACT_TIMEOUT, job).await {
        Ok(Ok(Ok(Ok(text)))) => text,
        Ok(Ok(Ok(Err(msg)))) => return Err(msg),
        Ok(Ok(Err(_panic))) => return Err("estrazione interrotta per un errore interno nel parser del documento".into()),
        Ok(Err(_join)) => return Err("estrazione del documento interrotta".into()),
        Err(_elapsed) => return Err("estrazione del documento interrotta per timeout (30 s)".into()),
    };

    finalize_text(&raw).ok_or_else(|| "il documento non contiene testo leggibile".into())
}

fn format_from_hint(name: &str, mime: &str) -> Option<DocFormat> {
    match mime.trim().to_ascii_lowercase().as_str() {
        "application/pdf" => return Some(DocFormat::Pdf),
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document" => return Some(DocFormat::Docx),
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" => return Some(DocFormat::Xlsx),
        "application/vnd.ms-excel" => return Some(DocFormat::Xls),
        "application/vnd.openxmlformats-officedocument.presentationml.presentation" => return Some(DocFormat::Pptx),
        "application/vnd.oasis.opendocument.text" => return Some(DocFormat::Odt),
        "application/vnd.oasis.opendocument.spreadsheet" => return Some(DocFormat::Ods),
        "application/epub+zip" => return Some(DocFormat::Epub),
        "application/msword" => return Some(DocFormat::LegacyDoc),
        "application/vnd.ms-powerpoint" => return Some(DocFormat::LegacyPpt),
        _ => {}
    }
    match extension(name).as_str() {
        "pdf" => Some(DocFormat::Pdf),
        "docx" => Some(DocFormat::Docx),
        "xlsx" => Some(DocFormat::Xlsx),
        "xls" => Some(DocFormat::Xls),
        "pptx" => Some(DocFormat::Pptx),
        "odt" => Some(DocFormat::Odt),
        "ods" => Some(DocFormat::Ods),
        "epub" => Some(DocFormat::Epub),
        "doc" => Some(DocFormat::LegacyDoc),
        "ppt" => Some(DocFormat::LegacyPpt),
        _ => None,
    }
}

fn extract_office_or_epub_sync(format: DocFormat, bytes: &[u8]) -> std::result::Result<String, String> {
    match format {
        DocFormat::Docx => extract_docx(bytes),
        DocFormat::Pptx => extract_pptx(bytes),
        DocFormat::Odt => extract_odt(bytes),
        DocFormat::Epub => extract_epub(bytes),
        DocFormat::Xlsx => {
            preflight_zip_archive(bytes)?;
            extract_xlsx(bytes)
        }
        DocFormat::Ods => {
            preflight_zip_archive(bytes)?;
            extract_ods(bytes)
        }
        DocFormat::Xls => extract_xls(bytes),
        DocFormat::LegacyDoc | DocFormat::LegacyPpt => {
            Err("i formati binari legacy (.doc, .ppt) non sono supportati: converti il file in .docx o .pptx".into())
        }
        DocFormat::EncryptedOffice => Err("il documento è protetto da password o cifrato e non può essere letto".into()),
        DocFormat::Pdf => Err("formato PDF non gestito dal parser Office".into()),
    }
}

// ------------------------------------------------------------------ PDF + OCR fallback

/// Extracts text from a PDF using `pdf-extract` first; if no alphanumeric text is found, falls
/// back to OCR according to `ocr`.
async fn extract_pdf_with_ocr(bytes: Vec<u8>, ocr: OcrConfig) -> std::result::Result<String, String> {
    let pdf_bytes = bytes.clone();
    let job = tokio::task::spawn_blocking(move || {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| pdf_extract::extract_text_from_mem(&pdf_bytes)))
    });
    let pdf_outcome = match tokio::time::timeout(EXTRACT_TIMEOUT, job).await {
        Ok(Ok(Ok(Ok(t)))) => Ok(t),
        Ok(Ok(Ok(Err(_)))) => Err("damaged"),
        Ok(Ok(Err(_))) => Err("panic"),
        Ok(Err(_)) => Err("join"),
        Err(_) => return Err("estrazione del PDF interrotta per timeout (30 s)".into()),
    };

    if let Ok(ref raw) = pdf_outcome {
        if let Some(text) = finalize_text(raw) {
            return Ok(text);
        }
    }

    // If pdf-extract failed because the file is completely invalid/corrupted (not a valid PDF
    // structure), don't waste time running OCR on garbage bytes.
    if pdf_outcome.is_err() {
        return Err("il PDF non è leggibile o è danneggiato".into());
    }

    // Valid PDF with no embedded text layer (likely a scan).
    if ocr.mode == OcrMode::Off {
        return Err(
            "il PDF non contiene testo selezionabile (probabile scansione) e l'OCR è disattivato: imposta kb.ocr.mode su «auto» o «local» per abilitarlo"
                .into(),
        );
    }

    // 1. Platform native OCR hook (works on both sandboxed and non-sandboxed builds).
    if let Some(provider) = ocr.native_ocr {
        let lang = ocr.language.clone();
        let pdf_for_native = bytes.clone();
        let native_job = tokio::task::spawn_blocking(move || {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| provider.ocr_pdf(&pdf_for_native, lang.as_deref())))
        });
        match tokio::time::timeout(EXTRACT_TIMEOUT, native_job).await {
            Ok(Ok(Ok(Ok(raw)))) => {
                if let Some(text) = finalize_text(&raw) {
                    return Ok(text);
                }
            }
            Ok(Ok(Ok(Err(e)))) => {
                tracing::warn!("native OCR failed: {e}");
            }
            Ok(Ok(Err(_))) => {
                tracing::warn!("native OCR panicked");
            }
            Ok(Err(_)) | Err(_) => {
                return Err("riconoscimento OCR del PDF interrotto per timeout (30 s)".into());
            }
        }
        // In sandboxed builds or if native OCR produced nothing, do not silently pretend it worked.
        if ocr.sandboxed {
            return Err("il PDF non contiene testo leggibile neanche con l'OCR nativo".into());
        }
    }

    // 2. Sandboxed builds must never launch external OCR subprocesses.
    if ocr.sandboxed {
        return Err(
            "il PDF non contiene testo selezionabile (probabile scansione): in questa build sandboxed serve un provider OCR nativo registrato"
                .into(),
        );
    }

    // 3. Non-sandboxed local OCR via `pdftoppm` + `tesseract`.
    let lang = ocr.language;
    let local_job = tokio::task::spawn_blocking(move || {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| ocr_pdf_with_tesseract(&bytes, lang.as_deref())))
    });
    match tokio::time::timeout(EXTRACT_TIMEOUT, local_job).await {
        Ok(Ok(Ok(Ok(raw)))) => finalize_text(&raw).ok_or_else(|| "l'OCR locale non ha rilevato testo leggibile nel PDF".into()),
        Ok(Ok(Ok(Err(msg)))) => Err(msg),
        Ok(Ok(Err(_))) => Err("errore interno durante l'OCR locale del PDF".into()),
        Ok(Err(_)) => Err("OCR locale del PDF interrotto".into()),
        Err(_) => Err("OCR locale del PDF interrotto per timeout (30 s)".into()),
    }
}

fn ocr_pdf_with_tesseract(pdf: &[u8], language: Option<&str>) -> std::result::Result<String, String> {
    let tesseract = which::which("tesseract").ok();
    let pdftoppm = which::which("pdftoppm").ok();
    let (Some(tesseract), Some(pdftoppm)) = (tesseract, pdftoppm) else {
        return Err(
            "il PDF non contiene testo selezionabile (probabile scansione) e nessun motore OCR locale è disponibile: installa Tesseract e Poppler (pdftoppm) oppure abilita l'OCR nativo"
                .into(),
        );
    };

    let dir = tempfile::tempdir().map_err(|e| format!("impossibile creare la cartella temporanea per l'OCR: {e}"))?;
    let pdf_path = dir.path().join("input.pdf");
    std::fs::write(&pdf_path, pdf).map_err(|e| format!("impossibile scrivere il PDF temporaneo per l'OCR: {e}"))?;
    let prefix = dir.path().join("page");

    let render = std::process::Command::new(&pdftoppm)
        .args(["-png", "-r", "150", "-f", "1", "-l", &MAX_OCR_PAGES.to_string()])
        .arg(&pdf_path)
        .arg(&prefix)
        .output()
        .map_err(|e| format!("impossibile eseguire pdftoppm per l'OCR: {e}"))?;
    if !render.status.success() {
        return Err("pdftoppm non è riuscito a convertire le pagine del PDF per l'OCR".into());
    }

    let mut pages: Vec<PathBuf> = std::fs::read_dir(dir.path())
        .map_err(|e| format!("impossibile leggere le pagine renderizzate per l'OCR: {e}"))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("png"))
        .collect();
    pages.sort();
    if pages.is_empty() {
        return Err("nessuna pagina rasterizzata dal PDF per l'OCR".into());
    }

    let tess_lang = language.and_then(map_tesseract_language);
    let mut out = String::new();
    let mut chars = 0usize;
    for page in pages {
        let mut cmd = std::process::Command::new(&tesseract);
        cmd.arg(&page).arg("stdout");
        if let Some(ref l) = tess_lang {
            cmd.arg("-l").arg(l);
        }
        let res = cmd.output().map_err(|e| format!("impossibile eseguire tesseract: {e}"))?;
        if res.status.success() {
            let chunk = String::from_utf8_lossy(&res.stdout);
            if !out.is_empty() && !chunk.trim().is_empty() {
                out.push_str("\n\n");
            }
            out.push_str(&chunk);
            chars += chunk.chars().count();
            if chars >= MAX_EXTRACTED_CHARS {
                break;
            }
        }
    }
    Ok(out)
}

/// Maps common ISO 639-1 codes to Tesseract 3-letter codes while allowing explicit Tesseract
/// language expressions like `ita+eng`. Rejects unexpected characters.
fn map_tesseract_language(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
        return None;
    }
    if !trimmed.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '_' | '-')) {
        return None;
    }
    let mapped = match trimmed.to_ascii_lowercase().as_str() {
        "it" => "ita",
        "en" => "eng",
        "fr" => "fra",
        "de" => "deu",
        "es" => "spa",
        "pt" => "por",
        "nl" => "nld",
        "pl" => "pol",
        "ru" => "rus",
        "ja" => "jpn",
        "zh" => "chi_sim",
        _ => return Some(trimmed.to_string()),
    };
    Some(mapped.to_string())
}

// ------------------------------------------------------------------ Safe ZIP reader

struct SafeZip<'a> {
    archive: ZipArchive<Cursor<&'a [u8]>>,
    total_read: u64,
}

impl<'a> SafeZip<'a> {
    fn open(bytes: &'a [u8]) -> std::result::Result<Self, String> {
        let archive = ZipArchive::new(Cursor::new(bytes)).map_err(map_zip_err)?;
        if archive.len() > MAX_ZIP_ENTRIES {
            return Err(format!("l'archivio contiene troppi file ({} > limite {MAX_ZIP_ENTRIES})", archive.len()));
        }
        Ok(Self { archive, total_read: 0 })
    }

    fn entry_names(&self) -> Vec<String> {
        (0..self.archive.len()).filter_map(|i| self.archive.name_for_index(i).map(String::from)).collect()
    }

    fn read_entry(&mut self, name: &str) -> std::result::Result<Vec<u8>, String> {
        let remaining = MAX_ZIP_DECOMPRESSED_BYTES.saturating_sub(self.total_read);
        let file = match self.archive.by_name(name) {
            Ok(f) => f,
            Err(ZipError::UnsupportedArchive(msg)) if msg.to_ascii_lowercase().contains("password") => {
                return Err("il documento è protetto da password o cifrato e non può essere letto".into());
            }
            Err(e) => return Err(map_zip_err(e)),
        };
        if file.encrypted() {
            return Err("il documento è protetto da password o cifrato e non può essere letto".into());
        }
        let mut buf = Vec::new();
        file.take(remaining + 1).read_to_end(&mut buf).map_err(|e| format!("archivio ZIP danneggiato o illeggibile ({name}): {e}"))?;
        if buf.len() as u64 > remaining {
            return Err(format!("l'archivio supera il limite di dimensione decompressa ({} MB)", MAX_ZIP_DECOMPRESSED_BYTES >> 20));
        }
        self.total_read += buf.len() as u64;
        Ok(buf)
    }
}

fn map_zip_err(e: ZipError) -> String {
    match e {
        ZipError::UnsupportedArchive(msg) if msg.to_ascii_lowercase().contains("password") => {
            "il documento è protetto da password o cifrato e non può essere letto".into()
        }
        ZipError::InvalidArchive(_) | ZipError::InvalidPassword => "archivio danneggiato o non valido".into(),
        ZipError::FileNotFound => "contenuto atteso mancante nell'archivio".into(),
        other => format!("impossibile aprire l'archivio: {other}"),
    }
}

/// Pre-flight check for ZIP-based spreadsheets (`.xlsx`, `.ods`) before handing bytes to
/// `calamine`: enforces entry count, encryption check, and cumulative decompressed byte cap.
fn preflight_zip_archive(bytes: &[u8]) -> std::result::Result<(), String> {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(map_zip_err)?;
    if archive.len() > MAX_ZIP_ENTRIES {
        return Err(format!("l'archivio contiene troppi file ({} > limite {MAX_ZIP_ENTRIES})", archive.len()));
    }
    let mut total = 0u64;
    let mut scratch = [0u8; 8192];
    for i in 0..archive.len() {
        let mut file = match archive.by_index(i) {
            Ok(f) => f,
            Err(ZipError::UnsupportedArchive(msg)) if msg.to_ascii_lowercase().contains("password") => {
                return Err("il documento è protetto da password o cifrato e non può essere letto".into());
            }
            Err(e) => return Err(map_zip_err(e)),
        };
        if file.encrypted() {
            return Err("il documento è protetto da password o cifrato e non può essere letto".into());
        }
        loop {
            let n = file.read(&mut scratch).map_err(|e| format!("archivio ZIP danneggiato: {e}"))?;
            if n == 0 {
                break;
            }
            total += n as u64;
            if total > MAX_ZIP_DECOMPRESSED_BYTES {
                return Err(format!("l'archivio supera il limite di dimensione decompressa ({} MB)", MAX_ZIP_DECOMPRESSED_BYTES >> 20));
            }
        }
    }
    Ok(())
}

// ------------------------------------------------------------------ DOCX

fn extract_docx(bytes: &[u8]) -> std::result::Result<String, String> {
    let mut zip = SafeZip::open(bytes)?;
    let xml = zip.read_entry("word/document.xml")?;
    parse_docx_xml(&xml)
}

fn parse_docx_xml(xml: &[u8]) -> std::result::Result<String, String> {
    let mut reader = XmlReader::from_reader(xml);
    reader.config_mut().trim_text(false);
    let mut buf = Vec::new();
    let mut out = String::new();

    let mut in_text = false;
    let mut in_table_row = false;
    let mut para_buf = String::new();
    let mut heading_level: Option<usize> = None;
    let mut row_cells: Vec<String> = Vec::new();
    let mut cell_paras: Vec<String> = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) => match local_name(e.name().as_ref()) {
                b"tr" => {
                    in_table_row = true;
                    row_cells.clear();
                }
                b"tc" => {
                    cell_paras.clear();
                }
                b"p" => {
                    para_buf.clear();
                    heading_level = None;
                }
                b"pStyle" => {
                    if let Some(val) = attr_value(e, b"val") {
                        heading_level = docx_heading_level(&val);
                    }
                }
                b"t" => in_text = true,
                b"tab" => para_buf.push('\t'),
                b"br" | b"cr" => para_buf.push('\n'),
                _ => {}
            },
            Ok(Event::Empty(ref e)) => match local_name(e.name().as_ref()) {
                b"pStyle" => {
                    if let Some(val) = attr_value(e, b"val") {
                        heading_level = docx_heading_level(&val);
                    }
                }
                b"tab" => para_buf.push('\t'),
                b"br" | b"cr" => para_buf.push('\n'),
                _ => {}
            },
            Ok(Event::Text(ref e)) if in_text => {
                if let Ok(t) = e.xml10_content() {
                    para_buf.push_str(&t);
                }
            }
            Ok(Event::GeneralRef(ref e)) if in_text => {
                if let Some(s) = decode_general_ref(e) {
                    para_buf.push_str(&s);
                }
            }
            Ok(Event::End(ref e)) => match local_name(e.name().as_ref()) {
                b"t" => in_text = false,
                b"p" => {
                    let trimmed = para_buf.trim();
                    if !trimmed.is_empty() {
                        if in_table_row {
                            cell_paras.push(trimmed.to_string());
                        } else {
                            if !out.is_empty() {
                                out.push_str("\n\n");
                            }
                            if let Some(lvl) = heading_level {
                                for _ in 0..lvl {
                                    out.push('#');
                                }
                                out.push(' ');
                            }
                            out.push_str(trimmed);
                        }
                    }
                    para_buf.clear();
                    heading_level = None;
                }
                b"tc" => {
                    if in_table_row {
                        row_cells.push(cell_paras.join(" "));
                        cell_paras.clear();
                    }
                }
                b"tr" if in_table_row => {
                    while row_cells.last().is_some_and(|c| c.is_empty()) {
                        row_cells.pop();
                    }
                    if !row_cells.is_empty() {
                        if !out.is_empty() {
                            out.push('\n');
                        }
                        out.push_str(&row_cells.join("\t"));
                    }
                    row_cells.clear();
                    in_table_row = false;
                }
                _ => {}
            },
            Ok(Event::Eof) => break,
            Err(e) => return Err(format!("XML DOCX non valido: {e}")),
            _ => {}
        }
        buf.clear();
    }
    Ok(out)
}

fn docx_heading_level(style: &str) -> Option<usize> {
    let s = style.trim().to_ascii_lowercase();
    if s == "title" || s == "titolo" {
        return Some(1);
    }
    if let Some(rest) = s.strip_prefix("heading").or_else(|| s.strip_prefix("titolo")) {
        if let Ok(n) = rest.trim().parse::<usize>() {
            if (1..=6).contains(&n) {
                return Some(n);
            }
        }
    }
    None
}

// ------------------------------------------------------------------ PPTX

fn extract_pptx(bytes: &[u8]) -> std::result::Result<String, String> {
    let mut zip = SafeZip::open(bytes)?;
    let names = zip.entry_names();

    let mut slides: Vec<(usize, String)> = names
        .iter()
        .filter_map(|name| {
            let rest = name.strip_prefix("ppt/slides/slide")?.strip_suffix(".xml")?;
            let num: usize = rest.parse().ok()?;
            Some((num, name.clone()))
        })
        .collect();
    slides.sort_by_key(|(num, _)| *num);

    if slides.is_empty() {
        return Err("la presentazione PPTX non contiene slide".into());
    }

    let mut out = String::new();
    for (num, slide_path) in slides {
        let slide_xml = zip.read_entry(&slide_path)?;
        let slide_text = parse_drawingml_text(&slide_xml)?;

        // Try slide relationship for notesSlide first, then fallback to conventional path.
        let rels_path = format!("ppt/slides/_rels/slide{num}.xml.rels");
        let notes_path = if names.iter().any(|n| n == &rels_path) {
            zip.read_entry(&rels_path).ok().and_then(|rels| find_notes_target(&rels))
        } else {
            None
        }
        .unwrap_or_else(|| format!("ppt/notesSlides/notesSlide{num}.xml"));

        let notes_text = if names.iter().any(|n| n == &notes_path) {
            zip.read_entry(&notes_path).ok().and_then(|xml| parse_drawingml_text(&xml).ok()).unwrap_or_default()
        } else {
            String::new()
        };

        if slide_text.is_empty() && notes_text.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        out.push_str(&format!("## Slide {num}"));
        if !slide_text.is_empty() {
            out.push('\n');
            out.push_str(&slide_text);
        }
        if !notes_text.is_empty() {
            out.push_str("\n\n### Notes\n");
            out.push_str(&notes_text);
        }
    }
    Ok(out)
}

fn find_notes_target(rels_xml: &[u8]) -> Option<String> {
    let mut reader = XmlReader::from_reader(rels_xml);
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) | Ok(Event::Empty(ref e)) if local_name(e.name().as_ref()) == b"Relationship" => {
                let ty = attr_value(e, b"Type").unwrap_or_default();
                if ty.ends_with("/notesSlide") {
                    if let Some(target) = attr_value(e, b"Target") {
                        return Some(resolve_zip_path("ppt/slides", &target));
                    }
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    None
}

fn parse_drawingml_text(xml: &[u8]) -> std::result::Result<String, String> {
    let mut reader = XmlReader::from_reader(xml);
    reader.config_mut().trim_text(false);
    let mut buf = Vec::new();
    let mut out = String::new();
    let mut para = String::new();
    let mut in_t = false;

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) => match local_name(e.name().as_ref()) {
                b"p" => para.clear(),
                b"t" => in_t = true,
                b"br" => para.push('\n'),
                _ => {}
            },
            Ok(Event::Empty(ref e)) => {
                if local_name(e.name().as_ref()) == b"br" {
                    para.push('\n');
                }
            }
            Ok(Event::Text(ref e)) if in_t => {
                if let Ok(t) = e.xml10_content() {
                    para.push_str(&t);
                }
            }
            Ok(Event::GeneralRef(ref e)) if in_t => {
                if let Some(s) = decode_general_ref(e) {
                    para.push_str(&s);
                }
            }
            Ok(Event::End(ref e)) => match local_name(e.name().as_ref()) {
                b"t" => in_t = false,
                b"p" => {
                    let trimmed = para.trim();
                    if !trimmed.is_empty() {
                        if !out.is_empty() {
                            out.push('\n');
                        }
                        out.push_str(trimmed);
                    }
                    para.clear();
                }
                _ => {}
            },
            Ok(Event::Eof) => break,
            Err(e) => return Err(format!("XML PPTX non valido: {e}")),
            _ => {}
        }
        buf.clear();
    }
    Ok(out)
}

// ------------------------------------------------------------------ ODT

fn extract_odt(bytes: &[u8]) -> std::result::Result<String, String> {
    let mut zip = SafeZip::open(bytes)?;
    let xml = zip.read_entry("content.xml")?;
    parse_odt_xml(&xml)
}

fn parse_odt_xml(xml: &[u8]) -> std::result::Result<String, String> {
    let mut reader = XmlReader::from_reader(xml);
    reader.config_mut().trim_text(false);
    let mut buf = Vec::new();
    let mut out = String::new();

    let mut in_block = false;
    let mut heading_level: Option<usize> = None;
    let mut block_buf = String::new();
    let mut in_table_row = false;
    let mut row_cells: Vec<String> = Vec::new();
    let mut cell_parts: Vec<String> = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) => match local_name(e.name().as_ref()) {
                b"table-row" => {
                    in_table_row = true;
                    row_cells.clear();
                }
                b"table-cell" => cell_parts.clear(),
                b"h" => {
                    in_block = true;
                    block_buf.clear();
                    let lvl = attr_value(e, b"outline-level").and_then(|v| v.parse::<usize>().ok()).unwrap_or(1).clamp(1, 6);
                    heading_level = Some(lvl);
                }
                b"p" => {
                    in_block = true;
                    block_buf.clear();
                    heading_level = None;
                }
                b"tab" if in_block => block_buf.push('\t'),
                b"line-break" if in_block => block_buf.push('\n'),
                b"s" if in_block => {
                    let count = attr_value(e, b"c").and_then(|v| v.parse::<usize>().ok()).unwrap_or(1).min(64);
                    for _ in 0..count {
                        block_buf.push(' ');
                    }
                }
                _ => {}
            },
            Ok(Event::Empty(ref e)) if in_block => match local_name(e.name().as_ref()) {
                b"tab" => block_buf.push('\t'),
                b"line-break" => block_buf.push('\n'),
                b"s" => {
                    let count = attr_value(e, b"c").and_then(|v| v.parse::<usize>().ok()).unwrap_or(1).min(64);
                    for _ in 0..count {
                        block_buf.push(' ');
                    }
                }
                _ => {}
            },
            Ok(Event::Text(ref e)) if in_block => {
                if let Ok(t) = e.xml10_content() {
                    block_buf.push_str(&t);
                }
            }
            Ok(Event::GeneralRef(ref e)) if in_block => {
                if let Some(s) = decode_general_ref(e) {
                    block_buf.push_str(&s);
                }
            }
            Ok(Event::End(ref e)) => match local_name(e.name().as_ref()) {
                b"h" | b"p" => {
                    let trimmed = block_buf.trim();
                    if !trimmed.is_empty() {
                        if in_table_row {
                            cell_parts.push(trimmed.to_string());
                        } else {
                            if !out.is_empty() {
                                out.push_str("\n\n");
                            }
                            if let Some(lvl) = heading_level {
                                for _ in 0..lvl {
                                    out.push('#');
                                }
                                out.push(' ');
                            }
                            out.push_str(trimmed);
                        }
                    }
                    in_block = false;
                    heading_level = None;
                    block_buf.clear();
                }
                b"table-cell" => {
                    if in_table_row {
                        row_cells.push(cell_parts.join(" "));
                        cell_parts.clear();
                    }
                }
                b"table-row" if in_table_row => {
                    while row_cells.last().is_some_and(|c| c.is_empty()) {
                        row_cells.pop();
                    }
                    if !row_cells.is_empty() {
                        if !out.is_empty() {
                            out.push('\n');
                        }
                        out.push_str(&row_cells.join("\t"));
                    }
                    row_cells.clear();
                    in_table_row = false;
                }
                _ => {}
            },
            Ok(Event::Eof) => break,
            Err(e) => return Err(format!("XML ODT non valido: {e}")),
            _ => {}
        }
        buf.clear();
    }
    Ok(out)
}

// ------------------------------------------------------------------ EPUB

fn extract_epub(bytes: &[u8]) -> std::result::Result<String, String> {
    let mut zip = SafeZip::open(bytes)?;
    let container_xml = zip.read_entry("META-INF/container.xml")?;
    let opf_path = parse_epub_container(&container_xml).ok_or_else(|| "file OPF mancante nell'EPUB".to_string())?;
    let opf_xml = zip.read_entry(&opf_path)?;
    let (title, spine_paths) = parse_epub_opf(&opf_path, &opf_xml)?;

    let mut out = String::new();
    if let Some(title) = title.filter(|t| !t.trim().is_empty()) {
        out.push_str("# ");
        out.push_str(title.trim());
    }

    for chapter_path in spine_paths {
        let Ok(xhtml) = zip.read_entry(&chapter_path) else { continue };
        let chapter_text = parse_xhtml_text(&xhtml);
        if !chapter_text.is_empty() {
            if !out.is_empty() {
                out.push_str("\n\n");
            }
            out.push_str(&chapter_text);
        }
    }
    Ok(out)
}

fn parse_epub_container(xml: &[u8]) -> Option<String> {
    let mut reader = XmlReader::from_reader(xml);
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) | Ok(Event::Empty(ref e)) if local_name(e.name().as_ref()) == b"rootfile" => {
                if let Some(p) = attr_value(e, b"full-path") {
                    return Some(p);
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    None
}

fn parse_epub_opf(opf_path: &str, xml: &[u8]) -> std::result::Result<(Option<String>, Vec<String>), String> {
    let mut reader = XmlReader::from_reader(xml);
    let mut buf = Vec::new();
    let mut title: Option<String> = None;
    let mut in_title = false;
    let mut manifest: HashMap<String, String> = HashMap::new();
    let mut spine_ids: Vec<String> = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) => match local_name(e.name().as_ref()) {
                b"title" if title.is_none() => in_title = true,
                b"item" => {
                    if let (Some(id), Some(href)) = (attr_value(e, b"id"), attr_value(e, b"href")) {
                        manifest.insert(id, href);
                    }
                }
                b"itemref" => {
                    if let Some(idref) = attr_value(e, b"idref") {
                        spine_ids.push(idref);
                    }
                }
                _ => {}
            },
            Ok(Event::Empty(ref e)) => match local_name(e.name().as_ref()) {
                b"item" => {
                    if let (Some(id), Some(href)) = (attr_value(e, b"id"), attr_value(e, b"href")) {
                        manifest.insert(id, href);
                    }
                }
                b"itemref" => {
                    if let Some(idref) = attr_value(e, b"idref") {
                        spine_ids.push(idref);
                    }
                }
                _ => {}
            },
            Ok(Event::Text(ref e)) if in_title => {
                if let Ok(t) = e.xml10_content() {
                    let s = t.trim();
                    if !s.is_empty() {
                        title = Some(s.to_string());
                    }
                }
            }
            Ok(Event::End(ref e)) => {
                if local_name(e.name().as_ref()) == b"title" {
                    in_title = false;
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(format!("OPF EPUB non valido: {e}")),
            _ => {}
        }
        buf.clear();
    }

    let base_dir = Path::new(opf_path).parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    let paths = spine_ids.into_iter().filter_map(|id| manifest.get(&id).map(|href| resolve_zip_path(&base_dir, href))).collect();
    Ok((title, paths))
}

fn parse_xhtml_text(xhtml: &[u8]) -> String {
    let mut reader = XmlReader::from_reader(xhtml);
    reader.config_mut().check_end_names = false;
    reader.config_mut().trim_text(false);
    let mut buf = Vec::new();
    let mut out = String::new();
    let mut skip_depth = 0usize;
    let mut heading_level: Option<usize> = None;
    let mut block_buf = String::new();

    let flush_block = |out: &mut String, block_buf: &mut String, heading_level: &mut Option<usize>| {
        let cleaned = collapse_inline_whitespace(block_buf);
        if !cleaned.is_empty() {
            if !out.is_empty() {
                out.push_str("\n\n");
            }
            if let Some(lvl) = *heading_level {
                for _ in 0..lvl {
                    out.push('#');
                }
                out.push(' ');
            }
            out.push_str(&cleaned);
        }
        block_buf.clear();
        *heading_level = None;
    };

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) => {
                let tag = local_name(e.name().as_ref()).to_ascii_lowercase();
                if matches!(tag.as_slice(), b"script" | b"style" | b"head") {
                    skip_depth += 1;
                } else if skip_depth == 0 {
                    if let Some(lvl) = html_heading_level(&tag) {
                        flush_block(&mut out, &mut block_buf, &mut heading_level);
                        heading_level = Some(lvl);
                    } else if is_html_block(&tag) {
                        flush_block(&mut out, &mut block_buf, &mut heading_level);
                    } else if tag == b"br" {
                        block_buf.push('\n');
                    }
                }
            }
            Ok(Event::Empty(ref e)) if skip_depth == 0 => {
                let tag = local_name(e.name().as_ref()).to_ascii_lowercase();
                if tag == b"br" {
                    block_buf.push('\n');
                }
            }
            Ok(Event::Text(ref e)) if skip_depth == 0 => {
                if let Ok(t) = e.xml10_content() {
                    block_buf.push_str(&t);
                }
            }
            Ok(Event::GeneralRef(ref e)) if skip_depth == 0 => {
                if let Some(s) = decode_general_ref(e) {
                    block_buf.push_str(&s);
                }
            }
            Ok(Event::End(ref e)) => {
                let tag = local_name(e.name().as_ref()).to_ascii_lowercase();
                if matches!(tag.as_slice(), b"script" | b"style" | b"head") {
                    skip_depth = skip_depth.saturating_sub(1);
                } else if skip_depth == 0 && (html_heading_level(&tag).is_some() || is_html_block(&tag)) {
                    flush_block(&mut out, &mut block_buf, &mut heading_level);
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    flush_block(&mut out, &mut block_buf, &mut heading_level);
    out
}

fn html_heading_level(tag: &[u8]) -> Option<usize> {
    match tag {
        b"h1" => Some(1),
        b"h2" => Some(2),
        b"h3" => Some(3),
        b"h4" => Some(4),
        b"h5" => Some(5),
        b"h6" => Some(6),
        _ => None,
    }
}

fn is_html_block(tag: &[u8]) -> bool {
    matches!(tag, b"p" | b"div" | b"li" | b"blockquote" | b"section" | b"article" | b"tr" | b"pre")
}

fn collapse_inline_whitespace(s: &str) -> String {
    let mut lines = Vec::new();
    for line in s.lines() {
        let collapsed: String = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if !collapsed.is_empty() {
            lines.push(collapsed);
        }
    }
    lines.join("\n")
}

// ------------------------------------------------------------------ Spreadsheets (calamine)

fn extract_xlsx(bytes: &[u8]) -> std::result::Result<String, String> {
    let mut wb: Xlsx<_> =
        calamine::open_workbook_from_rs(Cursor::new(bytes)).map_err(|e| format!("foglio di calcolo XLSX non valido o danneggiato: {e}"))?;
    render_workbook(&mut wb)
}

fn extract_xls(bytes: &[u8]) -> std::result::Result<String, String> {
    let mut wb: Xls<_> =
        calamine::open_workbook_from_rs(Cursor::new(bytes)).map_err(|e| format!("foglio di calcolo XLS non valido o danneggiato: {e}"))?;
    render_workbook(&mut wb)
}

fn extract_ods(bytes: &[u8]) -> std::result::Result<String, String> {
    let mut wb: Ods<_> =
        calamine::open_workbook_from_rs(Cursor::new(bytes)).map_err(|e| format!("foglio di calcolo ODS non valido o danneggiato: {e}"))?;
    render_workbook(&mut wb)
}

fn render_workbook<'a, R: Reader<Cursor<&'a [u8]>>>(wb: &mut R) -> std::result::Result<String, String> {
    let sheet_names = wb.sheet_names();
    let mut out = String::new();
    let mut total_chars = 0usize;

    for sheet in sheet_names {
        let Ok(range) = wb.worksheet_range(&sheet) else { continue };
        let mut sheet_lines = Vec::new();
        for row in range.rows() {
            let mut cells: Vec<String> = row.iter().map(format_cell).collect();
            while cells.last().is_some_and(|c| c.is_empty()) {
                cells.pop();
            }
            if cells.iter().any(|c| !c.is_empty()) {
                sheet_lines.push(cells.join("\t"));
            }
        }
        if sheet_lines.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        let header = format!("## {sheet}\n");
        out.push_str(&header);
        total_chars += header.chars().count();
        for line in sheet_lines {
            out.push_str(&line);
            out.push('\n');
            total_chars += line.chars().count() + 1;
            if total_chars >= MAX_EXTRACTED_CHARS {
                return Ok(out);
            }
        }
    }
    Ok(out)
}

fn format_cell(cell: &Data) -> String {
    match cell {
        Data::Empty => String::new(),
        Data::String(s) => s.replace(['\r', '\n', '\t'], " ").trim().to_string(),
        Data::Int(i) => i.to_string(),
        Data::Float(f) => {
            if f.fract() == 0.0 && f.abs() < 1e15 {
                format!("{:.0}", f)
            } else {
                f.to_string()
            }
        }
        Data::Bool(b) => b.to_string(),
        Data::DateTime(dt) => dt.to_string(),
        Data::DateTimeIso(s) | Data::DurationIso(s) => s.clone(),
        Data::Error(e) => format!("#{e:?}"),
    }
}

// ------------------------------------------------------------------ XML & text helpers

fn local_name(raw: &[u8]) -> &[u8] {
    match raw.iter().rposition(|&b| b == b':') {
        Some(i) => &raw[i + 1..],
        None => raw,
    }
}

fn attr_value(e: &quick_xml::events::BytesStart<'_>, target_local: &[u8]) -> Option<String> {
    for attr in e.attributes().flatten() {
        if local_name(attr.key.as_ref()) == target_local {
            if let Ok(v) = attr.normalized_value(quick_xml::XmlVersion::default()) {
                return Some(v.into_owned());
            }
        }
    }
    None
}

fn decode_general_ref(e: &BytesRef<'_>) -> Option<String> {
    if let Ok(Some(ch)) = e.resolve_char_ref() {
        return Some(ch.to_string());
    }
    let name = e.xml10_content().ok()?;
    let resolved = match name.as_ref() {
        "amp" => "&",
        "lt" => "<",
        "gt" => ">",
        "quot" => "\"",
        "apos" => "'",
        "nbsp" => " ",
        _ => return None,
    };
    Some(resolved.to_string())
}

fn resolve_zip_path(base_dir: &str, rel: &str) -> String {
    let rel = rel.split('#').next().unwrap_or(rel);
    let combined = if base_dir.is_empty() || rel.starts_with('/') {
        PathBuf::from(rel.trim_start_matches('/'))
    } else {
        Path::new(base_dir).join(rel)
    };
    let mut parts: Vec<String> = Vec::new();
    for comp in combined.components() {
        match comp {
            Component::Normal(s) => parts.push(s.to_string_lossy().into_owned()),
            Component::ParentDir => {
                parts.pop();
            }
            Component::CurDir | Component::RootDir | Component::Prefix(_) => {}
        }
    }
    parts.join("/")
}

/// Trims lines, collapses runs of blank lines, checks for alphanumeric content, and caps length at
/// [`MAX_EXTRACTED_CHARS`].
pub(crate) fn finalize_text(raw: &str) -> Option<String> {
    let tidied = tidy_text(raw);
    tidied.chars().any(|c| c.is_alphanumeric()).then(|| tidied.chars().take(MAX_EXTRACTED_CHARS).collect())
}

/// Trims trailing whitespace on lines and collapses runs of blank lines.
pub(crate) fn tidy_text(t: &str) -> String {
    let mut out = String::with_capacity(t.len());
    let mut blank = 0;
    for line in t.replace('\r', "").lines() {
        let line = line.trim_end();
        if line.trim().is_empty() {
            blank += 1;
            if blank > 1 {
                continue;
            }
        } else {
            blank = 0;
        }
        out.push_str(line);
        out.push('\n');
    }
    out.trim().to_string()
}
