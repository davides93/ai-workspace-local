import { Fragment } from "react";

/** Safe non-printable delimiters emitted by `Store::search_messages` (`char(2)` / `char(3)`). */
export const SNIPPET_MARK_START = "\u0002";
export const SNIPPET_MARK_END = "\u0003";

export interface SnippetPart {
  text: string;
  mark: boolean;
}

/**
 * Splits a search snippet containing `\u0002...\u0003` highlight markers into plain text and
 * highlighted segments. Never parses HTML, keeping snippet rendering completely XSS-safe.
 */
export function parseSnippet(raw: string): SnippetPart[] {
  if (!raw) return [];
  const parts: SnippetPart[] = [];
  let buf = "";
  let marking = false;
  for (let i = 0; i < raw.length; i++) {
    const ch = raw[i];
    if (ch === SNIPPET_MARK_START) {
      if (buf) {
        parts.push({ text: buf, mark: marking });
        buf = "";
      }
      marking = true;
    } else if (ch === SNIPPET_MARK_END) {
      if (buf) {
        parts.push({ text: buf, mark: marking });
        buf = "";
      }
      marking = false;
    } else {
      buf += ch;
    }
  }
  if (buf) parts.push({ text: buf, mark: marking });
  return parts;
}

/** Renders a snippet with `<mark>` spans parsed strictly from marker delimiters. */
export function HighlightedSnippet({ text, className }: { text: string; className?: string }) {
  const parts = parseSnippet(text);
  if (parts.length === 0) return null;
  return (
    <span className={className}>
      {parts.map((part, idx) =>
        part.mark ? (
          <mark key={`${idx}-${part.text}`} className="search-mark">
            {part.text}
          </mark>
        ) : (
          <Fragment key={`${idx}-${part.text}`}>{part.text}</Fragment>
        ),
      )}
    </span>
  );
}
