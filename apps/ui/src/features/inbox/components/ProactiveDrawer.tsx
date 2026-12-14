import { openMenu } from "../../../app/shell/openMenu";
import { t } from "../../../shared/i18n";
import { isNotFound } from "../../../shared/lib/errors";
import { formatNumber, relTime } from "../../../shared/lib/format";
import { Button, Drawer, EmptyState, Icon, QueryState } from "../../../shared/ui";
import { useApproveProposal, useDismissProposal, useProactiveStatus, useProactiveTick, useProposals, useTasks } from "../api";
import { decided, latestBriefing, waiting } from "../model/proposals";
import { finishedTasks, openTasks } from "../model/tasks";
import { useSetProactiveLevel } from "../useSetProactiveLevel";
import { proactiveLevelLabel } from "./ProactiveControls";
import { DoneRow, ProposalCard } from "./ProposalCard";
import { TasksPanel } from "./TasksPanel";
import "../inbox.css";

/**
 * Slide-over drawer mounted over Simple chat: shows the proactive status bar, morning briefing,
 * open proposal cards (approve, edit, dismiss), active/recent background tasks, recent decisions,
 * and a manual Check now trigger without leaving `/chat`.
 */
export function ProactiveDrawer({ onClose }: { onClose: () => void }) {
  const proposals = useProposals();
  const status = useProactiveStatus();
  const tasks = useTasks();
  const approve = useApproveProposal();
  const dismiss = useDismissProposal();
  const tick = useProactiveTick();
  const { resume, isPending: resuming } = useSetProactiveLevel();

  const busyId = approve.isPending ? approve.variables?.id : dismiss.isPending ? dismiss.variables : undefined;
  const level = status.data?.level ?? "off";
  const off = level === "off";
  const killed = status.data?.stopped_by_kill_switch === true;
  const taskList = tasks.data;
  const hasTasks = !!taskList && (openTasks(taskList).length > 0 || finishedTasks(taskList).length > 0);
  const tasksLoading = !taskList && tasks.isPending;
  const tasksError = !taskList && tasks.isError && !isNotFound(tasks.error);

  const statusText = !status.data
    ? null
    : killed
      ? t("inbox.proactive_status_halted")
      : off
        ? t("inbox.proactive_status_off")
        : t("inbox.proactive_status_bar", {
            level: proactiveLevelLabel(level),
            used: formatNumber(status.data.budget_used_minutes),
            total: formatNumber(status.data.budget_minutes),
          });

  const openSettings = () => {
    onClose();
    openMenu();
  };

  return (
    <Drawer
      title={t("inbox.dal_tuo_assistente")}
      actions={!off && !killed ? (
        <Button size="sm" icon="refresh" disabled={tick.isPending} onClick={() => tick.mutate()}>
          {t("inbox.controlla_adesso")}
        </Button>
      ) : undefined}
      onClose={onClose}
    >
      <div className="ib-drawer">
        {statusText && (
          <div className="ib-drawer-status" role="status">
            <span>{statusText}</span>
            <button type="button" className="ib-drawer-settings" onClick={openSettings}>
              {t("inbox.proactive_settings")}
            </button>
          </div>
        )}

        {killed && (
          <div className="ib-halted" role="status">
            <Icon name="alert" size={16} />
            <div className="ib-halted-body">
              <b>{t("inbox.proactive_halted_title")}</b>
              <span className="text-xs muted">{t("inbox.proactive_halted_hint")}</span>
            </div>
            <Button size="sm" variant="primary" disabled={resuming} onClick={() => resume(level)}>
              {t("inbox.proactive_resume")}
            </Button>
          </div>
        )}

        <QueryState query={proposals}>
          {(list) => {
            const briefing = latestBriefing(list);
            const open = waiting(list);
            const done = decided(list);
            if (!briefing && open.length === 0 && done.length === 0 && !hasTasks && !tasksLoading && !tasksError) {
              return (
                <EmptyState
                  icon="check"
                  title={t("inbox.nessuna_proposta_per_ora")}
                  description={off ? t("inbox.proactive_drawer_off_description") : t("inbox.quando_l_assistente_nota_qualcosa")}
                  action={off ? (
                    <Button size="sm" variant="primary" onClick={openSettings}>
                      {t("inbox.proactive_open_menu")}
                    </Button>
                  ) : undefined}
                />
              );
            }
            return (
              <div className="stack stack-lg">
                {briefing && (
                  <article className="ib-briefing-card" aria-label={briefing.title}>
                    <header className="ib-head">
                      <b className="ib-title">{briefing.title}</b>
                      <time className="faint text-xs" dateTime={briefing.created_at}>{relTime(briefing.created_at)}</time>
                    </header>
                    <p className="text-sm ib-briefing-text">{briefing.noticed}</p>
                    <div className="ib-briefing-actions">
                      <Button size="sm" variant="ghost" disabled={busyId === briefing.id} onClick={() => dismiss.mutate(briefing.id)}>
                        {t("inbox.fatto")}
                      </Button>
                    </div>
                  </article>
                )}

                {open.length > 0 && (
                  <div className="stack" aria-label={t("inbox.da_guardare")}>
                    {open.map((p) => (
                      <ProposalCard
                        key={p.id}
                        proposal={p}
                        busy={busyId === p.id}
                        onApprove={(instruction) => approve.mutate({ id: p.id, instruction })}
                        onDismiss={() => dismiss.mutate(p.id)}
                      />
                    ))}
                  </div>
                )}

                <TasksPanel compact hideWhenEmpty onNavigate={onClose} />

                {done.length > 0 && (
                  <section className="ib-drawer-section" aria-label={t("inbox.fatte")}>
                    <h3 className="ib-drawer-heading ib-drawer-heading-muted">{t("inbox.fatte")}</h3>
                    <ul className="ib-done-list ib-drawer-done-list">
                      {done.slice(0, 10).map((p) => (
                        <DoneRow key={p.id} proposal={p} onNavigate={onClose} />
                      ))}
                    </ul>
                  </section>
                )}
              </div>
            );
          }}
        </QueryState>
      </div>
    </Drawer>
  );
}
