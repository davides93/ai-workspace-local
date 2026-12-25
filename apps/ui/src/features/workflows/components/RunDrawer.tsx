import { useState } from "react";
import type { WorkflowDef, WorkflowRun } from "../../../shared/api/types";
import { t, tNode } from "../../../shared/i18n";
import { formatDateTime, formatDuration } from "../../../shared/lib/format";
import { Button, CopyButton, DecisionDialog, Drawer, Icon, KeyValue, Led, StatusPill } from "../../../shared/ui";
import { isActiveRun, useCancelWorkflowRun, useResumeWorkflowRun } from "../api";
import { stepMeta } from "../model/steps";
import { runSeconds } from "../model/triggers";
import { runProgress } from "./RunsPanel";
/** Detail of one run: every step with its status, result or error. Updates by itself while the run goes on. */
export function RunDrawer({
  run,
  workflow,
  onClose,
}: {
  run: WorkflowRun;
  workflow?: WorkflowDef;
  onClose: () => void;
}) {
  const active = isActiveRun(run);
  const paused = run.status === "paused";
  const resumeRun = useResumeWorkflowRun();
  const cancelRun = useCancelWorkflowRun();
  const [confirmCancel, setConfirmCancel] = useState(false);
  const busy = resumeRun.isPending || cancelRun.isPending;
  const secs = runSeconds(run.started_at, run.finished_at);
  const p = runProgress(run);
  return (
    <Drawer
      title={t("workflows.esecuzione")}
      subtitle={`${workflow?.name ?? run.workflow_id} · ${run.id}`}
      onClose={onClose}
    >
      <div className="run-summary">
        <KeyValue
          items={[
            [t("workflows.run_status"), <StatusPill key="s" status={run.status} />],
            [t("workflows.run_started"), formatDateTime(run.started_at)],
            run.parent_run_id
              ? [
                  t("workflows.run_parent"),
                  <span key="p" className="mono">
                    {run.parent_run_id}
                  </span>,
                ]
              : false,
            run.finished_at ? [t("workflows.run_finished"), formatDateTime(run.finished_at)] : false,
            secs !== null && [
              t("workflows.run_duration"),
              `${formatDuration(secs)}${active ? t("workflows.run_so_far") : ""}`,
            ],
            [t("workflows.passi"), t("workflows.run_steps_done", { done: p.done, total: p.total })],
          ]}
        />
        {active && (
          <p className="row text-sm" role="status">
            <Led tone="run" small decorative />
            {run.status === "waiting_approval"
              ? t("workflows.in_attesa_della_tua_conferma")
              : t("workflows.in_corso_la_pagina_si")}
          </p>
        )}
        {paused && (
          <div className="stack" role="status">
            <p className="muted text-sm">
              {run.pause_text ??
                (run.pause_reason === "restart"
                  ? t("inbox.routines_paused_restart")
                  : t("inbox.routines_paused_generic"))}
            </p>
            <div className="row">
              <Button
                size="sm"
                variant="primary"
                icon="play"
                disabled={busy}
                onClick={() => resumeRun.mutate({ id: run.id })}
              >
                {t("inbox.routines_resume")}
              </Button>
              <Button size="sm" variant="danger" icon="close" disabled={busy} onClick={() => setConfirmCancel(true)}>
                {t("inbox.routines_cancel")}
              </Button>
            </div>
          </div>
        )}
      </div>
      <ol className="run-steps-list" aria-label={t("workflows.passi_dell_esecuzione")}>
        {run.steps.map((s, i) => {
          const def = workflow?.steps.find((x) => x.id === s.id);
          return (
            <li key={s.id} className="run-step" data-status={s.status}>
              <div className="run-step-head">
                <span className="run-step-n" aria-hidden="true">
                  {i + 1}
                </span>
                {def && <Icon name={stepMeta(def.kind).icon} size={15} />}
                <b className="mono text-sm">{s.id}</b>
                {def && <span className="faint text-xs">{stepMeta(def.kind).label}</span>}
                <span className="ml-auto">
                  <StatusPill status={s.status} />
                </span>
              </div>
              {s.error && (
                <p className="run-error" role="alert">
                  <Icon name="alert" size={14} /> {s.error}
                </p>
              )}
              {s.output && (
                <div className="run-output">
                  <div className="row row-between">
                    <span className="eyebrow">{t("workflows.risultato")}</span>
                    <CopyButton text={s.output} />
                  </div>
                  <pre tabIndex={0}>{s.output}</pre>
                </div>
              )}
              {!s.output && !s.error && s.status === "skipped" && (
                <p className="faint text-xs">{t("workflows.saltato_nessuna_condizione_lo_ha")}</p>
              )}
            </li>
          );
        })}
      </ol>
      {confirmCancel && (
        <DecisionDialog
          title={t("inbox.routines_cancel_title")}
          confirmLabel={t("inbox.routines_cancel_confirm")}
          icon="close"
          onCancel={() => setConfirmCancel(false)}
          onConfirm={async () => {
            await cancelRun.mutateAsync(run.id);
            setConfirmCancel(false);
          }}
        >
          <p>{tNode("inbox.routines_cancel_body", { name: <b>{workflow?.name ?? run.workflow_id}</b> })}</p>
        </DecisionDialog>
      )}
    </Drawer>
  );
}
