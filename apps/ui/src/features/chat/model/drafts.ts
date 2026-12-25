import { addWithLimits } from "../../../shared/lib/attachments";
import type { PendingFile } from "./pending";

// Unsent message drafts per session. They live outside React so switching view (which unmounts
// the chat) or session does not lose what the user was typing, and typing only re-renders
// components that subscribe to the active draft key.
const drafts = new Map<string, string>();
const keyListeners = new Map<string, Set<() => void>>();
const anyListeners = new Set<() => void>();

export const getDraft = (sessionId: string | null): string => (sessionId ? (drafts.get(sessionId) ?? "") : "");

function notify(sessionId: string): void {
  const scoped = keyListeners.get(sessionId);
  if (scoped) {
    for (const listener of [...scoped]) listener();
  }
  if (anyListeners.size > 0) {
    for (const listener of [...anyListeners]) listener();
  }
}

export function setDraft(sessionId: string | null, text: string): void {
  if (!sessionId) return;
  const prev = drafts.get(sessionId) ?? "";
  if (prev === text) return;
  if (text) drafts.set(sessionId, text);
  else drafts.delete(sessionId);
  notify(sessionId);
}

/** Appends `text` to the stored draft for `sessionId` separated by `separator`, or sets it when empty. */
export function appendDraft(sessionId: string | null, text: string, separator = "\n"): string {
  const current = getDraft(sessionId);
  const next = current.trim() ? `${current.trimEnd()}${separator}${text}` : text;
  setDraft(sessionId, next);
  return next;
}

/** Subscribes to changes for a single draft key. Returns an unsubscribe function. */
export function subscribeDraft(sessionId: string | null, listener: () => void): () => void {
  if (!sessionId) return () => {};
  let set = keyListeners.get(sessionId);
  if (!set) {
    set = new Set();
    keyListeners.set(sessionId, set);
  }
  set.add(listener);
  return () => {
    const current = keyListeners.get(sessionId);
    if (!current) return;
    current.delete(listener);
    if (current.size === 0) keyListeners.delete(sessionId);
  };
}

/** Subscribes to changes across any draft key. Returns an unsubscribe function. */
export function subscribeDrafts(listener: () => void): () => void {
  anyListeners.add(listener);
  return () => {
    anyListeners.delete(listener);
  };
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
