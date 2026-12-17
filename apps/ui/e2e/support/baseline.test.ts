import type { Result } from "axe-core";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { describe, expect, it } from "vitest";
import { isBlocking } from "./axe";
import { evaluateAgainstBaseline, loadBaseline, updateBaselineEntry, type A11yBaseline } from "./baseline";

function fakeViolation(id: string, impact: Result["impact"], nodeCount = 1): Result {
  return {
    id,
    impact,
    help: `Help for ${id}`,
    description: `Description for ${id}`,
    helpUrl: `https://example.com/${id}`,
    tags: ["wcag22aa"],
    nodes: Array.from({ length: nodeCount }, (_, i) => ({
      html: `<div id="n${i}"></div>`,
      target: [`#n${i}`],
      failureSummary: `Fix #n${i}`,
      any: [],
      all: [],
      none: [],
    })),
  };
}

describe("a11y blocking filter", () => {
  it("treats critical, serious, moderate, and minor impacts as blocking", () => {
    for (const impact of ["critical", "serious", "moderate", "minor"] as const) {
      expect(isBlocking(fakeViolation("rule", impact)), impact).toBe(true);
    }
  });
});

describe("a11y ratcheting baseline", () => {
  const key = { route: "/devices", viewport: "320x568", theme: "dark-oled" };

  it("passes when violations exactly match the baseline", () => {
    const baseline: A11yBaseline = {
      "/devices": { "320x568": { "dark-oled": { "landmark-unique": 1 } } },
    };
    const res = evaluateAgainstBaseline(baseline, key, [fakeViolation("landmark-unique", "moderate", 1)]);
    expect(res.ok).toBe(true);
  });

  it("fails when an unlisted violation appears", () => {
    const res = evaluateAgainstBaseline({}, key, [fakeViolation("target-size", "serious", 1)]);
    expect(res.ok).toBe(false);
    expect(res.unexpected).toHaveLength(1);
    expect(res.message).toContain("Unlisted accessibility violation");
    expect(res.message).toContain("target-size");
  });

  it("fails when a tracked violation exceeds its baseline node count", () => {
    const baseline: A11yBaseline = {
      "/devices": { "320x568": { "dark-oled": { "landmark-unique": 1 } } },
    };
    const res = evaluateAgainstBaseline(baseline, key, [fakeViolation("landmark-unique", "moderate", 2)]);
    expect(res.ok).toBe(false);
    expect(res.exceeded).toHaveLength(1);
    expect(res.message).toContain("found 2 node(s), baseline allows 1");
  });

  it("fails when a tracked violation disappears or decreases so debt only ratchets down", () => {
    const baseline: A11yBaseline = {
      "/devices": { "320x568": { "dark-oled": { "landmark-unique": 1 } } },
    };
    const res = evaluateAgainstBaseline(baseline, key, []);
    expect(res.ok).toBe(false);
    expect(res.stale).toHaveLength(1);
    expect(res.message).toContain("UPDATE_A11Y_BASELINE=1");
  });

  it("atomically updates and prunes baseline.json entries in sorted order", () => {
    const dir = mkdtempSync(path.join(tmpdir(), "aiw-a11y-baseline-"));
    const file = path.join(dir, "baseline.json");
    try {
      updateBaselineEntry(key, [fakeViolation("landmark-unique", "moderate", 1)], file);
      expect(loadBaseline(file)).toEqual({
        "/devices": { "320x568": { "dark-oled": { "landmark-unique": 1 } } },
      });

      // Resolving the violation prunes the empty route/viewport/theme branch.
      updateBaselineEntry(key, [], file);
      expect(loadBaseline(file)).toEqual({});
      expect(readFileSync(file, "utf8")).toBe("{}\n");
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});
