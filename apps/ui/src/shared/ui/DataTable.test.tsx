import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { DataTable, type Column } from "./DataTable";

interface Row {
  id: string;
  name: string;
}

const rows: Row[] = [{ id: "1", name: "Uno" }];

describe("DataTable", () => {
  it("renders a region landmark by default and omits it when landmark={false} while keeping keyboard focus and table label", () => {
    const columns: Column<Row>[] = [{ key: "name", header: "Nome", render: (r) => r.name }];
    const { container, rerender } = render(
      <DataTable label="Acceleratori" columns={columns} rows={rows} rowKey={(r) => r.id} />,
    );
    const wrap = container.querySelector(".table-wrap") as HTMLElement;
    expect(wrap).toHaveAttribute("tabindex", "0");
    expect(wrap).toHaveAttribute("role", "region");
    expect(wrap).toHaveAttribute("aria-label", "Acceleratori");
    expect(screen.getByRole("table", { name: "Acceleratori" })).toBeInTheDocument();

    rerender(<DataTable label="Acceleratori" columns={columns} rows={rows} rowKey={(r) => r.id} landmark={false} />);
    expect(wrap).toHaveAttribute("tabindex", "0");
    expect(wrap).not.toHaveAttribute("role");
    expect(wrap).not.toHaveAttribute("aria-label");
    expect(screen.getByRole("table", { name: "Acceleratori" })).toBeInTheDocument();
  });

  it("renders sr-only headerLabel inside th when header is empty or omitted", () => {
    const columns: Column<Row>[] = [
      { key: "name", header: "Nome", render: (r) => r.name },
      { key: "empty", header: "", headerLabel: "Azioni", render: () => <button type="button">Elimina</button> },
      { key: "omitted", headerLabel: "Altre azioni", render: () => <button type="button">Copia</button> },
    ];
    const { container } = render(
      <DataTable label="Dataset" columns={columns} rows={rows} rowKey={(r) => r.id} />,
    );
    const headers = [...container.querySelectorAll("thead th")];
    expect(headers).toHaveLength(3);
    expect(headers[0].textContent).toBe("Nome");
    expect(headers[0].querySelector(".sr-only")).toBeNull();
    expect(headers[1].querySelector(".sr-only")?.textContent).toBe("Azioni");
    expect(headers[2].querySelector(".sr-only")?.textContent).toBe("Altre azioni");
    expect(screen.getByRole("columnheader", { name: "Azioni" })).toBeInTheDocument();
    expect(screen.getByRole("columnheader", { name: "Altre azioni" })).toBeInTheDocument();
  });
});
