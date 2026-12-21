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
