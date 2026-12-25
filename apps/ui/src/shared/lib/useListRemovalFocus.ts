import { type RefObject, useCallback, useLayoutEffect, useRef } from "react";

export interface UseListRemovalFocusOptions {
  /** CSS selector for the focusable target inside each remaining item (defaults to `"[data-row-remove]"`). */
  selector?: string;
  /** Optional fallback callback invoked when the list becomes empty (or no selector match exists) and `fallbackRef.current` is not mounted. */
  onFallback?: () => void;
  /** Optional key whose change also triggers focus handoff after `markRemoved` even when `count` stays equal (e.g. swapping an active item back into an inactive list). */
  changeKey?: unknown;
}

/**
 * Restores keyboard focus after a row or item is removed from a list (WCAG 2.2 SC 2.4.3).
 *
 * Call `markRemoved(index)` before removing the item from state. After React commits the updated
 * list, focus moves synchronously in `useLayoutEffect` to the adjacent item matching `selector`
 * (defaults to `"[data-row-remove]"`: the next item that slid into `index`, or the new last item
 * when the bottom item was removed), or to `fallbackRef` / `onFallback` when the list becomes empty.
 */
export function useListRemovalFocus<
  TList extends HTMLElement = HTMLElement,
  TFallback extends HTMLElement = HTMLElement,
>(
  count: number,
  options?: string | UseListRemovalFocusOptions,
): {
  listRef: RefObject<TList | null>;
  fallbackRef: RefObject<TFallback | null>;
  markRemoved: (index: number) => void;
  clearRemoved: () => void;
} {
  const resolved = typeof options === "string" ? { selector: options } : options;
  const selector = resolved?.selector ?? "[data-row-remove]";
  const changeKey = resolved?.changeKey;
  const onFallbackRef = useRef(resolved?.onFallback);
  onFallbackRef.current = resolved?.onFallback;

  const listRef = useRef<TList | null>(null);
  const fallbackRef = useRef<TFallback | null>(null);
  const pendingIndexRef = useRef<number | null>(null);
  const prevCountRef = useRef(count);
  const prevChangeKeyRef = useRef(changeKey);

  const markRemoved = useCallback((index: number) => {
    pendingIndexRef.current = index;
  }, []);

  const clearRemoved = useCallback(() => {
    pendingIndexRef.current = null;
  }, []);

  useLayoutEffect(() => {
    const prevCount = prevCountRef.current;
    prevCountRef.current = count;
    const prevChangeKey = prevChangeKeyRef.current;
    prevChangeKeyRef.current = changeKey;

    const removedIndex = pendingIndexRef.current;
    pendingIndexRef.current = null;
    const keyChanged = changeKey !== undefined && !Object.is(changeKey, prevChangeKey);
    if (removedIndex === null || (count >= prevCount && !keyChanged)) return;

    // Never steal focus if the user already moved focus to an unrelated control outside the list.
    const active = document.activeElement;
    if (active && active !== document.body && !listRef.current?.contains(active)) return;

    if (count > 0) {
      const targetIndex = Math.max(0, removedIndex < count ? removedIndex : count - 1);
      const targets = listRef.current?.querySelectorAll<HTMLElement>(selector);
      const target = targets?.[targetIndex];
      if (target) {
        target.focus();
        return;
      }
    }
    if (fallbackRef.current) {
      fallbackRef.current.focus();
    } else {
      onFallbackRef.current?.();
    }
  }, [count, selector, changeKey]);

  return { listRef, fallbackRef, markRemoved, clearRemoved };
}
