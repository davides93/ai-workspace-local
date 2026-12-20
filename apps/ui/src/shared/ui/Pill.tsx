import type { ReactNode } from "react";
import { cx } from "../lib/cx";

export type PillTone = "ok" | "run" | "warn" | "crit" | "info" | "neutral";

/** Rounded status label. */
export function Pill({
  tone = "neutral",
  children,
  className,
  title,
}: {
  tone?: PillTone;
  children: ReactNode;
  className?: string;
  title?: string;
}) {
  return (
    <span className={cx("pill", tone, className)} title={title}>
      {children}
    </span>
  );
}

export type LedTone = "ok" | "run" | "warn" | "crit" | "off";

export type LedProps = {
  tone?: LedTone;
  small?: boolean;
  className?: string;
} & ({ label: string; decorative?: false } | { decorative: true; label?: never });

function LedGlyph({ tone }: { tone: LedTone }) {
  switch (tone) {
    case "ok":
      return (
        <svg
          viewBox="0 0 16 16"
          fill="none"
          stroke="currentColor"
          strokeWidth={2.2}
          strokeLinecap="round"
          strokeLinejoin="round"
          aria-hidden="true"
        >
          <path d="M3 8.5l3.2 3.2L13 4.5" />
        </svg>
      );
    case "crit":
      return (
        <svg
          viewBox="0 0 16 16"
          fill="none"
          stroke="currentColor"
          strokeWidth={2.2}
          strokeLinecap="round"
          strokeLinejoin="round"
          aria-hidden="true"
        >
          <path d="M4 4l8 8M12 4l-8 8" />
        </svg>
      );
    case "warn":
      return (
        <svg
          viewBox="0 0 16 16"
          fill="none"
          stroke="currentColor"
          strokeWidth={1.8}
          strokeLinecap="round"
          strokeLinejoin="round"
          aria-hidden="true"
        >
          <path d="M8 2.5L14 13H2zM8 6.5v3M8 11.2h.01" />
        </svg>
      );
    case "run":
      return (
        <svg viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeLinecap="round" aria-hidden="true">
          <circle cx="8" cy="8" r="5.5" strokeWidth={2} strokeOpacity={0.25} />
          <path d="M8 2.5a5.5 5.5 0 1 1-4.8 8.2" strokeWidth={2.2} />
        </svg>
      );
    case "off":
      return (
        <svg viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth={1.8} aria-hidden="true">
          <circle cx="8" cy="8" r="4.8" />
        </svg>
      );
  }
}

/** Status indicator: per-tone non-color glyph plus either a screen-reader label or explicit decorative flag. */
export function Led({ tone = "off", small = false, className, label, decorative }: LedProps) {
  return (
    <span
      className={cx("led", tone, small && "sm", className)}
      data-tone={tone}
      aria-hidden={decorative ? "true" : undefined}
    >
      <LedGlyph tone={tone} />
      {!decorative && <span className="sr-only">{label}</span>}
    </span>
  );
}

/** Monospace tag (formats, quantizations, accelerators); `hot` highlights it. */
export function Chip({
  children,
  hot,
  title,
  className,
}: {
  children: ReactNode;
  hot?: boolean;
  title?: string;
  className?: string;
}) {
  return (
    <span className={cx("chip", hot && "hot", className)} title={title}>
      {children}
    </span>
  );
}

export function Chips({ children, label, className }: { children: ReactNode; label?: string; className?: string }) {
  return label ? (
    <div className={cx("chips", className)} role="group" aria-label={label}>
      {children}
    </div>
  ) : (
    <div className={cx("chips", className)}>{children}</div>
  );
}
