import { describe, expect, it } from "vitest";
import type { Session, SessionFolder } from "../../../shared/api/types";
import { dayGroup, filterSessions, groupSessions, resolveOpenSession, validateFolderName, validateTitle } from "./sessions";

// Wednesday 4 November 2026, 15:00 local time.
const now = new Date(2026, 10, 4, 15, 0, 0);
const at = (dayOffset: number, hour = 10) => new Date(2026, 10, 4 + dayOffset, hour, 0, 0).toISOString();
const session = (id: string, title: string, updated: string, agent = "operator"): Session => ({ id, title, agent_id: agent, created_at: updated, updated_at: updated });
const folder = (id: string, name: string, position: number, collapsed = false): SessionFolder => ({
  id,
  name,
  position,
  collapsed,
  created_at: at(-5),
  updated_at: at(-5),
});

describe("dayGroup", () => {
  it("buckets by calendar day in local time", () => {
    expect(dayGroup(at(0, 0), now)).toBe("today");
    expect(dayGroup(at(0, 23), now)).toBe("today");
    expect(dayGroup(at(-1, 23), now)).toBe("yesterday");
    expect(dayGroup(at(-2), now)).toBe("week");
    expect(dayGroup(at(-6), now)).toBe("week");
    expect(dayGroup(at(-7), now)).toBe("older");
    expect(dayGroup(at(-90), now)).toBe("older");
  });
  it("counts a future date as today and an invalid one as older", () => {
    expect(dayGroup(at(2), now)).toBe("today");
    expect(dayGroup("boh", now)).toBe("older");
  });
});

describe("groupSessions", () => {
  const list = [
    session("a", "Vecchia", at(-30)),
    session("b", "Oggi 1", at(0, 9)),
    session("c", "Ieri", at(-1)),
    session("d", "Oggi 2", at(0, 14)),
    session("e", "Giorni fa", at(-3)),
  ];
  it("orders the groups Oggi, Ieri, Questa settimana, Prima and each group newest first", () => {
    const groups = groupSessions(list, now);
    expect(groups.map((g) => g.label)).toEqual(["Oggi", "Ieri", "Questa settimana", "Prima"]);
    expect(groups[0].sessions.map((s) => s.id)).toEqual(["d", "b"]);
  });
  it("leaves out empty groups and does not touch the input", () => {
    const only = [list[0]];
    expect(groupSessions(only, now).map((g) => g.id)).toEqual(["older"]);
    expect(groupSessions([], now)).toEqual([]);
    expect(list[0].id).toBe("a");
  });
  it("places pinned sessions first, archived sessions last, and nests child branches under their parent", () => {
    const parent: Session = { ...session("p", "Parent", at(-3)), pinned_at: at(0, 12) };
    const child: Session = { ...session("c", "Child branch", at(0, 13)), parent_id: "p" };
    const arch: Session = { ...session("z", "Archived", at(0, 14)), archived_at: at(0, 14) };
    const regular: Session = session("r", "Regular", at(0, 11));
    const groups = groupSessions([regular, arch, child, parent], now);
    expect(groups.map((g) => g.id)).toEqual(["pinned", "today", "archived"]);
    expect(groups[0].entries.map((e) => [e.session.id, e.nested])).toEqual([
      ["p", false],
      ["c", true],
    ]);
    expect(groups[1].sessions.map((s) => s.id)).toEqual(["r"]);
    expect(groups[2].sessions.map((s) => s.id)).toEqual(["z"]);
  });
  it("keeps a branch of a branch under its parent, and a cycle stays visible", () => {
    const parent = session("p", "Parent", at(-3));
    const child: Session = { ...session("c", "Child", at(0, 12)), parent_id: "p" };
    const grandchild: Session = { ...session("g", "Grandchild", at(0, 13)), parent_id: "c" };
    const groups = groupSessions([grandchild, child, parent], now);
    const entries = groups.flatMap((g) => g.entries.map((e) => [e.session.id, e.nested]));
    expect(entries).toEqual([
      ["p", false],
      ["c", true],
      ["g", true],
    ]);

    const loopA: Session = { ...session("a", "Loop A", at(0, 10)), parent_id: "b" };
    const loopB: Session = { ...session("b", "Loop B", at(0, 11)), parent_id: "a" };
    const loopIds = groupSessions([loopA, loopB], now).flatMap((g) => g.sessions.map((s) => s.id));
    expect(loopIds.sort()).toEqual(["a", "b"]);
  });
  it("orders folders after pinned and before date buckets, nests same-folder branches, and hides empty folders while searching", () => {
    const fWork = folder("f_work", "Lavoro", 1);
    const fHome = folder("f_home", "Casa", 0);
    const fEmpty = folder("f_empty", "Vuota", 2);
    const pinned: Session = { ...session("pin", "Fissata", at(-2)), pinned_at: at(0, 14), folder_id: "f_work" };
    const workParent: Session = { ...session("wp", "Report", at(-3)), folder_id: "f_work" };
    const workChild: Session = { ...session("wc", "Branch report", at(0, 12)), parent_id: "wp", folder_id: "f_work" };
    const homeChat: Session = { ...session("hc", "Spesa", at(-1)), folder_id: "f_home" };
    const ungrouped: Session = session("u", "Oggi libera", at(0, 11));
    const archived: Session = { ...session("ar", "Archiviata", at(0, 10)), archived_at: at(0, 10), folder_id: "f_home" };

    const groups = groupSessions([ungrouped, archived, workChild, workParent, homeChat, pinned], now, {
      folders: [fWork, fEmpty, fHome],
    });
    expect(groups.map((g) => g.id)).toEqual(["pinned", "folder:f_home", "folder:f_work", "folder:f_empty", "today", "archived"]);
    expect(groups[0].sessions.map((s) => s.id)).toEqual(["pin"]);
    expect(groups[1].sessions.map((s) => s.id)).toEqual(["hc"]);
    expect(groups[2].entries.map((e) => [e.session.id, e.nested])).toEqual([
      ["wp", false],
      ["wc", true],
    ]);
    expect(groups[3].sessions).toEqual([]);
    expect(groups[4].sessions.map((s) => s.id)).toEqual(["u"]);
    expect(groups[5].sessions.map((s) => s.id)).toEqual(["ar"]);

    // While searching, empty folders are hidden.
    const searched = groupSessions([workParent], now, { folders: [fWork, fEmpty, fHome], searching: true });
    expect(searched.map((g) => g.id)).toEqual(["folder:f_work"]);
  });
});

describe("resolveOpenSession", () => {
  const parent = session("p", "Parent", at(0));
  const child = session("c", "Branch", at(0, 12));
  it("opens a branch the sidebar search filtered out, from the unfiltered cache", () => {
    expect(resolveOpenSession("c", [parent], [parent, child], parent)).toMatchObject({ id: "c" });
  });
  it("does not reuse the parent when the url names another chat that is not cached", () => {
    expect(resolveOpenSession("c", [parent], [parent], parent)).toBeNull();
  });
  it("returns null when the url has no session", () => {
    expect(resolveOpenSession(null, [parent], [parent], parent)).toBeNull();
  });
});

describe("filterSessions", () => {
  const list = [session("a", "Riordino PDF in Downloads", at(0)), session("b", "Prenotazione sala", at(0), "browser")];
  const name = (id: string) => ({ operator: "Operatore", browser: "Navigatore" })[id];
  it("matches title words regardless of case and accents", () => {
    expect(filterSessions(list, "pdf downloads", name).map((s) => s.id)).toEqual(["a"]);
    expect(filterSessions(list, "SALA", name).map((s) => s.id)).toEqual(["b"]);
  });
  it("also matches the agent name", () => {
    expect(filterSessions(list, "navigatore", name).map((s) => s.id)).toEqual(["b"]);
  });
  it("returns everything for an empty query and nothing for a miss", () => {
    expect(filterSessions(list, "  ", name)).toBe(list);
    expect(filterSessions(list, "zzz", name)).toEqual([]);
  });
});

describe("validateTitle", () => {
  it("collapses spaces and rejects empty or oversized titles", () => {
    expect(validateTitle("  Nuovo   titolo \n")).toEqual({ ok: true, title: "Nuovo titolo" });
    expect(validateTitle("   ")).toMatchObject({ ok: false });
    expect(validateTitle("x".repeat(200))).toMatchObject({ ok: true });
    expect(validateTitle("x".repeat(201))).toMatchObject({ ok: false });
  });
});

describe("validateFolderName", () => {
  it("trims spaces and rejects empty or >80 char folder names", () => {
    expect(validateFolderName("  Lavoro  \n")).toEqual({ ok: true, name: "Lavoro" });
    expect(validateFolderName("   ")).toMatchObject({ ok: false });
    expect(validateFolderName("x".repeat(80))).toMatchObject({ ok: true });
    expect(validateFolderName("x".repeat(81))).toMatchObject({ ok: false });
  });
});
