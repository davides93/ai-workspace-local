import type { UseQueryResult } from "@tanstack/react-query";
import type { CSSProperties, ReactNode } from "react";
import { t, t as tr } from "../i18n";
import { cx } from "../lib/cx";
import { errorMessage, isUnauthorized } from "../lib/errors";
import { useConnection } from "../query/system";
import { Button } from "./Button";
import { Icon } from "./Icon";
/** Nothing to show yet: say why and offer the next step. */
export function EmptyState({
  icon,
  title,
  description,
  action,
  className,
  headingLevel = 3,
}: {
  icon?: string;
  title: string;
  /** `1` for full-page states (404), `2` when the state sits straight under the page title (no section heading in between), so no level is skipped. */
  headingLevel?: 1 | 2 | 3;
  description?: ReactNode;
  action?: ReactNode;
  className?: string;
}) {
  const Heading = `h${headingLevel}` as const;
  return (
    <div className={cx("empty", className)}>
      {icon && <Icon name={icon} size={22} />}
      <Heading>{title}</Heading>
      {description && <p className="muted">{description}</p>}
      {action && <div className="row">{action}</div>}
    </div>
  );
}

/** A request failed: show the reason and a retry button. */
export function ErrorState({
  error,
  onRetry,
  title = tr("ui.qualcosa_non_ha_funzionato"),
  retrying,
  headingLevel = 3,
}: {
  error: unknown;
  onRetry?: () => void;
  title?: string;
  retrying?: boolean;
  /** `1` for full-page error boundaries, `2` directly under the page title, `3` inside a section. */
  headingLevel?: 1 | 2 | 3;
}) {
  const Heading = `h${headingLevel}` as const;
  return (
    <div className="empty error-state" role="alert">
      <Icon name="alert" size={22} />
      <Heading>{title}</Heading>
      <p className="muted">{errorMessage(error)}</p>
      {onRetry && (
        <Button size="sm" icon="refresh" onClick={onRetry} disabled={retrying}>
          {t("ui.riprova")}
        </Button>
      )}
    </div>
  );
}

/** Placeholder block shown while data loads. Sizes are layout values, not styling. */
export function Skeleton({
  width,
  height = 14,
  className,
}: {
  width?: number | string;
  height?: number | string;
  className?: string;
}) {
  const style: CSSProperties = { width, height };
  return <span className={cx("skeleton", className)} style={style} aria-hidden="true" />;
}

/** Several skeleton lines of varying width. */
export function SkeletonLines({ lines = 3 }: { lines?: number }) {
  const label = t("ui.caricamento");
  return (
    <div className="skeleton-lines" role="status" aria-label={label}>
      <span className="sr-only">{label}</span>
      {Array.from({ length: lines }, (_, i) => (
        <Skeleton key={i} width={`${92 - ((i * 17) % 40)}%`} />
      ))}
    </div>
  );
}

/** Full page placeholder (route suspense fallback). */
export function PageSkeleton() {
  const label = t("ui.caricamento");
  return (
    <div className="page" role="status" aria-label={label}>
      <span className="sr-only">{label}</span>
      <div className="stack">
        <Skeleton width={90} height={11} />
        <Skeleton width="min(320px, 60%)" height={28} />
        <Skeleton width="min(520px, 90%)" />
      </div>
      <div className="skeleton-grid">
        {Array.from({ length: 6 }, (_, i) => (
          <Skeleton key={i} height={96} className="skeleton-card" />
        ))}
      </div>
    </div>
  );
}

/** Calm placeholder shown inside panels when the workspace connection is lost. */
export function OfflineState() {
  return (
    <div className="offline-state">
      <Icon name="cloudOff" size={22} />
      <p>{t("ui.in_attesa_del_workspace")}</p>
    </div>
  );
}

/**
 * Uniform loading / error / empty handling of a query:
 * skeleton on the first load, muted offline placeholder when the workspace is unreachable,
 * error state with "Riprova" on single-endpoint failures, empty state when `isEmpty` says so.
 */
export function QueryState<T>({
  query,
  children,
  isEmpty,
  empty,
  skeleton,
}: {
  query: UseQueryResult<T>;
  children: (data: T) => ReactNode;
  isEmpty?: (data: T) => boolean;
  empty?: ReactNode;
  skeleton?: ReactNode;
}) {
  const { lost } = useConnection();
  if (query.isPending) return <>{skeleton ?? <SkeletonLines lines={4} />}</>;
  if (query.isError && query.data === undefined) {
    if (lost && !isUnauthorized(query.error)) return <OfflineState />;
    return <ErrorState error={query.error} onRetry={() => void query.refetch()} retrying={query.isFetching} />;
  }
  const data = query.data as T;
  if (isEmpty?.(data) && empty) return <>{empty}</>;
  return <>{children(data)}</>;
}
