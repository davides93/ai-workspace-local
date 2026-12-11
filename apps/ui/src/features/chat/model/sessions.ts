import { matchesQuery } from "../../../shared/lib/text";
import type { Session } from "../../../shared/api/types";

import { t as tr } from "../../../shared/i18n";
/** Longest title the backend accepts (`MAX_TITLE_CHARS`). */
export const MAX_TITLE = 200;

export type DayGroupId = "today" | "yesterday" | "week" | "older";

export const DAY_GROUP_LABEL: Record<DayGroupId, string> = {
  get today() { return tr("chat.oggi"); },
  get yesterday() { return tr("chat.ieri"); },
  get week() { return tr("chat.questa_settimana"); },
  get older() { return tr("chat.prima"); },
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

export interface SessionGroup {
  id: DayGroupId;
  label: string;
  sessions: Session[];
}

/** Most recently updated first. */
export const byRecent = (a: Session, b: Session): number => b.updated_at.localeCompare(a.updated_at);

/** Sessions grouped by day, newest first; empty groups are left out. */
export function groupSessions(sessions: Session[], now: Date = new Date()): SessionGroup[] {
  const groups = new Map<DayGroupId, Session[]>();
  for (const s of [...sessions].sort(byRecent)) {
    const g = dayGroup(s.updated_at, now);
    groups.set(g, [...(groups.get(g) ?? []), s]);
  }
  return (["today", "yesterday", "week", "older"] as const)
    .filter((id) => groups.has(id))
    .map((id) => ({ id, label: DAY_GROUP_LABEL[id], sessions: groups.get(id)! }));
}

export interface TopicSessionGroup {
  id: string;
  label: string;
  pinned?: boolean;
  sessions: Session[];
}

/** Sessions grouped with Pinned first, then by topic cluster ordered by most recent activity. */
export function groupSessionsByTopic(sessions: Session[]): TopicSessionGroup[] {
  const pinned: Session[] = [];
  const byTopic = new Map<string, { id: string; label: string; sessions: Session[] }>();
  for (const s of [...sessions].sort(byRecent)) {
    if (s.pinned_at) {
      pinned.push(s);
      continue;
    }
    const id = s.topic_id || "general";
    const label = s.topic_label || tr("chat.generale");
    const existing = byTopic.get(id);
    if (existing) existing.sessions.push(s);
    else byTopic.set(id, { id, label, sessions: [s] });
  }
  pinned.sort((a, b) => (b.pinned_at ?? "").localeCompare(a.pinned_at ?? "") || byRecent(a, b));
  const topicGroups = [...byTopic.values()].sort((a, b) => byRecent(a.sessions[0], b.sessions[0]));
  return [
    ...(pinned.length > 0 ? [{ id: "pinned", label: tr("chat.fissate"), pinned: true, sessions: pinned }] : []),
    ...topicGroups,
  ];
}

/** Sessions whose title, topic, summary, or agent name contains every word of the query. */
export function filterSessions(sessions: Session[], query: string, agentName: (agentId: string) => string | undefined): Session[] {
  if (!query.trim()) return sessions;
  return sessions.filter((s) =>
    matchesQuery(`${s.title} ${s.summary ?? ""} ${s.topic_label ?? ""} ${agentName(s.agent_id) ?? s.agent_id}`, query),
  );
}

/** A new title: spaces collapsed, not empty, not longer than the backend allows. */
export function validateTitle(raw: string): { ok: true; title: string } | { ok: false; error: string } {
  const title = raw.split(/\s+/).filter(Boolean).join(" ");
  if (!title) return { ok: false, error: tr("chat.il_titolo_non_puo_essere") };
  if ([...title].length > MAX_TITLE) return { ok: false, error: tr("chat.il_titolo_supera_i_caratteri", { max: MAX_TITLE }) };
  return { ok: true, title };
}
