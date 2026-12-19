// @vitest-environment jsdom
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { Button } from "./Button";

afterEach(cleanup);

describe("Button pending state", () => {
  it("sets disabled, aria-busy, pending class, and renders the spinner when pending is true", () => {
    render(
      <Button variant="primary" icon="play" pending>
        Esegui ora
      </Button>,
    );
    const btn = screen.getByRole("button", { name: "Esegui ora" });
    expect(btn).toBeDisabled();
    expect(btn).toHaveAttribute("aria-busy", "true");
    expect(btn).toHaveClass("is-pending");
    const spinner = btn.querySelector(".btn-spinner");
    expect(spinner).not.toBeNull();
    expect(spinner).toHaveAttribute("aria-hidden", "true");
    expect(btn.querySelector("svg")).toBeNull();
  });

  it("replaces visible label with pendingLabel while pending and preserves srSuffix", () => {
    const { rerender } = render(
      <Button variant="primary" icon="play" pending={false} pendingLabel="In esecuzione…" srSuffix="Report">
        Esegui ora
      </Button>,
    );
    const idle = screen.getByRole("button", { name: "Esegui ora Report" });
    expect(idle).not.toBeDisabled();
    expect(idle).not.toHaveAttribute("aria-busy");
    expect(idle.querySelector(".btn-spinner")).toBeNull();
    expect(idle.querySelector("svg")).not.toBeNull();

    rerender(
      <Button variant="primary" icon="play" pending pendingLabel="In esecuzione…" srSuffix="Report">
        Esegui ora
      </Button>,
    );
    const busy = screen.getByRole("button", { name: "In esecuzione… Report" });
    expect(busy).toBeDisabled();
    expect(busy).toHaveAttribute("aria-busy", "true");
    expect(busy.querySelector(".btn-spinner")).not.toBeNull();
  });
});
