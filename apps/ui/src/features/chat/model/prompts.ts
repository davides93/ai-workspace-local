/**
 * Pure helpers for saved prompt templates (`{{variable}}` placeholders) and `/` slash-command detection.
 */

const VAR_RE = /\{\{\s*([a-zA-Z0-9_.-]+)\s*\}\}/g;

/** Extracts unique `{{variable}}` names from a prompt template in order of first appearance. */
export function extractPromptVariables(body: string): string[] {
  const seen = new Set<string>();
  const vars: string[] = [];
  for (const match of body.matchAll(VAR_RE)) {
    const name = match[1];
    if (!seen.has(name)) {
      seen.add(name);
      vars.push(name);
    }
  }
  return vars;
}

/** Replaces `{{variable}}` tokens in `body` with their corresponding values. */
export function renderPromptTemplate(body: string, values: Record<string, string>): string {
  return body.replace(VAR_RE, (full, name: string) => {
    const val = values[name];
    return val !== undefined ? val : full;
  });
}

export interface SlashTrigger {
  /** Index of the leading `/` in the composer value. */
  start: number;
  /** Cursor offset (end of the active `/query` token). */
  end: number;
  /** Filter text after `/` (without the leading slash). */
  query: string;
}

/**
 * Detects an active `/query` trigger at `cursor` in `value`.
 * Triggers only when `/` is at index 0 or immediately after whitespace, and never inside file paths
 * (`/Users/name`) or URLs (`https://example.com`).
 */
export function detectSlashCommand(value: string, cursor: number): SlashTrigger | null {
  const safeCursor = Math.max(0, Math.min(cursor, value.length));
  const before = value.slice(0, safeCursor);

  // Walk backwards from cursor until whitespace.
  let tokenStart = safeCursor;
  while (tokenStart > 0 && !/\s/.test(before[tokenStart - 1])) {
    tokenStart -= 1;
  }

  const token = before.slice(tokenStart);
  if (!token.startsWith("/")) return null;

  // Reject paths like `/Users/name` or URLs/paths containing another slash, colon, or dot.
  const query = token.slice(1);
  if (!/^[a-zA-Z0-9_-]*$/.test(query)) return null;

  // Also ensure the character immediately after the cursor isn't a `/` (editing inside a path like `/Us|ers/name`).
  const rest = value.slice(safeCursor);
  const nextSpace = rest.search(/\s/);
  const tail = nextSpace === -1 ? rest : rest.slice(0, nextSpace);
  if (tail.includes("/") || tail.includes(":")) return null;

  return { start: tokenStart, end: safeCursor, query };
}

/** Replaces the detected `/query` span with `replacement` and returns the next value and cursor position. */
export function replaceSlashToken(
  value: string,
  range: { start: number; end: number },
  replacement: string,
): { nextValue: string; nextCursor: number } {
  const before = value.slice(0, range.start);
  const after = value.slice(range.end);
  const nextValue = `${before}${replacement}${after}`;
  return { nextValue, nextCursor: before.length + replacement.length };
}

/** Turns a free-form title into a valid lowercase prompt slug. */
export function slugifyPromptTitle(title: string): string {
  return title
    .toLowerCase()
    .normalize("NFKD")
    .replace(/[\u0300-\u036f]/g, "")
    .replace(/[^a-z0-9_-]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 64);
}
