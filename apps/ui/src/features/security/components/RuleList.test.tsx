import { render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { PolicyRule } from "../../../shared/api/types";
import type { Keyed } from "../../../shared/lib/keyedList";
import { globProblem } from "../model/glob";
import { checkRules } from "../model/policy";
import { RuleList } from "./RuleList";

describe("RuleList accessibility", () => {
  it("links field-specific errors to their inputs with aria-invalid and role=alert, and renders duplicate warnings with role=status", () => {
    const rows: Keyed<PolicyRule>[] = [
      { uid: 1, value: { tool: "", pattern: "[abc", action: "allow" } },
      { uid: 2, value: { tool: "shell", pattern: "git status*", action: "allow" } },
      { uid: 3, value: { tool: "shell", pattern: "git status*", action: "allow" } },
    ];
    const issues = checkRules(
      rows.map((r) => r.value),
      globProblem,
    );

    render(
      <RuleList
        rows={rows}
        issues={issues}
        marks={new Map()}
        onChange={vi.fn()}
        onMove={vi.fn()}
        onRemove={vi.fn()}
        focusUid={null}
      />,
    );

    const toolInput = document.getElementById("rule-tool-1")!;
    const patternInput = document.getElementById("rule-pat-1")!;
    const actionSelect = document.getElementById("rule-act-1")!;

    expect(toolInput).toHaveAttribute("aria-invalid", "true");
    const toolErrId = toolInput.getAttribute("aria-describedby")!;
    expect(toolErrId).toBeTruthy();
    const toolErr = document.getElementById(toolErrId)!;
    expect(toolErr).toHaveAttribute("role", "alert");
    expect(toolErr.textContent).toBeTruthy();

    expect(patternInput).toHaveAttribute("aria-invalid", "true");
    const patErrId = patternInput.getAttribute("aria-describedby")!;
    expect(patErrId).toBeTruthy();
    const patErr = document.getElementById(patErrId)!;
    expect(patErr).toHaveAttribute("role", "alert");
    expect(patErr.textContent).toContain("[abc");

    expect(actionSelect).not.toHaveAttribute("aria-invalid");

    // Duplicate rule warning on row 3 renders with role="status".
    const status = screen.getByRole("status");
    expect(status.id).toBe("rule-3-warn");
    expect(status.textContent).toContain("2");
  });
});
