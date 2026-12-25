import type { UseQueryResult } from "@tanstack/react-query";
import { type DragEvent, memo, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { openPalette } from "../../../app/palette/openPalette";
import { openMenu } from "../../../app/shell/openMenu";
import { UpdateDialog } from "../../../app/shell/UpdateDialog";
import type { AgentProfile, Session, SessionSearchHit, TeamDef } from "../../../shared/api/types";
import { t, t as tr } from "../../../shared/i18n";
import { errorMessage } from "../../../shared/lib/errors";
import { useLiveAnnouncement } from "../../../shared/lib/liveStatus";
import { toast } from "../../../shared/lib/toast";
import { useSystem } from "../../../shared/query/system";
import {
  AccessibleText,
  Button,
  EmptyState,
  Icon,
  IconButton,
  LiveStatus,
  QueryState,
  Select,
} from "../../../shared/ui";
import { useOpenProposalCount } from "../../inbox/api";
import { InboxBadge } from "../../inbox/components/InboxBadge";
import { useReflect } from "../../learning/api";
import { useUpdateStatus } from "../../settings/updateApi";
import { teamAgentId } from "../../teams/model/teams";
import { useImportSessions } from "../api";
import { groupSessions } from "../model/sessions";
import { DeleteSessionDialog } from "./DeleteSessionDialog";
import { SessionItem } from "./SessionItem";
export interface NewSessionInput {
  agent_id: string;
  isolation: "none" | "worktree";
}

/**
 * The sessions column: new session (agent, optional git worktree), search, and the sessions grouped
 * by day with rename and delete. The search box filters by title and agent name.
 * In the simple interface this is the unified left sidebar: brand header, «Nuova», search with Ctrl K,
 * grouped chats, and a compact footer with Menu and the update trigger.
 */
export const SessionList = memo(function SessionList({
  sessions,
  agents,
  teams = [],
  defaultAgent,
  selectedAgent,
  onSelectAgent,
  simple = false,
  activeId,
  creating,
  query,
  onQueryChange,
  searchHits,
  showArchived,
  onToggleArchived,
  onCreate,
  onCreateTemporary,
  temporaryActive = false,
  onSelect,
  onPin,
  onArchive,
  onBranch,
  onDeleted,
  onClose,
}: {
  sessions: UseQueryResult<Session[]>;
  agents: AgentProfile[];
  /** Teams are chosen like agents; their session agent id is `team:<id>`. */
  teams?: TeamDef[];
  defaultAgent: string;
  /** Controlled selected agent/assistant ID shared with empty state and command palette. */
  selectedAgent?: string;
  onSelectAgent?: (agentId: string) => void;
  /** The simple interface: unified left sidebar with brand, assistant selector, «Nuova», Ctrl K, and Menu footer. */
  simple?: boolean;
  activeId: string | null;
  creating: boolean;
  query: string;
  onQueryChange: (q: string) => void;
  /** Best matching FTS5 message snippet per session while search is active. */
  searchHits?: ReadonlyMap<string, SessionSearchHit>;
  showArchived: boolean;
  onToggleArchived: () => void;
  onCreate: (input: NewSessionInput) => void;
  onCreateTemporary?: (agentId: string) => void;
  temporaryActive?: boolean;
  onSelect: (id: string, messageId?: string) => void;
  onPin: (session: Session) => void;
  onArchive: (session: Session) => void;
  onBranch: (session: Session) => void;
  onDeleted: (id: string) => void;
  /** Present when the list is shown off-canvas. */
  onClose?: () => void;
}) {
  const [localAgent, setLocalAgent] = useState(defaultAgent);
  const agent = selectedAgent ?? localAgent;
  const setAgent = (next: string) => {
    setLocalAgent(next);
    onSelectAgent?.(next);
  };
  const [isolated, setIsolated] = useState(false);
  const [renamingId, setRenamingId] = useState<string | null>(null);
  const [deleting, setDeleting] = useState<Session | null>(null);
  const [updating, setUpdating] = useState(false);
  const [dragActive, setDragActive] = useState(false);
  const dragDepth = useRef(0);
  const reflect = useReflect();
  const importSessions = useImportSessions();
  const { data: system } = useSystem();
  const update = useUpdateStatus().data?.available;
  const openProposals = useOpenProposalCount();
  const proposalCountLabel =
    openProposals > 0
      ? openProposals === 1
        ? t("inbox.1_proposta_in_attesa")
        : t("inbox.proposte_in_attesa", { n: openProposals })
      : null;
  const menuLabel = proposalCountLabel ? `${t("shell.menu")} · ${proposalCountLabel}` : t("shell.menu");

  // The agents arrive after the first render: preselect the default once they are known.
  useEffect(() => {
    if (selectedAgent !== undefined) return;
    if (!agents.some((a) => a.id === localAgent) && (simple || !teams.some((t) => teamAgentId(t.id) === localAgent))) {
      setLocalAgent(defaultAgent);
    }
  }, [agents, teams, localAgent, defaultAgent, selectedAgent, simple]);

  const agentNameMap = useMemo(() => {
    const map = new Map<string, string>();
    for (const t of teams) map.set(teamAgentId(t.id), t.name);
    for (const a of agents) map.set(a.id, a.name);
    return map;
  }, [agents, teams]);
  const reflectMutateRef = useRef(reflect.mutate);
  reflectMutateRef.current = reflect.mutate;
  const handleRename = useCallback((id: string) => setRenamingId(id), []);
  const handleRenamed = useCallback(() => setRenamingId(null), []);
  const handleReflect = useCallback((id: string) => reflectMutateRef.current(id), []);
  const handleDelete = useCallback((s: Session) => setDeleting(s), []);
  const list = sessions.data;
  // Server-side FTS already filters `list` when `query` is set; keep all server hits intact.
  const shown = useMemo(() => list ?? [], [list]);
  const groups = useMemo(() => groupSessions(shown), [shown]);
  const initialQueryRef = useRef(query);
  const [filtered, setFiltered] = useState(false);
  const hasFiltered = filtered || query !== initialQueryRef.current;
  const filterStatus = hasFiltered
    ? shown.length === 0
      ? tr("chat.nessun_risultato")
      : t("ui.risultati_trovati", { n: shown.length })
    : null;
  const live = useLiveAnnouncement(filterStatus, {
    enabled: !sessions.isPending && !sessions.isFetching && sessions.data !== undefined,
  });

  const onDragEnter = (e: DragEvent<HTMLDivElement>) => {
    if (!e.dataTransfer?.types?.includes("Files")) return;
    e.preventDefault();
    dragDepth.current += 1;
    setDragActive(true);
  };
  const onDragOver = (e: DragEvent<HTMLDivElement>) => {
    if (!e.dataTransfer?.types?.includes("Files")) return;
    e.preventDefault();
    e.dataTransfer.dropEffect = "copy";
  };
  const onDragLeave = (e: DragEvent<HTMLDivElement>) => {
    if (!e.dataTransfer?.types?.includes("Files")) return;
    e.preventDefault();
    dragDepth.current = Math.max(0, dragDepth.current - 1);
    if (dragDepth.current === 0) setDragActive(false);
  };
  const onDrop = (e: DragEvent<HTMLDivElement>) => {
    e.preventDefault();
    dragDepth.current = 0;
    setDragActive(false);
    const file = e.dataTransfer?.files?.[0];
    if (!file) return;
    if (!file.name.toLowerCase().endsWith(".json") && file.type && !file.type.includes("json")) {
      toast(t("chat.importazione_solo_json"), "crit");
      return;
    }
    void file
      .text()
      .then((content) => {
        importSessions.mutate(
          { content, agent_id: agent || undefined },
          {
            onSuccess: (rep) => {
              if (rep.imported > 0 && rep.failed === 0) {
                toast(t("chat.importazione_completata", { n: rep.imported, format: rep.format }));
              } else if (rep.imported > 0) {
                toast(
                  t("chat.importazione_con_errori", { imported: rep.imported, failed: rep.failed, format: rep.format }),
                );
              } else {
                toast(t("chat.importazione_nessuna_chat", { failed: rep.failed }), "crit");
              }
            },
            onError: (err) => toast(errorMessage(err), "crit"),
          },
        );
      })
      .catch((err) => toast(errorMessage(err), "crit"));
  };

  return (
    <div
      className={`ws-sessions-in${dragActive ? " is-drag-over" : ""}`}
      onDragEnter={onDragEnter}
      onDragOver={onDragOver}
      onDragLeave={onDragLeave}
      onDrop={onDrop}
    >
      {dragActive && (
        <div className="ws-sessions-drop" role="status" aria-live="polite">
          <Icon name="download" size={20} />
          <span>{t("chat.rilascia_json_per_importare")}</span>
        </div>
      )}
      {simple ? (
        <div className="ws-sessions-brand">
          <h2 className="sr-only">{tr("chat.sessioni")}</h2>
          <div className="brand">
            <div className="brand-mark">
              <Icon name="bolt" size={18} />
            </div>
            <div className="brand-text">
              <div className="brand-name">{t("shell.ai_workspace")}</div>
              <div className="brand-sub">{t("shell.locale", { p: system?.version ?? "…" })}</div>
            </div>
          </div>
          <button
            type="button"
            className={`ws-archived-toggle${showArchived ? " is-on" : ""}`}
            aria-pressed={showArchived}
            title={tr("chat.mostra_archiviate")}
            onClick={onToggleArchived}
          >
            {tr("chat.archiviate")}
          </button>
          {onClose && (
            <IconButton aria-label={tr("chat.chiudi_l_elenco_delle_sessioni")} icon="close" onClick={onClose} />
          )}
        </div>
      ) : (
        <div className="ws-sessions-head">
          <h2 className="grow">{tr("chat.sessioni")}</h2>
          {list && list.length > 0 && (
            <AccessibleText className="faint text-xs num" label={tr("chat.sessioni_2", { length: list.length })}>
              {list.length}
            </AccessibleText>
          )}
          <button
            type="button"
            className={`ws-archived-toggle${showArchived ? " is-on" : ""}`}
            aria-pressed={showArchived}
            title={tr("chat.mostra_archiviate")}
            onClick={onToggleArchived}
          >
            {tr("chat.archiviate")}
          </button>
          {onClose && (
            <IconButton aria-label={tr("chat.chiudi_l_elenco_delle_sessioni")} icon="close" onClick={onClose} />
          )}
        </div>
      )}

      <div className="ws-new">
        {simple && (
          <div className="ws-new-agent">
            <Icon name="agent" size={14} className="ws-new-agent-icon" />
            <Select
              aria-label={tr("chat.assistente_della_nuova_sessione")}
              value={agent}
              onChange={(e) => setAgent(e.target.value)}
              disabled={agents.length === 0}
            >
              {agents.map((a) => (
                <option key={a.id} value={a.id}>
                  {a.name}
                </option>
              ))}
            </Select>
          </div>
        )}
        <div className="ws-new-row">
          {!simple && (
            <Select
              aria-label={tr("chat.agente_della_nuova_sessione")}
              value={agent}
              onChange={(e) => setAgent(e.target.value)}
              disabled={agents.length === 0}
            >
              {teams.length > 0 ? (
                <>
                  <optgroup label={tr("chat.agenti")}>
                    {agents.map((a) => (
                      <option key={a.id} value={a.id}>
                        {a.name}
                      </option>
                    ))}
                  </optgroup>
                  <optgroup label={tr("chat.team")}>
                    {teams.map((t) => (
                      <option key={t.id} value={teamAgentId(t.id)}>
                        {t.name}
                      </option>
                    ))}
                  </optgroup>
                </>
              ) : (
                agents.map((a) => (
                  <option key={a.id} value={a.id}>
                    {a.name}
                  </option>
                ))
              )}
            </Select>
          )}
          <Button
            variant="primary"
            icon="plus"
            pending={creating}
            disabled={!agent}
            onClick={() => onCreate({ agent_id: agent, isolation: !simple && isolated ? "worktree" : "none" })}
          >
            {tr("chat.nuova")}
          </Button>
          {onCreateTemporary && (
            <Button
              variant="ghost"
              icon="clock"
              className={temporaryActive ? "ws-temp-trigger is-on" : "ws-temp-trigger"}
              aria-pressed={temporaryActive}
              title={tr("chat.nuova_chat_temporanea_hint")}
              disabled={!agent || creating}
              onClick={() => onCreateTemporary(agent)}
            >
              {tr("chat.temporanea")}
            </Button>
          )}
        </div>
        {!simple && (
          <label className="ws-check" title={tr("chat.l_agente_lavora_su_un")}>
            <input type="checkbox" checked={isolated} onChange={(e) => setIsolated(e.target.checked)} />
            <Icon name="branch" size={14} /> {t("chat.isola_in_un_worktree_git")}
          </label>
        )}
      </div>

      <div className="ws-search">
        <Icon name="search" size={15} />
        <input
          type="search"
          className="ws-search-input"
          aria-label={tr("chat.cerca_nelle_sessioni")}
          placeholder={simple ? tr("chat.cerca_chat") : tr("chat.cerca_chat_e_messaggi")}
          value={query}
          onChange={(e) => {
            setFiltered(true);
            onQueryChange(e.target.value);
          }}
          onKeyDown={(e) => {
            if (e.key === "Escape" && query) {
              e.stopPropagation();
              setFiltered(true);
              onQueryChange("");
            }
          }}
        />
        {simple && (
          <button
            type="button"
            className="ws-search-kbd"
            onClick={() => {
              onClose?.();
              openPalette();
            }}
            title={t("shell.cerca_e_comandi_ctrl_k")}
            aria-label={t("shell.cerca_nome_accessibile")}
          >
            <kbd>Ctrl K</kbd>
          </button>
        )}
      </div>
      <LiveStatus message={live.message} />

      <div className="ws-sessions-scroll">
        <QueryState
          query={sessions}
          isEmpty={(l) => l.length === 0 && !query.trim()}
          empty={
            <EmptyState
              className="ws-sessions-empty"
              icon="chat"
              title={tr("chat.nessuna_sessione")}
              description={simple ? tr("chat.crea_la_prima_sessione_per") : tr("chat.scegli_un_agente_qui_sopra")}
            />
          }
        >
          {() =>
            groups.length === 0 ? (
              <EmptyState
                className="ws-sessions-empty"
                icon="search"
                title={tr("chat.nessun_risultato")}
                description={<>{t("chat.nessuna_sessione_contiene", { query })}</>}
                action={
                  <Button size="sm" onClick={() => onQueryChange("")}>
                    {tr("chat.azzera_la_ricerca")}
                  </Button>
                }
              />
            ) : (
              <nav aria-label={tr("chat.elenco_delle_sessioni")}>
                {groups.map((g) => (
                  <section key={g.id} aria-labelledby={`ws-group-${g.id}`}>
                    <h3 id={`ws-group-${g.id}`} className="ws-group">
                      {g.label}
                    </h3>
                    <ul className="ws-sessionlist">
                      {g.entries.map(({ session: s, nested }) => (
                        <SessionItem
                          key={s.id}
                          session={s}
                          agentName={agentNameMap.get(s.agent_id) ?? s.agent_id}
                          active={s.id === activeId}
                          nested={nested}
                          searchHit={query.trim() ? searchHits?.get(s.id) : undefined}
                          renaming={renamingId === s.id}
                          reflecting={reflect.isPending && reflect.variables === s.id}
                          onSelect={onSelect}
                          onPin={onPin}
                          onArchive={onArchive}
                          onBranch={onBranch}
                          onRename={handleRename}
                          onRenamed={handleRenamed}
                          onReflect={handleReflect}
                          onDelete={handleDelete}
                        />
                      ))}
                    </ul>
                  </section>
                ))}
              </nav>
            )
          }
        </QueryState>
      </div>
      {simple && (
        <div className="ws-sessions-foot">
          <div className="ws-foot-menu-wrap">
            <button
              type="button"
              className="ws-foot-btn"
              aria-haspopup="dialog"
              onClick={() => {
                onClose?.();
                openMenu();
              }}
              title={menuLabel}
            >
              <Icon name="more" size={16} />
              <span>{t("shell.menu")}</span>
              {proposalCountLabel && (
                <>
                  {" "}
                  <span className="sr-only">{proposalCountLabel}</span>
                </>
              )}
            </button>
            <InboxBadge decorative />
          </div>
          {update && (
            <button
              type="button"
              className="ws-foot-update"
              aria-haspopup="dialog"
              onClick={() => setUpdating(true)}
              title={t("shell.disponibile_la_versione", { version: update.version })}
            >
              <Icon name="download" size={15} />
              <span>{t("shell.aggiornamento", { version: update.version })}</span>{" "}
              <span className="sr-only">{`— ${t("shell.disponibile")}`}</span>
            </button>
          )}
        </div>
      )}
      {deleting && <DeleteSessionDialog session={deleting} onClose={() => setDeleting(null)} onDeleted={onDeleted} />}
      {updating && <UpdateDialog onClose={() => setUpdating(false)} />}
    </div>
  );
});
