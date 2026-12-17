import { matchesQuery } from "../../../shared/lib/text";
import type { Session, SessionFolder } from "../../../shared/api/types";

import { t as tr } from "../../../shared/i18n";
/** Longest title the backend accepts (`MAX_TITLE_CHARS`). */
export const MAX_TITLE = 200;
/** Longest folder name the backend accepts (`MAX_FOLDER_NAME_CHARS`). */
export const MAX_FOLDER_NAME = 80;

export type DayGroupId = "today" | "yesterday" | "week" | "older";
export type FolderGroupId = `folder:${string}`;
export type SessionGroupId = "pinned" | FolderGroupId | DayGroupId | "archived";

export const DAY_GROUP_LABEL: Record<"pinned" | DayGroupId | "archived", string> = {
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
  /** Present for user-defined flat folder groups. */
  folder?: SessionFolder;
}

export interface GroupSessionsOptions {
  folders?: readonly SessionFolder[];
  /** When true, only folders with matching sessions are emitted so search results stay focused. */
  searching?: boolean;
}

/** Most recently updated first. */
export const byRecent = (a: Session, b: Session): number => b.updated_at.localeCompare(a.updated_at);

/**
 * Sessions grouped into Pinned (top), flat folders in position order, ungrouped date buckets
 * (Today, Yesterday, This week, Older), and Archived (bottom, when present). Child branches
 * whose parent is visible in the same active section nest directly beneath their parent.
 */
export function groupSessions(sessions: Session[], now: Date = new Date(), options: GroupSessionsOptions = {}): SessionGroup[] {
  const sorted = [...sessions].sort(byRecent);
  const active = sorted.filter((s) => !s.archived_at);
  const archived = sorted.filter((s) => !!s.archived_at);

  const orderedFolders = [...(options.folders ?? [])].sort(
    (a, b) => a.position - b.position || a.created_at.localeCompare(b.created_at),
  );
  const folderIds = new Set(orderedFolders.map((f) => f.id));
  const effectiveFolder = (s: Session): string | null =>
    s.folder_id && folderIds.has(s.folder_id) ? s.folder_id : null;

  const activeIds = new Set(active.map((s) => s.id));
  const byId = new Map(active.map((s) => [s.id, s]));
  const canNestUnder = (child: Session, parent: Session): boolean => {
    if (child.pinned_at) return false;
    if (parent.pinned_at) return true;
    return effectiveFolder(child) === effectiveFolder(parent);
  };
  // Walking up to a node already on the path means the parent links loop. That chat stays a root
  // so a cycle cannot drop every participant out of the list.
  const cycles = (id: string, parentId: string): boolean => {
    const seen = new Set<string>([id]);
    let cur: string | undefined = parentId;
    while (cur) {
      if (seen.has(cur)) return true;
      seen.add(cur);
      const node = byId.get(cur);
      if (!node || node.pinned_at || !node.parent_id) return false;
      const next = byId.get(node.parent_id);
      if (!next || !canNestUnder(node, next)) return false;
      cur = node.parent_id;
    }
    return false;
  };
  const childrenByParent = new Map<string, Session[]>();
  const nestedIds = new Set<string>();
  for (const s of active) {
    if (s.parent_id && activeIds.has(s.parent_id)) {
      const parent = byId.get(s.parent_id)!;
      if (canNestUnder(s, parent) && !cycles(s.id, s.parent_id)) {
        childrenByParent.set(s.parent_id, [...(childrenByParent.get(s.parent_id) ?? []), s]);
        nestedIds.add(s.id);
      }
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

  const pinnedRoots = active.filter((s) => !!s.pinned_at).sort((a, b) => (b.pinned_at ?? "").localeCompare(a.pinned_at ?? ""));
  if (pinnedRoots.length > 0) {
    const entries = expand(pinnedRoots);
    result.push({ id: "pinned", label: DAY_GROUP_LABEL.pinned, sessions: entries.map((e) => e.session), entries });
  }

  const byFolder = new Map<string, Session[]>();
  const groups = new Map<DayGroupId, Session[]>();
  for (const s of active) {
    if (s.pinned_at || nestedIds.has(s.id)) continue;
    const fid = effectiveFolder(s);
    if (fid) {
      byFolder.set(fid, [...(byFolder.get(fid) ?? []), s]);
    } else {
      const g = dayGroup(s.updated_at, now);
      groups.set(g, [...(groups.get(g) ?? []), s]);
    }
  }

  for (const folder of orderedFolders) {
    const roots = byFolder.get(folder.id) ?? [];
    if (options.searching && roots.length === 0) continue;
    const entries = expand(roots);
    result.push({
      id: `folder:${folder.id}`,
      label: folder.name,
      sessions: entries.map((e) => e.session),
      entries,
      folder,
    });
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
  return visible?.find((s) => s.id === urlId)
    ?? cached?.find((s) => s.id === urlId)
    ?? (remembered?.id === urlId ? remembered : null);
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

/** A folder name: spaces collapsed, not empty, not longer than the backend allows. */
export function validateFolderName(raw: string): { ok: true; name: string } | { ok: false; error: string } {
  const name = raw.split(/\s+/).filter(Boolean).join(" ");
  if (!name) return { ok: false, error: tr("chat.il_nome_cartella_non_puo_essere") };
  if ([...name].length > MAX_FOLDER_NAME) return { ok: false, error: tr("chat.il_nome_cartella_supera_i_caratteri", { max: MAX_FOLDER_NAME }) };
  return { ok: true, name };
}
