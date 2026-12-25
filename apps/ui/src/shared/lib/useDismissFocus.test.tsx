import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useRef, useState } from "react";
import { describe, expect, it } from "vitest";
import { useDismissFocus } from "./useDismissFocus";

function UnmountBanner({
  onDismiss,
  fallbackRef,
  restorePrevious,
}: {
  onDismiss: () => void;
  fallbackRef?: React.RefObject<HTMLButtonElement | null>;
  restorePrevious?: boolean;
}) {
  const { regionRef, markDismissed } = useDismissFocus<HTMLDivElement>({
    fallbackRef,
    restorePrevious,
  });
  return (
    <div ref={regionRef} role="status">
      <button
        type="button"
        onClick={() => {
          markDismissed();
          onDismiss();
        }}
      >
        Dismiss
      </button>
    </div>
  );
}

function FallbackHarness() {
  const [show, setShow] = useState(true);
  const fallbackRef = useRef<HTMLButtonElement>(null);
  return (
    <div>
      <button ref={fallbackRef} type="button">
        Fallback
      </button>
      {show && <UnmountBanner fallbackRef={fallbackRef} onDismiss={() => setShow(false)} />}
    </div>
  );
}

function RestorePreviousHarness() {
  const [show, setShow] = useState(true);
  return (
    <div>
      <button type="button">Before</button>
      {show && <UnmountBanner restorePrevious onDismiss={() => setShow(false)} />}
    </div>
  );
}

function BackgroundHideHarness() {
  const [show, setShow] = useState(true);
  const fallbackRef = useRef<HTMLButtonElement>(null);
  return (
    <div>
      <button ref={fallbackRef} type="button">
        Fallback
      </button>
      <button type="button" onClick={() => setShow(false)}>
        Background hide
      </button>
      {show && <UnmountBanner fallbackRef={fallbackRef} onDismiss={() => setShow(false)} />}
    </div>
  );
}

function ParentToggleHarness() {
  const [open, setOpen] = useState(true);
  const fallbackRef = useRef<HTMLButtonElement>(null);
  const { regionRef, markDismissed } = useDismissFocus<HTMLDivElement>({
    active: open,
    fallbackRef,
  });
  return (
    <div>
      {open ? (
        <div ref={regionRef}>
          <button
            type="button"
            onClick={() => {
              markDismissed();
              setOpen(false);
            }}
          >
            Close bar
          </button>
        </div>
      ) : (
        <button ref={fallbackRef} type="button">
          Replacement
        </button>
      )}
    </div>
  );
}

describe("useDismissFocus", () => {
  it("restores focus to fallbackRef when a focused region unmounts", async () => {
    const user = userEvent.setup();
    render(<FallbackHarness />);
    const dismiss = screen.getByRole("button", { name: "Dismiss" });
    dismiss.focus();
    await user.keyboard("{Enter}");

    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Fallback" }));
  });

  it("restores focus to the previously focused element when restorePrevious is enabled", async () => {
    const user = userEvent.setup();
    render(<RestorePreviousHarness />);
    const before = screen.getByRole("button", { name: "Before" });
    const dismiss = screen.getByRole("button", { name: "Dismiss" });
    before.focus();
    dismiss.focus();
    await user.keyboard("{Enter}");

    expect(document.activeElement).toBe(before);
  });

  it("does not steal focus when the region unmounts while focus is elsewhere", async () => {
    const user = userEvent.setup();
    render(<BackgroundHideHarness />);
    const bgHide = screen.getByRole("button", { name: "Background hide" });
    await user.click(bgHide);
    expect(document.activeElement).toBe(bgHide);
  });

  it("restores focus when active flips from true to false in a parent component", async () => {
    const user = userEvent.setup();
    render(<ParentToggleHarness />);
    const closeBtn = screen.getByRole("button", { name: "Close bar" });
    closeBtn.focus();
    await user.keyboard("{Enter}");

    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Replacement" }));
  });
});
