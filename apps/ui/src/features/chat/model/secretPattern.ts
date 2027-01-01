// Whether what is being typed looks like a secret (a key, a token, a private key). When the text goes to a cloud model with
// masking on, the warning says that the engine tries to mask it: every shape here has to be masked by the engine too
// (crates/aiw-core/src/redaction.rs). A new one goes in both lists and in crates/aiw-core/src/redaction_samples.json, which the
// tests of both read. It is only a warning in the message box; nothing is blocked and nothing is stored here.
//
// The engine masks a little more, on purpose: `Basic …` headers and shorter `Bearer …` ones, which here would raise a false
// alarm on ordinary sentences, and secrets in addresses.
//
// `sk-` must not be the tail of a word: "disk-usage-analyzer-tool" or "task-force-ricerca" are not keys. It is written
// without a lookbehind (`(?<!…)`): WebKit has it only from Safari 16.4, and on an older macOS (the app runs on macOS 11) the
// literal is a SyntaxError when the file is parsed, which would take the whole chat block down with it.
//
// Tokens of providers that have no fixed prefix are not covered.

export const SECRET_PATTERNS: readonly RegExp[] = [
  /-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----/,
  /(?:^|[^A-Za-z0-9])sk-[A-Za-z0-9_-]{16,}/,
  /\bhf_[A-Za-z0-9]{20,}/,
  /gh[pousr]_[A-Za-z0-9]{20,}/,
  /github_pat_[A-Za-z0-9_]{20,}/,
  /\bAKIA[0-9A-Z]{16}\b/,
  /xox[baprs]-[A-Za-z0-9-]{10,}/,
  /\bAIza[0-9A-Za-z_-]{35,}/,
  /\beyJ[A-Za-z0-9_-]{10,}\.eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}/,
  /\bBearer\s+[A-Za-z0-9._~+/=-]{8,}/i,
];

/** The text holds something shaped like a secret. */
export const looksLikeSecret = (text: string): boolean => text !== "" && SECRET_PATTERNS.some((re) => re.test(text));
