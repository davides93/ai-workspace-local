import { useSyncExternalStore } from "react";
import type { AgentProfile, TeamDef } from "../api/types";
import { TEAM_PREFIX } from "../api/types";
import { newSessionAgentId } from "./agents";
import type { UiMode } from "./uiMode";

const KEY = "aiw.chat.selected_agent";
const listeners = new Set<() => void>();

function readStored(): string | null {
  try {
    return sessionStorage.getItem(KEY) || null;
  } catch {
    return null;
  }
}

let selected: string | null = readStored();

function notify() {
  for (const fn of listeners) fn();
}

function subscribe(fn: () => void): () => void {
  listeners.add(fn);
  return () => listeners.delete(fn);
}

export function getSelectedAgent(): string | null {
  return selected;
}

export function setSelectedAgent(id: string | null): void {
  const next = id?.trim() || null;
  if (next === selected) return;
  selected = next;
  try {
    if (next) sessionStorage.setItem(KEY, next);
    else sessionStorage.removeItem(KEY);
  } catch {
    /* storage unavailable: in-memory only */
  }
  notify();
}

export function useSelectedAgent(): [string | null, (id: string | null) => void] {
  const value = useSyncExternalStore(subscribe, getSelectedAgent, getSelectedAgent);
  return [value, setSelectedAgent];
}

/**
 * Resolves the effective assistant/agent ID for new sessions in the given UI mode.
 * Honors `chosen` when it matches a valid saved agent (or a team in Developer mode),
 * otherwise falls back to `newSessionAgentId(agents, configured, mode)`.
 */
export function resolveSelectedAgent(
  chosen: string | null | undefined,
  agents: readonly AgentProfile[],
  teams: readonly TeamDef[],
  configured: unknown,
  mode: UiMode,
): string {
  if (chosen) {
    if (agents.some((a) => a.id === chosen)) return chosen;
    if (mode === "developer" && teams.some((t) => `${TEAM_PREFIX}${t.id}` === chosen)) return chosen;
  }
  return newSessionAgentId(agents as AgentProfile[], configured, mode);
}
