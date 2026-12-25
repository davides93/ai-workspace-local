import { Link, useParams, useQueryParams } from "../../app/router";
import { useUiMode } from "../../app/useUiMode";
import { EmptyState, Icon, MasterDetail, Page, PageHeader, QueryState } from "../../shared/ui";
import { useAgents } from "./api";
import { AgentEditor } from "./components/AgentEditor";
import { AgentList } from "./components/AgentList";
import "./agents.css";

import { t as tr } from "../../shared/i18n";

/** `#/agents` and `#/agents/:agentId` (`new` opens a blank form, `?from=` a copy). */
export function AgentsView() {
  const [uiMode] = useUiMode();
  const simple = uiMode === "simple";
  const agentId = useParams().agentId;
  const query = useQueryParams();
  const agents = useAgents();
  const list = agents.data ?? [];
  // Wide screens show the first agent while the URL names none; on phones the list is the page.
  const selectedId = agentId ?? list[0]?.id;

  const content = (
    <QueryState
      query={agents}
      isEmpty={(a) => a.length === 0 && !agentId}
      empty={
        <EmptyState
          icon="agent"
          title={tr("agents.nessun_agente")}
          description={tr("agents.crea_il_primo_agente_scegli")}
          action={
            <Link to="/agents/new" className="btn primary">
              {simple ? tr("agents.nuovo_assistente") : tr("agents.nuovo_agente")}
            </Link>
          }
        />
      }
    >
      {(all) => (
        <MasterDetail
          className="agents-ws"
          detailOpen={!!agentId}
          list={<AgentList agents={all} selectedId={selectedId} />}
          detail={
            selectedId ? (
              <AgentEditor key={`${selectedId}|${query.from ?? ""}`} agentId={selectedId} from={query.from} />
            ) : null
          }
        />
      )}
    </QueryState>
  );

  return (
    <Page className="agents-page">
      <PageHeader
        eyebrow={tr("nav.group_work")}
        title={simple ? tr("nav.agents_simple") : tr("agents.agenti")}
        subtitle={simple ? tr("agents.subtitle_simple") : tr("agents.un_agente_unisce_un_profilo")}
        actions={
          <>
            {!simple && (
              <Link to="/models/profiles" className="btn ghost">
                {tr("agents.profili_di_inferenza")} <Icon name="forward" size={14} />
              </Link>
            )}
            <Link to="/agents/new" className="btn primary">
              <Icon name="plus" size={15} /> {simple ? tr("agents.nuovo_assistente") : tr("agents.nuovo_agente")}
            </Link>
          </>
        }
      />
      {content}
    </Page>
  );
}
