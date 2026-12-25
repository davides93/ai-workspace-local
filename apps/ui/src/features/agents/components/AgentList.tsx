import { useState } from "react";
import { Link, navigate } from "../../../app/router";
import type { AgentProfile } from "../../../shared/api/types";
import { t } from "../../../shared/i18n";
import { useLiveAnnouncement } from "../../../shared/lib/liveStatus";
import { approvalMode } from "../../../shared/lib/policyModes";
import { setSelectedAgent } from "../../../shared/lib/selectedAgent";
import { Icon, IconButton, Input, LiveStatus, Pill } from "../../../shared/ui";
import { useCreateSession } from "../../chat/api";
import { isBuiltinAgent, NEW_AGENT } from "../model/agents";

const SEARCH_FROM = 7;

/** Agents as a list of links with a compact chat launch action: the selected one lives in the URL (`#/agents/:agentId`). */
export function AgentList({ agents, selectedId }: { agents: AgentProfile[]; selectedId: string | undefined }) {
  const [query, setQuery] = useState("");
  const [filtered, setFiltered] = useState(false);
  const [launchingId, setLaunchingId] = useState<string | null>(null);
  const createSession = useCreateSession();
  const q = query.trim().toLowerCase();
  const shown = q ? agents.filter((a) => `${a.name} ${a.description} ${a.id}`.toLowerCase().includes(q)) : agents;
  const statusText = filtered
    ? shown.length === 0
      ? t("agents.nessun_agente_corrisponde")
      : t("ui.risultati_trovati", { n: shown.length })
    : null;
  const live = useLiveAnnouncement(statusText);

  const launchChat = (agentId: string) => {
    if (createSession.isPending) return;
    setLaunchingId(agentId);
    createSession.mutate(
      { agent_id: agentId, isolation: "none" },
      {
        onSuccess: (s) => {
          setSelectedAgent(agentId);
          navigate(`/chat/${encodeURIComponent(s.id)}`);
        },
        onSettled: () => setLaunchingId(null),
      },
    );
  };

  return (
    <div className="panel agent-list">
      {agents.length >= SEARCH_FROM && (
        <div className="agent-search">
          <Input
            type="search"
            aria-label={t("agents.cerca_un_agente")}
            placeholder={t("agents.cerca_un_agente_2")}
            value={query}
            onChange={(e) => {
              setFiltered(true);
              setQuery(e.target.value);
            }}
          />
        </div>
      )}
      <LiveStatus message={live.message} />
      <nav className="list" aria-label={t("agents.agenti")}>
        {selectedId === NEW_AGENT && (
          <div className="list-item agent-item" aria-current="true">
            <Icon name="plus" />
            <div className="grow">
              <b>{t("agents.nuovo_agente")}</b>
              <div className="faint text-xs">{t("agents.non_ancora_salvato")}</div>
            </div>
          </div>
        )}
        {shown.map((a) => {
          const mode = approvalMode(a.mode);
          return (
            <div key={a.id} className="agent-item-row" data-current={a.id === selectedId || undefined}>
              <Link
                to={`/agents/${encodeURIComponent(a.id)}`}
                className="list-item clickable agent-item grow"
                aria-current={a.id === selectedId}
              >
                <Icon name="agent" />
                <div className="grow">
                  <b>{a.name}</b>
                  {isBuiltinAgent(a.id) && (
                    <span className="builtin-mark" title={t("agents.agente_integrato_si_puo_modificare")}>
                      <Icon name="lock" size={12} />
                      <span className="sr-only">{t("agents.integrato")}</span>
                    </span>
                  )}
                  <div className="faint ellipsis text-xs">{a.description || t("agents.nessuna_descrizione")}</div>
                </div>
                <Pill tone={mode?.tone ?? "neutral"}>{mode?.label ?? a.mode}</Pill>
              </Link>
              <IconButton
                icon="chat"
                className="agent-item-chat"
                aria-label={t("agents.avvia_chat_con", { name: a.name })}
                title={t("agents.avvia_chat")}
                disabled={createSession.isPending && launchingId !== a.id}
                onClick={() => launchChat(a.id)}
              />
            </div>
          );
        })}
        {shown.length === 0 && <div className="list-item faint">{t("agents.nessun_agente_corrisponde")}</div>}
      </nav>
    </div>
  );
}
