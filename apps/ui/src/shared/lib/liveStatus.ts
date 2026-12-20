import { useCallback, useEffect, useRef, useState } from "react";

/** Default debounce delay (ms) for keystroke-driven filter announcements. */
export const LIVE_DEBOUNCE_MS = 300;

export interface UseLiveAnnouncementOptions {
  /** Debounce delay in ms for reactive `value` updates. Defaults to 300ms. */
  delay?: number;
  /** When false, reactive updates are paused (e.g. while an async query is fetching). Defaults to true. */
  enabled?: boolean;
}

export interface LiveAnnouncementControl {
  /** Current text to pass to `<LiveStatus message={...} />`. */
  message: string;
  /** Imperatively announce a status message (re-announces even if identical to the previous message). */
  announce: (text: string) => void;
  /** Silently clear the live region without announcing. */
  clear: () => void;
}

/**
 * Coordinates polite screen-reader status announcements for `<LiveStatus>`:
 * - Suppresses reactive announcements on initial mount so static views stay silent.
 * - Debounces rapid reactive updates (default 300ms) to avoid queued speech chatter while typing.
 * - Supports repeating identical messages (e.g. consecutive copy clicks) by clearing and restoring
 *   the text across a macrotask boundary without adding invisible characters.
 */
export function useLiveAnnouncement(
  value?: string | null,
  options: UseLiveAnnouncementOptions = {},
): LiveAnnouncementControl {
  const { delay = LIVE_DEBOUNCE_MS, enabled = true } = options;
  const [message, setMessage] = useState("");
  const currentRef = useRef("");
  const debounceTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const repeatTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const mountedRef = useRef(false);
  const lastValueRef = useRef<string | null | undefined>(value);

  const clearTimers = useCallback(() => {
    if (debounceTimer.current !== null) {
      clearTimeout(debounceTimer.current);
      debounceTimer.current = null;
    }
    if (repeatTimer.current !== null) {
      clearTimeout(repeatTimer.current);
      repeatTimer.current = null;
    }
  }, []);

  const announce = useCallback(
    (text: string) => {
      clearTimers();
      if (!text) {
        currentRef.current = "";
        setMessage("");
        return;
      }
      if (currentRef.current === text) {
        currentRef.current = "";
        setMessage("");
        repeatTimer.current = setTimeout(() => {
          repeatTimer.current = null;
          currentRef.current = text;
          setMessage(text);
        }, 0);
        return;
      }
      currentRef.current = text;
      setMessage(text);
    },
    [clearTimers],
  );

  const clear = useCallback(() => {
    clearTimers();
    currentRef.current = "";
    setMessage("");
  }, [clearTimers]);

  useEffect(() => {
    if (!mountedRef.current) {
      mountedRef.current = true;
      lastValueRef.current = value;
      return;
    }
    if (value === undefined) return;
    if (!enabled) {
      if (debounceTimer.current !== null) {
        clearTimeout(debounceTimer.current);
        debounceTimer.current = null;
      }
      return;
    }
    if (value === lastValueRef.current) return;
    lastValueRef.current = value;

    if (debounceTimer.current !== null) {
      clearTimeout(debounceTimer.current);
      debounceTimer.current = null;
    }

    if (!value) {
      clear();
      return;
    }
    if (delay <= 0) {
      announce(value);
      return;
    }
    debounceTimer.current = setTimeout(() => {
      debounceTimer.current = null;
      announce(value);
    }, delay);
  }, [value, delay, enabled, announce, clear]);

  useEffect(() => clearTimers, [clearTimers]);

  return { message, announce, clear };
}
