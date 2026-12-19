import { useState } from "react";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import type { Keyed } from "../../../shared/lib/keyedList";
import type { InputRow, Issue } from "../model/draft";
import { InputsEditor } from "./InputsEditor";

function StatefulInputs({ initial }: { initial: Keyed<InputRow>[] }) {
  const [rows, setRows] = useState(initial);
  return <InputsEditor rows={rows} setRows={setRows} issues={[]} />;
}

describe("InputsEditor ARIA associations", () => {
  it("links row key and value errors to their respective inputs via aria-describedby and aria-invalid", () => {
    const rows: Keyed<InputRow>[] = [
      { uid: 10, value: { key: "bad key", value: "{", json: true } },
    ];
    const issues: Issue[] = [
      { scope: "inputs", step: 0, field: "key", level: "error", message: "Chiave non valida" },
      { scope: "inputs", step: 0, field: "value", level: "error", message: "JSON non valido" },
    ];
    render(<InputsEditor rows={rows} setRows={vi.fn()} issues={issues} />);

    const keyInput = document.getElementById("in-10-key")!;
    const valueInput = document.getElementById("in-10-value")!;
    const keyErr = screen.getByText("Chiave non valida");
    const valueErr = screen.getByText("JSON non valido");

    expect(keyErr.id).toBe("in-10-err-0");
    expect(valueErr.id).toBe("in-10-err-1");
    expect(keyInput).toHaveAttribute("aria-invalid", "true");
    expect(keyInput).toHaveAttribute("aria-describedby", keyErr.id);
    expect(valueInput).toHaveAttribute("aria-invalid", "true");
    expect(valueInput).toHaveAttribute("aria-describedby", valueErr.id);
  });

  it("omits aria-invalid and aria-describedby when a row has no errors", () => {
    const rows: Keyed<InputRow>[] = [
      { uid: 20, value: { key: "folder", value: "/tmp", json: false } },
    ];
    render(<InputsEditor rows={rows} setRows={vi.fn()} issues={[]} />);

    const keyInput = document.getElementById("in-20-key")!;
    const valueInput = document.getElementById("in-20-value")!;
    expect(keyInput).not.toHaveAttribute("aria-invalid");
    expect(keyInput).not.toHaveAttribute("aria-describedby");
    expect(valueInput).not.toHaveAttribute("aria-invalid");
    expect(valueInput).not.toHaveAttribute("aria-describedby");
  });

  it("restores focus to adjacent remove buttons and then to Add input when removing rows via keyboard", async () => {
    const user = userEvent.setup();
    render(
      <StatefulInputs
        initial={[
          { uid: 1, value: { key: "first", value: "1", json: false } },
          { uid: 2, value: { key: "second", value: "2", json: false } },
        ]}
      />,
    );

    const removeFirst = screen.getByRole("button", { name: /Rimuovi l'input first/i });
    removeFirst.focus();
    await user.keyboard("{Enter}");
    expect(document.activeElement).toBe(screen.getByRole("button", { name: /Rimuovi l'input second/i }));

    await user.keyboard("{Enter}");
    expect(document.activeElement).toBe(screen.getByRole("button", { name: /Aggiungi input/i }));
  });
});
