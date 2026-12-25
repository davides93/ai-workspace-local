import type { ReactNode } from "react";
import { t } from "../../../shared/i18n";
import { useLiveAnnouncement } from "../../../shared/lib/liveStatus";
import { Button, LiveStatus, Pill } from "../../../shared/ui";
import { useProactiveStatus } from "../api";
import { statusLine } from "../model/proposals";
import { useSetProactiveLevel } from "../useSetProactiveLevel";

/**
 * Compact shared safety policy strip displayed in `InboxView`, `CollaboratorsSheet`, and `ProactiveDrawer`.
 * Surfaces kill switch state, quiet hours, power state, and shared daily time budget at a glance.
 */
export function AutomationSafetyBar({
  showNextWake = false,
  showResume = true,
  action,
}: {
  showNextWake?: boolean;
  showResume?: boolean;
  action?: ReactNode;
}) {
  const { data: status } = useProactiveStatus();
  const { resume, isPending } = useSetProactiveLevel();

  const stopped = status?.stopped_by_kill_switch ?? false;
  const off = Boolean(status) && !stopped && status?.level === "off";
  const badgeTone = stopped ? "crit" : off ? "neutral" : "ok";
  const badgeLabel = stopped ? t("inbox.safety_stopped") : off ? t("inbox.safety_off") : t("inbox.safety_active");

  const notice = status
    ? stopped
      ? t("inbox.safety_kill_notice")
      : (status.workflow_skipped_reason ?? (showNextWake ? statusLine(status) : status.skipped_reason))
    : undefined;

  // When `showResume` is false (e.g. ProactiveDrawer), ProactiveHaltedBanner announces the kill-switch halt.
  const rawAnnouncement = status
    ? stopped
      ? showResume
        ? [badgeLabel, notice].filter(Boolean).join(". ")
        : ""
      : (notice ?? "")
    : "";
  const liveAnnouncement = useLiveAnnouncement(rawAnnouncement, { delay: 0, enabled: Boolean(status) });

  if (!status) {
    return <LiveStatus message={liveAnnouncement.message} />;
  }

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
    <>
      <LiveStatus message={liveAnnouncement.message} />
      <section className={`asb${stopped ? " asb-stopped" : ""}`} aria-label={t("inbox.safety_title")}>
        <div className="asb-row">
          <div className="asb-head">
            <span className="asb-title">{t("inbox.safety_title")}</span>
            {action && <Pill tone={badgeTone}>{badgeLabel}</Pill>}
          </div>
          {action ?? details}
        </div>
        {action && details}
        {notice &&
          (stopped && showResume ? (
            <div className="asb-notice-row">
              <p className="asb-notice text-xs asb-notice-crit">{notice}</p>
              <Button size="sm" variant="primary" disabled={isPending} onClick={() => resume(status.level)}>
                {t("inbox.proactive_resume")}
              </Button>
            </div>
          ) : (
            <p className={`asb-notice text-xs${stopped ? " asb-notice-crit" : " muted"}`}>{notice}</p>
          ))}
      </section>
    </>
  );
}
