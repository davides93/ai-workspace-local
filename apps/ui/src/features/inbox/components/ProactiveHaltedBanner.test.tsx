import { describe, expect, it, vi } from "vitest";
import { renderIn, screen, within } from "../../../test-utils/render";
import { ProactiveHaltedBanner } from "./ProactiveHaltedBanner";

describe("ProactiveHaltedBanner", () => {
  it("keeps LiveStatus outside the interactive halted banner and calls onResume when clicked", async () => {
    const onResume = vi.fn();
    const { container, user } = renderIn(<ProactiveHaltedBanner disabled={false} onResume={onResume} />);

    const banner = container.querySelector(".ib-halted") as HTMLElement;
    expect(banner).not.toBeNull();
    expect(banner).not.toHaveAttribute("role");
    expect(banner).toHaveTextContent("Assistente proattivo fermato dal Kill switch");
    expect(banner).toHaveTextContent("Il lavoro in background resta fermo finché non lo riprendi.");

    const status = screen.getByRole("status");
    expect(status).toHaveAttribute("aria-live", "polite");
    expect(status).toHaveAttribute("aria-atomic", "true");
    expect(status).toHaveTextContent("Assistente proattivo fermato dal Kill switch");
    expect(status).toHaveTextContent("Il lavoro in background resta fermo finché non lo riprendi.");
    expect(within(status).queryByRole("button")).toBeNull();
    expect(status.contains(banner)).toBe(false);

    const button = within(banner).getByRole("button", { name: "Riprendi" });
    expect(button).toBeEnabled();
    await user.click(button);
    expect(onResume).toHaveBeenCalledTimes(1);
  });

  it("keeps the same LiveStatus DOM node mounted across halted transitions", () => {
    const onResume = vi.fn();
    const { container, rerender } = renderIn(
      <ProactiveHaltedBanner halted={false} disabled={false} onResume={onResume} />,
    );

    const status = screen.getByRole("status");
    expect(status).toHaveTextContent("");
    expect(container.querySelector(".ib-halted")).toBeNull();

    rerender(<ProactiveHaltedBanner halted disabled={false} onResume={onResume} />);
    expect(screen.getByRole("status")).toBe(status);
    expect(status).toHaveTextContent("Assistente proattivo fermato dal Kill switch");
    expect(container.querySelector(".ib-halted")).not.toBeNull();
  });

  it("disables the resume button and ignores clicks while pending", async () => {
    const onResume = vi.fn();
    const { user } = renderIn(<ProactiveHaltedBanner disabled onResume={onResume} />);

    const button = screen.getByRole("button", { name: "Riprendi" });
    expect(button).toBeDisabled();
    await user.click(button);
    expect(onResume).not.toHaveBeenCalled();
  });
});
