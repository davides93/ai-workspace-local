import { matchesQuery } from "../../../shared/lib/text";
import type { Session } from "../../../shared/api/types";

import { t as tr } from "../../../shared/i18n";
/** Longest title the backend accepts (`MAX_TITLE_CHARS`). */
export const MAX_TITLE = 200;

export type DayGroupId = "today" | "yesterday" | "week" | "older";
export type SessionGroupId = "pinned" | DayGroupId | "archived";

export const DAY_GROUP_LABEL: Record<SessionGroupId, string> = {
  get pinned() { return tr("chat.fissate"); },
  get today() { return tr("chat.oggi"); },
  get yesterday() { return tr("chat.ieri"); },
  get week() { return tr("chat.questa_settimana"); },
  get older() { return tr("chat.prima"); },
  get archived() { return tr("chat.archiviate"); },
};

const startOfDay = (d: Date) => new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();

/**
 * Day bucket of a session (calendar days in local time): today, yesterday, the five days before
 * that ("Questa settimana"), then everything older.
 */
export function dayGroup(iso: string, now: Date = new Date()): DayGroupId {
  const t = new Date(iso);
  if (Number.isNaN(t.getTime())) return "older";
  const days = Math.round((startOfDay(now) - startOfDay(t)) / 86_400_000);
  if (days <= 0) return "today";
  if (days === 1) return "yesterday";
  if (days <= 6) return "week";
  return "older";
}

export interface SessionGroupEntry {
  session: Session;
  /** True when rendered indented directly beneath its parent thread. */
  nested: boolean;
}

export interface SessionGroup {
  id: SessionGroupId;
  label: string;
  sessions: Session[];
  entries: SessionGroupEntry[];
}

/** Most recently updated first. */
export const byRecent = (a: Session, b: Session): number => b.updated_at.localeCompare(a.updated_at);

/**
 * Sessions grouped into Pinned (top), active date buckets (Today, Yesterday, This week, Older),
 * and Archived (bottom, when present). Child branches whose parent is visible in the active list
 * nest directly beneath their parent.
 */
export function groupSessions(sessions: Session[], now: Date = new Date()): SessionGroup[] {
  const sorted = [...sessions].sort(byRecent);
  const active = sorted.filter((s) => !s.archived_at);
  const archived = sorted.filter((s) => !!s.archived_at);

  const activeIds = new Set(active.map((s) => s.id));
  const childrenByParent = new Map<string, Session[]>();
  const nestedIds = new Set<string>();
  for (const s of active) {
    if (s.parent_id && activeIds.has(s.parent_id) && !s.pinned_at) {
      childrenByParent.set(s.parent_id, [...(childrenByParent.get(s.parent_id) ?? []), s]);
      nestedIds.add(s.id);
    }
  }

  const expand = (roots: Session[]): SessionGroupEntry[] => {
    const out: SessionGroupEntry[] = [];
    for (const root of roots) {
      out.push({ session: root, nested: false });
      for (const child of childrenByParent.get(root.id) ?? []) {
        out.push({ session: child, nested: true });
      }
    }
    return out;
  };

  const result: SessionGroup[] = [];

  const pinnedRoots = active.filter((s) => !!s.pinned_at).sort((a, b) => (b.pinned_at ?? "").localeCompare(a.pinned_at ?? ""));
  if (pinnedRoots.length > 0) {
    const entries = expand(pinnedRoots);
    result.push({ id: "pinned", label: DAY_GROUP_LABEL.pinned, sessions: entries.map((e) => e.session), entries });
  }

  const groups = new Map<DayGroupId, Session[]>();
  for (const s of active) {
    if (s.pinned_at || nestedIds.has(s.id)) continue;
    const g = dayGroup(s.updated_at, now);
    groups.set(g, [...(groups.get(g) ?? []), s]);
  }
  for (const id of ["today", "yesterday", "week", "older"] as const) {
    const roots = groups.get(id);
    if (!roots || roots.length === 0) continue;
    const entries = expand(roots);
    result.push({ id, label: DAY_GROUP_LABEL[id], sessions: entries.map((e) => e.session), entries });
  }

  if (archived.length > 0) {
    const entries = archived.map((session) => ({ session, nested: false }));
    result.push({ id: "archived", label: DAY_GROUP_LABEL.archived, sessions: archived, entries });
  }

  return result;
}

/** Sessions whose title, topic, or agent name contains every word of the query. */
export function filterSessions(sessions: Session[], query: string, agentName: (agentId: string) => string | undefined): Session[] {
  if (!query.trim()) return sessions;
  return sessions.filter((s) => matchesQuery(`${s.title} ${s.topic ?? ""} ${agentName(s.agent_id) ?? s.agent_id}`, query));
}

/** A new title: spaces collapsed, not empty, not longer than the backend allows. */
export function validateTitle(raw: string): { ok: true; title: string } | { ok: false; error: string } {
  const title = raw.split(/\s+/).filter(Boolean).join(" ");
  if (!title) return { ok: false, error: tr("chat.il_titolo_non_puo_essere") };
  if ([...title].length > MAX_TITLE) return { ok: false, error: tr("chat.il_titolo_supera_i_caratteri", { max: MAX_TITLE }) };
  return { ok: true, title };
}
