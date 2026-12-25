import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { setLanguageSetting } from "../i18n";
import { DecisionDialog } from "./DecisionDialog";

function deferred<T = void>() {
  let resolve!: (value: T | PromiseLike<T>) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

function RetryHarness({ onAttempt, onClosed }: { onAttempt: () => Promise<void>; onClosed: () => void }) {
  const [open, setOpen] = useState(true);
  if (!open) return <p>Closed</p>;
  return (
    <DecisionDialog
      title="Delete model"
      confirmLabel="Delete from disk"
      onCancel={() => {
        setOpen(false);
        onClosed();
      }}
      onConfirm={async () => {
        await onAttempt();
        setOpen(false);
        onClosed();
      }}
    >
      <p>Permanent deletion.</p>
    </DecisionDialog>
  );
}

function ReopenHarness() {
  const [open, setOpen] = useState(false);
  return (
    <>
      <button type="button" onClick={() => setOpen(true)}>
        Open dialog
      </button>
      {open && (
        <DecisionDialog
          title="Remove item"
          confirmLabel="Remove"
          onCancel={() => setOpen(false)}
          onConfirm={async () => {
            throw new Error("Permission denied");
          }}
        >
          <p>Are you sure?</p>
        </DecisionDialog>
      )}
    </>
  );
}

afterEach(() => {
  setLanguageSetting("it");
});

describe("DecisionDialog", () => {
  it("locks close button, Escape, backdrop click, and Cancel while an async onConfirm is pending", async () => {
    setLanguageSetting("en");
    const user = userEvent.setup();
    const d = deferred<void>();
    const onCancel = vi.fn();

    render(
      <DecisionDialog
        title="Delete model"
        confirmLabel="Delete from disk"
        pendingLabel="Deleting…"
        onCancel={onCancel}
        onConfirm={() => d.promise}
      >
        <p>Permanent deletion.</p>
      </DecisionDialog>,
    );

    const dialog = screen.getByRole("dialog", { name: "Delete model" });
    const cancelBtn = within(dialog).getByRole("button", { name: "Cancel" });
    const confirmBtn = within(dialog).getByRole("button", { name: "Delete from disk" });
    const closeBtn = within(dialog).getByRole("button", { name: "Close" });

    // Cancel receives initial autofocus.
    expect(cancelBtn).toHaveFocus();

    await user.click(confirmBtn);

    // Pending state locks all dismissal paths and disables repeat clicks.
    await waitFor(() =>
      expect(within(dialog).getByRole("button", { name: "Deleting…" })).toHaveAttribute("aria-disabled", "true"),
    );
    const busyConfirm = within(dialog).getByRole("button", { name: "Deleting…" });
    expect(busyConfirm).toHaveAttribute("aria-busy", "true");
    expect(busyConfirm.querySelector(".btn-spinner")).not.toBeNull();
    expect(cancelBtn).toBeDisabled();
    expect(closeBtn).toBeDisabled();

    // Pressing Escape does not dismiss.
    fireEvent.keyDown(document, { key: "Escape" });
    expect(onCancel).not.toHaveBeenCalled();

    // Clicking backdrop does not dismiss.
    const backdrop = document.querySelector(".overlay-backdrop") as HTMLElement;
    fireEvent.click(backdrop);
    expect(onCancel).not.toHaveBeenCalled();

    // Resolving unlocks dismissal.
    d.resolve();
    await waitFor(() => expect(cancelBtn).toBeEnabled());
    expect(closeBtn).toBeEnabled();

    fireEvent.keyDown(document, { key: "Escape" });
    expect(onCancel).toHaveBeenCalledTimes(1);
  });

  it("keeps dialog open on async rejection, renders inline role=alert error, and clears error on retry", async () => {
    setLanguageSetting("en");
    const user = userEvent.setup();
    let attempt = 0;
    const onClosed = vi.fn();

    render(
      <RetryHarness
        onClosed={onClosed}
        onAttempt={async () => {
          attempt += 1;
          if (attempt === 1) throw new Error("Model is currently loaded by llama.cpp server.");
        }}
      />,
    );
    const dialog = screen.getByRole("dialog", { name: "Delete model" });

    await user.click(within(dialog).getByRole("button", { name: "Delete from disk" }));

    // Dialog stays open and displays inline alert + Try again button.
    const alert = await within(dialog).findByRole("alert");
    expect(alert).toHaveTextContent("Model is currently loaded by llama.cpp server.");
    const retryBtn = within(dialog).getByRole("button", { name: "Try again" });
    expect(retryBtn).toBeEnabled();
    expect(onClosed).not.toHaveBeenCalled();

    // Clicking Try again retries and closes on success.
    await user.click(retryBtn);
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(attempt).toBe(2);
    expect(onClosed).toHaveBeenCalledTimes(1);
  });

  it("clears error state when cancelled and reopened", async () => {
    setLanguageSetting("en");
    const user = userEvent.setup();

    render(<ReopenHarness />);
    const trigger = screen.getByRole("button", { name: "Open dialog" });
    await user.click(trigger);

    const dialog = screen.getByRole("dialog", { name: "Remove item" });
    await user.click(within(dialog).getByRole("button", { name: "Remove" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("Permission denied");

    // Cancel closes the dialog and restores focus to trigger.
    await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(trigger).toHaveFocus();

    // Reopening has no stale error and shows original confirm label.
    await user.click(trigger);
    const reopened = screen.getByRole("dialog", { name: "Remove item" });
    expect(within(reopened).queryByRole("alert")).toBeNull();
    expect(within(reopened).getByRole("button", { name: "Remove" })).toBeInTheDocument();
  });

  it("remains backward-compatible with controlled pending and error props", async () => {
    setLanguageSetting("en");
    const onConfirm = vi.fn();
    const onCancel = vi.fn();

    const { rerender } = render(
      <DecisionDialog
        title="Delete agent"
        confirmLabel="Delete"
        pending={true}
        error={null}
        onConfirm={onConfirm}
        onCancel={onCancel}
      >
        <p>Body</p>
      </DecisionDialog>,
    );

    const dialog = screen.getByRole("dialog", { name: "Delete agent" });
    expect(within(dialog).getByRole("button", { name: "Delete" })).toHaveAttribute("aria-disabled", "true");
    expect(within(dialog).getByRole("button", { name: "Cancel" })).toBeDisabled();
    expect(within(dialog).getByRole("button", { name: "Close" })).toBeDisabled();
    fireEvent.keyDown(document, { key: "Escape" });
    expect(onCancel).not.toHaveBeenCalled();

    rerender(
      <DecisionDialog
        title="Delete agent"
        confirmLabel="Delete"
        pending={false}
        error={new Error("Built-in agent cannot be deleted")}
        onConfirm={onConfirm}
        onCancel={onCancel}
      >
        <p>Body</p>
      </DecisionDialog>,
    );

    expect(within(dialog).getByRole("alert")).toHaveTextContent("Built-in agent cannot be deleted");
    expect(within(dialog).getByRole("button", { name: "Try again" })).toBeEnabled();
  });
});
