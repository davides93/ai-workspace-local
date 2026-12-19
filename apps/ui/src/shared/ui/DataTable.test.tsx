import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { type Column, DataTable } from "./DataTable";

interface Row {
  id: string;
  name: string;
  reportUrl?: string;
}

const COLUMNS: Column<Row>[] = [
  { key: "name", header: "Nome", render: (r) => <b>{r.name}</b> },
  {
    key: "report",
    header: "Report",
    render: (r) => (r.reportUrl ? <a href={r.reportUrl}>Apri report</a> : "—"),
  },
];

const ROWS: Row[] = [
  { id: "base", name: "Prompt attuale", reportUrl: "#base" },
  { id: "v1", name: "Variante 1", reportUrl: "#v1" },
  { id: "v2", name: "Variante 2" },
];

describe("DataTable", () => {
  it("renders a region landmark by default and omits it when landmark={false} while keeping keyboard focus and table label", () => {
    const columns: Column<Row>[] = [{ key: "name", header: "Nome", render: (r) => r.name }];
    const { container, rerender } = render(
      <DataTable label="Acceleratori" columns={columns} rows={ROWS} rowKey={(r) => r.id} />,
    );
    const wrap = container.querySelector(".table-wrap") as HTMLElement;
    expect(wrap).toHaveAttribute("tabindex", "0");
    expect(wrap).toHaveAttribute("role", "region");
    expect(wrap).toHaveAttribute("aria-label", "Acceleratori");
    expect(screen.getByRole("table", { name: "Acceleratori" })).toBeInTheDocument();

    rerender(<DataTable label="Acceleratori" columns={columns} rows={ROWS} rowKey={(r) => r.id} landmark={false} />);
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
    const { container } = render(<DataTable label="Dataset" columns={columns} rows={ROWS} rowKey={(r) => r.id} />);
    const headers = [...container.querySelectorAll("thead th")];
    expect(headers).toHaveLength(3);
    expect(headers[0].textContent).toBe("Nome");
    expect(headers[0].querySelector(".sr-only")).toBeNull();
    expect(headers[1].querySelector(".sr-only")?.textContent).toBe("Azioni");
    expect(headers[2].querySelector(".sr-only")?.textContent).toBe("Altre azioni");
    expect(screen.getByRole("columnheader", { name: "Azioni" })).toBeInTheDocument();
    expect(screen.getByRole("columnheader", { name: "Altre azioni" })).toBeInTheDocument();
  });

  it("focuses clickable row buttons with Tab and activates them with Enter and Space", async () => {
    const user = userEvent.setup();
    const onRowClick = vi.fn();
    render(<DataTable label="Varianti" columns={COLUMNS} rows={ROWS} rowKey={(r) => r.id} onRowClick={onRowClick} />);

    // First Tab lands on the scrollable table-wrap region; second Tab lands on the first row button.
    await user.tab();
    await user.tab();

    const firstButton = screen.getByRole("button", { name: "Prompt attuale" });
    expect(firstButton).toHaveFocus();
    expect(firstButton).toHaveClass("table-row-action");
    expect(firstButton).not.toHaveAttribute("aria-label");

    await user.keyboard("{Enter}");
    expect(onRowClick).toHaveBeenCalledTimes(1);
    expect(onRowClick).toHaveBeenLastCalledWith(ROWS[0]);

    await user.keyboard(" ");
    expect(onRowClick).toHaveBeenCalledTimes(2);
    expect(onRowClick).toHaveBeenLastCalledWith(ROWS[0]);
  });

  it("invokes onRowClick once when clicking the cell button and supports full-row clicks", async () => {
    const user = userEvent.setup();
    const onRowClick = vi.fn();
    render(<DataTable label="Varianti" columns={COLUMNS} rows={ROWS} rowKey={(r) => r.id} onRowClick={onRowClick} />);

    await user.click(screen.getByRole("button", { name: "Variante 1" }));
    expect(onRowClick).toHaveBeenCalledTimes(1);
    expect(onRowClick).toHaveBeenLastCalledWith(ROWS[1]);

    // Clicking a non-interactive cell in the same row still triggers onRowClick.
    await user.click(screen.getByText("—"));
    expect(onRowClick).toHaveBeenCalledTimes(2);
    expect(onRowClick).toHaveBeenLastCalledWith(ROWS[2]);
  });

  it("does not invoke onRowClick when clicking a nested link inside a row", async () => {
    const user = userEvent.setup();
    const onRowClick = vi.fn();
    render(<DataTable label="Varianti" columns={COLUMNS} rows={ROWS} rowKey={(r) => r.id} onRowClick={onRowClick} />);

    const links = screen.getAllByRole("link", { name: "Apri report" });
    await user.click(links[1]);
    expect(onRowClick).not.toHaveBeenCalled();
  });

  it("filters interactive rows with isRowClickable", async () => {
    const user = userEvent.setup();
    const onRowClick = vi.fn();
    const { container } = render(
      <DataTable
        label="Varianti"
        columns={COLUMNS}
        rows={ROWS}
        rowKey={(r) => r.id}
        isRowClickable={(r) => r.id !== "base"}
        onRowClick={onRowClick}
      />,
    );

    expect(screen.queryByRole("button", { name: "Prompt attuale" })).toBeNull();
    expect(screen.getByRole("button", { name: "Variante 1" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Variante 2" })).toBeInTheDocument();

    const bodyRows = container.querySelectorAll("tbody tr");
    expect(bodyRows[0]).not.toHaveClass("clickable");
    expect(bodyRows[1]).toHaveClass("clickable");
    expect(bodyRows[2]).toHaveClass("clickable");

    await user.click(screen.getByText("Prompt attuale"));
    expect(onRowClick).not.toHaveBeenCalled();

    await user.click(screen.getByRole("button", { name: "Variante 1" }));
    expect(onRowClick).toHaveBeenCalledTimes(1);
    expect(onRowClick).toHaveBeenCalledWith(ROWS[1]);
  });

  it("applies aria-label only when rowActionLabel is provided", () => {
    render(
      <DataTable
        label="Varianti"
        columns={COLUMNS}
        rows={[ROWS[1]]}
        rowKey={(r) => r.id}
        onRowClick={vi.fn()}
        rowActionLabel={(r) => `Apri ${r.name}`}
      />,
    );

    const button = screen.getByRole("button", { name: "Apri Variante 1" });
    expect(button).toHaveAttribute("aria-label", "Apri Variante 1");
  });

  it("keeps read-only tables free of row buttons and clickable classes", () => {
    const { container } = render(<DataTable label="Solo lettura" columns={COLUMNS} rows={ROWS} rowKey={(r) => r.id} />);

    expect(screen.queryAllByRole("button")).toHaveLength(0);
    expect(container.querySelectorAll("tbody tr.clickable")).toHaveLength(0);
  });

  it("ignores row clicks while text is selected", async () => {
    const user = userEvent.setup();
    const onRowClick = vi.fn();
    const getSelectionSpy = vi
      .spyOn(window, "getSelection")
      .mockReturnValue({ toString: () => "Variante" } as Selection);
    try {
      render(<DataTable label="Varianti" columns={COLUMNS} rows={ROWS} rowKey={(r) => r.id} onRowClick={onRowClick} />);
      await user.click(screen.getByText("—"));
      expect(onRowClick).not.toHaveBeenCalled();
    } finally {
      getSelectionSpy.mockRestore();
    }
  });
});
