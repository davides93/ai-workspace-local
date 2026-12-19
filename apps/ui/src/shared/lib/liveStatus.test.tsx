import { act, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { LIVE_DEBOUNCE_MS, useLiveAnnouncement } from "./liveStatus";

afterEach(() => {
  vi.useRealTimers();
});

describe("useLiveAnnouncement", () => {
  it("suppresses reactive announcements on initial mount", () => {
    vi.useFakeTimers();
    const { result } = renderHook(({ value }) => useLiveAnnouncement(value), {
      initialProps: { value: "5 risultati trovati" as string | null },
    });

    expect(result.current.message).toBe("");
    act(() => vi.advanceTimersByTime(1000));
    expect(result.current.message).toBe("");
  });

  it("debounces rapid reactive filter updates by 300ms", () => {
    vi.useFakeTimers();
    const { result, rerender } = renderHook(({ value }) => useLiveAnnouncement(value), {
      initialProps: { value: null as string | null },
    });

    rerender({ value: "8 risultati trovati" });
    act(() => vi.advanceTimersByTime(150));
    expect(result.current.message).toBe("");

    rerender({ value: "3 risultati trovati" });
    act(() => vi.advanceTimersByTime(200));
    expect(result.current.message).toBe("");

    rerender({ value: "1 risultato trovato" });
    act(() => vi.advanceTimersByTime(LIVE_DEBOUNCE_MS - 1));
    expect(result.current.message).toBe("");

    act(() => vi.advanceTimersByTime(1));
    expect(result.current.message).toBe("1 risultato trovato");
  });

  it("waits until enabled is true before debouncing reactive updates", () => {
    vi.useFakeTimers();
    const { result, rerender } = renderHook(
      ({ value, enabled }) => useLiveAnnouncement(value, { enabled }),
      { initialProps: { value: null as string | null, enabled: false } },
    );

    rerender({ value: "Nessun risultato", enabled: false });
    act(() => vi.advanceTimersByTime(500));
    expect(result.current.message).toBe("");

    rerender({ value: "Nessun risultato", enabled: true });
    act(() => vi.advanceTimersByTime(LIVE_DEBOUNCE_MS));
    expect(result.current.message).toBe("Nessun risultato");
  });

  it("re-announces identical consecutive messages by clearing and restoring across a tick", () => {
    vi.useFakeTimers();
    const { result } = renderHook(() => useLiveAnnouncement());

    act(() => result.current.announce("Copiato"));
    expect(result.current.message).toBe("Copiato");

    // Second identical announcement clears first, then restores on next task.
    act(() => result.current.announce("Copiato"));
    expect(result.current.message).toBe("");

    act(() => vi.advanceTimersByTime(0));
    expect(result.current.message).toBe("Copiato");

    act(() => result.current.clear());
    expect(result.current.message).toBe("");
  });
});
