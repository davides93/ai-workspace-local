import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import type { AuditEntry } from "../../../shared/api/types";
import { AuditTable } from "./AuditTable";

const ROWS: AuditEntry[] = [
  {
    id: "aud-1",
    ts: "2026-04-10T09:15:00Z",
    run_id: "run-1234567890",
    actor: "agent",
    action: "tool_call",
    tool: "shell",
    decision: "allow",
    detail: "ls -la",
  },
  {
    id: "aud-2",
    ts: "2026-04-10T09:16:00Z",
    actor: "user",
    action: "login",
    detail: "",
  },
];

describe("AuditTable", () => {
  it("sets explicit ARIA table roles on all table elements for populated rows", () => {
    const { container } = render(<AuditTable rows={ROWS} empty={<span>Nessuna voce</span>} />);

    const region = container.querySelector(".act-wrap");
    expect(region).toHaveAttribute("role", "region");
    expect(region).toHaveAttribute("tabindex", "0");

    const table = container.querySelector("table.act-table");
    expect(table).toHaveAttribute("role", "table");
    expect(screen.getByRole("table")).toBe(table);

    const thead = container.querySelector("thead");
    const tbody = container.querySelector("tbody");
    expect(thead).toHaveAttribute("role", "rowgroup");
    expect(tbody).toHaveAttribute("role", "rowgroup");
    expect(screen.getAllByRole("rowgroup")).toHaveLength(2);

    const headerRows = container.querySelectorAll("thead tr");
    expect(headerRows).toHaveLength(1);
    expect(headerRows[0]).toHaveAttribute("role", "row");

    const headers = container.querySelectorAll("thead th");
    expect(headers).toHaveLength(6);
    for (const th of headers) {
      expect(th).toHaveAttribute("role", "columnheader");
      expect(th).toHaveAttribute("scope", "col");
    }
    expect(screen.getAllByRole("columnheader")).toHaveLength(6);

    const bodyRows = container.querySelectorAll("tbody tr");
    expect(bodyRows).toHaveLength(ROWS.length);
    for (const tr of bodyRows) {
      expect(tr).toHaveAttribute("role", "row");
    }
    expect(screen.getAllByRole("row")).toHaveLength(1 + ROWS.length);

    const cells = container.querySelectorAll("tbody td");
    expect(cells).toHaveLength(ROWS.length * 6);
    for (const td of cells) {
      expect(td).toHaveAttribute("role", "cell");
      expect(td).toHaveAttribute("data-label");
    }
    expect(screen.getAllByRole("cell")).toHaveLength(ROWS.length * 6);
  });

  it("preserves explicit ARIA table roles in the empty state", () => {
    const { container } = render(<AuditTable rows={[]} empty={<span>Nessuna voce</span>} />);

    const table = container.querySelector("table.act-table");
    expect(table).toHaveAttribute("role", "table");

    const thead = container.querySelector("thead");
    const tbody = container.querySelector("tbody");
    expect(thead).toHaveAttribute("role", "rowgroup");
    expect(tbody).toHaveAttribute("role", "rowgroup");

    const emptyRow = container.querySelector("tbody tr.act-empty-row");
    expect(emptyRow).toHaveAttribute("role", "row");

    const emptyCell = container.querySelector("tbody tr.act-empty-row td.table-empty");
    expect(emptyCell).toHaveAttribute("role", "cell");
    expect(emptyCell).toHaveAttribute("colspan", "6");
    expect(emptyCell).toHaveTextContent("Nessuna voce");

    expect(screen.getAllByRole("columnheader")).toHaveLength(6);
    expect(screen.getAllByRole("row")).toHaveLength(2);
    expect(screen.getAllByRole("cell")).toHaveLength(1);
  });
});
