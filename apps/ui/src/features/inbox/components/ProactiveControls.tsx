import type { ProactiveLevel } from "../../../shared/api/types";
import { t } from "../../../shared/i18n";
import { formatNumber } from "../../../shared/lib/format";
import { Button, Icon, Segmented } from "../../../shared/ui";
import { useConfig } from "../../settings/api";
import { useProactiveStatus } from "../api";
import { useSetProactiveLevel } from "../useSetProactiveLevel";
import "../inbox.css";

const LEVELS: readonly ProactiveLevel[] = ["off", "propose", "act_readonly"];

export function proactiveLevelLabel(level: ProactiveLevel): string {
  if (level === "off") return t("inbox.proactive_level_off");
  if (level === "act_readonly") return t("inbox.proactive_level_act_readonly");
  return t("inbox.proactive_level_propose");
}

/**
 * Inline proactive controls for Simple mode (mounted inside `MoreSheet`):
 * lets the user toggle between Off, Propose, and Propose & read, see daily budget usage,
 * and recover from a Kill Switch halt without switching to Developer mode.
 */
export function ProactiveControls() {
  const cfg = useConfig();
  const status = useProactiveStatus();
  const { setLevel, resume, isPending } = useSetProactiveLevel();

  const raw = status.data?.level ?? cfg.data?.effective["proactive.level"];
  const level: ProactiveLevel = raw === "propose" || raw === "act_readonly" ? raw : "off";
  const killed = status.data?.stopped_by_kill_switch === true;

  return (
    <div className="stack stack-sm ib-controls">
      <span className="eyebrow">{t("inbox.proactive_title")}</span>
      <Segmented
        label={t("inbox.proactive_title")}
        value={level}
        onChange={(next) => { if (!isPending) setLevel(next); }}
        options={LEVELS.map((id) => ({ id, label: proactiveLevelLabel(id) }))}
      />
      {killed ? (
        <div className="ib-halted" role="status">
          <Icon name="alert" size={16} />
          <div className="ib-halted-body">
            <b>{t("inbox.proactive_halted_title")}</b>
            <span className="text-xs muted">{t("inbox.proactive_halted_hint")}</span>
          </div>
          <Button size="sm" variant="primary" disabled={isPending} onClick={() => resume(level)}>
            {t("inbox.proactive_resume")}
          </Button>
        </div>
      ) : (
        status.data && level !== "off" && (
          <p className="muted text-xs ib-budget">
            {t("inbox.proactive_budget_today", {
              used: formatNumber(status.data.budget_used_minutes),
              total: formatNumber(status.data.budget_minutes),
            })}
          </p>
        )
      )}
    </div>
  );
}
