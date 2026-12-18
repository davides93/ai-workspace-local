// Opens the inline Documents drawer over the Simple chat from anywhere (e.g. MoreSheet),
// matching the pattern used by `openProactiveDrawer`, `openMenu`, and `openPalette`.

const listeners = new Set<() => void>();

/** Asks Simple chat to open the documents drawer. A no-op when ChatView is not mounted. */
export function openDocumentsDrawer(): void {
  for (const l of [...listeners]) l();
}

/** ChatView subscribes once while in Simple mode. Returns the unsubscribe function. */
export function onOpenDocumentsDrawer(handler: () => void): () => void {
  listeners.add(handler);
  return () => void listeners.delete(handler);
}
