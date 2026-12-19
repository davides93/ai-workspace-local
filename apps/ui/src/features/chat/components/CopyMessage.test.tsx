import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { CopyMessage } from "./CopyMessage";

afterEach(() => {
  vi.useRealTimers();
});

describe("CopyMessage", () => {
  it("keeps aria-label stable, announces copy via LiveStatus, supports repeat clicks, and stays silent on timer reset", async () => {
    vi.useFakeTimers();
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });

    render(<CopyMessage text="Risposta di prova" />);
    const button = screen.getByRole("button", { name: "Copia la risposta" });
    const status = screen.getByRole("status");

    expect(button).not.toHaveAttribute("aria-live");
    expect(status).toHaveAttribute("aria-live", "polite");
    expect(status).toHaveAttribute("aria-atomic", "true");
    expect(status).toHaveTextContent("");

    button.focus();
    await act(async () => {
      fireEvent.click(button);
      await Promise.resolve();
    });

    expect(writeText).toHaveBeenCalledWith("Risposta di prova");
    expect(document.activeElement).toBe(button);
    expect(button).toHaveAttribute("aria-label", "Copia la risposta");
    expect(status).toHaveTextContent("Risposta copiata");

    // Timer reset after 1600ms restores icon/title without mutating aria-label or speaking idle label.
    act(() => vi.advanceTimersByTime(1600));
    expect(button).toHaveAttribute("aria-label", "Copia la risposta");
    expect(status).toHaveTextContent("Risposta copiata");

    // Consecutive copy click clears and restores the live message so screen readers re-announce it.
    await act(async () => {
      fireEvent.click(button);
      await Promise.resolve();
    });
    expect(status).toHaveTextContent("");
    act(() => vi.advanceTimersByTime(0));
    expect(status).toHaveTextContent("Risposta copiata");
    expect(document.activeElement).toBe(button);
  });
});
