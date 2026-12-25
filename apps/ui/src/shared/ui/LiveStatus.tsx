import type { ReactNode } from "react";
import { cx } from "../lib/cx";

export interface LiveStatusProps {
  /** Status text to announce politely; omit or pass empty string while idle. */
  message?: string | null;
  /** Optional inline content (overrides `message` when provided). */
  children?: ReactNode;
  /** Render visibly for inline status copy instead of visually hidden (`sr-only`). Defaults to false. */
  visible?: boolean;
  /** Additional CSS class names for the status container. */
  className?: string;
  /** Optional DOM id. */
  id?: string;
}

export interface LiveAlertProps {
  /** Alert text to announce assertively; omit or pass empty string while idle. */
  message?: string | null;
  /** Optional inline content (overrides `message` when provided). */
  children?: ReactNode;
  /** Render visibly for inline alert copy instead of visually hidden (`sr-only`). Defaults to false. */
  visible?: boolean;
  /** Additional CSS class names for the alert container. */
  className?: string;
  /** Optional DOM id. */
  id?: string;
}

/**
 * Persistently mounted polite live region (`role="status"`, `aria-live="polite"`, `aria-atomic="true"`)
 * following WCAG 2.2 Technique ARIA22. Visually hidden by default (`sr-only`) so assistive technologies
 * announce status updates without moving keyboard focus or cluttering the visual layout.
 */
export function LiveStatus({ message, children, visible = false, className, id }: LiveStatusProps) {
  return (
    <div id={id} role="status" aria-live="polite" aria-atomic="true" className={cx(!visible && "sr-only", className)}>
      {children ?? message ?? ""}
    </div>
  );
}

/**
 * Persistently mounted assertive live region (`role="alert"`, `aria-live="assertive"`, `aria-atomic="true"`)
 * following WCAG 2.2 Technique ARIA19. Keep mounted from initial render with an immutable `role="alert"`
 * so assistive technologies announce urgent errors and disconnects immediately without wrapping controls.
 */
export function LiveAlert({ message, children, visible = false, className, id }: LiveAlertProps) {
  return (
    <div id={id} role="alert" aria-live="assertive" aria-atomic="true" className={cx(!visible && "sr-only", className)}>
      {children ?? message ?? ""}
    </div>
  );
}
