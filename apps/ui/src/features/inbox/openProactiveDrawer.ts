// Opens the proactive assistant drawer over the Simple chat from anywhere (e.g. MoreSheet),
// matching the pattern used by `openMenu` and `openPalette`.

const listeners = new Set<() => void>();

/** Asks Simple chat to open the proactive drawer. A no-op when ChatView is not mounted. */
export function openProactiveDrawer(): void {
  for (const l of [...listeners]) l();
}

/** ChatView subscribes once while in Simple mode. Returns the unsubscribe function. */
export function onOpenProactiveDrawer(handler: () => void): () => void {
  listeners.add(handler);
  return () => void listeners.delete(handler);
}
