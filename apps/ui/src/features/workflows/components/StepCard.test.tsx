import { render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { Issue } from "../model/draft";
import type { StepDraft } from "../model/steps";
import { StepCard } from "./StepCard";
import { ConditionFields, type StepCatalog } from "./StepForms";

const emptyCatalog: StepCatalog = {
  workflows: [],
  agents: [],
  teams: [],
  profiles: [],
  tools: [],
};

describe("StepCard and ConditionFields accessibility", () => {
  it("links workflow-level idIssue to the step ID input via aria-describedby, aria-invalid, and role=alert", () => {
    const steps: StepDraft[] = [
      { id: "dup", kind: "approval", message: "Proceed?" },
      { id: "dup", kind: "approval", message: "Proceed again?" },
    ];
    const issues: Issue[] = [
      { scope: "steps", step: 1, field: "id", level: "error", message: "ID duplicato: dup" },
    ];

    render(
      <ol>
        <StepCard
          uid={42}
          index={1}
          steps={steps}
          catalog={emptyCatalog}
          inputKeys={[]}
          issues={issues}
          collapsed={false}
          onToggle={vi.fn()}
          onChange={vi.fn()}
          onKind={vi.fn()}
          onRename={vi.fn()}
          onMove={vi.fn()}
          onRemove={vi.fn()}
        />
      </ol>,
    );

    const idInput = document.getElementById("st-42-id")!;
    const alert = screen.getByRole("alert");
    expect(alert.id).toBe("st-42-id-issue");
    expect(alert).toHaveTextContent("ID duplicato: dup");
    expect(idInput).toHaveAttribute("aria-invalid", "true");
    expect(idInput).toHaveAttribute("aria-describedby", "st-42-id-issue");
  });

  it("wraps ConditionFields branch targets in FieldGroup fieldsets linked to live error and warning messages", () => {
    const condStep: Extract<StepDraft, { kind: "condition" }> = {
      id: "check",
      kind: "condition",
      if: "{{steps.scan.output}} contains pdf",
      then: ["missing"],
      else: [],
    };
    const otherStep: StepDraft = { id: "scan", kind: "approval", message: "Scan?" };
    const issues: Issue[] = [
      { scope: "steps", step: 1, field: "then", level: "error", message: "Il passo «missing» non esiste." },
      { scope: "steps", step: 1, field: "then", level: "warn", message: "Il ramo è vuoto." },
    ];

    render(
      <ConditionFields
        step={condStep}
        uid={7}
        issues={issues}
        catalog={emptyCatalog}
        before={[otherStep]}
        inputKeys={[]}
        others={[otherStep]}
        onChange={vi.fn()}
      />,
    );

    const alert = screen.getByRole("alert");
    const status = screen.getByRole("status");
    expect(alert.id).toBe("st-7-branch-err");
    expect(status.id).toBe("st-7-branch-warn");

    const groups = [
      screen.getByRole("group", { name: /Se vero/i }),
      screen.getByRole("group", { name: /Altrimenti/i }),
    ];
    for (const fieldset of groups) {
      expect(fieldset.tagName).toBe("FIELDSET");
      expect(fieldset).toHaveAttribute("aria-invalid", "true");
      expect(fieldset).toHaveAttribute("aria-describedby", "st-7-branch-err st-7-branch-warn");
    }
  });
});
