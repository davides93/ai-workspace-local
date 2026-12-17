// @vitest-environment jsdom
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { BackLink, Button } from "./index";

afterEach(cleanup);

describe("accessible-name primitives", () => {
  it("BackLink keeps the visible label at the start of the accessible name with trailing sr-only context", () => {
    render(<BackLink to="/teams" label="Team" srSuffix="Back to teams" />);
    const link = screen.getByRole("link", { name: "Team — Back to teams" });
    expect(link).toHaveAttribute("href", "#/teams");
    expect(link).not.toHaveAttribute("aria-label");
    expect(link.querySelector(".sr-only")?.textContent).toBe("— Back to teams");
  });

  it("BackLink omits the sr-only span when srSuffix is not provided", () => {
    render(<BackLink to="/agents" label="Agents" />);
    const link = screen.getByRole("link", { name: "Agents" });
    expect(link.querySelector(".sr-only")).toBeNull();
  });

  it("Button appends srSuffix with a leading space so visible text stays first across dynamic states", () => {
    const { rerender } = render(<Button srSuffix="Ollama">Start</Button>);
    const btn = screen.getByRole("button", { name: "Start Ollama" });
    expect(btn).not.toHaveAttribute("aria-label");
    expect(btn.querySelector(".sr-only")?.textContent).toBe("Ollama");

    rerender(
      <Button disabled srSuffix="Ollama">
        Starting…
      </Button>,
    );
    expect(screen.getByRole("button", { name: "Starting… Ollama" })).toBeDisabled();
  });
});
