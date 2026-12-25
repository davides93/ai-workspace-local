import { type RefObject, useCallback, useLayoutEffect, useRef } from "react";

/**
 * Restores keyboard focus after an item is removed from a list (WCAG 2.2 SC 2.4.3).
 *
 * Call `markRemoved(index)` before removing the item from state. After React commits the shorter
 * list, focus moves synchronously in `useLayoutEffect` to the adjacent item matching `selector`
 * (defaults to `"[data-row-remove]"`: the next item that slid into `index`, or the new last item
 * when the bottom item was removed), or to `fallbackRef` when the list becomes empty.
 */
export function useListRemovalFocus<
  TList extends HTMLElement = HTMLElement,
  TFallback extends HTMLElement = HTMLElement,
>(
  count: number,
  selector = "[data-row-remove]",
): {
  listRef: RefObject<TList | null>;
  fallbackRef: RefObject<TFallback | null>;
  markRemoved: (index: number) => void;
  clearRemoved: () => void;
} {
  const listRef = useRef<TList | null>(null);
  const fallbackRef = useRef<TFallback | null>(null);
  const pendingIndexRef = useRef<number | null>(null);
  const prevCountRef = useRef(count);

  const markRemoved = useCallback((index: number) => {
    pendingIndexRef.current = index;
  }, []);

  const clearRemoved = useCallback(() => {
    pendingIndexRef.current = null;
  }, []);

  useLayoutEffect(() => {
    const prevCount = prevCountRef.current;
    prevCountRef.current = count;
    const removedIndex = pendingIndexRef.current;
    pendingIndexRef.current = null;
    if (removedIndex === null || count >= prevCount) return;

    if (count > 0) {
      const targetIndex = Math.max(0, removedIndex < count ? removedIndex : count - 1);
      const targets = listRef.current?.querySelectorAll<HTMLElement>(selector);
      const target = targets?.[targetIndex];
      if (target) {
        target.focus();
        return;
      }
    }
    fallbackRef.current?.focus();
  }, [count, selector]);

  return { listRef, fallbackRef, markRemoved, clearRemoved };
}
