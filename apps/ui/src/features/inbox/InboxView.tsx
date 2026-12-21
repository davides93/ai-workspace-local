import { useRef } from "react";
import { Link, navigate, useParams } from "../../app/router";
import { Button, EmptyState, Page, PageHeader, type TabItem, TabPanel, Tabs } from "../../shared/ui";
import { useWorkflowRuns, useWorkflows } from "../workflows/api";
import { useOpenProposalCount, useTasks } from "./api";
import { AutomationSafetyBar } from "./components/AutomationSafetyBar";
import { ProactiveHaltedBanner } from "./components/ProactiveHaltedBanner";
import { ProposalSections } from "./components/ProposalSections";
import { TasksPanel } from "./components/TasksPanel";
import { openTasks } from "./model/tasks";
import { useProactiveProposals } from "./useProactiveProposals";
import { useSetProactiveLevel } from "./useSetProactiveLevel";
import "./inbox.css";

import { t } from "../../shared/i18n";

type InboxTab = "suggestions" | "tasks";

/** `#/inbox` — "Proposte": what the assistant noticed on its own, separated from background tasks into two tabs. */
export function InboxView() {
  const param = useParams().tab;
  const tab: InboxTab = param === "tasks" ? "tasks" : "suggestions";
  const { proposals, status, busyId, level, killed, approve, dismiss, tick, isTicking } = useProactiveProposals();
  const { resume, isPending: resuming } = useSetProactiveLevel();
  const refreshBtnRef = useRef<HTMLButtonElement>(null);
  const openProposalCount = useOpenProposalCount();
  const tasks = useTasks();
  const workflows = useWorkflows();
  const runs = useWorkflowRuns();

  const off = status.data?.level === "off";
  const openTaskCount = tasks.data ? openTasks(tasks.data).length : undefined;

  const wfList = workflows.data ?? [];
  const runList = runs.data ?? [];
  const pausedRuns = runList.filter((r) => r.status === "paused");
  const scheduled = wfList.filter((w) => w.enabled && (w.trigger.kind === "cron" || w.trigger.kind === "interval"));
  const pausedWfIds = new Set(pausedRuns.map((r) => r.workflow_id));
  const upcoming = scheduled.filter((w) => !pausedWfIds.has(w.id));
  const routineParts: string[] = [];
  if (pausedRuns.length > 0) routineParts.push(t("inbox.routines_paused_count", { n: pausedRuns.length }));
  if (upcoming.length > 0) routineParts.push(t("inbox.routines_scheduled_count", { n: upcoming.length }));

  const workflowsLink =
    routineParts.length > 0 ? (
      <p className="ib-workflows-link text-xs muted">
        <span>{routineParts.join(" · ")}</span>
        <span aria-hidden="true"> · </span>
        <Link to="/workflows">{t("inbox.routines_manage_link")}</Link>
      </p>
    ) : undefined;

  const tabs: TabItem<InboxTab>[] = [
    { id: "suggestions", label: t("inbox.proposte"), count: openProposalCount },
    { id: "tasks", label: t("inbox.task_panel_title"), count: openTaskCount },
  ];

  return (
    <Page className="ib">
      <PageHeader
        eyebrow={t("nav.group_work")}
        title={t("inbox.proposte")}
        subtitle={t("inbox.cose_che_l_assistente_ha")}
        actions={
          !off && (
            <Button ref={refreshBtnRef} size="sm" icon="refresh" pending={isTicking} onClick={tick}>
              {t("inbox.controlla_adesso")}
            </Button>
          )
        }
      />
      <Tabs
        tabs={tabs}
        value={tab}
        onChange={(next) => navigate(next === "tasks" ? "/inbox/tasks" : "/inbox")}
        label={t("inbox.tab_list_label")}
        idPrefix="ib"
      />
      <TabPanel idPrefix="ib" id={tab}>
        {tab === "tasks" ? (
          <>
            <AutomationSafetyBar showNextWake />
            <TasksPanel />
          </>
        ) : (
          <>
            {killed && (
              <ProactiveHaltedBanner
                disabled={resuming}
                onResume={() => resume(level)}
                fallbackRef={refreshBtnRef}
                onFallback={() => document.getElementById("ib-tab-suggestions")?.focus({ preventScroll: true })}
              />
            )}
            <ProposalSections
              proposals={proposals}
              variant="page"
              doneLimit={20}
              busyId={busyId}
              onApprove={approve}
              onDismiss={dismiss}
              middleSlot={workflowsLink}
              emptyState={
                <EmptyState
                  icon="check"
                  title={t("inbox.nessuna_proposta_per_ora")}
                  description={
                    off ? t("inbox.accendi_l_assistente_proattivo_dalle") : t("inbox.quando_l_assistente_nota_qualcosa")
                  }
                />
              }
            />
          </>
        )}
      </TabPanel>
    </Page>
  );
}
