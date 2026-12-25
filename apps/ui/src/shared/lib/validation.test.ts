import { describe, expect, it } from "vitest";
import { hasErrors, type ValidationIssue } from "./validation";

describe("hasErrors", () => {
  it("returns false for empty lists and warning-only lists", () => {
    expect(hasErrors([])).toBe(false);
    expect(hasErrors([{ level: "warn" }, { level: "warn" }])).toBe(false);
  });

  it("returns true when any issue has level error", () => {
    const issues: (ValidationIssue & { field: string })[] = [
      { field: "name", level: "warn" },
      { field: "tools", level: "error" },
    ];
    expect(hasErrors(issues)).toBe(true);
  });
});
