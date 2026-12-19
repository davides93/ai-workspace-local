import type { ReactNode } from "react";

export interface AccessibleTextProps {
  /** Compact visual content, hidden from assistive technology. */
  children: ReactNode;
  /** Full spoken text for assistive technology. */
  label: string;
  className?: string;
  title?: string;
}

/**
 * Renders compact visual content inside `<span aria-hidden="true">` and full spoken text inside
 * `<span className="sr-only">`, avoiding prohibited `aria-label` on generic `<span>` elements.
 */
export function AccessibleText({ children, label, className, title }: AccessibleTextProps) {
  return (
    <span className={className} title={title}>
      <span aria-hidden="true">{children}</span>
      <span className="sr-only">{label}</span>
    </span>
  );
}
