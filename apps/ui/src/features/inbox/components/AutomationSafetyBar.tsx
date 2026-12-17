import { Button, Pill } from "../../../shared/ui";
import { useProactiveStatus } from "../api";
import { statusLine } from "../model/proposals";
import { useSetProactiveLevel } from "../useSetProactiveLevel";
import { t } from "../../../shared/i18n";

/**
 * Compact shared safety policy strip displayed in both `InboxView` and `CollaboratorsSheet`.
 * Surfaces kill switch state, quiet hours, power state, and shared daily time budget at a glance.
 */
export function AutomationSafetyBar({ showNextWake = false }: { showNextWake?: boolean }) {
  const { data: status } = useProactiveStatus();
  const { resume, isPending } = useSetProactiveLevel();
  if (!status) return null;

  const stopped = status.stopped_by_kill_switch;
  const off = !stopped && status.level === "off";
  const badgeTone = stopped ? "crit" : off ? "neutral" : "ok";
  const badgeLabel = stopped
    ? t("inbox.safety_stopped")
    : off
      ? t("inbox.safety_off")
      : t("inbox.safety_active");

  const quietLabel = status.quiet_hours
    ? status.in_quiet_hours
      ? t("inbox.safety_quiet_hours_active", { hours: status.quiet_hours })
      : t("inbox.safety_quiet_hours", { hours: status.quiet_hours })
    : t("inbox.safety_quiet_hours_off");

  const powerLabel = status.on_power === true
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
    : status.workflow_skipped_reason
      ?? (showNextWake ? statusLine(status) : status.skipped_reason);

  return (
    <section className={`asb${stopped ? " asb-stopped" : ""}`} role="status" aria-label={t("inbox.safety_title")}>
      <div className="asb-row">
        <span className="asb-title">{t("inbox.safety_title")}</span>
        <div className="asb-meta">
          <Pill tone={badgeTone}>{badgeLabel}</Pill>
          <span>{quietLabel}</span>
          {powerLabel && (
            <>
              <span className="asb-sep" aria-hidden="true">·</span>
              <span>{powerLabel}</span>
            </>
          )}
          <span className="asb-sep" aria-hidden="true">·</span>
          <span>{budgetLabel}</span>
        </div>
      </div>
      {notice && (
        stopped ? (
          <div className="asb-notice-row">
            <p className="asb-notice text-xs asb-notice-crit">{notice}</p>
            <Button size="sm" variant="primary" disabled={isPending} onClick={() => resume(status.level)}>
              {t("inbox.proactive_resume")}
            </Button>
          </div>
        ) : (
          <p className="asb-notice text-xs muted">{notice}</p>
        )
      )}
    </section>
  );
}
