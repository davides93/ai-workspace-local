import { type ComponentPropsWithRef, createContext, type ReactNode, useContext, useId } from "react";
import { cx } from "../lib/cx";

export interface FieldIds {
  controlId?: string;
  labelId?: string;
  hintId?: string;
  errorId?: string;
  describedBy?: string;
  invalid: boolean;
}

const DEFAULT_FIELD_IDS: FieldIds = { invalid: false };
const FieldContext = createContext<FieldIds>(DEFAULT_FIELD_IDS);

/** Returns the ARIA IDs and error state provided by the nearest enclosing `<Field>`. */
export function useFieldIds(): FieldIds {
  return useContext(FieldContext);
}

/** Merges space-separated ID lists while preserving order and removing duplicates. */
export function mergeDescribedBy(...parts: (string | undefined)[]): string | undefined {
  const seen = new Set<string>();
  const tokens: string[] = [];
  for (const part of parts) {
    if (!part) continue;
    for (const token of part.trim().split(/\s+/)) {
      if (token && !seen.has(token)) {
        seen.add(token);
        tokens.push(token);
      }
    }
  }
  return tokens.length > 0 ? tokens.join(" ") : undefined;
}

/**
 * Label + control + hint/error. Automatically wires `aria-describedby` (error before hint) and
 * `aria-invalid` to nested shared controls (`Input`, `Select`, `Textarea`, `Toggle`, `TagInput`).
 * Raw `<input>`, `<select>`, or `<textarea>` elements placed directly inside `<Field>` do not
 * consume `FieldContext`; use the shared primitives or `useFieldIds()`.
 */
export function Field({
  label,
  htmlFor,
  hint,
  error,
  errorId: customErrorId,
  children,
  className,
}: {
  label: string;
  htmlFor?: string;
  hint?: ReactNode;
  error?: string;
  /** Optional explicit ID for the error element (e.g. when shared across sibling fields). */
  errorId?: string;
  children: ReactNode;
  className?: string;
}) {
  const reactId = useId();
  const controlId = htmlFor ?? reactId;
  const labelId = `${reactId}-label`;
  const hasHint = hint !== undefined && hint !== null && hint !== false && hint !== "";
  const hasError = Boolean(error);
  const hintId = hasHint ? `${reactId}-hint` : undefined;
  const errorId = hasError ? (customErrorId ?? `${reactId}-error`) : undefined;
  const describedBy = mergeDescribedBy(errorId, hintId);
  const invalid = hasError;

  return (
    <FieldContext.Provider value={{ controlId, labelId, hintId, errorId, describedBy, invalid }}>
      <div className={cx("field", className)}>
        <label id={labelId} htmlFor={controlId}>
          {label}
        </label>
        {children}
        {hasHint && (
          <span id={hintId} className="hint">
            {hint}
          </span>
        )}
        {hasError && (
          <span id={errorId} className="field-error" role="alert">
            {error}
          </span>
        )}
      </div>
    </FieldContext.Provider>
  );
}

export function Input({
  className,
  mono,
  id,
  "aria-describedby": ariaDescribedBy,
  "aria-invalid": ariaInvalid,
  ...rest
}: ComponentPropsWithRef<"input"> & { mono?: boolean }) {
  const field = useFieldIds();
  return (
    <input
      id={id ?? field.controlId}
      className={cx("input", mono && "mono", className)}
      aria-describedby={mergeDescribedBy(field.errorId, ariaDescribedBy, field.hintId)}
      aria-invalid={ariaInvalid !== undefined ? ariaInvalid : field.invalid ? true : undefined}
      {...rest}
    />
  );
}

export function Select({
  className,
  children,
  id,
  "aria-describedby": ariaDescribedBy,
  "aria-invalid": ariaInvalid,
  ...rest
}: ComponentPropsWithRef<"select">) {
  const field = useFieldIds();
  return (
    <select
      id={id ?? field.controlId}
      className={cx("input", className)}
      aria-describedby={mergeDescribedBy(field.errorId, ariaDescribedBy, field.hintId)}
      aria-invalid={ariaInvalid !== undefined ? ariaInvalid : field.invalid ? true : undefined}
      {...rest}
    >
      {children}
    </select>
  );
}

export function Textarea({
  className,
  id,
  "aria-describedby": ariaDescribedBy,
  "aria-invalid": ariaInvalid,
  ...rest
}: ComponentPropsWithRef<"textarea">) {
  const field = useFieldIds();
  return (
    <textarea
      id={id ?? field.controlId}
      className={cx("input", className)}
      aria-describedby={mergeDescribedBy(field.errorId, ariaDescribedBy, field.hintId)}
      aria-invalid={ariaInvalid !== undefined ? ariaInvalid : field.invalid ? true : undefined}
      {...rest}
    />
  );
}
