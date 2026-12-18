import { describe, expect, it, vi } from "vitest";
import { renderIn, screen } from "../../../test-utils/render";
import { ProactiveHaltedBanner } from "./ProactiveHaltedBanner";

describe("ProactiveHaltedBanner", () => {
  it("renders the halted status banner and calls onResume when clicked", async () => {
    const onResume = vi.fn();
    const { user } = renderIn(<ProactiveHaltedBanner disabled={false} onResume={onResume} />);

    const banner = screen.getByRole("status");
    expect(banner).toHaveClass("ib-halted");
    expect(banner).toHaveTextContent("Assistente proattivo fermato dal Kill switch");
    expect(banner).toHaveTextContent("Il lavoro in background resta fermo finché non lo riprendi.");

    const button = screen.getByRole("button", { name: "Riprendi" });
    expect(button).toBeEnabled();
    await user.click(button);
    expect(onResume).toHaveBeenCalledTimes(1);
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
