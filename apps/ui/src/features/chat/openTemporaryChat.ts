/**
 * Lightweight coordination for entering Temporary Chat mode from anywhere in the app
 * (keyboard shortcut, command palette, URL `?temporary-chat=true`, or slash command)
 * and tracking ephemeral session IDs so navigation memory never persists them.
 */

type Listener = () => void;
const listeners = new Set<Listener>();
let pendingOpen = false;
const ephemeralIds = new Set<string>();

/** Requests the chat view to open a new temporary chat draft. */
export function openTemporaryChat(): void {
  if (listeners.size === 0) {
    pendingOpen = true;
    return;
  }
  for (const fn of listeners) fn();
}

/** Subscribes to temporary chat open requests. */
export function onOpenTemporaryChat(fn: Listener): () => void {
  listeners.add(fn);
  return () => {
    listeners.delete(fn);
  };
}

/** Consumes a pending temporary chat request emitted before ChatView mounted. */
export function consumePendingTemporaryChat(): boolean {
  if (!pendingOpen) return false;
  pendingOpen = false;
  return true;
}

/** Returns true when `?temporary-chat=true` (or `=1`) is present in either location.search or hash query. */
export function hasTemporaryChatParam(search: string, hash: string): boolean {
  const check = (qs: string): boolean => {
    if (!qs) return false;
    const params = new URLSearchParams(qs.startsWith("?") ? qs.slice(1) : qs);
    const val = params.get("temporary-chat");
    return val === "true" || val === "1" || val === "";
  };
  if (check(search)) return true;
  const qIdx = hash.indexOf("?");
  if (qIdx >= 0 && check(hash.slice(qIdx + 1))) return true;
  return false;
}

export function markEphemeralSession(id: string): void {
  ephemeralIds.add(id);
}

export function unmarkEphemeralSession(id: string): void {
  ephemeralIds.delete(id);
}

export function isMarkedEphemeral(id: string): boolean {
  return ephemeralIds.has(id);
}
