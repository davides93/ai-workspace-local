import { Fragment } from "react";
import { t } from "../../../shared/i18n";
import { Button, Icon } from "../../../shared/ui";
import { useProactiveStatus, useProposals, useTasks } from "../../inbox/api";
import { latestBriefing, waiting } from "../../inbox/model/proposals";
import { isFinished } from "../../inbox/model/tasks";
import { useSetProactiveLevel } from "../../inbox/useSetProactiveLevel";

/**
 * Simple interface: ambient strip directly above the composer when an unseen morning briefing,
 * an open proposal, a running or confirmation-waiting background task, or a Kill Switch halt exists.
 * Completely hidden when calm.
 */
export function ProactiveStrip({ onOpenDrawer }: { onOpenDrawer: () => void }) {
  const proposals = useProposals();
  const status = useProactiveStatus();
  const tasks = useTasks();
  const { resume, isPending: resuming } = useSetProactiveLevel();

  const list = proposals.data ?? [];
  const briefing = latestBriefing(list);
  const openCount = waiting(list).length;
  const taskList = tasks.data ?? [];
  const waitingCount = taskList.filter((task) => !isFinished(task) && Boolean(task.waiting_approval)).length;
  const runningCount = taskList.filter((task) => task.status === "running" && !task.waiting_approval).length;
  const killed = status.data?.stopped_by_kill_switch === true;
  const hasItems = Boolean(briefing) || openCount > 0 || waitingCount > 0 || runningCount > 0;

  if (!hasItems && !killed) return null;

  if (killed) {
    return (
      <section className="ws-proactive" aria-label={t("inbox.proactive_strip_region")}>
        <div className="ws-proactive-bar is-halted" role="status">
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
            <Button size="sm" variant="primary" disabled={resuming} onClick={() => resume(status.data?.level)}>
              {t("inbox.proactive_resume")}
            </Button>
          </div>
        </div>
      </section>
    );
  }

  const parts: string[] = [];
  if (waitingCount > 0) parts.push(t("inbox.proactive_confirmations_waiting", { n: waitingCount }));
  if (briefing) parts.push(t("inbox.proactive_briefing_ready"));
  if (runningCount > 0) parts.push(t("inbox.task_summary_running", { n: runningCount }));
  if (openCount > 0) parts.push(t("inbox.proactive_proposals_waiting", { n: openCount }));

  return (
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
        <Button size="sm" aria-haspopup="dialog" onClick={onOpenDrawer}>
          {t("inbox.proactive_review")}
        </Button>
      </div>
    </section>
  );
}
