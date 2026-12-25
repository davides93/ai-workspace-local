import { type RefObject, useLayoutEffect, useRef } from "react";

const FOCUSABLE_SELECTOR =
  'button:not(:disabled), [href], input:not(:disabled), select:not(:disabled), textarea:not(:disabled), [tabindex]:not([tabindex="-1"])';

const DIRECTLY_FOCUSABLE_TAGS = new Set(["BUTTON", "INPUT", "SELECT", "TEXTAREA", "A"]);

function isDirectlyFocusable(el: HTMLElement): boolean {
  if (el.hasAttribute("tabindex")) return true;
  if (DIRECTLY_FOCUSABLE_TAGS.has(el.tagName)) {
    return !(el as HTMLButtonElement).disabled;
  }
  return false;
}

export interface UseInlineFocusOptions {
  /** Optional selector inside `targetRef` to focus when `targetRef` points to a container. */
  targetSelector?: string;
  /** Optional fallback callback when closing and `triggerRef.current` is not mounted. */
  onRestoreFallback?: () => void;
}

/**
 * Manages synchronous keyboard focus handoffs for inline editors and confirmation toggles
 * (WCAG 2.2 SC 2.4.3).
 *
 * - When `open` transitions from `false` to `true`, moves focus in `useLayoutEffect` to
 *   `targetRef.current` (or the first focusable descendant when `targetRef` is a container).
 * - When `open` transitions from `true` to `false`, restores focus to `triggerRef.current`
 *   (or `onRestoreFallback`) only if focus was inside `targetRef` or dropped to `document.body`.
 * - Does nothing on initial mount or background re-renders when `open` does not change.
 */
export function useInlineFocus<
  TTrigger extends HTMLElement = HTMLButtonElement,
  TTarget extends HTMLElement = HTMLElement,
>(
  open: boolean,
  options?: UseInlineFocusOptions,
): {
  triggerRef: RefObject<TTrigger | null>;
  targetRef: RefObject<TTarget | null>;
} {
  const triggerRef = useRef<TTrigger | null>(null);
  const targetRef = useRef<TTarget | null>(null);
  const prevOpenRef = useRef(open);
  const targetSelector = options?.targetSelector;
  const onRestoreFallbackRef = useRef(options?.onRestoreFallback);
  onRestoreFallbackRef.current = options?.onRestoreFallback;

  useLayoutEffect(() => {
    const prevOpen = prevOpenRef.current;
    prevOpenRef.current = open;
    if (open === prevOpen) return;

    if (open) {
      const root = targetRef.current;
      if (!root) return;
      const target = targetSelector
        ? root.querySelector<HTMLElement>(targetSelector)
        : isDirectlyFocusable(root)
          ? root
          : root.querySelector<HTMLElement>(FOCUSABLE_SELECTOR);
      target?.focus();
      return;
    }

    const active = document.activeElement;
    const focusDroppedOrInside =
      active === null || active === document.body || Boolean(targetRef.current?.contains(active));
    if (!focusDroppedOrInside) return;

    if (triggerRef.current) {
      triggerRef.current.focus();
    } else {
      onRestoreFallbackRef.current?.();
    }
  }, [open, targetSelector]);

  return { triggerRef, targetRef };
}
