import { type ReactNode, type RefObject, useEffect, useRef } from "react";
import { createPortal } from "react-dom";
import { parseHash } from "../../app/router";

const FOCUSABLE = [
  "a[href]",
  "button:not([disabled])",
  "input:not([disabled])",
  "select:not([disabled])",
  "textarea:not([disabled])",
  "details > summary:first-of-type",
  "audio[controls]",
  "video[controls]",
  '[tabindex]:not([tabindex="-1"])',
].join(", ");

interface ModalEntry {
  token: symbol;
  /** Focus-trap surface element. */
  el: HTMLElement;
  /** Outer overlay container to isolate when another isolating modal stacks above it. */
  container: HTMLElement;
  /** Whether this modal isolates `#root` and lower stacked overlays. */
  isolateBackground: boolean;
}

/** Open modals, innermost last: only the top one reacts to Esc and Tab. */
const stack: ModalEntry[] = [];

function focusables(root: HTMLElement): HTMLElement[] {
  return [...root.querySelectorAll<HTMLElement>(FOCUSABLE)].filter(
    (el) => !el.hasAttribute("hidden") && el.getClientRects().length > 0,
  );
}

function setIsolated(el: HTMLElement, isolated: boolean): void {
  el.inert = isolated;
  if (isolated) {
    el.setAttribute("inert", "");
    el.setAttribute("aria-hidden", "true");
  } else {
    el.removeAttribute("inert");
    el.removeAttribute("aria-hidden");
  }
}

function syncIsolation(): void {
  let topIsolatingIndex = -1;
  for (let i = stack.length - 1; i >= 0; i--) {
    if (stack[i].isolateBackground) {
      topIsolatingIndex = i;
      break;
    }
  }
  const root = document.getElementById("root");
  if (topIsolatingIndex === -1) {
    if (root) setIsolated(root, false);
    for (const entry of stack) setIsolated(entry.container, false);
    return;
  }
  const top = stack[topIsolatingIndex];
  if (root) setIsolated(root, !root.contains(top.el));
  for (let i = 0; i < stack.length; i++) {
    const entry = stack[i];
    const shouldIsolate =
      i < topIsolatingIndex && !entry.container.contains(top.el) && !top.container.contains(entry.el);
    setIsolated(entry.container, shouldIsolate);
  }
}

function canFocus(el: HTMLElement): boolean {
  if (!el.isConnected || el === document.body || el === document.documentElement) return false;
  if ("disabled" in el && (el as HTMLButtonElement).disabled) return false;
  if (el.hasAttribute("tabindex")) return true;
  return el.tabIndex >= 0;
}

export interface UseModalOptions {
  /** Move focus into the modal on open (default: true). May be a predicate receiving the opener element. */
  autoFocus?: boolean | ((opener: HTMLElement | null) => boolean);
  /** Close when Escape is pressed (default: true). */
  escapeCloses?: boolean;
  /** Apply `inert` and `aria-hidden="true"` to `#root` and lower modals (default: true). */
  isolateBackground?: boolean;
  /** Activate modal stack, focus management, and keyboard trapping (default: true). */
  enabled?: boolean;
  /** Outer container element to isolate when another isolating modal stacks above this one (defaults to `ref`). */
  container?: RefObject<HTMLElement | null>;
  /** Fallback focus target on close when the opener is unavailable or non-focusable. */
  fallbackFocus?: () => HTMLElement | null;
  /** Restore focus to the opener (or fallbackFocus) on close (default: true). Skipped automatically if the route path changed while open. */
  restoreFocus?: boolean;
  /** Trap Tab navigation inside the modal surface (default: true). Set to false for non-trapping popups such as menus. */
  trapFocus?: boolean;
}

/**
 * Modal behaviour shared by Dialog, Drawer, Sheet, the command palette, and inline alert dialogs:
 * focus moves inside on open (first `[data-autofocus]`, else the first control, else the
 * container), Tab is trapped, Esc closes, `#root` and lower stacked overlays are isolated with
 * `inert` + `aria-hidden="true"`, and focus returns to the opener on close. Esc is left alone
 * while the focus is in a descendant marked `data-own-keys`, which sends the keys elsewhere
 * (and lets Tab leave it).
 */
export function useModal(ref: RefObject<HTMLElement | null>, onClose: () => void, options?: UseModalOptions): void {
  const autoFocus = options?.autoFocus ?? true;
  const escapeCloses = options?.escapeCloses ?? true;
  const isolateBackground = options?.isolateBackground ?? true;
  const enabled = options?.enabled ?? true;
  const container = options?.container;
  const fallbackFocus = options?.fallbackFocus;
  const restoreFocus = options?.restoreFocus ?? true;
  const trapFocus = options?.trapFocus ?? true;

  const closeRef = useRef(onClose);
  closeRef.current = onClose;
  const autoFocusRef = useRef(autoFocus);
  autoFocusRef.current = autoFocus;
  const escapeClosesRef = useRef(escapeCloses);
  escapeClosesRef.current = escapeCloses;
  const fallbackFocusRef = useRef(fallbackFocus);
  fallbackFocusRef.current = fallbackFocus;
  const restoreFocusRef = useRef(restoreFocus);
  restoreFocusRef.current = restoreFocus;
  const trapFocusRef = useRef(trapFocus);
  trapFocusRef.current = trapFocus;

  useEffect(() => {
    if (!enabled) return;
    const el = ref.current;
    if (!el) return;
    const containerEl = container?.current ?? el;
    const opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const openPath = parseHash(location.hash).path;
    const entry: ModalEntry = {
      token: Symbol("modal"),
      el,
      container: containerEl,
      isolateBackground,
    };
    const descendantIdx = stack.findIndex((existing) => entry.container.contains(existing.el));
    if (descendantIdx >= 0) {
      stack.splice(descendantIdx, 0, entry);
    } else {
      stack.push(entry);
    }
    syncIsolation();

    const shouldAutoFocus =
      typeof autoFocusRef.current === "function" ? autoFocusRef.current(opener) : autoFocusRef.current;
    if (shouldAutoFocus && descendantIdx < 0) {
      const first = el.querySelector<HTMLElement>("[data-autofocus]") ?? focusables(el)[0] ?? el;
      first.focus({ preventScroll: true });
    }

    const onKey = (e: KeyboardEvent) => {
      if (stack[stack.length - 1]?.token !== entry.token) return;
      if (e.isComposing) return;
      const active = document.activeElement;
      if (e.key === "Escape") {
        if (!escapeClosesRef.current) return;
        if (!isolateBackground && !el.contains(active) && !(e.target instanceof Node && el.contains(e.target))) return;
        // A descendant that forwards the keys (`data-own-keys`: the remote view of the browser, or a nested SiteDialog) keeps Esc for itself.
        const ownKeys = e.target instanceof Element ? e.target.closest("[data-own-keys]") : null;
        if (ownKeys && ownKeys !== el) return;
        e.preventDefault();
        e.stopPropagation();
        closeRef.current();
        return;
      }
      if (e.key !== "Tab") return;
      if (!trapFocusRef.current) return;
      if (!isolateBackground && !el.contains(active)) return;
      const items = focusables(el);
      if (items.length === 0) {
        e.preventDefault();
        el.focus();
        return;
      }
      const firstEl = items[0];
      const lastEl = items[items.length - 1];
      if (e.shiftKey && (active === firstEl || active === el)) {
        e.preventDefault();
        lastEl.focus();
      } else if (!e.shiftKey && active === lastEl) {
        e.preventDefault();
        firstEl.focus();
      } else if (!el.contains(active)) {
        e.preventDefault();
        firstEl.focus();
      }
    };
    document.addEventListener("keydown", onKey, true);
    return () => {
      document.removeEventListener("keydown", onKey, true);
      const i = stack.indexOf(entry);
      if (i >= 0) stack.splice(i, 1);
      setIsolated(entry.container, false);
      syncIsolation();
      const routeChanged = parseHash(location.hash).path !== openPath;
      const active = document.activeElement;
      const shouldRestore =
        restoreFocusRef.current &&
        !routeChanged &&
        (isolateBackground ||
          !active ||
          active === document.body ||
          active === document.documentElement ||
          el.contains(active));
      if (!shouldRestore) return;
      if (opener && canFocus(opener)) {
        opener.focus({ preventScroll: true });
        return;
      }
      const fallback = fallbackFocusRef.current?.();
      if (fallback && canFocus(fallback)) fallback.focus({ preventScroll: true });
    };
  }, [ref, container, enabled, isolateBackground]);
}

/** Backdrop + positioned surface rendered in a portal; the base of every overlay. */
export function ModalShell({
  id,
  variant,
  title,
  onClose,
  children,
  className,
  restoreFocus,
  dismissible = true,
}: {
  id?: string;
  variant: "dialog" | "drawer" | "sheet" | "palette";
  /** Accessible name of the dialog. */
  title: string;
  onClose: () => void;
  children: ReactNode;
  className?: string;
  restoreFocus?: boolean;
  /** Allow Escape and backdrop clicks to close the modal (default: true). */
  dismissible?: boolean;
}) {
  const overlayRef = useRef<HTMLDivElement>(null);
  const ref = useRef<HTMLDivElement>(null);
  useModal(ref, onClose, { container: overlayRef, restoreFocus, escapeCloses: dismissible });
  return createPortal(
    <div ref={overlayRef} className={`overlay overlay-${variant}`}>
      <div className="overlay-backdrop" onClick={dismissible ? onClose : undefined} aria-hidden="true" />
      <div
        ref={ref}
        id={id}
        className={`overlay-surface ${variant}${className ? ` ${className}` : ""}`}
        role="dialog"
        aria-modal="true"
        aria-label={title}
        tabIndex={-1}
      >
        {children}
      </div>
    </div>,
    document.body,
  );
}
