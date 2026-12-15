import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { EmptyState, ErrorState } from "./states";

describe("EmptyState", () => {
  it("defaults to heading level 3 and supports levels 1, 2, and 3", () => {
    const { rerender } = render(<EmptyState title="Vuoto" />);
    expect(screen.getByRole("heading", { level: 3, name: "Vuoto" })).toBeInTheDocument();

    rerender(<EmptyState title="Pagina non trovata" headingLevel={1} />);
    expect(screen.getByRole("heading", { level: 1, name: "Pagina non trovata" })).toBeInTheDocument();

    rerender(<EmptyState title="Nessun risultato" headingLevel={2} />);
    expect(screen.getByRole("heading", { level: 2, name: "Nessun risultato" })).toBeInTheDocument();
  });
});

describe("ErrorState", () => {
  it("defaults to heading level 3 and supports levels 1, 2, and 3", () => {
    const { rerender } = render(<ErrorState title="Errore" error={new Error("boom")} />);
    expect(screen.getByRole("heading", { level: 3, name: "Errore" })).toBeInTheDocument();
    expect(screen.getByRole("alert")).toBeInTheDocument();

    rerender(<ErrorState title="Pagina non caricata" error={new Error("boom")} headingLevel={1} />);
    expect(screen.getByRole("heading", { level: 1, name: "Pagina non caricata" })).toBeInTheDocument();

    rerender(<ErrorState title="Sezione in errore" error={new Error("boom")} headingLevel={2} />);
    expect(screen.getByRole("heading", { level: 2, name: "Sezione in errore" })).toBeInTheDocument();
  });
});
