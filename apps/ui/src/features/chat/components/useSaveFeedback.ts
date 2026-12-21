import { useCallback, useEffect, useRef, useState } from "react";
import { errorMessage } from "../../../shared/lib/errors";

export type SaveFeedbackState = "idle" | "saving" | "saved" | "error";

const SAVED_BADGE_MS = 2000;

/**
 * Tracks per-control pending flags, inline error messages, and a shared transient
 * Saving / Saved status indicator for session control panels (`Inspector` and `ConversationOptions`).
 */
export function useSaveFeedback<K extends string>(sessionId?: string | null) {
  const [pending, setPending] = useState<Partial<Record<K, boolean>>>({});
  const [errors, setErrors] = useState<Partial<Record<K, string>>>({});
  const [status, setStatus] = useState<"idle" | "saving" | "saved">("idle");
  const savedTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const mountedRef = useRef(true);

  const clearSavedTimer = useCallback(() => {
    if (savedTimerRef.current) {
      clearTimeout(savedTimerRef.current);
      savedTimerRef.current = null;
    }
  }, []);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      clearSavedTimer();
    };
  }, [clearSavedTimer]);

  // Reset transient feedback when switching sessions.
  // biome-ignore lint/correctness/useExhaustiveDependencies: sessionId intentionally resets panel feedback on switch.
  useEffect(() => {
    clearSavedTimer();
    setPending({});
    setErrors({});
    setStatus("idle");
  }, [sessionId, clearSavedTimer]);

  const markSaved = useCallback(() => {
    clearSavedTimer();
    setStatus("saved");
    savedTimerRef.current = setTimeout(() => {
      savedTimerRef.current = null;
      if (mountedRef.current) setStatus("idle");
    }, SAVED_BADGE_MS);
  }, [clearSavedTimer]);

  const notifyExternalState = useCallback(
    (next: SaveFeedbackState) => {
      if (!mountedRef.current) return;
      if (next === "saving") {
        clearSavedTimer();
        setStatus("saving");
      } else if (next === "saved") {
        markSaved();
      } else {
        clearSavedTimer();
        setStatus("idle");
      }
    },
    [clearSavedTimer, markSaved],
  );

  const runAction = useCallback(
    async (key: K, action: () => Promise<unknown> | void): Promise<boolean> => {
      clearSavedTimer();
      setPending((prev) => ({ ...prev, [key]: true }));
      setErrors((prev) => {
        if (!prev[key]) return prev;
        const copy = { ...prev };
        delete copy[key];
        return copy;
      });
      setStatus("saving");
      try {
        await Promise.resolve(action());
        if (!mountedRef.current) return true;
        setPending((prev) => ({ ...prev, [key]: false }));
        markSaved();
        return true;
      } catch (err) {
        if (!mountedRef.current) return false;
        setPending((prev) => ({ ...prev, [key]: false }));
        setStatus("idle");
        setErrors((prev) => ({ ...prev, [key]: errorMessage(err) }));
        return false;
      }
    },
    [clearSavedTimer, markSaved],
  );

  return {
    pending,
    errors,
    status,
    runAction,
    notifyExternalState,
  };
}
