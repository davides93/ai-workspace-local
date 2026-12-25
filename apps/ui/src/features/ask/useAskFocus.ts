import { type RefObject, useEffect, useLayoutEffect, useRef, useState } from "react";

/** Is the focus parked where the person is not working on something else: nowhere, in an empty message box, or in the conversation? */
export function focusIsParked(active: Element | null): boolean {
  if (!active || active === document.body || active === document.documentElement) return true;
  if (active.id === "composer") {
    return !((active as HTMLTextAreaElement | HTMLInputElement).value ?? "");
  }
  return !!active.closest('[role="log"]');
}

/**
 * Moves the focus to the first thing to answer (`[data-ask-first]`) when the card appears, but only if the person was in an
 * empty message box or the log (or nowhere): a card must not take the focus away from a field the person is typing in.
 * Runs synchronously in `useLayoutEffect` so focus moves on commit rather than after the person has already clicked or typed
 * into another control.
 */
export function useFocusOnOpen(root: RefObject<HTMLElement | null>): void {
  useLayoutEffect(() => {
    const el = root.current;
    if (!el) return;
    if (focusIsParked(document.activeElement))
      el.querySelector<HTMLElement>("[data-ask-first]")?.focus({ preventScroll: true });
    el.scrollIntoView?.({ block: "nearest" });
  }, [root]);
}

/**
 * Moves focus to the resolved card container (`tabIndex={-1}`) when an open card transitions to closed while holding focus.
 * Does not steal focus when rendering historical closed cards or when focus already moved to another control outside the card.
 */
export function useFocusOnClose(
  closed: boolean,
  hadFocus: RefObject<boolean>,
  closedRef: RefObject<HTMLElement | null>,
): void {
  const wasOpen = useRef(!closed);
  useLayoutEffect(() => {
    if (closed && wasOpen.current && hadFocus.current) {
      const active = document.activeElement;
      if (!active || active === document.body || active === document.documentElement) {
        closedRef.current?.focus({ preventScroll: true });
      }
    }
    wasOpen.current = !closed;
    if (closed) hadFocus.current = false;
  }, [closed, hadFocus, closedRef]);
}

/**
 * Text for a polite live region. A region that exists with its text already in it is not always read, so the text goes in a
 * moment after the card is on screen.
 */
export function useAnnounce(text: string): string {
  const [said, setSaid] = useState("");
  useEffect(() => {
    const id = setTimeout(() => setSaid(text), 120);
    return () => clearTimeout(id);
  }, [text]);
  return said;
}
