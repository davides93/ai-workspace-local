// Pure helpers for attaching Knowledge Base collections from the chat composer (`#` trigger and prompt context).

import { t } from "../../../shared/i18n";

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
 * Returns null if the cursor is not inside a `#` trigger token.
 */
export function activeHashQuery(value: string, cursor: number): HashMatch | null {
  const before = value.slice(0, cursor);
  const match = /(?:^|\s)(#([^\s#]*))$/.exec(before);
  if (!match) return null;
  const token = match[1];
  const start = cursor - token.length;
  return { start, end: cursor, query: match[2] };
}

/** Removes the `#query` token from `value` when a collection is chosen from the `#` popover. */
export function stripHashToken(value: string, start: number, end: number): string {
  const head = value.slice(0, start);
  const tail = value.slice(end);
  if (head.endsWith(" ") && tail.startsWith(" ")) return head + tail.slice(1);
  return head + tail;
}

/**
 * Prepends selected Knowledge Base collection names as explicit context to the outgoing message payload,
 * without changing the backend `startRun` schema.
 */
export function withKnowledgeContext(text: string, collectionNames: readonly string[]): string {
  const unique = [...new Set(collectionNames.map((n) => n.trim()).filter(Boolean))];
  if (unique.length === 0) return text;
  const prefix = t("chat.contesto_raccolte_prefisso", { names: unique.join(", ") });
  return text ? `${prefix}\n\n${text}` : prefix;
}
