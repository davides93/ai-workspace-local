// Unsent message drafts per session. They live outside React so switching view (which unmounts
// the chat) or session does not lose what the user was typing.
const drafts = new Map<string, string>();
const listenersByKey = new Map<string, Set<() => void>>();
const globalListeners = new Set<() => void>();

function notify(sessionId: string): void {
  const keyListeners = listenersByKey.get(sessionId);
  if (keyListeners) {
    for (const l of [...keyListeners]) l();
  }
  for (const l of [...globalListeners]) l();
}

export const getDraft = (sessionId: string | null): string => (sessionId ? drafts.get(sessionId) ?? "" : "");

export function setDraft(sessionId: string | null, text: string): void {
  if (!sessionId) return;
  const prev = drafts.get(sessionId) ?? "";
  if (prev === text) return;
  if (text) drafts.set(sessionId, text);
  else drafts.delete(sessionId);
  notify(sessionId);
}

/** Appends `text` to the session draft using `separator` when existing non-whitespace text is present. */
export function appendDraft(sessionId: string | null, text: string, separator = "\n"): void {
  if (!sessionId) return;
  const prev = getDraft(sessionId);
  setDraft(sessionId, prev.trim() ? `${prev.trimEnd()}${separator}${text}` : text);
}

/** Subscribes to draft changes for a single session key. */
export function subscribeDraft(sessionId: string | null, listener: () => void): () => void {
  if (!sessionId) return () => {};
  let set = listenersByKey.get(sessionId);
  if (!set) {
    set = new Set();
    listenersByKey.set(sessionId, set);
  }
  set.add(listener);
  return () => {
    const current = listenersByKey.get(sessionId);
    if (!current) return;
    current.delete(listener);
    if (current.size === 0) listenersByKey.delete(sessionId);
  };
}

/** Subscribes to draft changes across any session key. */
export function subscribeDrafts(listener: () => void): () => void {
  globalListeners.add(listener);
  return () => {
    globalListeners.delete(listener);
  };
}
