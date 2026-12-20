import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { LiveStatus } from "./LiveStatus";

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
