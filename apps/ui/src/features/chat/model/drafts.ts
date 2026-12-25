import { addWithLimits } from "../../../shared/lib/attachments";
import type { PendingFile } from "./pending";

// Unsent message drafts per session. They live outside React so switching view (which unmounts
// the chat) or session does not lose what the user was typing.
const drafts = new Map<string, string>();

export const getDraft = (sessionId: string | null): string => (sessionId ? (drafts.get(sessionId) ?? "") : "");

export function setDraft(sessionId: string | null, text: string): void {
  if (!sessionId) return;
  if (text) drafts.set(sessionId, text);
  else drafts.delete(sessionId);
}

/** The files and Knowledge Base collections that go with a message. */
export interface Extras {
  files: PendingFile[];
  collections: string[];
}

/** A message that did not start. */
export type Unsent = Extras & { text: string };

// What waits for a chat that is not on screen, besides its text (which is in its draft).
const aside = new Map<string, Extras>();
// The composer on screen, by the chat it shows.
const composers = new Map<string, (back: Unsent) => void>();

export const getAside = (key: string): Extras | undefined => aside.get(key);

export function setAside(key: string, extras: Extras): void {
  if (extras.files.length > 0 || extras.collections.length > 0) aside.set(key, extras);
  else aside.delete(key);
}

export function showComposer(key: string, take: (back: Unsent) => void): () => void {
  composers.set(key, take);
  return () => {
    if (composers.get(key) === take) composers.delete(key);
  };
}

/** The returned message first, then whatever was typed since. */
export const withTyped = (back: string, typed: string): string =>
  [back, typed === back ? "" : typed].filter(Boolean).join("\n\n");

/**
 * Gives a message that did not start back to the chat it was written in, and to no other: into its composer when it is
 * on screen, otherwise into its draft (above what was typed there since) and aside until the chat is opened again.
 */
export function giveBack(key: string, back: Unsent): void {
  const take = composers.get(key);
  if (take) {
    take(back);
    return;
  }
  setDraft(key, withTyped(back.text, getDraft(key)));
  const kept = aside.get(key);
  setAside(key, {
    files: addWithLimits(back.files, kept?.files ?? []).files,
    collections: [...new Set([...back.collections, ...(kept?.collections ?? [])])],
  });
}
