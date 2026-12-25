// @vitest-environment jsdom
import { act, renderHook } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { useVisualJsonMode } from "./useVisualJsonMode";

describe("useVisualJsonMode", () => {
  it("initializes mode from boolean or predicate", () => {
    const predicate = vi.fn(() => false);
    const { result: fromBool } = renderHook(() =>
      useVisualJsonMode({ initialVisual: true, canEnterVisual: () => ({ ok: true }) }),
    );
    const { result: fromFn, rerender } = renderHook(() =>
      useVisualJsonMode({ initialVisual: predicate, canEnterVisual: () => ({ ok: true }) }),
    );

    expect(fromBool.current.mode).toBe("visual");
    expect(fromBool.current.switchError).toBeUndefined();
    expect(fromFn.current.mode).toBe("json");
    rerender();
    expect(predicate).toHaveBeenCalledTimes(1);
  });

  it("switches validly between visual and json and invokes callbacks", () => {
    const onEnterJson = vi.fn();
    const onSwitchError = vi.fn();
    const canEnterVisual = vi.fn(() => ({ ok: true as const }));

    const { result } = renderHook(() =>
      useVisualJsonMode({ initialVisual: true, canEnterVisual, onEnterJson, onSwitchError }),
    );

    // Switching to the current mode is a no-op
    act(() => result.current.switchMode("visual"));
    expect(canEnterVisual).not.toHaveBeenCalled();
    expect(onEnterJson).not.toHaveBeenCalled();

    // Visual -> JSON
    act(() => result.current.switchMode("json"));
    expect(result.current.mode).toBe("json");
    expect(onEnterJson).toHaveBeenCalledTimes(1);

    // JSON -> JSON is a no-op
    act(() => result.current.switchMode("json"));
    expect(onEnterJson).toHaveBeenCalledTimes(1);

    // JSON -> Visual
    act(() => result.current.switchMode("visual"));
    expect(canEnterVisual).toHaveBeenCalledTimes(1);
    expect(result.current.mode).toBe("visual");
    expect(result.current.switchError).toBeUndefined();
    expect(onSwitchError).toHaveBeenLastCalledWith(undefined);
  });

  it("blocks switching to visual with an error message and allows clearing it", () => {
    let valid = false;
    const onSwitchError = vi.fn();
    const { result } = renderHook(() =>
      useVisualJsonMode({
        initialVisual: false,
        canEnterVisual: () => (valid ? { ok: true } : { ok: false, error: "Invalid JSON" }),
        onSwitchError,
      }),
    );

    act(() => result.current.switchMode("visual"));
    expect(result.current.mode).toBe("json");
    expect(result.current.switchError).toBe("Invalid JSON");
    expect(onSwitchError).toHaveBeenLastCalledWith("Invalid JSON");

    act(() => result.current.clearSwitchError());
    expect(result.current.switchError).toBeUndefined();
    expect(onSwitchError).toHaveBeenLastCalledWith(undefined);

    // Retrying after fixing succeeds and switches to visual
    valid = true;
    act(() => result.current.switchMode("visual"));
    expect(result.current.mode).toBe("visual");
    expect(result.current.switchError).toBeUndefined();
  });

  it("blocks switching to visual without an error message", () => {
    const onSwitchError = vi.fn();
    const { result } = renderHook(() =>
      useVisualJsonMode({
        initialVisual: false,
        canEnterVisual: () => ({ ok: false }),
        onSwitchError,
      }),
    );

    act(() => result.current.switchMode("visual"));
    expect(result.current.mode).toBe("json");
    expect(result.current.switchError).toBeUndefined();
    expect(onSwitchError).not.toHaveBeenCalled();
  });
});
