import { render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { BudgetSection } from "./BudgetSection";

describe("BudgetSection ARIA associations", () => {
  it("shares the visible error element ID and aria-invalid across all three budget inputs", () => {
    render(
      <BudgetSection
        agent={{ budget: { max_tokens: 0 } }}
        issues={[{ field: "budget", level: "error", message: "Inserisci valori maggiori di zero" }]}
        onChange={vi.fn()}
      />,
    );

    const alert = screen.getByRole("alert");
    expect(alert.id).toBeTruthy();
    expect(alert.textContent).toBe("Inserisci valori maggiori di zero");

    for (const id of ["ag-budget-tokens", "ag-budget-turns", "ag-budget-seconds"]) {
      const input = document.getElementById(id)!;
      expect(input).toHaveAttribute("aria-invalid", "true");
      const ids = (input.getAttribute("aria-describedby") ?? "").split(" ");
      expect(ids[0]).toBe(alert.id);
      expect(ids.length).toBe(2);
    }
  });

  it("omits the error ID when there is no budget error", () => {
    render(<BudgetSection agent={{}} issues={[]} onChange={vi.fn()} />);

    expect(screen.queryByRole("alert")).toBeNull();
    for (const id of ["ag-budget-tokens", "ag-budget-turns", "ag-budget-seconds"]) {
      const input = document.getElementById(id)!;
      expect(input).toHaveAttribute("aria-invalid", "false");
      const ids = (input.getAttribute("aria-describedby") ?? "").split(" ");
      expect(ids.length).toBe(1);
      expect(document.getElementById(ids[0])).not.toBeNull();
    }
  });
});
