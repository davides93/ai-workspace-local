import { Button, EmptyState, Page, PageHeader } from "../../shared/ui";
import { AutomationSafetyBar } from "./components/AutomationSafetyBar";
import { ProposalSections } from "./components/ProposalSections";
import { ScheduledRoutinesPanel } from "./components/ScheduledRoutinesPanel";
import { TasksPanel } from "./components/TasksPanel";
import { useProactiveProposals } from "./useProactiveProposals";
import "./inbox.css";

import { t } from "../../shared/i18n";
/** `#/inbox` — "Proposte": what the assistant noticed on its own. It never acts alone: Approva starts a normal run. */
export function InboxView() {
  const { proposals, status, busyId, approve, dismiss, tick, isTicking } = useProactiveProposals();
  const off = status.data?.level === "off";
  return (
    <Page className="ib">
      <PageHeader
        eyebrow={t("nav.group_work")}
        title={t("inbox.proposte")}
        subtitle={t("inbox.cose_che_l_assistente_ha")}
        actions={
          !off && (
            <Button size="sm" icon="refresh" disabled={isTicking} onClick={tick}>
              {t("inbox.controlla_adesso")}
            </Button>
          )
        }
      />
      <AutomationSafetyBar showNextWake />
      <TasksPanel />
      <ScheduledRoutinesPanel />
      <ProposalSections
        proposals={proposals}
        variant="page"
        doneLimit={20}
        busyId={busyId}
        onApprove={approve}
        onDismiss={dismiss}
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
    </Page>
  );
}
