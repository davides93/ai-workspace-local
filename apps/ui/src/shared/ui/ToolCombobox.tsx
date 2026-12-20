import { type ComponentPropsWithRef, type KeyboardEvent, useId, useMemo, useState } from "react";
import type { ToolInfo } from "../api/types";
import { t } from "../i18n";
import { cx } from "../lib/cx";
import { mergeDescribedBy, useFieldIds } from "./Field";
import "./ToolCombobox.css";

export type ToolComboboxOption = Pick<ToolInfo, "name" | "description">;

export interface ToolComboboxProps extends Omit<ComponentPropsWithRef<"input">, "value" | "onChange"> {
  value: string;
  onChange: (value: string) => void;
  tools: readonly ToolComboboxOption[];
  mono?: boolean;
}

/**
 * Catalog-backed tool combobox that suggests registered tools with their descriptions
 * while still allowing arbitrary glob expressions (e.g. `mcp_*`, `write_*`).
 */
export function ToolCombobox({
  value,
  onChange,
  tools,
  mono = true,
  id,
  className,
  disabled,
  onFocus,
  onBlur,
  onKeyDown,
  "aria-describedby": ariaDescribedBy,
  "aria-invalid": ariaInvalid,
  ...rest
}: ToolComboboxProps) {
  const field = useFieldIds();
  const autoId = useId();
  const inputId = id ?? field.controlId ?? autoId;
  const listId = `${inputId}-listbox`;
  const [open, setOpen] = useState(false);
  const [active, setActive] = useState(0);

  const sorted = useMemo(() => [...tools].sort((a, b) => a.name.localeCompare(b.name)), [tools]);

  const matches = useMemo(() => {
    const q = value.trim().toLowerCase();
    if (!q) return sorted;
    return sorted.filter((item) => item.name.toLowerCase().includes(q) || item.description.toLowerCase().includes(q));
  }, [sorted, value]);

  const activeIndex = matches.length === 0 ? -1 : Math.min(active, matches.length - 1);
  const showList = open && !disabled && sorted.length > 0;

  const choose = (name: string) => {
    onChange(name);
    setOpen(false);
    setActive(0);
  };

  const handleKeyDown = (e: KeyboardEvent<HTMLInputElement>) => {
    onKeyDown?.(e);
    if (e.defaultPrevented || disabled) return;
    if (e.key === "ArrowDown") {
      e.preventDefault();
      if (!open) {
        setOpen(true);
        setActive(0);
      } else if (matches.length > 0) {
        setActive((prev) => (prev + 1) % matches.length);
      }
    } else if (e.key === "ArrowUp") {
      if (!open) return;
      e.preventDefault();
      if (matches.length > 0) {
        setActive((prev) => (prev - 1 + matches.length) % matches.length);
      }
    } else if (e.key === "Enter" && showList && activeIndex >= 0 && matches[activeIndex]) {
      e.preventDefault();
      choose(matches[activeIndex].name);
    } else if (e.key === "Escape" && open) {
      e.preventDefault();
      setOpen(false);
    }
  };

  return (
    <div className="tool-combo">
      <input
        {...rest}
        id={inputId}
        type="text"
        role="combobox"
        aria-autocomplete="list"
        aria-expanded={showList}
        aria-controls={showList ? listId : undefined}
        aria-activedescendant={showList && activeIndex >= 0 ? `${listId}-opt-${activeIndex}` : undefined}
        aria-describedby={mergeDescribedBy(field.errorId, ariaDescribedBy, field.hintId)}
        aria-invalid={ariaInvalid !== undefined ? ariaInvalid : field.invalid ? true : undefined}
        className={cx("input", mono && "mono", className)}
        value={value}
        disabled={disabled}
        autoComplete="off"
        spellCheck={false}
        onFocus={(e) => {
          onFocus?.(e);
          if (!disabled && sorted.length > 0) setOpen(true);
        }}
        onBlur={(e) => {
          onBlur?.(e);
          setOpen(false);
        }}
        onChange={(e) => {
          onChange(e.target.value);
          setActive(0);
          if (!disabled && sorted.length > 0) setOpen(true);
        }}
        onKeyDown={handleKeyDown}
      />
      {showList && (
        <ul id={listId} className="tool-combo-list" role="listbox" aria-label={t("ui.tool_suggestions")}>
          {matches.length === 0 ? (
            <li className="tool-combo-empty" role="presentation">
              {t("ui.tool_no_matches")}
            </li>
          ) : (
            matches.map((item, idx) => (
              <li
                key={item.name}
                id={`${listId}-opt-${idx}`}
                role="option"
                aria-selected={item.name === value}
                data-active={idx === activeIndex || undefined}
                className="tool-combo-opt"
                onMouseDown={(e) => {
                  e.preventDefault();
                  choose(item.name);
                }}
                onMouseEnter={() => setActive(idx)}
              >
                <span className="tool-combo-name mono">{item.name}</span>
                {item.description && <span className="tool-combo-desc">{item.description}</span>}
              </li>
            ))
          )}
        </ul>
      )}
    </div>
  );
}
