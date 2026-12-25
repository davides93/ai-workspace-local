import { cx } from "../lib/cx";
import { mergeDescribedBy, useFieldIds } from "./Field";

export interface SegmentedOption<T extends string> {
  id: T;
  label: string;
  title?: string;
  disabled?: boolean;
}

/** Compact single-choice control (theme, filters, views). Not a tab list: it does not own a panel. */
export function Segmented<T extends string>({
  options,
  value,
  onChange,
  label,
  className,
  "aria-describedby": ariaDescribedBy,
}: {
  options: SegmentedOption<T>[];
  value: T;
  onChange: (id: T) => void;
  label: string;
  className?: string;
  "aria-describedby"?: string;
}) {
  const field = useFieldIds();
  const describedBy = mergeDescribedBy(field.errorId, ariaDescribedBy, field.hintId);
  return (
    <div className={cx("seg", className)} role="group" aria-label={label} aria-describedby={describedBy}>
      {options.map((o) => (
        <button
          key={o.id}
          type="button"
          aria-pressed={value === o.id}
          title={o.title}
          disabled={o.disabled}
          onClick={() => onChange(o.id)}
        >
          {o.label}
        </button>
      ))}
    </div>
  );
}
