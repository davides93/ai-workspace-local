import type { AriaAttributes } from "react";
import { cx } from "../lib/cx";
import { mergeDescribedBy, useFieldIds } from "./Field";

/** On/off switch (`role="switch"`). Give it a visible label via `aria-labelledby`, `<Field>`, or `label`. */
export function Toggle({
  checked,
  onChange,
  label,
  disabled,
  id,
  className,
  "aria-labelledby": ariaLabelledBy,
  "aria-describedby": ariaDescribedBy,
  "aria-invalid": ariaInvalid,
}: {
  checked: boolean;
  onChange: (next: boolean) => void;
  /** Accessible name; omitted when `aria-labelledby` is provided or inherited from `<Field>`. */
  label?: string;
  disabled?: boolean;
  id?: string;
  className?: string;
  "aria-labelledby"?: string;
  "aria-describedby"?: string;
  "aria-invalid"?: AriaAttributes["aria-invalid"];
}) {
  const field = useFieldIds();
  const labelledBy = ariaLabelledBy ?? field.labelId;
  return (
    <button
      type="button"
      role="switch"
      id={id ?? field.controlId}
      aria-checked={checked}
      aria-labelledby={labelledBy}
      aria-label={labelledBy ? undefined : label}
      aria-describedby={mergeDescribedBy(field.errorId, ariaDescribedBy, field.hintId)}
      aria-invalid={ariaInvalid !== undefined ? ariaInvalid : field.invalid ? true : undefined}
      disabled={disabled}
      className={cx("switch", className)}
      onClick={(e) => {
        e.stopPropagation();
        onChange(!checked);
      }}
    >
      <span className="switch-thumb" aria-hidden="true" />
    </button>
  );
}
