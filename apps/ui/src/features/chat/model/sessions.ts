import type { Session } from "../../../shared/api/types";
import { t as tr } from "../../../shared/i18n";
import { matchesQuery } from "../../../shared/lib/text";
/** Longest title the backend accepts (`MAX_TITLE_CHARS`). */
export const MAX_TITLE = 200;

export type DayGroupId = "today" | "yesterday" | "week" | "older";
export type SessionGroupId = "pinned" | DayGroupId | "archived";

export const DAY_GROUP_LABEL: Record<SessionGroupId, string> = {
  get pinned() {
    return tr("chat.fissate");
  },
  get today() {
    return tr("chat.oggi");
  },
  get yesterday() {
    return tr("chat.ieri");
  },
  get week() {
    return tr("chat.questa_settimana");
  },
  get older() {
    return tr("chat.prima");
  },
  get archived() {
    return tr("chat.archiviate");
  },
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
  const byId = new Map(active.map((s) => [s.id, s]));
  // Walking up to a node already on the path means the parent links loop. That chat stays a root
  // so a cycle cannot drop every participant out of the list.
  const cycles = (id: string, parentId: string): boolean => {
    const seen = new Set<string>([id]);
    let cur: string | undefined = parentId;
    while (cur) {
      if (seen.has(cur)) return true;
      seen.add(cur);
      const node = byId.get(cur);
      if (!node || node.pinned_at || !node.parent_id || !byId.has(node.parent_id)) return false;
      cur = node.parent_id;
    }
    return false;
  };
  const childrenByParent = new Map<string, Session[]>();
  const nestedIds = new Set<string>();
  for (const s of active) {
    if (s.parent_id && activeIds.has(s.parent_id) && !s.pinned_at && !cycles(s.id, s.parent_id)) {
      let children = childrenByParent.get(s.parent_id);
      if (!children) {
        children = [];
        childrenByParent.set(s.parent_id, children);
      }
      children.push(s);
      nestedIds.add(s.id);
    }
  }

  const expand = (roots: Session[], trail: Set<string> = new Set()): SessionGroupEntry[] => {
    const out: SessionGroupEntry[] = [];
    for (const root of roots) {
      if (trail.has(root.id)) continue;
      trail.add(root.id);
      out.push({ session: root, nested: trail.size > 1 });
      out.push(...expand(childrenByParent.get(root.id) ?? [], trail));
      trail.delete(root.id);
    }
    return out;
  };

  const result: SessionGroup[] = [];

  const pinnedRoots = active
    .filter((s) => !!s.pinned_at)
    .sort((a, b) => (b.pinned_at ?? "").localeCompare(a.pinned_at ?? ""));
  if (pinnedRoots.length > 0) {
    const entries = expand(pinnedRoots);
    result.push({ id: "pinned", label: DAY_GROUP_LABEL.pinned, sessions: entries.map((e) => e.session), entries });
  }

  const groups = new Map<DayGroupId, Session[]>();
  for (const s of active) {
    if (s.pinned_at || nestedIds.has(s.id)) continue;
    const g = dayGroup(s.updated_at, now);
    let bucket = groups.get(g);
    if (!bucket) {
      bucket = [];
      groups.set(g, bucket);
    }
    bucket.push(s);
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

/**
 * The session named by the URL. A sidebar search hides threads that do not match, but the open
 * chat is still the one in the unfiltered cache: otherwise the log stays on the loading state
 * and the composer treats the missing id as "no session" and starts a different chat.
 */
export function resolveOpenSession(
  urlId: string | null,
  visible: readonly Session[] | null | undefined,
  cached: readonly Session[] | null | undefined,
  remembered: Session | null,
): Session | null {
  if (!urlId) return null;
  return (
    visible?.find((s) => s.id === urlId) ??
    cached?.find((s) => s.id === urlId) ??
    (remembered?.id === urlId ? remembered : null)
  );
}

/** Sessions whose title, topic, or agent name contains every word of the query. */
export function filterSessions(
  sessions: Session[],
  query: string,
  agentName: (agentId: string) => string | undefined,
): Session[] {
  if (!query.trim()) return sessions;
  return sessions.filter((s) =>
    matchesQuery(`${s.title} ${s.topic ?? ""} ${agentName(s.agent_id) ?? s.agent_id}`, query),
  );
}

/** A new title: spaces collapsed, not empty, not longer than the backend allows. */
export function validateTitle(raw: string): { ok: true; title: string } | { ok: false; error: string } {
  const title = raw.split(/\s+/).filter(Boolean).join(" ");
  if (!title) return { ok: false, error: tr("chat.il_titolo_non_puo_essere") };
  if ([...title].length > MAX_TITLE)
    return { ok: false, error: tr("chat.il_titolo_supera_i_caratteri", { max: MAX_TITLE }) };
  return { ok: true, title };
}
