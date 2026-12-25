import { useRef, useState } from "react";
import { describe, expect, it, vi } from "vitest";
import { MockTransport } from "../../../shared/api/mock";
import { renderIn, screen, waitFor, within } from "../../../test-utils/render";
import { ProactiveControls } from "./ProactiveControls";
import { ProactiveHaltedBanner } from "./ProactiveHaltedBanner";

function BannerHarness() {
  const [killed, setKilled] = useState(true);
  const fallbackRef = useRef<HTMLButtonElement>(null);
  return (
    <div>
      <button ref={fallbackRef} type="button">
        Impostazioni
      </button>
      {killed && <ProactiveHaltedBanner disabled={false} fallbackRef={fallbackRef} onResume={() => setKilled(false)} />}
    </div>
  );
}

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

  it("restores focus to fallbackRef when the banner unmounts after Resume", async () => {
    const { user } = renderIn(<BannerHarness />);
    const resumeBtn = screen.getByRole("button", { name: "Riprendi" });
    resumeBtn.focus();
    await user.keyboard("{Enter}");

    expect(screen.queryByRole("button", { name: "Riprendi" })).toBeNull();
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Impostazioni" }));
  });

  it("restores focus to the active segmented button when resuming from ProactiveControls", async () => {
    const api = new MockTransport();
    await api.setConfig("global", "proactive.level", "propose");
    await api.kill();

    const { user } = renderIn(<ProactiveControls />, api);
    const resumeBtn = await screen.findByRole("button", { name: "Riprendi" });
    resumeBtn.focus();
    await user.keyboard("{Enter}");

    await waitFor(() => expect(screen.queryByRole("button", { name: "Riprendi" })).toBeNull());
    expect(document.activeElement).not.toBe(document.body);
    expect(document.activeElement?.getAttribute("aria-pressed")).toBe("true");
  });
});
