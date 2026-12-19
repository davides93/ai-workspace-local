import { useCallback, useEffect, useRef, useState } from "react";
import { blockNavigation } from "./navGate";

/** Normalizes `/agents/x`, `agents/x` and `#/agents/x` to a hash. */
function toHash(to: string): string {
  return to.startsWith("#") ? to : `#${to.startsWith("/") ? to : `/${to}`}`;
}

type PendingExit = { kind: "nav"; to: string } | { kind: "action"; run: () => void };

export interface UnsavedGuard {
  /** Hash the user tried to reach while the form had unsaved changes; null when nothing is waiting or an action is pending. */
  pending: string | null;
  /** True when a route transition or guarded action is waiting for confirmation. */
  isPending: boolean;
  /** Dismisses the prompt and keeps editing. */
  stay: () => void;
  /** Throws the changes away (`onDiscard`) and completes the pending navigation or action. */
  leave: () => void;
  /** Completes the pending navigation or action without discarding (e.g. after a successful save). */
  proceed: () => void;
  /** Runs `action` immediately when clean, or queues it behind the confirmation prompt when dirty. */
  guardAction: (action: () => void) => void;
  /** Goes to `to` without asking (for navigation the form itself triggers, e.g. after a successful save). */
  go: (to: string, opts?: { replace?: boolean }) => void;
}

/**
 * Guards a form with unsaved changes against leaving it or dismissing its overlay.
 *
 * The router is a hash router, so every route way out (a link, the rail, the back button, a tab) ends in a
 * `hashchange`. The navigation gate (see `navGate`) asks this guard before the router renders the new
 * route: while `dirty` is true the old URL is put back and the target is kept as pending; non-route
 * dismissals (Close, Cancel, Escape, backdrop) call `guardAction(fn)` to queue the same confirmation
 * prompt. Closing or reloading the tab asks through the browser's own prompt.
 */
export function useUnsavedGuard(
  dirty: boolean,
  opts: {
    onDiscard?: () => void;
    /** True when moving between these two hashes keeps the form alive (a tab or a drawer of the same page). */
    keep?: (from: string, to: string) => boolean;
  } = {},
): UnsavedGuard {
  const [pendingState, setPendingState] = useState<PendingExit | null>(null);
  const pendingRef = useRef<PendingExit | null>(null);
  pendingRef.current = pendingState;
  const dirtyRef = useRef(dirty);
  dirtyRef.current = dirty;
  const discardRef = useRef(opts.onDiscard);
  discardRef.current = opts.onDiscard;
  const keepRef = useRef(opts.keep);
  keepRef.current = opts.keep;
  /** Location the form itself navigates to: let it through once. */
  const allowed = useRef<string | null>(null);
  /** Confirmed action (e.g. closing a URL-backed drawer) may trigger a hashchange before React re-renders clean. */
  const bypassActionNav = useRef(false);
  if (!dirty) bypassActionNav.current = false;

  useEffect(
    () =>
      blockNavigation((to, from) => {
        if (bypassActionNav.current) {
          bypassActionNav.current = false;
          return false;
        }
        if (allowed.current === to) {
          allowed.current = null;
          return false;
        }
        if (!dirtyRef.current || keepRef.current?.(from, to)) return false;
        history.replaceState(null, "", `${location.pathname}${location.search}${from}`);
        setPendingState({ kind: "nav", to });
        return true;
      }),
    [],
  );

  useEffect(() => {
    if (!dirty) return;
    const onUnload = (e: BeforeUnloadEvent) => {
      e.preventDefault();
      e.returnValue = "";
    };
    window.addEventListener("beforeunload", onUnload);
    return () => window.removeEventListener("beforeunload", onUnload);
  }, [dirty]);

  const go = useCallback((to: string, o: { replace?: boolean } = {}) => {
    const hash = toHash(to);
    pendingRef.current = null;
    setPendingState(null);
    if (location.hash === hash) return;
    allowed.current = hash;
    if (o.replace) {
      history.replaceState(null, "", `${location.pathname}${location.search}${hash}`);
      window.dispatchEvent(new HashChangeEvent("hashchange"));
    } else {
      location.hash = hash;
    }
  }, []);

  const guardAction = useCallback((action: () => void) => {
    if (!dirtyRef.current) {
      action();
      return;
    }
    const next: PendingExit = { kind: "action", run: action };
    pendingRef.current = next;
    setPendingState(next);
  }, []);

  const stay = useCallback(() => {
    pendingRef.current = null;
    setPendingState(null);
  }, []);

  const proceed = useCallback(() => {
    const current = pendingRef.current;
    if (!current) return;
    pendingRef.current = null;
    setPendingState(null);
    if (current.kind === "nav") {
      go(current.to);
    } else {
      bypassActionNav.current = true;
      current.run();
    }
  }, [go]);

  const leave = useCallback(() => {
    if (!pendingRef.current) return;
    discardRef.current?.();
    proceed();
  }, [proceed]);

  return {
    pending: pendingState?.kind === "nav" ? pendingState.to : null,
    isPending: pendingState !== null,
    stay,
    leave,
    proceed,
    guardAction,
    go,
  };
}
