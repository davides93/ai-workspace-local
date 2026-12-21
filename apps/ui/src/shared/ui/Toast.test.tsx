import { act, fireEvent, render, renderHook, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { forceLocale } from "../i18n/locale";
import { dismissToast, pauseToast, resumeToast, toast, useToasts } from "../lib/toast";
import { Dialog } from "./Dialog";
import { ToastHost } from "./Toast";

function clearAllToasts() {
  const { result, unmount } = renderHook(() => useToasts());
  act(() => {
    for (const item of [...result.current]) dismissToast(item.id);
  });
  unmount();
}

afterEach(() => {
  clearAllToasts();
  vi.useRealTimers();
  forceLocale("it");
});

describe("toast timer store", () => {
  it("auto-dismisses non-critical toasts after 3800ms and supports pause/resume of remaining duration", () => {
    vi.useFakeTimers();
    const { result } = renderHook(() => useToasts());

    act(() => toast("Salvato"));
    expect(result.current).toHaveLength(1);
    const id = result.current[0].id;

    // Advance 2000ms, then pause: 1800ms should remain.
    act(() => vi.advanceTimersByTime(2000));
    expect(result.current).toHaveLength(1);

    act(() => pauseToast(id));
    // Even after a long time paused, the toast remains visible.
    act(() => vi.advanceTimersByTime(10_000));
    expect(result.current).toHaveLength(1);

    // Resume: still present before the remaining 1800ms elapses, dismissed once it elapses.
    act(() => resumeToast(id));
    act(() => vi.advanceTimersByTime(1700));
    expect(result.current).toHaveLength(1);

    act(() => vi.advanceTimersByTime(150));
    expect(result.current).toHaveLength(0);
  });

  it("never auto-dismisses critical toasts until explicitly dismissed", () => {
    vi.useFakeTimers();
    const { result } = renderHook(() => useToasts());

    act(() => toast("Errore critico", "crit"));
    expect(result.current).toHaveLength(1);
    const id = result.current[0].id;

    act(() => vi.advanceTimersByTime(60_000));
    expect(result.current).toHaveLength(1);

    act(() => dismissToast(id));
    expect(result.current).toHaveLength(0);
  });
});

describe("ToastHost", () => {
  it("keeps polite and assertive atomic live regions permanently mounted even when empty", () => {
    render(<ToastHost />);
    const polite = screen.getByRole("status");
    const assertive = screen.getByRole("alert");

    expect(polite).toHaveAttribute("aria-live", "polite");
    expect(polite).toHaveAttribute("aria-atomic", "true");
    expect(assertive).toHaveAttribute("aria-live", "assertive");
    expect(assertive).toHaveAttribute("aria-atomic", "true");
  });

  it("renders non-clickable toast containers with focusable localized close buttons", async () => {
    const user = userEvent.setup();
    render(<ToastHost />);

    act(() => {
      toast("Operazione completata");
      toast("Connessione rifiutata", "crit");
    });

    const polite = screen.getByRole("status");
    const assertive = screen.getByRole("alert");

    // Clicking the toast text/container itself does not dismiss it.
    await user.click(within(polite).getByText("Operazione completata"));
    expect(within(polite).getByText("Operazione completata")).toBeInTheDocument();

    // Every toast has a focusable close button with localized accessible name.
    const politeClose = within(polite).getByRole("button", { name: "Chiudi" });
    const critClose = within(assertive).getByRole("button", { name: "Chiudi" });

    // Dismiss polite toast with Enter on close button.
    politeClose.focus();
    await user.keyboard("{Enter}");
    expect(within(polite).queryByText("Operazione completata")).not.toBeInTheDocument();

    // Dismiss critical toast with Space on close button.
    critClose.focus();
    await user.keyboard(" ");
    expect(within(assertive).queryByText("Connessione rifiutata")).not.toBeInTheDocument();
  });

  it("dismisses a toast on Escape when focus is inside it and localizes the close button in English", async () => {
    forceLocale("en");
    const user = userEvent.setup();
    render(<ToastHost />);

    act(() => toast("Critical failure", "crit"));

    const assertive = screen.getByRole("alert");
    const closeBtn = within(assertive).getByRole("button", { name: "Close" });
    closeBtn.focus();
    await user.keyboard("{Escape}");

    expect(within(assertive).queryByText("Critical failure")).not.toBeInTheDocument();
  });

  it("pauses auto-dismiss on hover or keyboard focus and resumes only when both end", () => {
    vi.useFakeTimers();
    render(<ToastHost />);

    act(() => toast("Messaggio temporaneo"));
    const polite = screen.getByRole("status");
    const toastEl = within(polite).getByText("Messaggio temporaneo").closest(".toast") as HTMLElement;
    const closeBtn = within(polite).getByRole("button", { name: "Chiudi" });

    // Advance 2000ms, then hover to pause.
    act(() => vi.advanceTimersByTime(2000));
    fireEvent.mouseEnter(toastEl);
    act(() => vi.advanceTimersByTime(10_000));
    expect(within(polite).getByText("Messaggio temporaneo")).toBeInTheDocument();

    // Focus close button while hovered, then mouseLeave: should stay paused because focus is still inside.
    fireEvent.focus(closeBtn);
    fireEvent.mouseLeave(toastEl);
    act(() => vi.advanceTimersByTime(10_000));
    expect(within(polite).getByText("Messaggio temporaneo")).toBeInTheDocument();

    // Blur out of the toast: remaining ~1800ms resumes and dismisses the toast.
    fireEvent.blur(closeBtn, { relatedTarget: document.body });
    act(() => vi.advanceTimersByTime(1700));
    expect(within(polite).getByText("Messaggio temporaneo")).toBeInTheDocument();

    act(() => vi.advanceTimersByTime(150));
    expect(within(polite).queryByText("Messaggio temporaneo")).not.toBeInTheDocument();
  });

  it("portals into document.body outside #root and stays reachable while a Dialog is open", async () => {
    const user = userEvent.setup();
    const onClose = vi.fn();
    const rootEl = document.createElement("div");
    rootEl.id = "root";
    document.body.appendChild(rootEl);

    try {
      render(
        <>
          <Dialog title="Conferma" onClose={onClose}>
            <p>Contenuto</p>
          </Dialog>
          <ToastHost />
        </>,
        { container: rootEl },
      );

      act(() => toast("Errore durante il salvataggio", "crit"));

      const toastsContainer = document.querySelector(".toasts") as HTMLElement;
      expect(toastsContainer).toBeInTheDocument();
      expect(toastsContainer.parentElement).toBe(document.body);
      expect(rootEl.contains(toastsContainer)).toBe(false);
      expect(rootEl.inert).toBe(true);
      expect(rootEl).toHaveAttribute("aria-hidden", "true");
      expect(toastsContainer.inert).toBeFalsy();
      expect(toastsContainer).not.toHaveAttribute("inert");
      expect(toastsContainer).not.toHaveAttribute("aria-hidden");

      const assertive = screen.getByRole("alert");
      const closeBtn = within(assertive).getByRole("button", { name: "Chiudi" });
      closeBtn.focus();
      await user.keyboard("{Escape}");

      expect(within(assertive).queryByText("Errore durante il salvataggio")).not.toBeInTheDocument();
      expect(onClose).not.toHaveBeenCalled();
    } finally {
      rootEl.remove();
    }
  });

  it("restores focus to the previously focused element when a focused toast is dismissed via Escape or close button", async () => {
    const user = userEvent.setup();
    render(
      <>
        <button type="button">Origine</button>
        <ToastHost />
      </>,
    );

    const origin = screen.getByRole("button", { name: "Origine" });

    // Dismiss via Escape restores focus to Origine
    act(() => toast("Notifica uno", "crit"));
    origin.focus();
    const closeOne = screen.getByRole("button", { name: "Chiudi" });
    closeOne.focus();
    await user.keyboard("{Escape}");
    expect(screen.queryByText("Notifica uno")).toBeNull();
    expect(document.activeElement).toBe(origin);

    // Dismiss via close button restores focus to Origine
    act(() => toast("Notifica due", "crit"));
    origin.focus();
    const closeTwo = screen.getByRole("button", { name: "Chiudi" });
    closeTwo.focus();
    await user.keyboard("{Enter}");
    expect(screen.queryByText("Notifica due")).toBeNull();
    expect(document.activeElement).toBe(origin);
  });
});
