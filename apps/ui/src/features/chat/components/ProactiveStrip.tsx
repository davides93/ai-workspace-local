import { Fragment, type RefObject, useRef } from "react";
import { t } from "../../../shared/i18n";
import { useLiveAnnouncement } from "../../../shared/lib/liveStatus";
import { useDismissFocus } from "../../../shared/lib/useDismissFocus";
import { Button, Icon, LiveStatus } from "../../../shared/ui";
import { useProactiveStatus, useProposals, useTasks } from "../../inbox/api";
import { latestBriefing, waiting } from "../../inbox/model/proposals";
import { isFinished } from "../../inbox/model/tasks";
import { useSetProactiveLevel } from "../../inbox/useSetProactiveLevel";
import { useWorkflowRuns, useWorkflows } from "../../workflows/api";

/**
 * Simple interface: ambient strip directly above the composer when an unseen morning briefing,
 * an open proposal, an active or paused background task, a paused scheduled routine, an active
 * soft safety gate (when background automation is active), a skipped workflow trigger, or a Kill
 * Switch halt exists. Completely hidden when calm.
 */
export function ProactiveStrip({
  onOpenDrawer,
  fallbackRef,
}: {
  onOpenDrawer: () => void;
  fallbackRef?: RefObject<HTMLElement | null>;
}) {
  const proposals = useProposals();
  const status = useProactiveStatus();
  const tasks = useTasks();
  const workflows = useWorkflows();
  const workflowRuns = useWorkflowRuns();
  const { resume, isPending: resuming } = useSetProactiveLevel();
  const reviewBtnRef = useRef<HTMLButtonElement>(null);

  const list = proposals.data ?? [];
  const briefing = latestBriefing(list);
  const openCount = waiting(list).length;
  const taskList = tasks.data ?? [];
  const hasOpenTasks = taskList.some((task) => !isFinished(task));
  const waitingCount = taskList.filter((task) => !isFinished(task) && Boolean(task.waiting_approval)).length;
  const runningCount = taskList.filter((task) => task.status === "running" && !task.waiting_approval).length;
  const pausedTaskCount = taskList.filter(
    (task) => (task.status === "paused" || task.status === "queued") && !task.waiting_approval,
  ).length;
  const pausedRoutineCount = (workflowRuns.data ?? []).filter((run) => run.status === "paused").length;
  const hasScheduledWorkflows = (workflows.data ?? []).some(
    (workflow) => workflow.enabled && (workflow.trigger.kind === "cron" || workflow.trigger.kind === "interval"),
  );

  const st = status.data;
  const killed = st?.stopped_by_kill_switch === true;
  const hasActiveAutomation =
    (st != null && st.level !== "off") || hasOpenTasks || pausedRoutineCount > 0 || hasScheduledWorkflows;
  const inQuietHours = hasActiveAutomation && st?.in_quiet_hours === true;
  const batteryBlocked = hasActiveAutomation && st?.only_on_power === true && st?.on_power === false;
  const budgetExhausted =
    hasActiveAutomation && st != null && st.budget_minutes > 0 && st.budget_used_minutes >= st.budget_minutes;
  const workflowSkipped = st?.workflow_skipped_reason?.trim() || undefined;
  const hasActiveSoftGate = inQuietHours || batteryBlocked || budgetExhausted || Boolean(workflowSkipped);

  const hasItems =
    Boolean(briefing) ||
    openCount > 0 ||
    waitingCount > 0 ||
    runningCount > 0 ||
    pausedTaskCount > 0 ||
    pausedRoutineCount > 0 ||
    hasActiveSoftGate;

  const haltedAnnouncement = useLiveAnnouncement(killed ? t("inbox.proactive_halted_title") : "", { delay: 0 });

  const { regionRef: haltedRef, markDismissed: markHaltedDismissed } = useDismissFocus<HTMLElement>({
    active: killed,
    onFallback: () => {
      if (reviewBtnRef.current) {
        reviewBtnRef.current.focus({ preventScroll: true });
        return;
      }
      if (fallbackRef?.current) {
        fallbackRef.current.focus({ preventScroll: true });
        return;
      }
      document.getElementById("composer")?.focus({ preventScroll: true });
    },
  });

  if (!hasItems && !killed) return <LiveStatus message={haltedAnnouncement.message} />;

  if (killed) {
    return (
      <>
        <LiveStatus message={haltedAnnouncement.message} />
        <section ref={haltedRef} className="ws-proactive" aria-label={t("inbox.proactive_strip_region")}>
          <div className="ws-proactive-bar is-halted">
            <div className="ws-proactive-text">
              <Icon name="alert" size={15} />
              <span className="ws-proactive-main">{t("inbox.proactive_halted_title")}</span>
            </div>
            <div className="ws-proactive-actions">
              {hasItems && (
                <Button size="sm" variant="ghost" aria-haspopup="dialog" onClick={onOpenDrawer}>
                  {t("inbox.proactive_review")}
                </Button>
              )}
              <Button
                size="sm"
                variant="primary"
                disabled={resuming}
                onClick={() => {
                  markHaltedDismissed();
                  resume(status.data?.level);
                }}
              >
                {t("inbox.proactive_resume")}
              </Button>
            </div>
          </div>
        </section>
      </>
    );
  }

  const parts: string[] = [];
  if (waitingCount > 0) parts.push(t("inbox.proactive_confirmations_waiting", { n: waitingCount }));
  if (briefing) parts.push(t("inbox.proactive_briefing_ready"));
  if (runningCount > 0) parts.push(t("inbox.task_summary_running", { n: runningCount }));
  if (pausedTaskCount > 0) parts.push(t("inbox.task_summary_paused", { n: pausedTaskCount }));
  if (pausedRoutineCount > 0) parts.push(t("inbox.proactive_routines_paused", { n: pausedRoutineCount }));
  if (openCount > 0) parts.push(t("inbox.proactive_proposals_waiting", { n: openCount }));
  if (inQuietHours) parts.push(t("inbox.proactive_gate_quiet_hours"));
  if (batteryBlocked) parts.push(t("inbox.proactive_gate_battery"));
  if (budgetExhausted) parts.push(t("inbox.proactive_gate_budget"));
  if (workflowSkipped && !inQuietHours && !batteryBlocked && !budgetExhausted) parts.push(workflowSkipped);

  return (
    <>
      <LiveStatus message={haltedAnnouncement.message} />
      <section className="ws-proactive" aria-label={t("inbox.proactive_strip_region")}>
        <div className="ws-proactive-bar">
          <div className="ws-proactive-text">
            <Icon name={waitingCount > 0 ? "alert" : "bulb"} size={15} />
            {parts.map((text, index) => (
              <Fragment key={index}>
                {index > 0 && (
                  <span className="ws-proactive-sep" aria-hidden="true">
                    ·
                  </span>
                )}
                <span className={index === 0 ? "ws-proactive-main" : "ws-proactive-sub"}>{text}</span>
              </Fragment>
            ))}
          </div>
          <Button ref={reviewBtnRef} size="sm" aria-haspopup="dialog" onClick={onOpenDrawer}>
            {t("inbox.proactive_review")}
          </Button>
        </div>
      </section>
    </>
  );
}
