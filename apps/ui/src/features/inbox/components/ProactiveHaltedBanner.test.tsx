import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { ProactiveHaltedBanner } from "./ProactiveHaltedBanner";

describe("ProactiveHaltedBanner", () => {
  it("renders the halted status banner and triggers onResume when clicked", async () => {
    const user = userEvent.setup({ delay: null });
    const onResume = vi.fn();

    render(<ProactiveHaltedBanner disabled={false} onResume={onResume} />);

    const banner = screen.getByRole("status");
    expect(banner).toHaveClass("ib-halted");
    expect(within(banner).getByText("Assistente proattivo fermato dal Kill switch")).toBeInTheDocument();
    expect(within(banner).getByText("Il lavoro in background resta fermo finché non lo riprendi.")).toBeInTheDocument();
    const resumeBtn = within(banner).getByRole("button", { name: "Riprendi" });
    expect(resumeBtn).toBeEnabled();

    await user.click(resumeBtn);
    expect(onResume).toHaveBeenCalledTimes(1);
  });

  it("disables the resume button when disabled is true", async () => {
    const user = userEvent.setup({ delay: null });
    const onResume = vi.fn();

    render(<ProactiveHaltedBanner disabled={true} onResume={onResume} />);

    const resumeBtn = screen.getByRole("button", { name: "Riprendi" });
    expect(resumeBtn).toBeDisabled();

    await user.click(resumeBtn);
    expect(onResume).not.toHaveBeenCalled();
  });
});
