// @vitest-environment jsdom
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { Button } from "./Button";

afterEach(cleanup);

describe("Button pending state", () => {
  it("soft-disables with aria-disabled and aria-busy (omitting native disabled) and renders the spinner when pending is true", () => {
    render(
      <Button variant="primary" icon="play" pending>
        Esegui ora
      </Button>,
    );
    const btn = screen.getByRole("button", { name: "Esegui ora" });
    expect(btn).not.toBeDisabled();
    expect(btn).toHaveAttribute("aria-disabled", "true");
    expect(btn).toHaveAttribute("aria-busy", "true");
    expect(btn).toHaveClass("is-pending");
    const spinner = btn.querySelector(".btn-spinner");
    expect(spinner).not.toBeNull();
    expect(spinner).toHaveAttribute("aria-hidden", "true");
    expect(btn.querySelector("svg")).toBeNull();
  });

  it("replaces visible label with pendingLabel while pending and preserves srSuffix and focus", async () => {
    const user = userEvent.setup();
    const { rerender } = render(
      <Button variant="primary" icon="play" pending={false} pendingLabel="In esecuzione…" srSuffix="Report">
        Esegui ora
      </Button>,
    );
    const idle = screen.getByRole("button", { name: "Esegui ora Report" });
    expect(idle).not.toBeDisabled();
    expect(idle).not.toHaveAttribute("aria-disabled");
    expect(idle).not.toHaveAttribute("aria-busy");
    expect(idle.querySelector(".btn-spinner")).toBeNull();
    expect(idle.querySelector("svg")).not.toBeNull();

    await user.click(idle);
    expect(idle).toHaveFocus();

    rerender(
      <Button variant="primary" icon="play" pending pendingLabel="In esecuzione…" srSuffix="Report">
        Esegui ora
      </Button>,
    );
    const busy = screen.getByRole("button", { name: "In esecuzione… Report" });
    expect(busy).not.toBeDisabled();
    expect(busy).toHaveAttribute("aria-disabled", "true");
    expect(busy).toHaveAttribute("aria-busy", "true");
    expect(busy).toHaveFocus();
    expect(busy.querySelector(".btn-spinner")).not.toBeNull();
  });

  it("suppresses pointer, Enter, and Space activations and keeps focus while pending", async () => {
    const user = userEvent.setup();
    const onClick = vi.fn();
    render(
      <Button pending onClick={onClick}>
        Salva
      </Button>,
    );
    const btn = screen.getByRole("button", { name: "Salva" });
    btn.focus();
    expect(btn).toHaveFocus();

    await user.click(btn);
    await user.keyboard("{Enter}{ }");
    expect(onClick).not.toHaveBeenCalled();
    expect(btn).toHaveFocus();
  });

  it("blocks native form submission when a type='submit' button is pending", async () => {
    const user = userEvent.setup();
    const onSubmit = vi.fn((event: React.FormEvent) => event.preventDefault());
    render(
      <form onSubmit={onSubmit}>
        <Button type="submit" pending>
          Invia
        </Button>
      </form>,
    );
    const submitBtn = screen.getByRole("button", { name: "Invia" });
    submitBtn.focus();
    await user.click(submitBtn);
    await user.keyboard("{Enter}");
    expect(onSubmit).not.toHaveBeenCalled();
    expect(submitBtn).toHaveFocus();
  });

  it("keeps native disabled attribute when disabled is explicitly true", () => {
    render(<Button disabled>Non disponibile</Button>);
    const btn = screen.getByRole("button", { name: "Non disponibile" });
    expect(btn).toBeDisabled();
    expect(btn).not.toHaveAttribute("aria-disabled");
    expect(btn).not.toHaveAttribute("aria-busy");
  });
});
