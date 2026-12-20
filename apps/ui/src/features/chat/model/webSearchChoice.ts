import { isWebSearchMode } from "../../../shared/lib/webSearch";
import type { WebSearchMode } from "../../../shared/api/types";

// The per-chat web search choice. Like "Ragionamento", it is a device-local convenience stored in
// memory and browser storage (which may be unavailable) and cleared when the session is deleted.
const chosen = new Map<string, WebSearchMode>();
const KEY = (sessionId: string) => `aiw.chat.web_search.${sessionId}`;

export function getWebSearchChoice(sessionId: string | null): WebSearchMode | undefined {
  if (!sessionId) return undefined;
  const mem = chosen.get(sessionId);
  if (mem) return mem;
  try {
    const v = localStorage.getItem(KEY(sessionId));
    if (isWebSearchMode(v)) {
      chosen.set(sessionId, v);
      return v;
    }
  } catch {
    /* storage unavailable: the choice lasts until the page is reloaded */
  }
  return undefined;
}

export function setWebSearchChoice(sessionId: string | null, mode: WebSearchMode): void {
  if (!sessionId) return;
  chosen.set(sessionId, mode);
  try {
    localStorage.setItem(KEY(sessionId), mode);
  } catch {
    /* see above */
  }
}

/** A deleted conversation takes its choice with it. */
export function forgetWebSearchChoice(sessionId: string): void {
  chosen.delete(sessionId);
  try {
    localStorage.removeItem(KEY(sessionId));
  } catch {
    /* see above */
  }
}
