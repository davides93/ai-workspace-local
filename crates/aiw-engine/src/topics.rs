//! Lightweight, deterministic, offline topic labeling and topic-shift detection.
//!
//! Runs in the background after a turn finishes so it never adds latency to replies,
//! works without any local embedding or LLM model, and never moves messages automatically.

use aiw_core::api::{ChatMessage, TopicSuggestion};
use std::collections::{HashMap, HashSet};

const STOPWORDS: &[&str] = &[
    // English
    "the",
    "and",
    "for",
    "that",
    "this",
    "with",
    "from",
    "have",
    "what",
    "when",
    "where",
    "which",
    "who",
    "how",
    "why",
    "can",
    "could",
    "would",
    "should",
    "will",
    "just",
    "about",
    "into",
    "your",
    "you",
    "are",
    "was",
    "were",
    "been",
    "being",
    "they",
    "them",
    "their",
    "there",
    "here",
    "then",
    "than",
    "also",
    "more",
    "some",
    "any",
    "all",
    "not",
    "but",
    "out",
    "now",
    "please",
    "help",
    "need",
    "want",
    "make",
    "give",
    "show",
    "tell",
    "check",
    "look",
    "find",
    "list",
    "many",
    "much",
    "does",
    "did",
    "done",
    "use",
    "using",
    // Italian
    "che",
    "con",
    "per",
    "una",
    "uno",
    "del",
    "della",
    "delle",
    "degli",
    "dei",
    "dal",
    "dalla",
    "dalle",
    "nel",
    "nella",
    "nelle",
    "negli",
    "nei",
    "sul",
    "sulla",
    "sulle",
    "sugli",
    "sui",
    "come",
    "dove",
    "quando",
    "perche",
    "cosa",
    "sono",
    "siamo",
    "stato",
    "stata",
    "stati",
    "state",
    "essere",
    "avere",
    "puoi",
    "posso",
    "vorrei",
    "voglio",
    "fare",
    "fatto",
    "quanti",
    "quante",
    "quanto",
    "quanta",
    "ci",
    "anche",
    "solo",
    "tutto",
    "tutti",
    "tutte",
    "questo",
    "questa",
    "questi",
    "queste",
    "quello",
    "quella",
    "quelli",
    "quelle",
    "mio",
    "mia",
    "tuo",
    "tua",
    "suo",
    "sua",
    "nostro",
    "vostro",
    "loro",
    "tra",
    "fra",
    "senza",
    "dopo",
    "prima",
    "ancora",
    "molto",
    "poco",
    "bene",
    "male",
    "ciao",
    "grazie",
    "favore",
    "controlla",
    "guarda",
    "dimmi",
    "mostra",
    "trova",
    "scrivi",
    "leggi",
    "apri",
    "vedi",
    "usando",
    "usa",
    "totale",
];

struct DomainRule {
    label: &'static str,
    keywords: &'static [&'static str],
}

const DOMAIN_RULES: &[DomainRule] = &[
    DomainRule {
        label: "Files & PDFs",
        keywords: &[
            "pdf",
            "downloads",
            "cartella",
            "folder",
            "file",
            "files",
            "documento",
            "documenti",
            "archivio",
            "riordino",
            "rinomina",
        ],
    },
    DomainRule {
        label: "Code & Tests",
        keywords: &[
            "bug",
            "test",
            "tests",
            "parser",
            "rust",
            "cargo",
            "typescript",
            "react",
            "git",
            "branch",
            "commit",
            "diff",
            "codice",
            "code",
            "fix",
            "errore",
            "error",
            "compile",
            "build",
            "gguf",
            "sqlite",
            "api",
        ],
    },
    DomainRule {
        label: "Email & Calendar",
        keywords: &[
            "email",
            "mail",
            "bozza",
            "draft",
            "calendario",
            "calendar",
            "riunione",
            "meeting",
            "appuntamento",
            "prenotazione",
            "sala",
            "scadenza",
            "scadenze",
            "invito",
        ],
    },
    DomainRule {
        label: "Quotes & Vendors",
        keywords: &[
            "offerta",
            "offerte",
            "fornitore",
            "fornitori",
            "preventivo",
            "preventivi",
            "prezzo",
            "prezzi",
            "contratto",
            "contratti",
            "fattura",
            "fatture",
            "vendor",
            "quote",
            "invoice",
            "budget",
        ],
    },
    DomainRule {
        label: "Data & Reports",
        keywords: &[
            "tabella",
            "csv",
            "excel",
            "report",
            "grafico",
            "dati",
            "analisi",
            "statistiche",
            "dataset",
            "spreadsheet",
            "summary",
            "riassunto",
        ],
    },
    DomainRule {
        label: "Web & Research",
        keywords: &["sito", "pagina", "browser", "web", "ricerca", "articolo", "notizie", "link", "url", "search"],
    },
];

fn fold_char(c: char) -> char {
    match c {
        'à' | 'á' | 'â' | 'ä' => 'a',
        'è' | 'é' | 'ê' | 'ë' => 'e',
        'ì' | 'í' | 'î' | 'ï' => 'i',
        'ò' | 'ó' | 'ô' | 'ö' => 'o',
        'ù' | 'ú' | 'û' | 'ü' => 'u',
        other => other,
    }
}

/// Tokenizes text into normalized, lowercase, accent-folded content words (excluding stopwords).
pub fn content_tokens(text: &str) -> Vec<String> {
    let stopwords: HashSet<&str> = STOPWORDS.iter().copied().collect();
    let mut out = Vec::new();
    let mut cur = String::new();
    for ch in text.chars() {
        if ch.is_alphanumeric() {
            for lc in ch.to_lowercase() {
                cur.push(fold_char(lc));
            }
        } else if !cur.is_empty() {
            if cur.chars().count() >= 3 && !cur.chars().all(|c| c.is_ascii_digit()) && !stopwords.contains(cur.as_str()) {
                out.push(std::mem::take(&mut cur));
            } else {
                cur.clear();
            }
        }
    }
    if cur.chars().count() >= 3 && !cur.chars().all(|c| c.is_ascii_digit()) && !stopwords.contains(cur.as_str()) {
        out.push(cur);
    }
    out
}

fn classify_tokens(tokens: &[String]) -> Option<String> {
    if tokens.is_empty() {
        return None;
    }
    let mut best_rule: Option<(&'static str, usize)> = None;
    for rule in DOMAIN_RULES {
        let hits = tokens.iter().filter(|t| rule.keywords.contains(&t.as_str())).count();
        if hits > 0 && best_rule.map(|(_, b)| hits > b).unwrap_or(true) {
            best_rule = Some((rule.label, hits));
        }
    }
    if let Some((label, _)) = best_rule {
        return Some(label.to_string());
    }

    // Fallback: pick up to 2 most frequent salient tokens, capitalized cleanly.
    let mut counts: HashMap<&str, (usize, usize)> = HashMap::new();
    for (idx, tok) in tokens.iter().enumerate() {
        counts.entry(tok.as_str()).and_modify(|(c, _)| *c += 1).or_insert((1, idx));
    }
    let mut ranked: Vec<(&str, usize, usize)> = counts.into_iter().map(|(k, (c, i))| (k, c, i)).collect();
    ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.2.cmp(&b.2)));
    let top: Vec<String> = ranked
        .into_iter()
        .take(2)
        .map(|(w, _, _)| {
            let mut chars = w.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
                None => String::new(),
            }
        })
        .filter(|s| !s.is_empty())
        .collect();
    if top.is_empty() {
        None
    } else {
        Some(top.join(" · "))
    }
}

/// Infers a short topic label from a conversation's user messages.
pub fn infer_topic(messages: &[ChatMessage]) -> Option<String> {
    let user_msgs: Vec<&ChatMessage> = messages.iter().filter(|m| m.role == "user" && m.name.is_none()).collect();
    if user_msgs.is_empty() {
        return None;
    }
    // Weight the opening user messages so the thread's core topic stays stable.
    let mut tokens = Vec::new();
    for m in user_msgs.iter().take(3) {
        tokens.extend(content_tokens(&m.content));
    }
    classify_tokens(&tokens)
}

/// Detects whether the latest user message strongly shifted away from earlier turns in the thread.
/// Returns `Some(TopicSuggestion)` only when there is a clear, substantive topic shift.
pub fn detect_topic_shift(messages: &[ChatMessage], current_topic: Option<&str>) -> Option<TopicSuggestion> {
    let user_msgs: Vec<&ChatMessage> = messages.iter().filter(|m| m.role == "user" && m.name.is_none()).collect();
    if user_msgs.len() < 2 {
        return None;
    }
    let latest = *user_msgs.last()?;
    let latest_tokens = content_tokens(&latest.content);
    // Ignore very short follow-ups ("yes", "ok", "do it", "try again").
    if latest_tokens.len() < 3 {
        return None;
    }
    let mut earlier_set: HashSet<String> = HashSet::new();
    let mut earlier_tokens: Vec<String> = Vec::new();
    for m in &user_msgs[..user_msgs.len() - 1] {
        for tok in content_tokens(&m.content) {
            earlier_set.insert(tok.clone());
            earlier_tokens.push(tok);
        }
    }
    if earlier_set.is_empty() {
        return None;
    }
    let latest_set: HashSet<String> = latest_tokens.iter().cloned().collect();
    let intersection = latest_set.intersection(&earlier_set).count();
    let overlap = intersection as f64 / latest_set.len().max(1) as f64;
    if overlap >= 0.15 {
        return None;
    }
    let base_topic = current_topic.map(|s| s.to_string()).or_else(|| classify_tokens(&earlier_tokens));
    let next_topic = classify_tokens(&latest_tokens)?;
    if base_topic.as_deref() == Some(next_topic.as_str()) {
        return None;
    }
    Some(TopicSuggestion {
        topic: next_topic,
        message_id: latest.id.clone(),
        reason: base_topic.map(|prev| format!("Shifted from {prev}")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(id: &str, role: &str, content: &str) -> ChatMessage {
        ChatMessage {
            id: id.into(),
            role: role.into(),
            content: content.into(),
            reasoning: None,
            tool_calls: None,
            tool_call_id: None,
            name: None,
            attachments: None,
            error_code: None,
            error_params: None,
            created_at: "2026-12-01T10:00:00Z".into(),
        }
    }

    #[test]
    fn infers_domain_topic_from_user_messages() {
        let msgs = vec![
            msg("m1", "user", "Quanti PDF ci sono in Downloads e quanto pesano in totale?"),
            msg("m2", "assistant", "Ci sono 7 PDF per 19.2 MB."),
        ];
        assert_eq!(infer_topic(&msgs).as_deref(), Some("Files & PDFs"));
    }

    #[test]
    fn detects_strong_topic_shift_and_ignores_same_topic() {
        let same_topic = vec![
            msg("m1", "user", "Quanti PDF ci sono in Downloads?"),
            msg("m2", "assistant", "Ci sono 7 PDF."),
            msg("m3", "user", "Ordina i PDF in Downloads per anno e dimensione"),
        ];
        assert_eq!(detect_topic_shift(&same_topic, Some("Files & PDFs")), None);

        let shifted = vec![
            msg("m1", "user", "Quanti PDF ci sono in Downloads?"),
            msg("m2", "assistant", "Ci sono 7 PDF."),
            msg("m3", "user", "Controlla anche le offerte dei fornitori e confronta i preventivi ricevuti"),
        ];
        let suggestion = detect_topic_shift(&shifted, Some("Files & PDFs")).expect("should suggest split");
        assert_eq!(suggestion.topic, "Quotes & Vendors");
        assert_eq!(suggestion.message_id, "m3");
    }

    #[test]
    fn ignores_short_followups_for_topic_shift() {
        let short_followup = vec![
            msg("m1", "user", "Fix the GGUF parser unit tests in Rust"),
            msg("m2", "assistant", "I found the failing assertion."),
            msg("m3", "user", "Va bene procedi"),
        ];
        assert_eq!(detect_topic_shift(&short_followup, Some("Code & Tests")), None);
    }
}
