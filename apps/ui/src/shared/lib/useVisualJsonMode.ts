import { useState } from "react";

export type VisualJsonMode = "visual" | "json";

export type VisualSwitchResult = { ok: true } | { ok: false; error?: string };

export interface UseVisualJsonModeOptions {
  /** Predicate evaluated once on mount to pick the initial mode (`true` → `"visual"`, `false` → `"json"`). */
  initialVisual: () => boolean;
  /** Validates and resyncs visual state before leaving JSON mode. */
  onEnterVisual: () => VisualSwitchResult;
  /** Optional side effect run when switching from visual mode to JSON mode. */
  onEnterJson?: () => void;
  /** Optional error sink for callers that share error state with form submission. */
  onError?: (error: string | undefined) => void;
}

/** Shared state machine for guided editors with a Visual view and a raw JSON fallback. */
export function useVisualJsonMode({ initialVisual, onEnterVisual, onEnterJson, onError }: UseVisualJsonModeOptions) {
  const [mode, setMode] = useState<VisualJsonMode>(() => (initialVisual() ? "visual" : "json"));
  const [switchError, setSwitchError] = useState<string | undefined>();

  const clearSwitchError = () => {
    setSwitchError(undefined);
    onError?.(undefined);
  };

  const switchMode = (nextMode: VisualJsonMode) => {
    if (nextMode === mode) return;
    if (nextMode === "json") {
      setSwitchError(undefined);
      onEnterJson?.();
      setMode("json");
      return;
    }
    const res = onEnterVisual();
    if (!res.ok) {
      if (res.error !== undefined) {
        setSwitchError(res.error);
        onError?.(res.error);
      }
      return;
    }
    setSwitchError(undefined);
    onError?.(undefined);
    setMode("visual");
  };

  return { mode, switchError, clearSwitchError, switchMode };
}
