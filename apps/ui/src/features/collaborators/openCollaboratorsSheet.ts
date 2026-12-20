// Opens the background tasks (Collaborators) sheet from anywhere in Simple mode (e.g. MoreSheet or
// ProactiveDrawer), matching the pattern used by `openMenu`, `openPalette`, and `openProactiveDrawer`.

const listeners = new Set<() => void>();

/** Asks the app shell to open the background tasks sheet. A no-op when the shell is not mounted. */
export function openCollaboratorsSheet(): void {
  for (const l of [...listeners]) l();
}

/** App subscribes once. Returns the unsubscribe function. */
export function onOpenCollaboratorsSheet(handler: () => void): () => void {
  listeners.add(handler);
  return () => void listeners.delete(handler);
}
