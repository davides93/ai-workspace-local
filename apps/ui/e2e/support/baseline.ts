import {
  closeSync,
  existsSync,
  mkdirSync,
  openSync,
  readFileSync,
  renameSync,
  statSync,
  unlinkSync,
  writeFileSync,
} from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import type { Result } from "axe-core";
import { formatViolations } from "./axe";

export type RuleCounts = Record<string, number>;
export type ThemeBaseline = Record<string, RuleCounts>;
export type ViewportBaseline = Record<string, ThemeBaseline>;
export type A11yBaseline = Record<string, ViewportBaseline>;

export interface BaselineKey {
  route: string;
  viewport: string;
  theme: string;
}

export interface BaselineEvaluation {
  ok: boolean;
  unexpected: Result[];
  exceeded: { violation: Result; allowed: number; actual: number }[];
  stale: { ruleId: string; allowed: number; actual: number }[];
  message: string;
}

const here = path.dirname(fileURLToPath(import.meta.url));
export const DEFAULT_BASELINE_PATH = path.resolve(here, "..", "a11y", "baseline.json");

export function shouldUpdateBaseline(env: NodeJS.ProcessEnv = process.env): boolean {
  return env.UPDATE_A11Y_BASELINE === "1" || env.UPDATE_A11Y_BASELINE === "true";
}

export function loadBaseline(filePath = DEFAULT_BASELINE_PATH): A11yBaseline {
  if (!existsSync(filePath)) return {};
  const raw = readFileSync(filePath, "utf8").trim();
  if (!raw) return {};
  return JSON.parse(raw) as A11yBaseline;
}

export function sortBaseline(baseline: A11yBaseline): A11yBaseline {
  const out: A11yBaseline = {};
  for (const route of Object.keys(baseline).sort()) {
    const viewports = baseline[route];
    const sortedViewports: ViewportBaseline = {};
    for (const viewport of Object.keys(viewports).sort()) {
      const themes = viewports[viewport];
      const sortedThemes: ThemeBaseline = {};
      for (const theme of Object.keys(themes).sort()) {
        const rules = themes[theme];
        const sortedRules: RuleCounts = {};
        for (const ruleId of Object.keys(rules).sort()) {
          if (rules[ruleId] > 0) sortedRules[ruleId] = rules[ruleId];
        }
        if (Object.keys(sortedRules).length > 0) sortedThemes[theme] = sortedRules;
      }
      if (Object.keys(sortedThemes).length > 0) sortedViewports[viewport] = sortedThemes;
    }
    if (Object.keys(sortedViewports).length > 0) out[route] = sortedViewports;
  }
  return out;
}

export function countsFromViolations(violations: Result[]): RuleCounts {
  const counts: RuleCounts = {};
  for (const v of violations) {
    counts[v.id] = (counts[v.id] ?? 0) + v.nodes.length;
  }
  return counts;
}

export function evaluateAgainstBaseline(
  baseline: A11yBaseline,
  key: BaselineKey,
  violations: Result[],
): BaselineEvaluation {
  const expected: RuleCounts = baseline[key.route]?.[key.viewport]?.[key.theme] ?? {};
  const actualCounts = countsFromViolations(violations);
  const byId = new Map<string, Result>();
  for (const v of violations) byId.set(v.id, v);

  const unexpected: Result[] = [];
  const exceeded: { violation: Result; allowed: number; actual: number }[] = [];
  const stale: { ruleId: string; allowed: number; actual: number }[] = [];

  for (const [ruleId, actual] of Object.entries(actualCounts)) {
    const allowed = expected[ruleId];
    const violation = byId.get(ruleId)!;
    if (allowed === undefined) {
      unexpected.push(violation);
    } else if (actual > allowed) {
      exceeded.push({ violation, allowed, actual });
    }
  }

  for (const [ruleId, allowed] of Object.entries(expected)) {
    const actual = actualCounts[ruleId] ?? 0;
    if (actual < allowed) {
      stale.push({ ruleId, allowed, actual });
    }
  }

  const label = `${key.route} | ${key.viewport} | ${key.theme}`;
  const parts: string[] = [];

  if (unexpected.length > 0) {
    parts.push(`Unlisted accessibility violation(s) on ${label}:\n${formatViolations(unexpected)}`);
  }
  if (exceeded.length > 0) {
    const lines = exceeded.map(
      ({ violation, allowed, actual }) =>
        `  - ${violation.id}: found ${actual} node(s), baseline allows ${allowed}\n${formatViolations([violation])}`,
    );
    parts.push(`Accessibility violation count exceeded baseline on ${label}:\n${lines.join("\n")}`);
  }
  if (stale.length > 0) {
    const lines = stale.map(
      ({ ruleId, allowed, actual }) => `  - ${ruleId}: baseline allows ${allowed} node(s), but only ${actual} found`,
    );
    parts.push(
      `Stale accessibility baseline entries on ${label} (violations were fixed!):\n${lines.join("\n")}\nRun with UPDATE_A11Y_BASELINE=1 to ratchet apps/ui/e2e/a11y/baseline.json down.`,
    );
  }

  return {
    ok: parts.length === 0,
    unexpected,
    exceeded,
    stale,
    message: parts.join("\n\n"),
  };
}

function sleepSync(ms: number): void {
  Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, ms);
}

function withFileLock<T>(lockPath: string, fn: () => T): T {
  const deadline = Date.now() + 15_000;
  let fd: number | undefined;
  while (fd === undefined) {
    try {
      fd = openSync(lockPath, "wx");
    } catch (err) {
      const code = (err as NodeJS.ErrnoException).code;
      if (code !== "EEXIST") throw err;
      try {
        const st = statSync(lockPath);
        if (Date.now() - st.mtimeMs > 30_000) unlinkSync(lockPath);
      } catch {
        /* lock released concurrently */
      }
      if (Date.now() > deadline) throw new Error(`Timed out waiting for baseline lock ${lockPath}`);
      sleepSync(20);
    }
  }
  try {
    return fn();
  } finally {
    closeSync(fd);
    try {
      unlinkSync(lockPath);
    } catch {
      /* already removed */
    }
  }
}

export function updateBaselineEntry(key: BaselineKey, violations: Result[], filePath = DEFAULT_BASELINE_PATH): void {
  mkdirSync(path.dirname(filePath), { recursive: true });
  const lockPath = `${filePath}.lock`;
  withFileLock(lockPath, () => {
    const baseline = loadBaseline(filePath);
    const counts = countsFromViolations(violations);

    if (Object.keys(counts).length === 0) {
      if (baseline[key.route]?.[key.viewport]) {
        delete baseline[key.route][key.viewport][key.theme];
      }
    } else {
      baseline[key.route] ??= {};
      baseline[key.route][key.viewport] ??= {};
      baseline[key.route][key.viewport][key.theme] = counts;
    }

    const sorted = sortBaseline(baseline);
    const tmpPath = `${filePath}.${process.pid}.${Date.now()}.tmp`;
    writeFileSync(tmpPath, `${JSON.stringify(sorted, null, 2)}\n`, "utf8");
    renameSync(tmpPath, filePath);
  });
}
