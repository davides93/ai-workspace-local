import { useCallback, useEffect, useRef, useState } from "react";
import { errorMessage } from "../../../shared/lib/errors";
import { toast } from "../../../shared/lib/toast";
import { isRunFailureClaimed } from "../runWrites";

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
  // One object per chat shown, with what is still unanswered there. An action answered after a switch is told
  // apart from the current ones, and the badge says "Saved" only when nothing else is in flight.
  const shownRef = useRef({ sessionId, actions: 0, fields: false });
  if (shownRef.current.sessionId !== sessionId) shownRef.current = { sessionId, actions: 0, fields: false };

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
      const shown = shownRef.current;
      shown.fields = next === "saving";
      if (next === "saving" || shown.actions > 0) {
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
      const shown = shownRef.current;
      const stillShown = () => mountedRef.current && shownRef.current === shown;
      clearSavedTimer();
      setPending((prev) => ({ ...prev, [key]: true }));
      setErrors((prev) => {
        if (!prev[key]) return prev;
        const copy = { ...prev };
        delete copy[key];
        return copy;
      });
      setStatus("saving");
      shown.actions += 1;
      try {
        await Promise.resolve(action());
        shown.actions -= 1;
        if (!stillShown()) return true;
        setPending((prev) => ({ ...prev, [key]: false }));
        if (shown.actions === 0 && !shown.fields) markSaved();
        return true;
      } catch (err) {
        shown.actions -= 1;
        if (!stillShown()) {
          // The panel cannot show it any more: say it once, app-wide, unless a held message already does.
          if (!isRunFailureClaimed(err)) toast(errorMessage(err), "crit");
          return false;
        }
        setPending((prev) => ({ ...prev, [key]: false }));
        setStatus(shown.actions > 0 || shown.fields ? "saving" : "idle");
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
