import { useState } from "react";

export type VisualJsonMode = "visual" | "json";

export type VisualSwitchResult = { ok: true } | { ok: false; error?: string };

export interface UseVisualJsonModeOptions {
  /** Whether the editor starts in visual mode (evaluated once on mount). */
  initialVisual: boolean | (() => boolean);
  /** Validates and resyncs visual state before leaving JSON mode. Return `{ ok: false }` to stay in JSON mode. */
  canEnterVisual: () => VisualSwitchResult;
  /** Optional callback invoked when transitioning from visual to JSON mode. */
  onEnterJson?: () => void;
  /** Optional callback invoked when a switch error is set or cleared (for callers sharing form error state). */
  onSwitchError?: (error: string | undefined) => void;
}

/**
 * Shared Visual / JSON editing mode state machine for guided editors.
 */
export function useVisualJsonMode({
  initialVisual,
  canEnterVisual,
  onEnterJson,
  onSwitchError,
}: UseVisualJsonModeOptions) {
  const [mode, setMode] = useState<VisualJsonMode>(() => {
    const visual = typeof initialVisual === "function" ? initialVisual() : initialVisual;
    return visual ? "visual" : "json";
  });
  const [switchError, setSwitchError] = useState<string | undefined>();

  const clearSwitchError = () => {
    setSwitchError(undefined);
    onSwitchError?.(undefined);
  };

  const switchMode = (nextMode: VisualJsonMode) => {
    if (nextMode === mode) return;
    if (nextMode === "json") {
      setSwitchError(undefined);
      onEnterJson?.();
      setMode("json");
      return;
    }
    const res = canEnterVisual();
    if (!res.ok) {
      setSwitchError(res.error);
      if (res.error !== undefined) onSwitchError?.(res.error);
      return;
    }
    setSwitchError(undefined);
    onSwitchError?.(undefined);
    setMode("visual");
  };

  return { mode, switchError, clearSwitchError, switchMode };
}
