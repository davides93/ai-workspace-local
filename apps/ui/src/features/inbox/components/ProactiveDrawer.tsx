import { openMenu } from "../../../app/shell/openMenu";
import { t } from "../../../shared/i18n";
import { isNotFound } from "../../../shared/lib/errors";
import { Button, Drawer, EmptyState } from "../../../shared/ui";
import { useChannels } from "../../channels/api";
import { useWorkflowRuns, useWorkflows } from "../../workflows/api";
import { useTasks } from "../api";
import { finishedTasks, openTasks } from "../model/tasks";
import { useProactiveProposals } from "../useProactiveProposals";
import { useSetProactiveLevel } from "../useSetProactiveLevel";
import { AutomationSafetyBar } from "./AutomationSafetyBar";
import { ProactiveHaltedBanner } from "./ProactiveHaltedBanner";
import { ProposalSections } from "./ProposalSections";
import { ScheduledRoutinesPanel } from "./ScheduledRoutinesPanel";
import { TasksPanel } from "./TasksPanel";
import "../inbox.css";

/**
 * Slide-over drawer mounted over Simple chat: shows the background safety bar, morning briefing,
 * open proposal cards (approve, edit, dismiss), active/recent background tasks, scheduled routines,
 * recent decisions, and a manual Check now trigger without leaving `/chat`.
 */
export function ProactiveDrawer({ onClose }: { onClose: () => void }) {
  const { proposals, busyId, level, killed, approve, dismiss, tick, isTicking } = useProactiveProposals();
  const tasks = useTasks();
  const channels = useChannels(killed);
  const hasDisabledChannels = (channels.data ?? []).some((c) => !c.enabled);
  const workflows = useWorkflows();
  const workflowRuns = useWorkflowRuns();
  const { resume, isPending: resuming } = useSetProactiveLevel();

  const off = level === "off";
  const taskList = tasks.data;
  const hasTasks = !!taskList && (openTasks(taskList).length > 0 || finishedTasks(taskList).length > 0);
  const tasksLoading = !taskList && tasks.isPending;
  const tasksError = !taskList && tasks.isError && !isNotFound(tasks.error);

  const wfList = workflows.data;
  const runList = workflowRuns.data;
  const hasPausedRuns = !!runList && runList.some((r) => r.status === "paused");
  const hasScheduledWorkflows =
    !!wfList && wfList.some((w) => w.enabled && (w.trigger.kind === "cron" || w.trigger.kind === "interval"));
  const hasRoutines = hasPausedRuns || hasScheduledWorkflows;
  const routinesLoading = (!wfList && workflows.isPending) || (!runList && workflowRuns.isPending);

  const openSettings = () => {
    onClose();
    openMenu();
  };

  return (
    <Drawer
      title={t("inbox.dal_tuo_assistente")}
      actions={
        !off && !killed ? (
          <Button size="sm" icon="refresh" disabled={isTicking} onClick={tick}>
            {t("inbox.controlla_adesso")}
          </Button>
        ) : undefined
      }
      onClose={onClose}
    >
      <div className="ib-drawer">
        <AutomationSafetyBar
          showResume={false}
          action={
            <button type="button" className="ib-drawer-settings" onClick={openSettings}>
              {t("inbox.proactive_settings")}
            </button>
          }
        />

        {killed && (
          <ProactiveHaltedBanner
            disabled={resuming}
            hasDisabledChannels={hasDisabledChannels}
            onResume={() => resume(level)}
          />
        )}

        <ProposalSections
          proposals={proposals}
          variant="drawer"
          doneLimit={10}
          busyId={busyId}
          onApprove={approve}
          onDismiss={dismiss}
          canShowEmpty={!hasTasks && !tasksLoading && !tasksError && !hasRoutines && !routinesLoading}
          emptyState={
            <EmptyState
              icon="check"
              title={t("inbox.nessuna_proposta_per_ora")}
              description={
                off ? t("inbox.proactive_drawer_off_description") : t("inbox.quando_l_assistente_nota_qualcosa")
              }
              action={
                off ? (
                  <Button size="sm" variant="primary" onClick={openSettings}>
                    {t("inbox.proactive_open_menu")}
                  </Button>
                ) : undefined
              }
            />
          }
          middleSlot={
            <>
              <TasksPanel compact hideWhenEmpty onNavigate={onClose} />
              <ScheduledRoutinesPanel />
            </>
          }
          onNavigate={onClose}
        />
      </div>
    </Drawer>
  );
}
