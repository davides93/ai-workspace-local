import { describe, expect, it } from "vitest";
import { groupLabel, hasNavigation, navGroups, routeLabel, visibleRoutes, visibleTabRoutes } from "./navigation";
import { resolveRoute } from "./router";
import { type AppRoute, GROUPS, ROUTES, type RouteId } from "./routes";

const ids = (rs: { id: string }[]) => rs.map((r) => r.id);
const routeById = (id: RouteId): AppRoute => ROUTES.find((r) => r.id === id)!;

describe("visibleRoutes", () => {
  it("shows the five simple sections in simple mode", () => {
    expect(ids(visibleRoutes(ROUTES, "simple"))).toEqual(["home", "chat", "agents", "models", "settings"]);
  });
  it("shows the whole table in developer mode", () => {
    expect(visibleRoutes(ROUTES, "developer")).toEqual(ROUTES);
    expect(ROUTES).toHaveLength(19);
  });
  it("keeps every route in the table and resolvable by URL (the shell, not the table, redirects in simple mode)", () => {
    expect(ids(visibleRoutes(ROUTES, "simple"))).not.toContain("runtimes");
    expect(resolveRoute(ROUTES, "#/runtimes")?.route.id).toBe("runtimes");
    expect(resolveRoute(ROUTES, "#/security/policy")?.route.id).toBe("security");
    expect(resolveRoute(ROUTES, "#/settings")?.route.id).toBe("settings");
  });
  it("marks exactly the five promised sections as simple", () => {
    expect(ROUTES.filter((r) => r.simple).map((r) => r.id)).toEqual(["home", "chat", "agents", "models", "settings"]);
  });
});

describe("labels", () => {
  it("uses the plainer names in simple mode only", () => {
    expect(routeLabel(routeById("chat"), "simple")).toBe("Chat");
    expect(routeLabel(routeById("chat"), "developer")).toBe("Workspace");
    expect(routeLabel(routeById("agents"), "simple")).toBe("Assistenti");
    expect(routeLabel(routeById("agents"), "developer")).toBe("Agenti");
    expect(routeLabel(routeById("models"), "developer")).toBe("Modelli");
  });
  it("renames the inference group in simple mode", () => {
    const g = GROUPS.find((x) => x.id === "inference")!;
    expect(groupLabel(g, "simple")).not.toMatch(/inferenza/i);
    expect(groupLabel(g, "developer")).toBe("Inferenza");
  });
});

describe("hasNavigation", () => {
  it("is true in both simple mode (5 destinations) and developer mode", () => {
    expect(hasNavigation(ROUTES, "simple")).toBe(true);
    expect(hasNavigation(ROUTES, "developer")).toBe(true);
  });
});

describe("visibleTabRoutes", () => {
  it("keeps the simple tab bar entries in tab order", () => {
    expect(ids(visibleTabRoutes(ROUTES, "simple"))).toEqual(["home", "chat", "models"]);
  });
  it("keeps the four tabs in developer mode, without Insegna (it is in Altro)", () => {
    expect(ids(visibleTabRoutes(ROUTES, "developer"))).toEqual(["home", "chat", "models", "runtimes"]);
  });
});

describe("navGroups", () => {
  it("keeps the non-empty groups for the five simple sections", () => {
    const simple = navGroups(GROUPS, ROUTES, "simple");
    expect(simple.map((g) => g.group.id)).toEqual(["overview", "work", "inference", "control"]);
    expect(simple.flatMap((g) => g.routes.map((r) => r.id))).toEqual(["home", "chat", "agents", "models", "settings"]);
  });
  it("keeps every group in developer mode, with every route", () => {
    const all = navGroups(GROUPS, ROUTES, "developer");
    expect(all).toHaveLength(GROUPS.length);
    expect(all.flatMap((g) => g.routes)).toHaveLength(ROUTES.length);
  });
  it("gives the first group no label", () => {
    expect(navGroups(GROUPS, ROUTES, "developer")[0].label).toBeUndefined();
  });
  it("defines a distinct icon for every group in GROUPS", () => {
    const icons = GROUPS.map((g) => g.icon);
    expect(icons.every((icon) => typeof icon === "string" && icon.length > 0)).toBe(true);
    expect(new Set(icons).size).toBe(GROUPS.length);
  });
});

describe("Insegna and Addestramento", () => {
  it("are developer sections: not in the simple interface", () => {
    const simple = ids(visibleRoutes(ROUTES, "simple"));
    expect(simple).not.toContain("teach");
    expect(simple).not.toContain("training");
  });
  it("show up in developer mode, Insegna right after the agents", () => {
    const all = ids(visibleRoutes(ROUTES, "developer"));
    expect(all).toContain("training");
    expect(all.indexOf("teach")).toBe(all.indexOf("agents") + 1);
    expect(routeLabel(routeById("teach"), "developer")).toBe("Insegna");
    expect(routeLabel(routeById("training"), "developer")).toBe("Addestramento");
  });
  it("open by URL in either mode", () => {
    expect(resolveRoute(ROUTES, "#/teach")?.route.id).toBe("teach");
    expect(resolveRoute(ROUTES, "#/training/jobs")?.route.id).toBe("training");
  });
  it("never has more than four tabs, so that Altro always fits", () => {
    for (const mode of ["simple", "developer"] as const) {
      const tabs = visibleTabRoutes(ROUTES, mode);
      expect(tabs.length).toBeLessThanOrEqual(4);
      expect(new Set(tabs.map((r) => r.id)).size).toBe(tabs.length);
    }
  });
});
