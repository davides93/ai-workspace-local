import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { UnsavedChangesDialog } from "../ui/UnsavedChangesDialog";
import { navGate } from "./navGate";
import { type UnsavedGuard, useUnsavedGuard } from "./useUnsavedGuard";

function Harness({
  dirty,
  onDiscard,
  onSave,
  canSave = true,
  onGuard,
}: {
  dirty: boolean;
  onDiscard?: () => void;
  onSave?: () => Promise<boolean>;
  canSave?: boolean;
  onGuard: (g: UnsavedGuard) => void;
}) {
  const guard = useUnsavedGuard(dirty, { onDiscard });
  onGuard(guard);
  return <UnsavedChangesDialog guard={guard} subject="test form" onSave={onSave} canSave={canSave} />;
}

describe("useUnsavedGuard", () => {
  beforeEach(() => {
    location.hash = "#/start";
    navGate.check();
  });

  it("runs guardAction immediately and does not register beforeunload when clean", () => {
    let guard!: UnsavedGuard;
    render(
      <Harness
        dirty={false}
        onGuard={(g) => {
          guard = g;
        }}
      />,
    );

    const action = vi.fn();
    act(() => guard.guardAction(action));
    expect(action).toHaveBeenCalledTimes(1);
    expect(guard.isPending).toBe(false);
    expect(screen.queryByRole("dialog")).toBeNull();

    const ev = new Event("beforeunload", { cancelable: true });
    window.dispatchEvent(ev);
    expect(ev.defaultPrevented).toBe(false);
  });

  it("blocks guardAction when dirty and supports stay, leave, and save-and-continue", async () => {
    let guard!: UnsavedGuard;
    const onDiscard = vi.fn();
    const onSave = vi.fn(async () => true);
    render(
      <Harness
        dirty={true}
        onDiscard={onDiscard}
        onSave={onSave}
        onGuard={(g) => {
          guard = g;
        }}
      />,
    );

    // beforeunload is active while dirty
    const ev = new Event("beforeunload", { cancelable: true });
    window.dispatchEvent(ev);
    expect(ev.defaultPrevented).toBe(true);

    const close = vi.fn();
    act(() => guard.guardAction(close));
    expect(close).not.toHaveBeenCalled();
    expect(guard.isPending).toBe(true);
    expect(guard.pending).toBeNull();
    expect(screen.getByRole("dialog")).toBeInTheDocument();

    // Keep editing closes only the prompt
    fireEvent.click(screen.getByRole("button", { name: "Continua a modificare" }));
    expect(guard.isPending).toBe(false);
    expect(close).not.toHaveBeenCalled();
    expect(onDiscard).not.toHaveBeenCalled();

    // Discard runs onDiscard and executes the queued action
    act(() => guard.guardAction(close));
    fireEvent.click(screen.getByRole("button", { name: "Scarta" }));
    expect(onDiscard).toHaveBeenCalledTimes(1);
    expect(close).toHaveBeenCalledTimes(1);
    expect(guard.isPending).toBe(false);

    // Save and continue saves and executes the queued action without onDiscard
    act(() => guard.guardAction(close));
    fireEvent.click(screen.getByRole("button", { name: "Salva e continua" }));
    await waitFor(() => expect(close).toHaveBeenCalledTimes(2));
    expect(onSave).toHaveBeenCalledTimes(1);
    expect(onDiscard).toHaveBeenCalledTimes(1);
  });

  it("keeps the form open when Save and continue fails", async () => {
    let guard!: UnsavedGuard;
    const onSave = vi.fn(async () => false);
    render(
      <Harness
        dirty={true}
        onSave={onSave}
        onGuard={(g) => {
          guard = g;
        }}
      />,
    );

    const close = vi.fn();
    act(() => guard.guardAction(close));
    fireEvent.click(screen.getByRole("button", { name: "Salva e continua" }));

    await waitFor(() => expect(onSave).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(close).not.toHaveBeenCalled();
  });

  it("allows a confirmed action that triggers hash navigation without re-blocking", () => {
    let guard!: UnsavedGuard;
    render(
      <Harness
        dirty={true}
        onGuard={(g) => {
          guard = g;
        }}
      />,
    );

    const closeViaNav = () => {
      location.hash = "#/runtimes";
      expect(navGate.check()).toBe(true);
    };
    act(() => guard.guardAction(closeViaNav));
    expect(guard.isPending).toBe(true);

    act(() => guard.leave());
    expect(location.hash).toBe("#/runtimes");
    expect(guard.isPending).toBe(false);
  });

  it("blocks hash navigation via navGate when dirty and completes it on proceed", async () => {
    let guard!: UnsavedGuard;
    const onSave = vi.fn(async () => true);
    render(
      <Harness
        dirty={true}
        onSave={onSave}
        onGuard={(g) => {
          guard = g;
        }}
      />,
    );

    act(() => {
      location.hash = "#/other";
      expect(navGate.check()).toBe(false);
    });
    expect(location.hash).toBe("#/start");
    expect(guard.pending).toBe("#/other");
    expect(guard.isPending).toBe(true);

    fireEvent.click(screen.getByRole("button", { name: "Salva e continua" }));
    await waitFor(() => expect(location.hash).toBe("#/other"));
    expect(onSave).toHaveBeenCalledTimes(1);
  });
});
