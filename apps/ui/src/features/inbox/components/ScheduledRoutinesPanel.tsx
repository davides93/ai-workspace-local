import { useState } from "react";
import { errorMessage, errorStatus } from "../../../shared/lib/errors";
import { Button, Pill } from "../../../shared/ui";
import { formatDateTime } from "../../../shared/lib/format";
import { useCancelWorkflowRun, useResumeWorkflowRun, useWorkflowRuns, useWorkflows } from "../../workflows/api";
import { summarizeTrigger } from "../../workflows/model/triggers";
import { useProactiveStatus } from "../api";
import { t } from "../../../shared/i18n";

/**
 * Compact shared card showing paused workflow runs (with explicit Resume / Resume anyway / Cancel
 * controls) and enabled scheduled routines (cron / interval triggers). Used in `CollaboratorsSheet`,
 * `InboxView`, and `ProactiveDrawer`.
 */
export function ScheduledRoutinesPanel() {
  const workflows = useWorkflows();
  const runs = useWorkflowRuns();
  const status = useProactiveStatus();
  const resumeRun = useResumeWorkflowRun();
  const cancelRun = useCancelWorkflowRun();
  const [refusals, setRefusals] = useState<Record<string, string>>({});

  const wfList = workflows.data ?? [];
  const runList = runs.data ?? [];
  const killed = status.data?.stopped_by_kill_switch === true;

  const pausedRuns = runList.filter((r) => r.status === "paused");
  const scheduled = wfList.filter(
    (w) => w.enabled && (w.trigger.kind === "cron" || w.trigger.kind === "interval"),
  );

  // Avoid showing duplicate entries when a scheduled workflow already appears in pausedRuns.
  const pausedWfIds = new Set(pausedRuns.map((r) => r.workflow_id));
  const upcoming = scheduled.filter((w) => !pausedWfIds.has(w.id));

  if (pausedRuns.length === 0 && upcoming.length === 0) return null;

  const nameOf = (wfId: string) => wfList.find((w) => w.id === wfId)?.name ?? wfId;
  const busyId = resumeRun.isPending
    ? resumeRun.variables?.id
    : cancelRun.isPending
      ? cancelRun.variables
      : undefined;

  const clearRefusal = (runId: string) =>
    setRefusals((prev) => {
      if (!(runId in prev)) return prev;
      const next = { ...prev };
      delete next[runId];
      return next;
    });

  const handleResume = (runId: string, force = false) => {
    void resumeRun.mutateAsync(force ? { id: runId, force: true } : { id: runId }).then(
      () => clearRefusal(runId),
      (e) => {
        if (errorStatus(e) === 409) {
          setRefusals((prev) => ({ ...prev, [runId]: errorMessage(e) }));
        } else {
          clearRefusal(runId);
        }
      },
    );
  };

  const handleCancel = (runId: string) => {
    void cancelRun.mutateAsync(runId).then(
      () => clearRefusal(runId),
      () => undefined,
    );
  };

  return (
    <section className="sr-card" aria-label={t("inbox.routines_title")}>
      <div className="sr-eyebrow">{t("inbox.routines_title")}</div>
      <ul className="sr-list">
        {pausedRuns.map((run) => {
          const reason = run.pause_reason === "restart"
            ? t("inbox.routines_paused_restart")
            : run.pause_text ?? t("inbox.routines_paused_generic");
          const busy = busyId === run.id;
          const refusal = !killed ? refusals[run.id] : undefined;
          return (
            <li key={run.id} className="sr-item" data-run={run.id} data-status="paused">
              <div className="sr-info">
                <div className="sr-head">
                  <b className="sr-name">{nameOf(run.workflow_id)}</b>
                  <Pill tone="warn">{t("ui.status_paused")}</Pill>
                </div>
                <p className="muted text-xs sr-detail">{reason}</p>
                <div role="alert" className="tk-refusal-live">
                  {refusal && <p className="sr-refusal text-xs">{refusal}</p>}
                </div>
              </div>
              <div className="sr-actions">
                <Button
                  size="sm"
                  variant="primary"
                  disabled={busy || killed}
                  onClick={() => handleResume(run.id)}
                >
                  {t("inbox.routines_resume")}
                </Button>
                {refusal && !killed && (
                  <Button
                    size="sm"
                    disabled={busy}
                    onClick={() => handleResume(run.id, true)}
                  >
                    {t("inbox.routines_resume_anyway")}
                  </Button>
                )}
                <Button
                  size="sm"
                  variant="ghost"
                  disabled={busy}
                  onClick={() => handleCancel(run.id)}
                >
                  {t("inbox.routines_cancel")}
                </Button>
              </div>
            </li>
          );
        })}
        {upcoming.map((wf) => {
          const lastRun = runList.find((r) => r.workflow_id === wf.id);
          const summary = summarizeTrigger(wf.trigger, { enabled: wf.enabled, lastRun });
          return (
            <li key={wf.id} className="sr-item" data-workflow={wf.id} data-status={killed ? "stopped" : "active"}>
              <div className="sr-info">
                <div className="sr-head">
                  <b className="sr-name">{wf.name}</b>
                  <Pill tone={killed ? "crit" : "ok"}>
                    {killed ? t("inbox.routines_blocked") : t("inbox.routines_active")}
                  </Pill>
                </div>
                <p className="muted text-xs sr-detail">
                  {summary.label}
                  {summary.next ? ` · ${formatDateTime(summary.next)}` : summary.note ? ` · ${summary.note}` : ""}
                </p>
              </div>
            </li>
          );
        })}
      </ul>
    </section>
  );
}
