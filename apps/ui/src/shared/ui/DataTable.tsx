import type { MouseEvent, ReactNode } from "react";
import { t } from "../i18n";
import { cx } from "../lib/cx";
export interface Column<T> {
  key: string;
  header?: ReactNode;
  /** Screen-reader-only column header text used when `header` is empty or omitted (e.g. action columns). */
  headerLabel?: string;
  render: (row: T) => ReactNode;
  /** Applied to the cells of this column (e.g. `num`, `mono`). */
  className?: string;
  nowrap?: boolean;
}

const INTERACTIVE_SELECTOR = "a, button, input, select, textarea, [role='button'], [role='link']";

/** Data table inside a horizontally scrollable wrapper (it never widens the page on phones). */
export function DataTable<T>({
  columns,
  rows,
  rowKey,
  onRowClick,
  isRowClickable,
  rowActionLabel,
  empty,
  label,
  className,
  landmark = true,
}: {
  columns: Column<T>[];
  rows: T[];
  rowKey: (row: T) => string;
  onRowClick?: (row: T) => void;
  /** Restricts row clickability to a subset of rows when `onRowClick` is set. */
  isRowClickable?: (row: T) => boolean;
  /** Optional accessible label for the row action button when column 0 text alone is not enough. */
  rowActionLabel?: (row: T) => string;
  /** Shown in place of the body when there are no rows. */
  empty?: ReactNode;
  /** Accessible name of the table. */
  label: string;
  className?: string;
  /** Whether the scroll wrapper exposes `role="region"` and `aria-label` (set `false` if already inside a matching landmark). */
  landmark?: boolean;
}) {
  const handleRowClick = (e: MouseEvent<HTMLTableRowElement>, row: T) => {
    if (!onRowClick) return;
    const target = e.target instanceof Element ? e.target : (e.target as Node | null)?.parentElement;
    if (target?.closest(INTERACTIVE_SELECTOR)) return;
    if (window.getSelection()?.toString()) return;
    onRowClick(row);
  };

  // The wrapper scrolls sideways, so it takes the focus: the keyboard can scroll it too.
  return (
    <div
      className={cx("table-wrap", className)}
      tabIndex={0}
      role={landmark ? "region" : undefined}
      aria-label={landmark ? label : undefined}
    >
      <table className="data" aria-label={label}>
        <thead>
          <tr>
            {columns.map((c) => {
              const hasHeader = c.header !== undefined && c.header !== null && c.header !== "" && c.header !== false;
              return (
                <th key={c.key} scope="col">
                  {hasHeader ? c.header : c.headerLabel ? <span className="sr-only">{c.headerLabel}</span> : null}
                </th>
              );
            })}
          </tr>
        </thead>
        <tbody>
          {rows.map((row) => {
            const clickable = Boolean(onRowClick) && (isRowClickable ? isRowClickable(row) : true);
            return (
              <tr
                key={rowKey(row)}
                className={clickable ? "clickable" : undefined}
                onClick={clickable ? (e) => handleRowClick(e, row) : undefined}
              >
                {columns.map((c, idx) => (
                  <td key={c.key} className={cx(c.className, c.nowrap && "nowrap")}>
                    {clickable && idx === 0 ? (
                      <button
                        type="button"
                        className="table-row-action"
                        aria-label={rowActionLabel?.(row)}
                        onClick={() => onRowClick!(row)}
                      >
                        {c.render(row)}
                      </button>
                    ) : (
                      c.render(row)
                    )}
                  </td>
                ))}
              </tr>
            );
          })}
          {rows.length === 0 && (
            <tr>
              <td colSpan={columns.length} className="table-empty">
                {empty ?? t("ui.nessun_dato")}
              </td>
            </tr>
          )}
        </tbody>
      </table>
    </div>
  );
}
