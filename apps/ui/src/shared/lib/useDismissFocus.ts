import { type RefObject, useCallback, useLayoutEffect, useRef } from "react";

function isElementFocusable(el: HTMLElement | null | undefined, exclude?: HTMLElement | null): el is HTMLElement {
  if (!el?.isConnected) return false;
  if (exclude?.contains(el)) return false;
  if (el.closest("[inert]")) return false;
  if ("disabled" in el && (el as HTMLButtonElement).disabled) return false;
  return true;
}

export interface UseDismissFocusOptions {
  /**
   * Whether the dismissible region is currently visible/mounted.
   * Omit (defaults to `true`) when the hook lives inside the unmounting component itself;
   * pass a boolean when the hook lives in a parent that conditionally renders the region.
   */
  active?: boolean;
  /** Preferred fallback element to focus when the region dismisses. */
  fallbackRef?: RefObject<HTMLElement | null>;
  /** Optional fallback callback when `fallbackRef` is not set or not mounted. */
  onFallback?: () => void;
  /**
   * When `true`, attempts to restore the element that held focus immediately before entering
   * `regionRef` first, falling back to `fallbackRef` / `onFallback` if unavailable.
   * Defaults to `true` when neither `fallbackRef` nor `onFallback` is supplied.
   */
  restorePrevious?: boolean;
}

/**
 * Restores keyboard focus when a focused region (banner, strip, toast, or undo bar) unmounts
 * or hides (WCAG 2.2 SC 2.4.3).
 *
 * Attach `regionRef` to the dismissible container and call `markDismissed()` inside user-triggered
 * dismiss handlers (important when an async mutation disables the trigger before unmount).
 * Focus is never stolen when the region unmounts without having held focus or been dismissed by the user.
 */
export function useDismissFocus<TRegion extends HTMLElement = HTMLElement>(
  options?: UseDismissFocusOptions,
): {
  regionRef: RefObject<TRegion | null>;
  markDismissed: () => void;
} {
  const active = options?.active ?? true;
  const fallbackRef = options?.fallbackRef;
  const onFallbackRef = useRef(options?.onFallback);
  onFallbackRef.current = options?.onFallback;
  const restorePrevious = options?.restorePrevious ?? (!fallbackRef && !options?.onFallback);

  const regionRef = useRef<TRegion | null>(null);
  const previousFocusRef = useRef<HTMLElement | null>(null);
  const hasFocusRef = useRef(false);
  const dismissedRef = useRef(false);
  const pendingRestoreRef = useRef(false);

  const markDismissed = useCallback(() => {
    dismissedRef.current = true;
  }, []);

  const restore = useCallback(
    (regionEl: HTMLElement | null): boolean => {
      const focusPrevious = () => {
        const prev = previousFocusRef.current;
        if (isElementFocusable(prev, regionEl)) {
          prev.focus({ preventScroll: true });
          return true;
        }
        return false;
      };
      const focusFallback = () => {
        if (isElementFocusable(fallbackRef?.current, regionEl)) {
          fallbackRef.current.focus({ preventScroll: true });
          return true;
        }
        if (onFallbackRef.current) {
          onFallbackRef.current();
          return document.activeElement !== null && document.activeElement !== document.body;
        }
        return false;
      };

      if (restorePrevious) {
        return focusPrevious() || focusFallback();
      }
      return focusFallback() || focusPrevious();
    },
    [fallbackRef, restorePrevious],
  );

  // Track focus entering/leaving `regionRef` and restore focus when `active` flips to `false` or unmounts.
  useLayoutEffect(() => {
    if (!active) {
      if (pendingRestoreRef.current) {
        pendingRestoreRef.current = false;
        const activeEl = document.activeElement;
        if (activeEl === null || activeEl === document.body) {
          restore(null);
        }
      }
      return;
    }
    dismissedRef.current = false;
    pendingRestoreRef.current = false;
    const el = regionRef.current;
    if (!el) return;

    hasFocusRef.current = Boolean(document.activeElement && el.contains(document.activeElement));

    const onFocusIn = (event: FocusEvent) => {
      hasFocusRef.current = true;
      const prev = event.relatedTarget;
      if (prev instanceof HTMLElement && !el.contains(prev)) {
        previousFocusRef.current = prev;
      }
    };
    const onFocusOut = (event: FocusEvent) => {
      const next = event.relatedTarget;
      if (!(next instanceof Node) || !el.contains(next)) {
        hasFocusRef.current = false;
      }
    };

    el.addEventListener("focusin", onFocusIn);
    el.addEventListener("focusout", onFocusOut);

    return () => {
      el.removeEventListener("focusin", onFocusIn);
      el.removeEventListener("focusout", onFocusOut);

      const activeEl = document.activeElement;
      const focusInside = Boolean(activeEl && el.contains(activeEl));
      const focusDropped = activeEl === null || activeEl === document.body;
      const shouldRestore =
        (focusInside || hasFocusRef.current || dismissedRef.current) && (focusInside || focusDropped);

      hasFocusRef.current = false;
      dismissedRef.current = false;

      if (!shouldRestore) return;
      if (!restore(el)) {
        pendingRestoreRef.current = true;
      }
    };
  }, [active, restore]);

  return { regionRef, markDismissed };
}
