// Pure helpers for attaching Knowledge Base collections from the chat composer (`#` trigger).

export interface HashMatch {
  /** Start index of `#` in the textarea value. */
  start: number;
  /** End index (cursor position) of the `#query` token. */
  end: number;
  /** Text typed after `#` (without `#`). */
  query: string;
}

/**
 * Finds an active `#query` token ending at `cursor` (preceded by start-of-string or whitespace).
 * Supports `http://` and `https://` URLs including `#fragment` suffixes.
 * Returns null if the cursor is not inside a `#` trigger token.
 */
export function activeHashQuery(value: string, cursor: number): HashMatch | null {
  const before = value.slice(0, cursor);
  const match = /(?:^|\s)(#(https?:\/\/\S+|[^\s#]*))$/.exec(before);
  if (!match) return null;
  const token = match[1];
  const start = cursor - token.length;
  return { start, end: cursor, query: match[2] };
}

/**
 * Returns the trimmed HTTP(S) URL if a `#query` value is a valid `http://` or `https://` URL
 * with a non-empty host, or null otherwise.
 */
export function extractHashUrl(query: string): string | null {
  const trimmed = query.trim();
  if (!/^https?:\/\//i.test(trimmed)) return null;
  try {
    const parsed = new URL(trimmed);
    if ((parsed.protocol !== "http:" && parsed.protocol !== "https:") || !parsed.hostname) {
      return null;
    }
    return trimmed;
  } catch {
    return null;
  }
}

/** Removes the `#query` token from `value` when a collection is chosen from the `#` popover. */
export function stripHashToken(value: string, start: number, end: number): string {
  const head = value.slice(0, start);
  const tail = value.slice(end);
  if (head.endsWith(" ") && tail.startsWith(" ")) return head + tail.slice(1);
  return head + tail;
}
