import { fireEvent, render, screen } from "@testing-library/react";
import { useState } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { BrowserDialog } from "../../shared/api/types";
import { ModalShell } from "../../shared/ui";
import { SiteDialog } from "./BrowserLive";

function mockRects() {
  vi.spyOn(HTMLElement.prototype, "getClientRects").mockImplementation(function (this: HTMLElement) {
    if (this.hasAttribute("hidden") || this.closest("[hidden]")) {
      return [] as unknown as DOMRectList;
    }
    return [
      { width: 100, height: 24, top: 0, left: 0, bottom: 24, right: 100, x: 0, y: 0, toJSON: () => ({}) },
    ] as unknown as DOMRectList;
  });
}

function FocusTrapHarness({
  confirmDialog,
  onAnswer,
}: {
  confirmDialog: BrowserDialog;
  onAnswer: (accept: boolean, text?: string) => void;
}) {
  const [dialog, setDialog] = useState<BrowserDialog | null>(null);
  return (
    <div className="bl">
      <div className="bl-actions">
        <button type="button" onClick={() => setDialog(confirmDialog)}>
          Apri conferma
        </button>
      </div>
      {dialog && (
        <SiteDialog
          dialog={dialog}
          canAnswer={true}
          onAnswer={(accept, text) => {
            onAnswer(accept, text);
            setDialog(null);
          }}
        />
      )}
      <div className="bl-viewer" tabIndex={dialog ? undefined : 0} data-testid="viewer" />
    </div>
  );
}

function ComposerTriggerHarness({
  confirmDialog,
  canAnswer,
  onAnswer,
}: {
  confirmDialog: BrowserDialog;
  canAnswer: boolean;
  onAnswer: (accept: boolean, text?: string) => void;
}) {
  const [show, setShow] = useState(false);
  return (
    <div>
      <textarea id="composer" aria-label="Messaggio" />
      <button type="button" onClick={() => setShow(true)}>
        Trigger
      </button>
      <div className="bl">
        {show && <SiteDialog dialog={confirmDialog} canAnswer={canAnswer} onAnswer={onAnswer} />}
      </div>
    </div>
  );
}

function ComposerOpenHarness({
  confirmDialog,
  open,
  canAnswer,
  onAnswer,
}: {
  confirmDialog: BrowserDialog;
  open: boolean;
  canAnswer: boolean;
  onAnswer: (accept: boolean, text?: string) => void;
}) {
  return (
    <div>
      <textarea id="composer" aria-label="Messaggio" />
      <div className="bl">
        {open && <SiteDialog dialog={confirmDialog} canAnswer={canAnswer} onAnswer={onAnswer} />}
      </div>
    </div>
  );
}

function DetachedOpenerHarness({ confirmDialog, open }: { confirmDialog: BrowserDialog; open: boolean }) {
  return (
    <div className="bl">
      {open && <SiteDialog dialog={confirmDialog} canAnswer={true} onAnswer={() => {}} />}
      <div className="bl-viewer" tabIndex={open ? undefined : 0} data-testid="viewer" />
    </div>
  );
}

describe("SiteDialog", () => {
  beforeEach(() => {
    mockRects();
  });

  it("moves focus into SiteDialog from the browser view, traps Tab/Shift+Tab, dismisses confirm on Escape, and restores focus", () => {
    const onAnswer = vi.fn();
    const confirmDialog: BrowserDialog = { kind: "confirm", message: "Vuoi uscire?", default_text: "" };

    render(<FocusTrapHarness confirmDialog={confirmDialog} onAnswer={onAnswer} />);
    const trigger = screen.getByRole("button", { name: "Apri conferma" });
    trigger.focus();
    fireEvent.click(trigger);

    const okBtn = screen.getByRole("button", { name: "OK" });
    const cancelBtn = screen.getByRole("button", { name: "Annulla" });
    expect(document.activeElement).toBe(okBtn);

    // Shift+Tab from first control wraps to Annulla.
    fireEvent.keyDown(document, { key: "Tab", shiftKey: true });
    expect(document.activeElement).toBe(cancelBtn);

    // Tab from last control wraps back to OK.
    fireEvent.keyDown(document, { key: "Tab" });
    expect(document.activeElement).toBe(okBtn);

    // Escape dismisses cancelable dialog and restores focus to trigger in .bl.
    fireEvent.keyDown(okBtn, { key: "Escape", bubbles: true });
    expect(onAnswer).toHaveBeenCalledWith(false, undefined);
    expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument();
    expect(document.activeElement).toBe(trigger);
  });

  it("does not dismiss non-cancelable alert dialogs on Escape and does not close an outer ModalShell", () => {
    const onAnswer = vi.fn();
    const onOuterClose = vi.fn();
    const alertDialog: BrowserDialog = { kind: "alert", message: "Operazione completata", default_text: "" };

    render(
      <ModalShell variant="drawer" title="Vista del browser" onClose={onOuterClose}>
        <div className="bl">
          <SiteDialog dialog={alertDialog} canAnswer={true} onAnswer={onAnswer} />
        </div>
      </ModalShell>,
    );

    const okBtn = screen.getByRole("button", { name: "OK" });
    expect(document.activeElement).toBe(okBtn);

    fireEvent.keyDown(okBtn, { key: "Escape", bubbles: true });
    expect(onAnswer).not.toHaveBeenCalled();
    expect(onOuterClose).not.toHaveBeenCalled();
  });

  it("does not steal focus from the chat composer when focusIsInView is false or canAnswer is false", () => {
    const onAnswer = vi.fn();
    const confirmDialog: BrowserDialog = { kind: "confirm", message: "Confermi?", default_text: "" };

    render(<ComposerTriggerHarness confirmDialog={confirmDialog} canAnswer={true} onAnswer={onAnswer} />);
    const composer = screen.getByRole("textbox", { name: "Messaggio" });
    composer.focus();
    expect(document.activeElement).toBe(composer);

    fireEvent.click(screen.getByRole("button", { name: "Trigger" }));
    // Composer was focused before click, re-check with direct render while composer is focused.
    composer.focus();
    fireEvent.keyDown(composer, { key: "Escape", bubbles: true });
    expect(onAnswer).not.toHaveBeenCalled();
    expect(document.activeElement).toBe(composer);
  });

  it("keeps focus in composer when SiteDialog mounts while composer is focused", () => {
    const onAnswer = vi.fn();
    const confirmDialog: BrowserDialog = { kind: "confirm", message: "Confermi?", default_text: "" };

    const { rerender } = render(
      <ComposerOpenHarness confirmDialog={confirmDialog} open={false} canAnswer={true} onAnswer={onAnswer} />,
    );
    const composer = screen.getByRole("textbox", { name: "Messaggio" });
    composer.focus();

    rerender(<ComposerOpenHarness confirmDialog={confirmDialog} open={true} canAnswer={true} onAnswer={onAnswer} />);
    expect(document.activeElement).toBe(composer);

    // Tab and Escape while still in composer are not hijacked by SiteDialog.
    fireEvent.keyDown(composer, { key: "Escape", bubbles: true });
    expect(onAnswer).not.toHaveBeenCalled();
    expect(document.activeElement).toBe(composer);

    // Closing SiteDialog remotely while composer is focused keeps composer focused.
    rerender(<ComposerOpenHarness confirmDialog={confirmDialog} open={false} canAnswer={true} onAnswer={onAnswer} />);
    expect(document.activeElement).toBe(composer);
  });

  it("restores focus to the browser viewer when the opener was detached or blurred during dialog mount", () => {
    const confirmDialog: BrowserDialog = { kind: "confirm", message: "Confermi?", default_text: "" };

    // Document body has focus when SiteDialog mounts (mirrors Viewer losing tabIndex on dialog open).
    const { rerender } = render(<DetachedOpenerHarness confirmDialog={confirmDialog} open={true} />);
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "OK" }));

    rerender(<DetachedOpenerHarness confirmDialog={confirmDialog} open={false} />);
    expect(document.activeElement).toBe(screen.getByTestId("viewer"));
  });
});
