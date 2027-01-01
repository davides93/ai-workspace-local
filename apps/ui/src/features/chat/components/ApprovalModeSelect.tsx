import type { PolicyMode } from "../../../shared/api/types";
import { t } from "../../../shared/i18n";
import { Select } from "../../../shared/ui";
import { APPROVAL_MODES, MODE_INFO, modeInfo } from "../model/labels";

export interface ApprovalModeSelectProps {
  id: string;
  value?: PolicyMode;
  agentMode?: PolicyMode;
  disabled?: boolean;
  onChange: (mode: PolicyMode | null) => void;
}

/** Layout-neutral approval mode selector with agent default inheritance. */
export function ApprovalModeSelect({ id, value, agentMode, disabled, onChange }: ApprovalModeSelectProps) {
  return (
    <Select
      id={id}
      value={value ?? ""}
      disabled={disabled}
      onChange={(e) => {
        const v = e.target.value;
        onChange(v === "" ? null : (v as PolicyMode));
      }}
    >
      <option value="">
        {agentMode
          ? `${t("chat.opz_approvazione_default")} (${modeInfo(agentMode).label})`
          : t("chat.opz_approvazione_default")}
      </option>
      {APPROVAL_MODES.map((m) => (
        <option key={m} value={m}>
          {MODE_INFO[m].label}
        </option>
      ))}
    </Select>
  );
}
