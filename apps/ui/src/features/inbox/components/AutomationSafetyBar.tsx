import type { ReactNode } from "react";
import { t } from "../../../shared/i18n";
import { Pill } from "../../../shared/ui";
import { useProactiveStatus } from "../api";
import { statusLine } from "../model/proposals";

/**
 * Compact shared safety policy strip displayed in `InboxView`, `CollaboratorsSheet`, and `ProactiveDrawer`.
 * Surfaces kill switch state, quiet hours, power state, and shared daily time budget at a glance.
 */
export function AutomationSafetyBar({ showNextWake = false, action }: { showNextWake?: boolean; action?: ReactNode }) {
  const { data: status } = useProactiveStatus();
  if (!status) return null;

  const stopped = status.stopped_by_kill_switch;
  const off = !stopped && status.level === "off";
  const badgeTone = stopped ? "crit" : off ? "neutral" : "ok";
  const badgeLabel = stopped ? t("inbox.safety_stopped") : off ? t("inbox.safety_off") : t("inbox.safety_active");

  const quietLabel = status.quiet_hours
    ? status.in_quiet_hours
      ? t("inbox.safety_quiet_hours_active", { hours: status.quiet_hours })
      : t("inbox.safety_quiet_hours", { hours: status.quiet_hours })
    : t("inbox.safety_quiet_hours_off");

  const powerLabel =
    status.on_power === true
      ? t("inbox.safety_power_plugged")
      : status.on_power === false
        ? t("inbox.safety_power_battery")
        : undefined;

  const used = Number.isInteger(status.budget_used_minutes)
    ? String(status.budget_used_minutes)
    : status.budget_used_minutes.toFixed(1);
  const budgetLabel = t("inbox.safety_budget", { used, total: status.budget_minutes });

  const notice = stopped
    ? t("inbox.safety_kill_notice")
    : (status.workflow_skipped_reason ?? (showNextWake ? statusLine(status) : status.skipped_reason));

  const details = (
    <div className="asb-meta">
      {!action && <Pill tone={badgeTone}>{badgeLabel}</Pill>}
      <span>{quietLabel}</span>
      {powerLabel && (
        <>
          <span className="asb-sep" aria-hidden="true">
            ·
          </span>
          <span>{powerLabel}</span>
        </>
      )}
      <span className="asb-sep" aria-hidden="true">
        ·
      </span>
      <span>{budgetLabel}</span>
    </div>
  );

  return (
    <section className={`asb${stopped ? " asb-stopped" : ""}`} role="status" aria-label={t("inbox.safety_title")}>
      <div className="asb-row">
        <div className="asb-head">
          <span className="asb-title">{t("inbox.safety_title")}</span>
          {action && <Pill tone={badgeTone}>{badgeLabel}</Pill>}
        </div>
        {action ?? details}
      </div>
      {action && details}
      {notice && <p className={`asb-notice text-xs${stopped ? " asb-notice-crit" : " muted"}`}>{notice}</p>}
    </section>
  );
}
