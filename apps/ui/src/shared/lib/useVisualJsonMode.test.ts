// @vitest-environment jsdom
import { act, renderHook } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { useVisualJsonMode } from "./useVisualJsonMode";

describe("useVisualJsonMode", () => {
  it("initializes mode from initialVisual predicate once on mount", () => {
    const visualPred = vi.fn(() => true);
    const { result, rerender } = renderHook(() =>
      useVisualJsonMode({
        initialVisual: visualPred,
        onEnterVisual: () => ({ ok: true }),
      }),
    );

    expect(result.current.mode).toBe("visual");
    expect(result.current.switchError).toBeUndefined();
    expect(visualPred).toHaveBeenCalledTimes(1);

    rerender();
    expect(visualPred).toHaveBeenCalledTimes(1);

    const { result: jsonResult } = renderHook(() =>
      useVisualJsonMode({
        initialVisual: () => false,
        onEnterVisual: () => ({ ok: true }),
      }),
    );
    expect(jsonResult.current.mode).toBe("json");
  });

  it("switches between visual and json modes and ignores no-op switches", () => {
    const onEnterJson = vi.fn();
    const onEnterVisual = vi.fn(() => ({ ok: true as const }));
    const onError = vi.fn();

    const { result } = renderHook(() =>
      useVisualJsonMode({
        initialVisual: () => true,
        onEnterVisual,
        onEnterJson,
        onError,
      }),
    );

    // No-op switch to current mode
    act(() => result.current.switchMode("visual"));
    expect(onEnterVisual).not.toHaveBeenCalled();
    expect(onEnterJson).not.toHaveBeenCalled();

    // Switch to JSON
    act(() => result.current.switchMode("json"));
    expect(result.current.mode).toBe("json");
    expect(onEnterJson).toHaveBeenCalledTimes(1);

    // No-op switch to JSON again
    act(() => result.current.switchMode("json"));
    expect(onEnterJson).toHaveBeenCalledTimes(1);

    // Switch back to Visual
    act(() => result.current.switchMode("visual"));
    expect(result.current.mode).toBe("visual");
    expect(onEnterVisual).toHaveBeenCalledTimes(1);
    expect(onError).toHaveBeenCalledWith(undefined);
    expect(result.current.switchError).toBeUndefined();
  });

  it("blocks switching to visual with an error message and reports it via onError", () => {
    const onError = vi.fn();
    const { result } = renderHook(() =>
      useVisualJsonMode({
        initialVisual: () => false,
        onEnterVisual: () => ({ ok: false, error: "Invalid JSON" }),
        onError,
      }),
    );

    act(() => result.current.switchMode("visual"));
    expect(result.current.mode).toBe("json");
    expect(result.current.switchError).toBe("Invalid JSON");
    expect(onError).toHaveBeenCalledWith("Invalid JSON");
  });

  it("blocks switching to visual without an error message without setting switchError or calling onError", () => {
    const onError = vi.fn();
    const onBlocked = vi.fn();
    const { result } = renderHook(() =>
      useVisualJsonMode({
        initialVisual: () => false,
        onEnterVisual: () => {
          onBlocked();
          return { ok: false };
        },
        onError,
      }),
    );

    act(() => result.current.switchMode("visual"));
    expect(result.current.mode).toBe("json");
    expect(onBlocked).toHaveBeenCalledTimes(1);
    expect(result.current.switchError).toBeUndefined();
    expect(onError).not.toHaveBeenCalled();
  });

  it("clears switchError via clearSwitchError and on subsequent valid visual switch", () => {
    let valid = false;
    const onError = vi.fn();
    const { result } = renderHook(() =>
      useVisualJsonMode({
        initialVisual: () => false,
        onEnterVisual: () => (valid ? { ok: true } : { ok: false, error: "Bad syntax" }),
        onError,
      }),
    );

    act(() => result.current.switchMode("visual"));
    expect(result.current.switchError).toBe("Bad syntax");
    expect(onError).toHaveBeenLastCalledWith("Bad syntax");

    act(() => result.current.clearSwitchError());
    expect(result.current.switchError).toBeUndefined();
    expect(onError).toHaveBeenLastCalledWith(undefined);

    // Trigger error again, then succeed
    act(() => result.current.switchMode("visual"));
    expect(result.current.switchError).toBe("Bad syntax");

    valid = true;
    act(() => result.current.switchMode("visual"));
    expect(result.current.mode).toBe("visual");
    expect(result.current.switchError).toBeUndefined();
    expect(onError).toHaveBeenLastCalledWith(undefined);
  });
});
