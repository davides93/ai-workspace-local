import { type RefObject, useCallback, useLayoutEffect, useRef } from "react";

/**
 * Restores keyboard focus after a row is removed from an editable list (WCAG 2.2 SC 2.4.3).
 *
 * Call `markRemoved(index)` before removing the row from state. After React commits the shorter
 * list, focus moves synchronously in `useLayoutEffect` to the adjacent row's `[data-row-remove]`
 * button (the next row that slid into `index`, or the new last row when the bottom row was
 * removed), or to `fallbackRef` when the list becomes empty.
 */
export function useListRemovalFocus<
  TList extends HTMLElement = HTMLElement,
  TFallback extends HTMLElement = HTMLElement,
>(
  count: number,
): {
  listRef: RefObject<TList | null>;
  fallbackRef: RefObject<TFallback | null>;
  markRemoved: (index: number) => void;
} {
  const listRef = useRef<TList | null>(null);
  const fallbackRef = useRef<TFallback | null>(null);
  const pendingIndexRef = useRef<number | null>(null);
  const prevCountRef = useRef(count);

  const markRemoved = useCallback((index: number) => {
    pendingIndexRef.current = index;
  }, []);

  useLayoutEffect(() => {
    const prevCount = prevCountRef.current;
    prevCountRef.current = count;
    const removedIndex = pendingIndexRef.current;
    pendingIndexRef.current = null;
    if (removedIndex === null || count >= prevCount) return;

    if (count > 0) {
      const targetIndex = Math.max(0, removedIndex < count ? removedIndex : count - 1);
      const buttons = listRef.current?.querySelectorAll<HTMLElement>("[data-row-remove]");
      const target = buttons?.[targetIndex];
      if (target) {
        target.focus();
        return;
      }
    }
    fallbackRef.current?.focus();
  }, [count]);

  return { listRef, fallbackRef, markRemoved };
}
