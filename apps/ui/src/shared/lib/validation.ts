/** Minimal shape shared by feature validation issues (`agents`, `teams`, `workflows`). */
export interface ValidationIssue {
  level: "error" | "warn";
}

/** True when at least one validation issue blocks saving. */
export const hasErrors = (issues: readonly ValidationIssue[]): boolean => issues.some((i) => i.level === "error");
