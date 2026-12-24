import { t } from "../i18n";
import type { VisualJsonMode } from "../lib/useVisualJsonMode";
import { Segmented } from "./Segmented";

export interface VisualJsonModeToggleProps {
  value: VisualJsonMode;
  onChange: (mode: VisualJsonMode) => void;
  className?: string;
}

/** Shared Visual / JSON mode toggle for guided editors with a raw JSON fallback. */
export function VisualJsonModeToggle({ value, onChange, className }: VisualJsonModeToggleProps) {
  return (
    <Segmented
      label={t("ui.mode_editor")}
      value={value}
      onChange={onChange}
      className={className}
      options={[
        { id: "visual", label: t("ui.mode_visual") },
        { id: "json", label: t("ui.mode_json") },
      ]}
    />
  );
}
