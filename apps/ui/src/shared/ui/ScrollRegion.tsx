import { type FocusEvent, type HTMLAttributes, useCallback, useEffect, useRef, useState } from "react";
import { cx } from "../lib/cx";

export interface ScrollRegionProps extends Omit<HTMLAttributes<HTMLDivElement>, "role" | "tabIndex" | "aria-label"> {
  /** Localized accessible name announced when the container overflows and becomes a focusable region. */
  label: string;
}

/**
 * Overflow-aware scrollable container.
 *
 * Applies `tabIndex={0}`, `role="region"`, and `aria-label` only when content overflows
 * (`scrollWidth > clientWidth` or `scrollHeight > clientHeight`), or while the container
 * currently holds keyboard focus (preventing abrupt focus loss during layout resizes).
 */
export function ScrollRegion({
  label,
  className,
  children,
  dangerouslySetInnerHTML,
  onFocus,
  onBlur,
  ...rest
}: ScrollRegionProps) {
  const ref = useRef<HTMLDivElement | null>(null);
  const [overflows, setOverflows] = useState(false);
  const [focused, setFocused] = useState(false);

  const measure = useCallback(() => {
    const el = ref.current;
    if (!el) return;
    const next = el.scrollWidth > el.clientWidth || el.scrollHeight > el.clientHeight;
    setOverflows((prev) => (prev === next ? prev : next));
  }, []);

  useEffect(() => {
    const el = ref.current;
    if (!el) return;

    measure();

    let ro: ResizeObserver | undefined;
    const observed = new Set<Element>();

    const syncObservedChildren = () => {
      if (!ro) return;
      const currentChildren = new Set<Element>(Array.from(el.children));
      for (const node of observed) {
        if (node !== el && !currentChildren.has(node)) {
          ro.unobserve(node);
          observed.delete(node);
        }
      }
      for (const child of currentChildren) {
        if (!observed.has(child)) {
          ro.observe(child);
          observed.add(child);
        }
      }
    };

    if (typeof ResizeObserver !== "undefined") {
      ro = new ResizeObserver(() => {
        measure();
      });
      ro.observe(el);
      observed.add(el);
      syncObservedChildren();
    }

    let mo: MutationObserver | undefined;
    if (typeof MutationObserver !== "undefined") {
      mo = new MutationObserver(() => {
        syncObservedChildren();
        measure();
      });
      mo.observe(el, { childList: true, subtree: true, characterData: true });
    }

    return () => {
      mo?.disconnect();
      ro?.disconnect();
      observed.clear();
    };
  }, [measure]);

  const html = dangerouslySetInnerHTML?.__html;
  useEffect(() => {
    measure();
  }, [children, html, measure]);

  const handleFocus = (e: FocusEvent<HTMLDivElement>) => {
    if (e.target === e.currentTarget) {
      setFocused(true);
    }
    onFocus?.(e);
  };

  const handleBlur = (e: FocusEvent<HTMLDivElement>) => {
    if (e.target === e.currentTarget) {
      setFocused(false);
    }
    onBlur?.(e);
  };

  const active = overflows || focused;

  if (dangerouslySetInnerHTML) {
    return (
      <div
        {...rest}
        ref={ref}
        className={cx("scroll-region", className)}
        tabIndex={active ? 0 : undefined}
        role={active ? "region" : undefined}
        aria-label={active ? label : undefined}
        onFocus={handleFocus}
        onBlur={handleBlur}
        // biome-ignore lint/security/noDangerouslySetInnerHtml: forwards caller-sanitized HTML (such as KaTeX MathML) without children
        dangerouslySetInnerHTML={dangerouslySetInnerHTML}
      />
    );
  }

  return (
    <div
      {...rest}
      ref={ref}
      className={cx("scroll-region", className)}
      tabIndex={active ? 0 : undefined}
      role={active ? "region" : undefined}
      aria-label={active ? label : undefined}
      onFocus={handleFocus}
      onBlur={handleBlur}
    >
      {children}
    </div>
  );
}
