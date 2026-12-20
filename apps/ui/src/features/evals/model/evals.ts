import type { EvalGraderSpec, EvalReport, EvalSuite, EvalTask, EvalTaskResult } from "../../../shared/api/types";
import { t } from "../../../shared/i18n";
import { formatFixed } from "../../../shared/lib/format";
import { validateJsonSchema } from "../../../shared/lib/jsonSchema";

/** The report is still being filled in: the page polls it. */
export const isRunning = (r: Pick<EvalReport, "status">): boolean => r.status === "running";

/** Poll interval of the reports, used only while one of them is still going. */
export const EVAL_POLL_MS = 2_000;

/** Longest repeat the engine accepts. */
export const MAX_REPEAT = 50;

/** Longest timeout for a task or command grader (seconds). */
export const MAX_EVAL_TIMEOUT_S = 3600;

/** All six grader kinds supported by `EvalGraderSpec` (`crates/aiw-eval/src/suite.rs`). */
export const EVAL_GRADER_KINDS = [
  "file_exists",
  "file_contains",
  "output_matches",
  "json_schema",
  "command",
  "judge",
] as const;

export type EvalGraderKind = (typeof EVAL_GRADER_KINDS)[number];

const GRADER_KIND_SET = new Set<string>(EVAL_GRADER_KINDS);
const EVAL_ID_RE = /^[A-Za-z0-9_-][A-Za-z0-9_.-]{0,63}$/;

/** Default grader template for each of the six grader kinds. */
export function blankGrader(kind: EvalGraderKind): EvalGraderSpec {
  switch (kind) {
    case "file_exists":
      return { kind: "file_exists", path: "" };
    case "file_contains":
      return { kind: "file_contains", path: "", pattern: "" };
    case "output_matches":
      return { kind: "output_matches", pattern: "" };
    case "json_schema":
      return { kind: "json_schema", schema: { type: "object", properties: {} } };
    case "command":
      return { kind: "command", run: "", expect_exit: 0 };
    case "judge":
      return { kind: "judge", criteria: "" };
  }
}

/** Creates a new task with a unique id. */
export function blankTask(existingIds: readonly string[]): EvalTask {
  const used = new Set(existingIds);
  let id = "task-1";
  for (let n = 1; used.has(id); n++) id = `task-${n}`;
  return { id, prompt: "", graders: [blankGrader("file_exists")] };
}

/** Pass rate or score as a percentage of the unit: 0.756 → "76%". */
export const pct = (ratio: number): string => `${Math.round(ratio * 100)}%`;

/** A blank suite to start from in the editor. */
export function blankSuite(id = "nuova-suite"): EvalSuite {
  return {
    id,
    name: t("evals.blank_suite_name"),
    tasks: [
      { id: "primo-task", prompt: t("evals.blank_suite_prompt"), graders: [{ kind: "file_exists", path: "note.md" }] },
    ],
  };
}

/** The suite as the editor shows it. */
export const suiteText = (s: EvalSuite): string => JSON.stringify(s, null, 2);

export type ParsedSuite = { suite: EvalSuite; error?: undefined } | { suite?: undefined; error: string };

/**
 * Reads the editor text: checks JSON syntax, object root, and non-empty `id`.
 * Full structural and reference validation is performed by `validateSuite`.
 */
export function parseSuiteText(text: string): ParsedSuite {
  let v: unknown;
  try {
    v = JSON.parse(text);
  } catch (e) {
    return { error: t("evals.json_invalid", { error: e instanceof Error ? e.message : String(e) }) };
  }
  if (typeof v !== "object" || v === null || Array.isArray(v)) return { error: t("evals.suite_not_object") };
  const id = (v as { id?: unknown }).id;
  if (typeof id !== "string" || !id.trim()) return { error: t("evals.suite_missing_id") };
  return { suite: v as EvalSuite };
}

export interface EvalValidationContext {
  agents?: readonly string[];
  profiles?: readonly string[];
}

export interface EvalIssue {
  /** Dotted path of the field (e.g. `id`, `tasks.0.prompt`, `tasks.0.graders.1.pattern`). */
  path: string;
  message: string;
}

function isSafeRelativePath(path: string): boolean {
  const trimmed = path.trim();
  if (!trimmed) return false;
  if (trimmed.startsWith("/") || trimmed.startsWith("\\") || /^[A-Za-z]:/.test(trimmed)) return false;
  const parts = trimmed.split(/[\\/]+/);
  return parts.some((p) => p !== "" && p !== ".") && !parts.includes("..");
}

function regexProblem(pattern: string): string | null {
  try {
    new RegExp(pattern);
    return null;
  } catch (e) {
    return e instanceof Error ? e.message : String(e);
  }
}

/**
 * Client-side validation of an eval suite before saving: checks suite metadata, task IDs, non-empty prompts,
 * starting file paths, known grader kinds, required grader fields, and agent/profile references.
 */
export function validateSuite(suite: EvalSuite, ctx: EvalValidationContext = {}): EvalIssue[] {
  const issues: EvalIssue[] = [];
  const add = (path: string, message: string) => issues.push({ path, message });
  const hasAgents = (ctx.agents?.length ?? 0) > 0;
  const hasProfiles = (ctx.profiles?.length ?? 0) > 0;

  if (typeof suite.id !== "string" || !suite.id.trim()) {
    add("id", t("evals.suite_missing_id"));
  } else if (!EVAL_ID_RE.test(suite.id)) {
    add("id", t("evals.v_suite_id_invalid"));
  }
  if (typeof suite.name !== "string" || !suite.name.trim()) {
    add("name", t("evals.v_suite_name"));
  }
  if (suite.agent && hasAgents && !ctx.agents!.includes(suite.agent)) {
    add("agent", t("evals.v_agent_unknown", { agent: suite.agent }));
  }
  if (suite.profile && hasProfiles && !ctx.profiles!.includes(suite.profile)) {
    add("profile", t("evals.v_profile_unknown", { profile: suite.profile }));
  }

  const tasks = Array.isArray(suite.tasks) ? suite.tasks : [];
  if (tasks.length === 0) {
    add("tasks", t("evals.v_tasks_empty"));
    return issues;
  }

  const seenTaskIds = new Set<string>();
  tasks.forEach((task, ti) => {
    const tp = `tasks.${ti}`;
    const id = typeof task.id === "string" ? task.id.trim() : "";
    const label = id || `#${ti + 1}`;
    if (!id) {
      add(`${tp}.id`, t("evals.v_task_id_empty", { n: ti + 1 }));
    } else if (!EVAL_ID_RE.test(id)) {
      add(`${tp}.id`, t("evals.v_task_id_invalid", { id }));
    } else if (seenTaskIds.has(id)) {
      add(`${tp}.id`, t("evals.v_task_id_dup", { id }));
    } else {
      seenTaskIds.add(id);
    }

    if (typeof task.prompt !== "string" || !task.prompt.trim()) {
      add(`${tp}.prompt`, t("evals.v_task_prompt", { id: label }));
    }
    if (task.agent && hasAgents && !ctx.agents!.includes(task.agent)) {
      add(`${tp}.agent`, t("evals.v_agent_unknown", { agent: task.agent }));
    }
    if (task.profile && hasProfiles && !ctx.profiles!.includes(task.profile)) {
      add(`${tp}.profile`, t("evals.v_profile_unknown", { profile: task.profile }));
    }
    if (
      task.timeout_s !== undefined &&
      (!Number.isInteger(task.timeout_s) || task.timeout_s < 1 || task.timeout_s > MAX_EVAL_TIMEOUT_S)
    ) {
      add(`${tp}.timeout_s`, t("evals.v_timeout_range", { max: MAX_EVAL_TIMEOUT_S }));
    }
    if (task.files && typeof task.files === "object") {
      for (const filePath of Object.keys(task.files)) {
        if (!isSafeRelativePath(filePath)) {
          add(`${tp}.files`, t("evals.v_file_path", { path: filePath }));
        }
      }
    }

    const graders = Array.isArray(task.graders) ? task.graders : [];
    if (graders.length === 0) {
      add(`${tp}.graders`, t("evals.v_graders_empty", { id: label }));
      return;
    }

    graders.forEach((g, gi) => {
      const gp = `${tp}.graders.${gi}`;
      const kind = typeof g?.kind === "string" ? g.kind : "";
      if (!GRADER_KIND_SET.has(kind)) {
        add(`${gp}.kind`, t("evals.v_grader_kind", { kind: kind || "?" }));
        return;
      }
      switch (kind as EvalGraderKind) {
        case "file_exists": {
          const p = typeof g.path === "string" ? g.path : "";
          if (!isSafeRelativePath(p)) add(`${gp}.path`, t("evals.v_grader_path"));
          break;
        }
        case "file_contains": {
          const p = typeof g.path === "string" ? g.path : "";
          if (!isSafeRelativePath(p)) add(`${gp}.path`, t("evals.v_grader_path"));
          const pat = typeof g.pattern === "string" ? g.pattern : "";
          if (!pat.trim()) add(`${gp}.pattern`, t("evals.v_grader_pattern_empty"));
          else {
            const err = regexProblem(pat);
            if (err) add(`${gp}.pattern`, t("evals.v_grader_pattern_invalid", { error: err }));
          }
          break;
        }
        case "output_matches": {
          const pat = typeof g.pattern === "string" ? g.pattern : "";
          if (!pat.trim()) add(`${gp}.pattern`, t("evals.v_grader_pattern_empty"));
          else {
            const err = regexProblem(pat);
            if (err) add(`${gp}.pattern`, t("evals.v_grader_pattern_invalid", { error: err }));
          }
          break;
        }
        case "json_schema": {
          const schemaErr = validateJsonSchema(g.schema);
          if (schemaErr) add(`${gp}.schema`, t("evals.v_grader_schema", { error: schemaErr }));
          break;
        }
        case "command": {
          const run = typeof g.run === "string" ? g.run : "";
          if (!run.trim()) add(`${gp}.run`, t("evals.v_grader_run"));
          if (g.expect_exit !== undefined && (typeof g.expect_exit !== "number" || !Number.isInteger(g.expect_exit))) {
            add(`${gp}.expect_exit`, t("evals.v_grader_exit"));
          }
          if (
            g.timeout_s !== undefined &&
            (typeof g.timeout_s !== "number" ||
              !Number.isInteger(g.timeout_s) ||
              g.timeout_s < 1 ||
              g.timeout_s > MAX_EVAL_TIMEOUT_S)
          ) {
            add(`${gp}.timeout_s`, t("evals.v_timeout_range", { max: MAX_EVAL_TIMEOUT_S }));
          }
          break;
        }
        case "judge": {
          const criteria = typeof g.criteria === "string" ? g.criteria : "";
          if (!criteria.trim()) add(`${gp}.criteria`, t("evals.v_grader_criteria"));
          if (typeof g.profile === "string" && g.profile && hasProfiles && !ctx.profiles!.includes(g.profile)) {
            add(`${gp}.profile`, t("evals.v_profile_unknown", { profile: g.profile }));
          }
          if (
            g.threshold !== undefined &&
            (typeof g.threshold !== "number" || !Number.isFinite(g.threshold) || g.threshold < 0 || g.threshold > 1)
          ) {
            add(`${gp}.threshold`, t("evals.v_grader_threshold"));
          }
          break;
        }
      }
    });
  });

  return issues;
}

/** What the attempts of one task add up to. */
export interface TaskRow {
  task_id: string;
  attempts: number;
  passed: number;
  pass_rate: number;
  score: number;
  avg_tokens: number;
  avg_duration_ms: number;
  results: EvalTaskResult[];
}

/** One row per task, in the order the report ran them; the attempts are averaged. */
export function taskRows(report: Pick<EvalReport, "tasks">): TaskRow[] {
  const byTask = new Map<string, EvalTaskResult[]>();
  for (const t of report.tasks) byTask.set(t.task_id, [...(byTask.get(t.task_id) ?? []), t]);
  return [...byTask].map(([task_id, results]) => {
    const n = results.length;
    const passed = results.filter((r) => r.passed).length;
    const mean = (f: (r: EvalTaskResult) => number) => results.reduce((s, r) => s + f(r), 0) / n;
    return {
      task_id,
      attempts: n,
      passed,
      pass_rate: passed / n,
      score: mean((r) => r.score),
      avg_tokens: mean((r) => r.tokens),
      avg_duration_ms: mean((r) => r.duration_ms),
      results,
    };
  });
}

/** How far along a running report is: attempts done out of the total (tasks × repeat). */
export function progress(
  report: Pick<EvalReport, "tasks" | "repeat">,
  suite: Pick<EvalSuite, "tasks"> | undefined,
): { done: number; total: number | null } {
  return { done: report.tasks.length, total: suite ? suite.tasks.length * report.repeat : null };
}

/** Who the report was made with: the agent and profile asked for, if any. */
export function reportWho(r: Pick<EvalReport, "agent" | "profile">): string {
  return [r.agent, r.profile].filter(Boolean).join(" · ") || t("evals.suite_defaults");
}

export type DeltaTone = "better" | "worse" | "same";

export const deltaTone = (delta: number | null | undefined, epsilon = 0.005): DeltaTone | null =>
  delta === null || delta === undefined ? null : delta > epsilon ? "better" : delta < -epsilon ? "worse" : "same";

/** Signed difference of two ratios in percentage points: "+25 pt", "−10 pt", "0 pt". */
export function pointsDelta(delta: number | null | undefined): string {
  if (delta === null || delta === undefined) return "—";
  const p = Math.round(delta * 100);
  return p === 0 ? "0 pt" : `${p > 0 ? "+" : "−"}${Math.abs(p)} pt`;
}

/** Signed difference of two scores: "+0,50", "−0,12". */
export function scoreDelta(delta: number | null | undefined): string {
  if (delta === null || delta === undefined) return "—";
  const v = Math.round(delta * 100) / 100;
  return v === 0 ? formatFixed(0, 2) : `${v > 0 ? "+" : "−"}${formatFixed(Math.abs(v), 2)}`;
}

/** Reports of the same suite as `report` that can be compared with it, most recent first. */
export const comparableWith = (report: EvalReport, all: EvalReport[]): EvalReport[] =>
  all.filter((r) => r.id !== report.id && r.suite_id === report.suite_id && r.tasks.length > 0);
