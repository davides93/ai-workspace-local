import { type ComponentPropsWithRef, createContext, type ReactNode, useContext, useId } from "react";
import { cx } from "../lib/cx";

export interface FieldIds {
  controlId?: string;
  labelId?: string;
  hintId?: string;
  errorId?: string;
  describedBy?: string;
  invalid: boolean;
  required: boolean;
}

const DEFAULT_FIELD_IDS: FieldIds = { invalid: false, required: false };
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

export interface FieldErrorProps {
  /** Stable ID for `aria-describedby` linkage; auto-generated when omitted. */
  id?: string;
  /** Single message or list of messages. Renders nothing when empty. */
  message?: string | readonly string[] | null;
  /** `"error"` (default) uses `role="alert"` and `.field-error`; `"warn"` uses `role="status"` and `.row-warn`. */
  tone?: "error" | "warn";
  className?: string;
}

/** Accessible live validation message (`role="alert"` for errors, `role="status"` for warnings). */
export function FieldError({ id, message, tone = "error", className }: FieldErrorProps) {
  const reactId = useId();
  const resolvedId = id ?? reactId;
  const items = Array.isArray(message) ? message.filter((m): m is string => Boolean(m)) : message ? [message] : [];
  if (items.length === 0) return null;

  const role = tone === "warn" ? "status" : "alert";
  const toneClass = tone === "warn" ? "row-warn" : "field-error";

  if (items.length === 1) {
    return (
      <span id={resolvedId} className={cx(toneClass, className)} role={role}>
        {items[0]}
      </span>
    );
  }

  return (
    <ul id={resolvedId} className={cx("rule-issues", className)} role={role}>
      {items.map((item, idx) => (
        <li key={`${idx}-${item}`} className={toneClass}>
          {item}
        </li>
      ))}
    </ul>
  );
}

export interface FieldGroupProps {
  legend: ReactNode;
  hint?: ReactNode;
  error?: string | readonly string[] | null;
  /** `"error"` (default) uses `role="alert"` and marks the fieldset invalid; `"warn"` uses `role="status"`. */
  errorTone?: "error" | "warn";
  /** Optional explicit ID for the rendered error element. */
  errorId?: string;
  /** Optional ID of an external error element to link via `aria-describedby`. */
  externalErrorId?: string;
  /** Explicit `aria-invalid` override; defaults to true when an error or `externalErrorId` is present. */
  invalid?: boolean;
  "aria-describedby"?: string;
  className?: string;
  legendClassName?: string;
  children: ReactNode;
}

/** Accessible `<fieldset>` + `<legend>` group with automatic `aria-invalid` and `aria-describedby` wiring. */
export function FieldGroup({
  legend,
  hint,
  error,
  errorTone = "error",
  errorId: customErrorId,
  externalErrorId,
  invalid,
  "aria-describedby": ariaDescribedBy,
  className,
  legendClassName,
  children,
}: FieldGroupProps) {
  const reactId = useId();
  const hasHint = hint !== undefined && hint !== null && hint !== false && hint !== "";
  const hasError = Array.isArray(error) ? error.some(Boolean) : Boolean(error);
  const hintId = hasHint ? `${reactId}-hint` : undefined;
  const inlineErrorId = hasError ? (customErrorId ?? `${reactId}-error`) : undefined;
  const effectiveErrorId = mergeDescribedBy(inlineErrorId, externalErrorId);
  const describedBy = mergeDescribedBy(effectiveErrorId, ariaDescribedBy, hintId);
  const isInvalid = invalid ?? ((hasError && errorTone !== "warn") || Boolean(externalErrorId));

  return (
    <fieldset
      className={cx("field-group", className)}
      aria-invalid={isInvalid ? true : undefined}
      aria-describedby={describedBy}
    >
      <legend className={cx("field-label", legendClassName)}>{legend}</legend>
      {children}
      {hasHint && (
        <span id={hintId} className="hint">
          {hint}
        </span>
      )}
      {hasError && <FieldError id={inlineErrorId} message={error} tone={errorTone} />}
    </fieldset>
  );
}

/**
 * Label + control + hint/error. Automatically wires `aria-describedby` (error before hint),
 * `aria-invalid`, and `required`/`aria-required` to nested shared controls (`Input`, `RangeInput`,
 * `Select`, `Textarea`, `Toggle`, `TagInput`). Raw `<input>`, `<select>`, or `<textarea>` elements placed
 * directly inside `<Field>` do not consume `FieldContext`; use the shared primitives or `useFieldIds()`.
 */
export function Field({
  label,
  htmlFor,
  hint,
  error,
  errorId: customErrorId,
  externalErrorId,
  invalid,
  required,
  layout = "stack",
  labelHidden,
  labelClassName,
  children,
  className,
}: {
  label: string;
  htmlFor?: string;
  hint?: ReactNode;
  error?: string;
  /** Optional explicit ID for the error element (e.g. when shared across sibling fields). */
  errorId?: string;
  /** Optional ID of an external error element rendered outside `<Field>` to include in `aria-describedby`. */
  externalErrorId?: string;
  /** Explicit invalid state override; defaults to true when `error` or `externalErrorId` is present. */
  invalid?: boolean;
  /** Marks the field required with a decorative `*` (`aria-hidden="true"`) and propagates `required`/`aria-required`. */
  required?: boolean;
  /** `"stack"` (default) places label above control; `"inline"` places label and control on one row with hint/error below. */
  layout?: "stack" | "inline";
  /** Visually hides the `<label>` using `.sr-only` while keeping it available to assistive technologies. */
  labelHidden?: boolean;
  /** Optional extra class name(s) applied to the `<label>` element (e.g. `"eyebrow"`). */
  labelClassName?: string;
  children: ReactNode;
  className?: string;
}) {
  const reactId = useId();
  const controlId = htmlFor ?? reactId;
  const labelId = `${reactId}-label`;
  const hasHint = hint !== undefined && hint !== null && hint !== false && hint !== "";
  const hasError = Boolean(error);
  const hintId = hasHint ? `${reactId}-hint` : undefined;
  const inlineErrorId = hasError ? (customErrorId ?? `${reactId}-error`) : undefined;
  const errorId = mergeDescribedBy(inlineErrorId, externalErrorId);
  const describedBy = mergeDescribedBy(errorId, hintId);
  const isInvalid = invalid ?? (hasError || Boolean(externalErrorId));
  const isRequired = Boolean(required);

  const labelEl = (
    <label id={labelId} htmlFor={controlId} className={cx(labelClassName, labelHidden && "sr-only")}>
      {label}
      {isRequired && <span aria-hidden="true"> *</span>}
    </label>
  );

  return (
    <FieldContext
      value={{ controlId, labelId, hintId, errorId, describedBy, invalid: isInvalid, required: isRequired }}
    >
      <div className={cx("field", layout === "inline" && "field-inline", className)}>
        {layout === "inline" ? (
          <div className="field-inline-row">
            {labelEl}
            {children}
          </div>
        ) : (
          <>
            {labelEl}
            {children}
          </>
        )}
        {hasHint && (
          <span id={hintId} className="hint">
            {hint}
          </span>
        )}
        {hasError && <FieldError id={inlineErrorId} message={error} />}
      </div>
    </FieldContext>
  );
}

export function Input({
  className,
  mono,
  id,
  required,
  "aria-describedby": ariaDescribedBy,
  "aria-invalid": ariaInvalid,
  "aria-required": ariaRequired,
  ...rest
}: ComponentPropsWithRef<"input"> & { mono?: boolean }) {
  const field = useFieldIds();
  const isRequired = required !== undefined ? required : field.required || undefined;
  return (
    <input
      id={id ?? field.controlId}
      className={cx("input", mono && "mono", className)}
      required={isRequired}
      aria-required={ariaRequired !== undefined ? ariaRequired : isRequired ? true : undefined}
      aria-describedby={mergeDescribedBy(field.errorId, ariaDescribedBy, field.hintId)}
      aria-invalid={ariaInvalid !== undefined ? ariaInvalid : field.invalid ? true : undefined}
      {...rest}
    />
  );
}

export function RangeInput({
  className,
  id,
  valueText,
  "aria-describedby": ariaDescribedBy,
  "aria-invalid": ariaInvalid,
  "aria-valuetext": ariaValueText,
  ...rest
}: Omit<ComponentPropsWithRef<"input">, "type"> & { valueText?: string }) {
  const field = useFieldIds();
  const resolvedValueText = ariaValueText !== undefined ? ariaValueText : valueText;
  return (
    <input
      type="range"
      id={id ?? field.controlId}
      className={className}
      aria-describedby={mergeDescribedBy(field.errorId, ariaDescribedBy, field.hintId)}
      aria-invalid={ariaInvalid !== undefined ? ariaInvalid : field.invalid ? true : undefined}
      aria-valuetext={resolvedValueText ? resolvedValueText : undefined}
      {...rest}
    />
  );
}

export function Select({
  className,
  children,
  id,
  required,
  "aria-describedby": ariaDescribedBy,
  "aria-invalid": ariaInvalid,
  "aria-required": ariaRequired,
  ...rest
}: ComponentPropsWithRef<"select">) {
  const field = useFieldIds();
  const isRequired = required !== undefined ? required : field.required || undefined;
  return (
    <select
      id={id ?? field.controlId}
      className={cx("input", className)}
      required={isRequired}
      aria-required={ariaRequired !== undefined ? ariaRequired : isRequired ? true : undefined}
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
  required,
  "aria-describedby": ariaDescribedBy,
  "aria-invalid": ariaInvalid,
  "aria-required": ariaRequired,
  ...rest
}: ComponentPropsWithRef<"textarea">) {
  const field = useFieldIds();
  const isRequired = required !== undefined ? required : field.required || undefined;
  return (
    <textarea
      id={id ?? field.controlId}
      className={cx("input", className)}
      required={isRequired}
      aria-required={ariaRequired !== undefined ? ariaRequired : isRequired ? true : undefined}
      aria-describedby={mergeDescribedBy(field.errorId, ariaDescribedBy, field.hintId)}
      aria-invalid={ariaInvalid !== undefined ? ariaInvalid : field.invalid ? true : undefined}
      {...rest}
    />
  );
}
