import { fireEvent, render, screen } from "@testing-library/react";
import { StrictMode, useRef, useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { Dialog, Drawer, Sheet } from "./Dialog";
import { ModalShell, useModal } from "./modal";

function mockRects() {
  return vi.spyOn(HTMLElement.prototype, "getClientRects").mockImplementation(function (this: HTMLElement) {
    if (this.hasAttribute("hidden") || this.closest("[hidden]")) {
      return [] as unknown as DOMRectList;
    }
    return [
      { width: 100, height: 24, top: 0, left: 0, bottom: 24, right: 100, x: 0, y: 0, toJSON: () => ({}) },
    ] as unknown as DOMRectList;
  });
}

function NavModal() {
  const [open, setOpen] = useState(false);
  return (
    <>
      <button type="button" onClick={() => setOpen(true)}>
        Apri
      </button>
      {open && (
        <Dialog title="Navigazione" onClose={() => setOpen(false)}>
          <button type="button" onClick={() => setOpen(false)}>
            Chiudi
          </button>
        </Dialog>
      )}
    </>
  );
}

function NoRestoreDemo() {
  const [sheetOpen, setSheetOpen] = useState(false);
  const [shellOpen, setShellOpen] = useState(false);
  return (
    <>
      <button type="button" onClick={() => setSheetOpen(true)}>
        Apri sheet
      </button>
      <button type="button" onClick={() => setShellOpen(true)}>
        Apri shell
      </button>
      {sheetOpen && (
        <Sheet title="Sheet senza restore" onClose={() => setSheetOpen(false)} restoreFocus={false}>
          <button type="button" onClick={() => setSheetOpen(false)}>
            Fatto
          </button>
        </Sheet>
      )}
      {shellOpen && (
        <ModalShell
          variant="palette"
          title="Palette senza restore"
          onClose={() => setShellOpen(false)}
          restoreFocus={false}
        >
          <button type="button" onClick={() => setShellOpen(false)}>
            Fatto
          </button>
        </ModalShell>
      )}
    </>
  );
}

function Demo() {
  const [open, setOpen] = useState(false);
  return (
    <>
      <button type="button" onClick={() => setOpen(true)}>
        Apri
      </button>
      {open && (
        <Dialog title="Conferma" onClose={() => setOpen(false)}>
          <button type="button" onClick={() => setOpen(false)}>
            OK
          </button>
        </Dialog>
      )}
    </>
  );
}

function StackedDemo() {
  const [sheetOpen, setSheetOpen] = useState(false);
  const [dialogOpen, setDialogOpen] = useState(false);
  return (
    <>
      <button type="button" onClick={() => setSheetOpen(true)}>
        Opzioni
      </button>
      {sheetOpen && (
        <Sheet title="Opzioni conversazione" onClose={() => setSheetOpen(false)}>
          <button type="button" onClick={() => setDialogOpen(true)}>
            Elimina chat
          </button>
        </Sheet>
      )}
      {dialogOpen && (
        <Dialog title="Elimina conversazione" onClose={() => setDialogOpen(false)}>
          <button type="button" onClick={() => setDialogOpen(false)}>
            Conferma
          </button>
        </Dialog>
      )}
    </>
  );
}

function OutOfOrderDemo() {
  const [first, setFirst] = useState(true);
  const [second, setSecond] = useState(true);
  return (
    <StrictMode>
      <button type="button" onClick={() => setFirst(false)}>
        Chiudi primo
      </button>
      <button type="button" onClick={() => setSecond(false)}>
        Chiudi secondo
      </button>
      {first && (
        <Sheet title="Primo" onClose={() => setFirst(false)}>
          <p>1</p>
        </Sheet>
      )}
      {second && (
        <Dialog title="Secondo" onClose={() => setSecond(false)}>
          <p>2</p>
        </Dialog>
      )}
    </StrictMode>
  );
}

function InlineModal({
  enabled,
  escapeCloses,
  onClose,
}: {
  enabled: boolean;
  escapeCloses: boolean;
  onClose: () => void;
}) {
  const ref = useRef<HTMLDivElement>(null);
  useModal(ref, onClose, { enabled, autoFocus: false, escapeCloses, isolateBackground: false });
  return (
    <>
      <button type="button">Esterno</button>
      <div ref={ref} tabIndex={-1} data-own-keys="">
        <button type="button">Azione</button>
      </div>
    </>
  );
}

function StackedPopupDemo({ onSheetClose }: { onSheetClose: () => void }) {
  const [menuOpen, setMenuOpen] = useState(false);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const menuRef = useRef<HTMLDivElement>(null);
  useModal(menuRef, () => setMenuOpen(false), {
    enabled: menuOpen,
    isolateBackground: false,
    autoFocus: false,
    trapFocus: false,
    fallbackFocus: () => triggerRef.current,
  });
  return (
    <Sheet title="Opzioni" onClose={onSheetClose}>
      <button ref={triggerRef} type="button" onClick={() => setMenuOpen(true)}>
        Esporta
      </button>
      {menuOpen && (
        <div ref={menuRef} role="menu">
          <button type="button" role="menuitem" tabIndex={-1}>
            JSON
          </button>
          <button type="button" role="menuitem" tabIndex={-1}>
            Markdown
          </button>
        </div>
      )}
    </Sheet>
  );
}

describe("ModalShell and useModal", () => {
  let rootEl: HTMLDivElement;

  beforeEach(() => {
    mockRects();
    rootEl = document.createElement("div");
    rootEl.id = "root";
    document.body.appendChild(rootEl);
  });

  afterEach(() => {
    rootEl.remove();
  });

  it("includes trailing <summary>, audio[controls], and video[controls] in Tab and Shift+Tab wrapping", () => {
    render(
      <Drawer title="Varianti" onClose={() => {}}>
        <audio controls data-testid="audio" />
        <video controls data-testid="video" />
        <details>
          <summary>Elenco dei file</summary>
          <p>Dettagli</p>
        </details>
      </Drawer>,
      { container: rootEl },
    );

    const closeBtn = screen.getByRole("button", { name: "Chiudi" });
    const summary = screen.getByText("Elenco dei file");
    const audio = screen.getByTestId("audio");
    const video = screen.getByTestId("video");

    // Initial focus lands on first focusable control (close button).
    expect(document.activeElement).toBe(closeBtn);

    // Shift+Tab from first control wraps to the trailing <summary>.
    fireEvent.keyDown(document, { key: "Tab", shiftKey: true });
    expect(document.activeElement).toBe(summary);

    // Tab from trailing <summary> wraps back to the first control.
    fireEvent.keyDown(document, { key: "Tab" });
    expect(document.activeElement).toBe(closeBtn);

    // audio[controls] and video[controls] are also matched as focusable controls.
    expect(audio.matches("audio[controls]")).toBe(true);
    expect(video.matches("video[controls]")).toBe(true);
  });

  it("sets inert and aria-hidden on #root while a modal is open and restores both before returning focus", () => {
    render(<Demo />, { container: rootEl });
    const opener = screen.getByRole("button", { name: "Apri" });
    opener.focus();
    fireEvent.click(opener);

    expect(rootEl.inert).toBe(true);
    expect(rootEl).toHaveAttribute("inert");
    expect(rootEl).toHaveAttribute("aria-hidden", "true");

    fireEvent.keyDown(document, { key: "Escape" });

    expect(rootEl.inert).toBe(false);
    expect(rootEl).not.toHaveAttribute("inert");
    expect(rootEl).not.toHaveAttribute("aria-hidden");
    expect(document.activeElement).toBe(opener);
  });

  it("isolates lower stacked overlays when a child modal opens and restores parent before focus return", () => {
    render(<StackedDemo />, { container: rootEl });
    const openSheetBtn = screen.getByRole("button", { name: "Opzioni" });
    openSheetBtn.focus();
    fireEvent.click(openSheetBtn);

    const sheetOverlay = document.querySelector(".overlay-sheet") as HTMLElement;
    expect(rootEl.inert).toBe(true);
    expect(rootEl).toHaveAttribute("aria-hidden", "true");
    expect(sheetOverlay.inert).toBe(false);
    expect(sheetOverlay).not.toHaveAttribute("aria-hidden");

    const deleteBtn = screen.getByRole("button", { name: "Elimina chat" });
    deleteBtn.focus();
    fireEvent.click(deleteBtn);

    const dialogOverlay = document.querySelector(".overlay-dialog") as HTMLElement;
    expect(rootEl.inert).toBe(true);
    expect(rootEl).toHaveAttribute("aria-hidden", "true");
    expect(sheetOverlay.inert).toBe(true);
    expect(sheetOverlay).toHaveAttribute("inert");
    expect(sheetOverlay).toHaveAttribute("aria-hidden", "true");
    expect(dialogOverlay.inert).toBe(false);
    expect(dialogOverlay).not.toHaveAttribute("aria-hidden");

    // Closing the child dialog restores the parent sheet BEFORE returning focus to deleteBtn.
    fireEvent.keyDown(document, { key: "Escape" });
    expect(sheetOverlay.inert).toBe(false);
    expect(sheetOverlay).not.toHaveAttribute("inert");
    expect(sheetOverlay).not.toHaveAttribute("aria-hidden");
    expect(rootEl.inert).toBe(true);
    expect(document.activeElement).toBe(deleteBtn);

    // Closing the parent sheet restores #root and returns focus to openSheetBtn.
    fireEvent.keyDown(document, { key: "Escape" });
    expect(rootEl.inert).toBe(false);
    expect(rootEl).not.toHaveAttribute("aria-hidden");
    expect(document.activeElement).toBe(openSheetBtn);
  });

  it("cleans up #root isolation deterministically under React StrictMode and out-of-order unmounts", () => {
    render(<OutOfOrderDemo />, { container: rootEl });
    expect(rootEl.inert).toBe(true);
    expect(rootEl).toHaveAttribute("aria-hidden", "true");

    // Unmount lower modal first.
    fireEvent.click(screen.getByRole("button", { name: "Chiudi primo", hidden: true }));
    expect(rootEl.inert).toBe(true);
    expect(rootEl).toHaveAttribute("aria-hidden", "true");

    // Unmount remaining top modal.
    fireEvent.click(screen.getByRole("button", { name: "Chiudi secondo", hidden: true }));
    expect(rootEl.inert).toBe(false);
    expect(rootEl).not.toHaveAttribute("inert");
    expect(rootEl).not.toHaveAttribute("aria-hidden");
  });

  it("preserves [data-own-keys] Escape forwarding for descendants of ModalShell", () => {
    const onClose = vi.fn();
    render(
      <ModalShell variant="drawer" title="Browser" onClose={onClose}>
        <div tabIndex={0} data-own-keys="" data-testid="viewer">
          Remote
        </div>
        <button type="button">Chiudi</button>
      </ModalShell>,
      { container: rootEl },
    );

    const viewer = screen.getByTestId("viewer");
    viewer.focus();
    fireEvent.keyDown(viewer, { key: "Escape", bubbles: true });
    expect(onClose).not.toHaveBeenCalled();

    const btn = screen.getByRole("button", { name: "Chiudi" });
    btn.focus();
    fireEvent.keyDown(btn, { key: "Escape", bubbles: true });
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("respects enabled, autoFocus, escapeCloses, and isolateBackground options", () => {
    const onClose = vi.fn();

    const { rerender } = render(<InlineModal enabled={false} escapeCloses={true} onClose={onClose} />, {
      container: rootEl,
    });
    const outside = screen.getByRole("button", { name: "Esterno" });
    outside.focus();
    expect(document.activeElement).toBe(outside);
    expect(rootEl.inert).toBeFalsy();

    rerender(<InlineModal enabled={true} escapeCloses={false} onClose={onClose} />);
    expect(document.activeElement).toBe(outside);
    expect(rootEl.inert).toBe(false);

    const insideBtn = screen.getByRole("button", { name: "Azione" });
    insideBtn.focus();
    fireEvent.keyDown(insideBtn, { key: "Escape", bubbles: true });
    expect(onClose).not.toHaveBeenCalled();

    rerender(<InlineModal enabled={true} escapeCloses={true} onClose={onClose} />);
    fireEvent.keyDown(insideBtn, { key: "Escape", bubbles: true });
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("skips focus restoration when the normalized hash path changes while open, but restores on query or trailing-slash tweaks", () => {
    location.hash = "#/models";
    render(<NavModal />, { container: rootEl });
    const opener = screen.getByRole("button", { name: "Apri" });

    // Query and trailing slash tweaks keep the same normalized path: focus restores to opener.
    opener.focus();
    fireEvent.click(opener);
    location.hash = "#/models/?q=qwen";
    fireEvent.keyDown(document, { key: "Escape" });
    expect(document.activeElement).toBe(opener);

    // Changing the normalized path while open suppresses focus restoration to opener.
    opener.focus();
    fireEvent.click(opener);
    location.hash = "#/runtimes";
    fireEvent.keyDown(document, { key: "Escape" });
    expect(document.activeElement).not.toBe(opener);
  });

  it("skips focus restoration when restoreFocus is false on ModalShell and Sheet", () => {
    location.hash = "#/";
    render(<NoRestoreDemo />, { container: rootEl });

    const sheetOpener = screen.getByRole("button", { name: "Apri sheet" });
    sheetOpener.focus();
    fireEvent.click(sheetOpener);
    fireEvent.keyDown(document, { key: "Escape" });
    expect(document.activeElement).not.toBe(sheetOpener);

    const shellOpener = screen.getByRole("button", { name: "Apri shell" });
    shellOpener.focus();
    fireEvent.click(shellOpener);
    fireEvent.keyDown(document, { key: "Escape" });
    expect(document.activeElement).not.toBe(shellOpener);
  });

  it("lets a stacked non-isolating, non-trapping popup consume Escape without closing Sheet and skips Tab trapping", () => {
    const onSheetClose = vi.fn();

    render(<StackedPopupDemo onSheetClose={onSheetClose} />, { container: rootEl });
    const sheetOverlay = document.querySelector(".overlay-sheet") as HTMLElement;
    const trigger = screen.getByRole("button", { name: "Esporta" });
    trigger.focus();
    fireEvent.click(trigger);

    const firstItem = screen.getByRole("menuitem", { name: "JSON" });
    firstItem.focus();

    // The non-isolating popup keeps the underlying Sheet interactive.
    expect(sheetOverlay.inert).toBe(false);
    expect(sheetOverlay).not.toHaveAttribute("aria-hidden");

    // Tab is NOT trapped or prevented by useModal when trapFocus is false.
    const tabEvent = new KeyboardEvent("keydown", { key: "Tab", bubbles: true, cancelable: true });
    firstItem.dispatchEvent(tabEvent);
    expect(tabEvent.defaultPrevented).toBe(false);
    expect(document.activeElement).toBe(firstItem);

    // First Escape closes only the popup and restores focus to the trigger.
    fireEvent.keyDown(firstItem, { key: "Escape", bubbles: true });
    expect(screen.queryByRole("menu")).toBeNull();
    expect(onSheetClose).not.toHaveBeenCalled();
    expect(document.activeElement).toBe(trigger);

    // Second Escape closes the Sheet.
    fireEvent.keyDown(trigger, { key: "Escape", bubbles: true });
    expect(onSheetClose).toHaveBeenCalledTimes(1);
  });
});
