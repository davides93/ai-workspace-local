import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { LiveAlert, LiveStatus } from "./LiveStatus";

describe("LiveStatus", () => {
  it("renders a persistently mounted polite atomic status region hidden with sr-only by default", () => {
    const { rerender } = render(<LiveStatus message="" />);
    const region = screen.getByRole("status");

    expect(region).toHaveAttribute("aria-live", "polite");
    expect(region).toHaveAttribute("aria-atomic", "true");
    expect(region).toHaveClass("sr-only");
    expect(region).toHaveTextContent("");

    rerender(<LiveStatus message="3 risultati trovati" />);
    expect(screen.getByRole("status")).toBe(region);
    expect(region).toHaveTextContent("3 risultati trovati");
  });

  it("supports visible inline rendering without sr-only", () => {
    render(
      <LiveStatus visible className="inline-note">
        Salvato
      </LiveStatus>,
    );
    const region = screen.getByRole("status");

    expect(region).not.toHaveClass("sr-only");
    expect(region).toHaveClass("inline-note");
    expect(region).toHaveTextContent("Salvato");
  });
});

describe("LiveAlert", () => {
  it("renders a persistently mounted assertive atomic alert region hidden with sr-only by default", () => {
    const { rerender } = render(<LiveAlert message="" />);
    const region = screen.getByRole("alert");

    expect(region).toHaveAttribute("aria-live", "assertive");
    expect(region).toHaveAttribute("aria-atomic", "true");
    expect(region).toHaveClass("sr-only");
    expect(region).toHaveTextContent("");

    rerender(<LiveAlert message="Connessione persa" />);
    expect(screen.getByRole("alert")).toBe(region);
    expect(region).toHaveTextContent("Connessione persa");
  });

  it("supports visible inline rendering without sr-only", () => {
    render(
      <LiveAlert visible className="field-error">
        Token non valido
      </LiveAlert>,
    );
    const region = screen.getByRole("alert");

    expect(region).not.toHaveClass("sr-only");
    expect(region).toHaveClass("field-error");
    expect(region).toHaveTextContent("Token non valido");
  });
});
