import type { ToolInfo } from "../../../shared/api/types";
import { t, t as tr } from "../../../shared/i18n";
import { cx } from "../../../shared/lib/cx";
import { Chip, Pill, Toggle } from "../../../shared/ui";
import { isInternalTool, shortToolName, TOOL_RISK } from "../model/tools";
/**
 * One tool: name, what it does, its risk and the switch that gives or takes it from every agent. An internal tool
 * (of the agent loop) has no switch: it is always on, and says so with an "Interno" label.
 */
export function ToolRow({ tool, onToggle }: { tool: ToolInfo; onToggle: (enabled: boolean) => void }) {
  const risk = TOOL_RISK[tool.risk];
  const internal = isInternalTool(tool);
  return (
    <li className={cx("cap-tool", !tool.available && "is-unavailable", !tool.enabled && "is-off")}>
      <div className="cap-tool-main">
        <code className="cap-tool-name" title={tool.name}>
          {shortToolName(tool)}
        </code>
        {tool.description && <span className="cap-tool-desc">{tool.description}</span>}
        {!tool.available && (
          <span className="cap-tool-why">
            {tool.unavailable_reason
              ? t("capabilities.non_disponibile", { p: `: ${tool.unavailable_reason}` })
              : t("capabilities.non_disponibile_su_questo_sistema")}
          </span>
        )}
      </div>
      <Pill tone={risk.tone} title={risk.hint}>
        {risk.label}
      </Pill>
      {internal ? (
        <Chip className="cap-tool-internal" title={tr("capabilities.implementato_dal_ciclo_dell_agente")}>
          {t("capabilities.interno")}
        </Chip>
      ) : (
        <Toggle label={t("capabilities.attiva", { name: tool.name })} checked={tool.enabled} onChange={onToggle} />
      )}
    </li>
  );
}
