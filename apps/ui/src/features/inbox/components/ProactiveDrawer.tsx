import { openMenu } from "../../../app/shell/openMenu";
import { openCollaboratorsSheet } from "../../collaborators/openCollaboratorsSheet";
import { t } from "../../../shared/i18n";
import { isNotFound } from "../../../shared/lib/errors";
import { formatNumber } from "../../../shared/lib/format";
import { Button, Drawer, EmptyState, Icon } from "../../../shared/ui";
import { useTasks } from "../api";
import { finishedTasks, openTasks, taskSummary } from "../model/tasks";
import { useProactiveProposals } from "../useProactiveProposals";
import { useSetProactiveLevel } from "../useSetProactiveLevel";
import { proactiveLevelLabel } from "./ProactiveControls";
import { ProactiveHaltedBanner } from "./ProactiveHaltedBanner";
import { ProposalSections } from "./ProposalSections";
import "../inbox.css";

/**
 * Slide-over drawer mounted over Simple chat: shows the proactive status bar, morning briefing,
 * open proposal cards (approve, edit, dismiss), a compact background tasks summary link that opens
 * the single task manager sheet, recent decisions, and a manual Check now trigger without leaving `/chat`.
 */
export function ProactiveDrawer({ onClose }: { onClose: () => void }) {
  const { proposals, status, busyId, level, killed, approve, dismiss, tick, isTicking } = useProactiveProposals();
  const tasks = useTasks();
  const { resume, isPending: resuming } = useSetProactiveLevel();

  const off = level === "off";
  const taskList = tasks.data;
  const openCount = taskList ? openTasks(taskList).length : 0;
  const doneCount = taskList ? finishedTasks(taskList).length : 0;
  const hasTasks = openCount > 0 || doneCount > 0;
  const tasksLoading = !taskList && tasks.isPending;
  const tasksError = !taskList && tasks.isError && !isNotFound(tasks.error);

  const summaryText = taskSummary(taskList) ?? (doneCount > 0 ? t("inbox.task_finished_count", { n: doneCount }) : undefined);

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

  const openTasksSheet = () => {
    onClose();
    openCollaboratorsSheet();
  };

  const tasksSummaryRow = hasTasks && summaryText ? (
    <section className="ib-drawer-tasks" aria-label={t("inbox.task_panel_title")}>
      <div className="ib-drawer-tasks-info">
        <Icon name="bolt" size={14} />
        <span className="ib-drawer-tasks-title">{t("inbox.task_panel_title")}</span>
        <span className="muted text-xs">{summaryText}</span>
      </div>
      <Button size="sm" variant="ghost" onClick={openTasksSheet}>
        {t("inbox.task_manage_link")}
      </Button>
    </section>
  ) : undefined;

  return (
    <Drawer
      title={t("inbox.dal_tuo_assistente")}
      actions={!off && !killed ? (
        <Button size="sm" icon="refresh" disabled={isTicking} onClick={tick}>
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

        {killed && <ProactiveHaltedBanner disabled={resuming} onResume={() => resume(level)} />}

        <ProposalSections
          proposals={proposals}
          variant="drawer"
          doneLimit={10}
          busyId={busyId}
          onApprove={approve}
          onDismiss={dismiss}
          canShowEmpty={!hasTasks && !tasksLoading && !tasksError}
          emptyState={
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
          }
          middleSlot={tasksSummaryRow}
          onNavigate={onClose}
        />
      </div>
    </Drawer>
  );
}
