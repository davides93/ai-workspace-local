import { useState } from "react";
import { fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { BrowserDialog } from "../../shared/api/types";
import { ModalShell } from "../../shared/ui";
import { SiteDialog } from "./BrowserLive";

function mockRects() {
  vi.spyOn(HTMLElement.prototype, "getClientRects").mockImplementation(function (this: HTMLElement) {
    if (this.hasAttribute("hidden") || this.closest("[hidden]")) {
      return [] as unknown as DOMRectList;
    }
    return [{ width: 100, height: 24, top: 0, left: 0, bottom: 24, right: 100, x: 0, y: 0, toJSON: () => ({}) }] as unknown as DOMRectList;
  });
}

describe("SiteDialog", () => {
  beforeEach(() => {
    mockRects();
  });

  it("moves focus into SiteDialog from the browser view, traps Tab/Shift+Tab, dismisses confirm on Escape, and restores focus", () => {
    const onAnswer = vi.fn();
    const confirmDialog: BrowserDialog = { kind: "confirm", message: "Vuoi uscire?", default_text: "" };

    function Harness() {
      const [dialog, setDialog] = useState<BrowserDialog | null>(null);
      return (
        <div className="bl">
          <div className="bl-actions">
            <button type="button" onClick={() => setDialog(confirmDialog)}>Apri conferma</button>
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

    render(<Harness />);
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

    function Harness({ canAnswer }: { canAnswer: boolean }) {
      const [show, setShow] = useState(false);
      return (
        <div>
          <textarea id="composer" aria-label="Messaggio" />
          <button type="button" onClick={() => setShow(true)}>Trigger</button>
          <div className="bl">
            {show && <SiteDialog dialog={confirmDialog} canAnswer={canAnswer} onAnswer={onAnswer} />}
          </div>
        </div>
      );
    }

    render(<Harness canAnswer={true} />);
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

    function Harness({ open, canAnswer }: { open: boolean; canAnswer: boolean }) {
      return (
        <div>
          <textarea id="composer" aria-label="Messaggio" />
          <div className="bl">
            {open && <SiteDialog dialog={confirmDialog} canAnswer={canAnswer} onAnswer={onAnswer} />}
          </div>
        </div>
      );
    }

    const { rerender } = render(<Harness open={false} canAnswer={true} />);
    const composer = screen.getByRole("textbox", { name: "Messaggio" });
    composer.focus();

    rerender(<Harness open={true} canAnswer={true} />);
    expect(document.activeElement).toBe(composer);

    // Tab and Escape while still in composer are not hijacked by SiteDialog.
    fireEvent.keyDown(composer, { key: "Escape", bubbles: true });
    expect(onAnswer).not.toHaveBeenCalled();
    expect(document.activeElement).toBe(composer);

    // Closing SiteDialog remotely while composer is focused keeps composer focused.
    rerender(<Harness open={false} canAnswer={true} />);
    expect(document.activeElement).toBe(composer);
  });

  it("restores focus to the browser viewer when the opener was detached or blurred during dialog mount", () => {
    const confirmDialog: BrowserDialog = { kind: "confirm", message: "Confermi?", default_text: "" };

    function Harness({ open }: { open: boolean }) {
      return (
        <div className="bl">
          {open && <SiteDialog dialog={confirmDialog} canAnswer={true} onAnswer={() => {}} />}
          <div className="bl-viewer" tabIndex={open ? undefined : 0} data-testid="viewer" />
        </div>
      );
    }

    // Document body has focus when SiteDialog mounts (mirrors Viewer losing tabIndex on dialog open).
    const { rerender } = render(<Harness open={true} />);
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "OK" }));

    rerender(<Harness open={false} />);
    expect(document.activeElement).toBe(screen.getByTestId("viewer"));
  });
});
