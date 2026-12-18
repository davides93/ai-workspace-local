import { render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { forceLocale } from "../i18n/locale";
import { EmptyState, ErrorState, PageSkeleton, SkeletonLines } from "./states";

afterEach(() => forceLocale("it"));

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

describe("loading skeletons live regions", () => {
  it("SkeletonLines exposes sr-only localized loading text inside role=status and keeps skeletons aria-hidden", () => {
    const { container } = render(<SkeletonLines lines={3} />);
    const status = screen.getByRole("status", { name: "Caricamento" });

    const srText = within(status).getByText("Caricamento");
    expect(srText).toHaveClass("sr-only");
    expect(srText).not.toHaveAttribute("aria-hidden", "true");

    const skeletons = container.querySelectorAll(".skeleton");
    expect(skeletons).toHaveLength(3);
    for (const sk of skeletons) {
      expect(sk).toHaveAttribute("aria-hidden", "true");
    }
  });

  it("PageSkeleton exposes sr-only localized loading text inside role=status and keeps skeletons aria-hidden", () => {
    forceLocale("en");
    const { container } = render(<PageSkeleton />);
    const status = screen.getByRole("status", { name: "Loading" });

    const srText = within(status).getByText("Loading");
    expect(srText).toHaveClass("sr-only");
    expect(srText).not.toHaveAttribute("aria-hidden", "true");

    const skeletons = container.querySelectorAll(".skeleton");
    expect(skeletons.length).toBeGreaterThan(0);
    for (const sk of skeletons) {
      expect(sk).toHaveAttribute("aria-hidden", "true");
    }
  });
});
