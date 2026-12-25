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
    expect(polite).toHaveClass("sr-only");
    expect(assertive).toHaveAttribute("aria-live", "assertive");
    expect(assertive).toHaveAttribute("aria-atomic", "true");
    expect(assertive).toHaveClass("sr-only");
  });

  it("keeps interactive toast cards outside live regions and announces only plain toast text", async () => {
    const user = userEvent.setup();
    render(<ToastHost />);

    const polite = screen.getByRole("status");
    const assertive = screen.getByRole("alert");

    act(() => {
      toast("Operazione completata");
      toast("Connessione rifiutata", "crit");
    });

    // Live regions announce only the plain toast text and contain zero focusable controls.
    expect(polite).toHaveTextContent("Operazione completata");
    expect(assertive).toHaveTextContent("Connessione rifiutata");
    expect(within(polite).queryByRole("button")).toBeNull();
    expect(within(assertive).queryByRole("button")).toBeNull();

    const cards = Array.from(document.querySelectorAll<HTMLElement>(".toast"));
    expect(cards).toHaveLength(2);
    const politeCard = cards.find((el) => !el.classList.contains("crit")) as HTMLElement;
    const critCard = cards.find((el) => el.classList.contains("crit")) as HTMLElement;
    expect(polite.contains(politeCard)).toBe(false);
    expect(assertive.contains(critCard)).toBe(false);

    // Clicking the toast text/container itself does not dismiss it.
    await user.click(within(politeCard).getByText("Operazione completata"));
    expect(within(politeCard).getByText("Operazione completata")).toBeInTheDocument();

    // Every toast has a focusable close button with localized accessible name.
    const politeClose = within(politeCard).getByRole("button", { name: "Chiudi" });
    const critClose = within(critCard).getByRole("button", { name: "Chiudi" });

    // Dismiss polite toast with Enter on close button.
    politeClose.focus();
    await user.keyboard("{Enter}");
    expect(document.querySelectorAll(".toast:not(.crit)")).toHaveLength(0);
    expect(polite).toHaveTextContent("");

    // Dismiss critical toast with Space on close button.
    critClose.focus();
    await user.keyboard(" ");
    expect(document.querySelectorAll(".toast.crit")).toHaveLength(0);
    expect(assertive).toHaveTextContent("");
  });

  it("announces each new toast without re-reading older sibling toasts when one is dismissed", async () => {
    const user = userEvent.setup();
    render(<ToastHost />);
    const polite = screen.getByRole("status");

    act(() => toast("Prima notifica"));
    expect(polite).toHaveTextContent("Prima notifica");

    act(() => toast("Seconda notifica"));
    expect(polite).toHaveTextContent("Seconda notifica");

    // Dismiss the second toast while the first remains visible: the live region must NOT re-read "Prima notifica".
    const secondCard = Array.from(document.querySelectorAll<HTMLElement>(".toast")).find((el) =>
      el.textContent?.includes("Seconda notifica"),
    ) as HTMLElement;
    await user.click(within(secondCard).getByRole("button", { name: "Chiudi" }));

    expect(document.querySelectorAll(".toast")).toHaveLength(1);
    expect(polite).not.toHaveTextContent("Prima notifica");
    expect(within(polite).queryByRole("button")).toBeNull();
  });

  it("dismisses a toast on Escape when focus is inside it and localizes the close button in English", async () => {
    forceLocale("en");
    const user = userEvent.setup();
    render(<ToastHost />);

    act(() => toast("Critical failure", "crit"));

    const assertive = screen.getByRole("alert");
    expect(assertive).toHaveTextContent("Critical failure");
    const critCard = document.querySelector(".toast.crit") as HTMLElement;
    const closeBtn = within(critCard).getByRole("button", { name: "Close" });
    closeBtn.focus();
    await user.keyboard("{Escape}");

    expect(document.querySelector(".toast.crit")).toBeNull();
    expect(assertive).toHaveTextContent("");
  });

  it("pauses auto-dismiss on hover or keyboard focus and resumes only when both end", () => {
    vi.useFakeTimers();
    render(<ToastHost />);

    act(() => toast("Messaggio temporaneo"));
    const toastEl = document.querySelector(".toast") as HTMLElement;
    const closeBtn = within(toastEl).getByRole("button", { name: "Chiudi" });

    // Advance 2000ms, then hover to pause.
    act(() => vi.advanceTimersByTime(2000));
    fireEvent.mouseEnter(toastEl);
    act(() => vi.advanceTimersByTime(10_000));
    expect(document.querySelector(".toast")).toBeInTheDocument();

    // Focus close button while hovered, then mouseLeave: should stay paused because focus is still inside.
    fireEvent.focus(closeBtn);
    fireEvent.mouseLeave(toastEl);
    act(() => vi.advanceTimersByTime(10_000));
    expect(document.querySelector(".toast")).toBeInTheDocument();

    // Blur out of the toast: remaining ~1800ms resumes and dismisses the toast.
    fireEvent.blur(closeBtn, { relatedTarget: document.body });
    act(() => vi.advanceTimersByTime(1700));
    expect(document.querySelector(".toast")).toBeInTheDocument();

    act(() => vi.advanceTimersByTime(150));
    expect(document.querySelector(".toast")).toBeNull();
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
      expect(assertive).toHaveTextContent("Errore durante il salvataggio");
      const critCard = toastsContainer.querySelector(".toast.crit") as HTMLElement;
      const closeBtn = within(critCard).getByRole("button", { name: "Chiudi" });
      closeBtn.focus();
      await user.keyboard("{Escape}");

      expect(toastsContainer.querySelector(".toast.crit")).toBeNull();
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
