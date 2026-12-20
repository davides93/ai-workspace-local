import { useApprovals } from "../../features/approvals/api";
import { useChannels } from "../../features/channels/api";
import { useSessions } from "../../features/chat/api";
import { useProactiveStatus } from "../../features/inbox/api";
import { useTrainJobs } from "../../features/training/api";
import { isActive as isActiveTrainJob } from "../../features/training/model/training";
import { isActiveRun as isActiveWorkflowRun, useWorkflowRuns } from "../../features/workflows/api";
import { t } from "../../shared/i18n";
import { useKill } from "../../shared/query/system";
import { DecisionDialog, Icon, Pill } from "../../shared/ui";

/**
 * Shared confirmation modal for the emergency kill switch.
 * Previews live counts of active subsystems and warns that enabled channels turn off persistently.
 */
export function KillSwitchDialog({ onClose }: { onClose: () => void }) {
  const kill = useKill();
  const sessions = useSessions();
  const workflowRuns = useWorkflowRuns();
  const approvals = useApprovals();
  const trainJobs = useTrainJobs();
  const proactive = useProactiveStatus();
  const channels = useChannels();

  const activeRuns = (sessions.data ?? []).filter(
    (s) => s.last_status === "running" || s.last_status === "waiting_approval",
  ).length;
  const activeWorkflows = (workflowRuns.data ?? []).filter(isActiveWorkflowRun).length;
  const pendingApprovals = (approvals.data ?? []).length;
  const activeTraining = (trainJobs.data ?? []).filter(isActiveTrainJob).length;
  const enabledChannels = (channels.data ?? []).filter((c) => c.enabled).length;

  const proactiveStopped = proactive.data?.stopped_by_kill_switch === true;
  const proactiveActive = !proactiveStopped && !!proactive.data && proactive.data.level !== "off";
  const proactiveLabel = proactiveStopped
    ? t("shell.kill_preview_proactive_halted")
    : proactiveActive
      ? t("shell.kill_preview_proactive_active")
      : t("shell.kill_preview_proactive_off");

  const items: { id: string; label: string; value: string; active: boolean; tone?: "warn" | "crit" | "neutral" }[] = [
    { id: "runs", label: t("shell.kill_preview_runs"), value: String(activeRuns), active: activeRuns > 0 },
    {
      id: "workflows",
      label: t("shell.kill_preview_workflows"),
      value: String(activeWorkflows),
      active: activeWorkflows > 0,
    },
    {
      id: "approvals",
      label: t("shell.kill_preview_approvals"),
      value: String(pendingApprovals),
      active: pendingApprovals > 0,
    },
    {
      id: "training",
      label: t("shell.kill_preview_training"),
      value: String(activeTraining),
      active: activeTraining > 0,
    },
    {
      id: "channels",
      label: t("shell.kill_preview_channels"),
      value: String(enabledChannels),
      active: enabledChannels > 0,
      tone: enabledChannels > 0 ? "crit" : "neutral",
    },
    {
      id: "proactive",
      label: t("shell.kill_preview_proactive"),
      value: proactiveLabel,
      active: proactiveActive,
      tone: proactiveActive ? "warn" : "neutral",
    },
  ];

  const warningText =
    enabledChannels > 0
      ? t("shell.kill_dialog_channels_warning_count", { n: enabledChannels })
      : t("shell.kill_dialog_channels_warning");

  return (
    <DecisionDialog
      title={t("shell.kill_dialog_title")}
      confirmLabel={t("shell.kill_dialog_confirm")}
      tone="danger"
      icon="power"
      pending={kill.isPending}
      error={kill.error}
      onCancel={onClose}
      onConfirm={() => kill.mutate(undefined, { onSuccess: () => onClose() })}
    >
      <div className="stack stack-md">
        <p className="muted text-sm kill-dialog-lead">{t("shell.kill_dialog_lead")}</p>
        <div className="stack stack-xs">
          <span className="eyebrow">{t("shell.kill_dialog_preview_label")}</span>
          <ul className="kill-impact-list" aria-label={t("shell.kill_dialog_preview_label")}>
            {items.map((item) => (
              <li key={item.id} className="kill-impact-row">
                <span>{item.label}</span>
                <Pill tone={item.tone ?? (item.active ? "warn" : "neutral")}>{item.value}</Pill>
              </li>
            ))}
          </ul>
        </div>
        <div className="kill-warning" role="note">
          <Icon name="alert" size={16} />
          <span>{warningText}</span>
        </div>
      </div>
    </DecisionDialog>
  );
}
