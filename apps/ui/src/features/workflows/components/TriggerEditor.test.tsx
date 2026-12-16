import { describe, expect, it, vi } from "vitest";
import { renderIn, screen } from "../../../test-utils/render";
import type { Issue } from "../model/draft";
import { TriggerEditor } from "./TriggerEditor";

describe("TriggerEditor ARIA associations", () => {
  it("applies aria-invalid and error aria-describedby to wf-interval via FieldContext", () => {
    const issues: Issue[] = [
      { scope: "trigger", field: "amount", level: "error", message: "Indica un intervallo maggiore di zero" },
    ];
    renderIn(
      <TriggerEditor
        trigger={{ kind: "interval", amount: 0, unit: "min" }}
        onChange={vi.fn()}
        issues={issues}
        workflowId="wf-1"
        savedSecret=""
        enabled={true}
      />,
    );

    const input = document.getElementById("wf-interval")!;
    const error = screen.getByRole("alert");
    expect(error.textContent).toBe("Indica un intervallo maggiore di zero");
    expect(input).toHaveAttribute("aria-invalid", "true");
    expect(input).toHaveAttribute("aria-describedby", error.id);
  });

  it("links the interval warning paragraph to wf-interval via aria-describedby", () => {
    const issues: Issue[] = [
      { scope: "trigger", field: "amount", level: "warn", message: "Intervallo molto frequente" },
    ];
    renderIn(
      <TriggerEditor
        trigger={{ kind: "interval", amount: 10, unit: "s" }}
        onChange={vi.fn()}
        issues={issues}
        workflowId="wf-1"
        savedSecret=""
        enabled={true}
      />,
    );

    const input = document.getElementById("wf-interval")!;
    const warn = screen.getByText("Intervallo molto frequente");
    expect(warn.id).toBe("wf-interval-warn");
    expect(input).not.toHaveAttribute("aria-invalid");
    expect(input).toHaveAttribute("aria-describedby", "wf-interval-warn");
  });
});
