import { useState } from "react";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import type { KvRow } from "../lib/kvRows";
import { KeyValueEditor } from "./KeyValueEditor";

function StatefulKv({ initial, mask }: { initial: KvRow[]; mask?: string }) {
  const [rows, setRows] = useState(initial);
  return <KeyValueEditor idPrefix="env" label="Variabili" rows={rows} onChange={setRows} mask={mask} />;
}

describe("KeyValueEditor focus management", () => {
  it("moves focus to adjacent remove button and then to Add button when emptying rows via keyboard", async () => {
    const user = userEvent.setup();
    render(
      <StatefulKv
        initial={[
          { id: "r1", key: "A", value: "1" },
          { id: "r2", key: "B", value: "2" },
          { id: "r3", key: "C", value: "3" },
        ]}
      />,
    );

    // Delete middle row (row 2) -> focus moves to new row 2 (previously C)
    const remove2 = screen.getByRole("button", { name: "Rimuovi la riga 2" });
    remove2.focus();
    await user.keyboard("{Enter}");
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Rimuovi la riga 2" }));

    // Delete last row (row 2) -> focus moves to row 1
    await user.keyboard("{Enter}");
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Rimuovi la riga 1" }));

    // Delete final remaining row -> focus moves to Add button
    await user.keyboard("{Enter}");
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Aggiungi riga" }));
  });

  it("still focuses the value input when clicking Cambia on a masked secret row", async () => {
    const user = userEvent.setup();
    render(
      <StatefulKv
        mask="***"
        initial={[{ id: "s1", key: "API_KEY", value: "***", kept: "API_KEY" }]}
      />,
    );

    await user.click(screen.getByRole("button", { name: /Cambia il valore/i }));
    expect(document.activeElement).toBe(document.getElementById("env-v0"));
  });
});
