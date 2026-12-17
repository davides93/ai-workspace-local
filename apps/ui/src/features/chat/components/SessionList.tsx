import { useEffect, useMemo, useRef, useState, type DragEvent, type FormEvent, type KeyboardEvent } from "react";
import type { UseQueryResult } from "@tanstack/react-query";
import { openPalette } from "../../../app/palette/openPalette";
import { openMenu } from "../../../app/shell/openMenu";
import { UpdateDialog } from "../../../app/shell/UpdateDialog";
import { useUpdateStatus } from "../../settings/updateApi";
import { useSystem } from "../../../shared/query/system";
import { cx } from "../../../shared/lib/cx";
import { Button, EmptyState, Icon, IconButton, QueryState, Select } from "../../../shared/ui";
import type { AgentProfile, Session, SessionFolder, TeamDef } from "../../../shared/api/types";
import { useReflect } from "../../learning/api";
import { useOpenProposalCount } from "../../inbox/api";
import { InboxBadge } from "../../inbox/components/InboxBadge";
import { teamAgentId } from "../../teams/model/teams";
import {
  useCreateSessionFolder, useMoveSessionToFolder, useReorderSessionFolders,
  useSessionFolders, useUpdateSessionFolder,
} from "../api";
import { groupSessions, MAX_FOLDER_NAME, validateFolderName } from "../model/sessions";
import { DeleteFolderDialog } from "./DeleteFolderDialog";
import { DeleteSessionDialog } from "./DeleteSessionDialog";
import { SESSION_DRAG_MIME, SessionItem } from "./SessionItem";

import { t as tr, t } from "../../../shared/i18n";
export interface NewSessionInput {
  agent_id: string;
  isolation: "none" | "worktree";
  folder_id?: string;
}

const FOLDER_DRAG_MIME = "application/x-aiw-folder-id";

/** Inline form to create or rename a flat folder: Enter saves, Escape cancels. */
function FolderNameForm({
  initial = "",
  pending,
  submitLabel,
  onSubmit,
  onCancel,
}: {
  initial?: string;
  pending: boolean;
  submitLabel: string;
  onSubmit: (name: string) => void;
  onCancel: () => void;
}) {
  const [value, setValue] = useState(initial);
  const [error, setError] = useState<string | null>(null);
  const input = useRef<HTMLInputElement>(null);
  useEffect(() => {
    input.current?.focus();
    input.current?.select();
  }, []);

  const submit = (e?: FormEvent) => {
    e?.preventDefault();
    const v = validateFolderName(value);
    if (!v.ok) return setError(v.error);
    if (initial && v.name === initial) return onCancel();
    onSubmit(v.name);
  };
  const onKey = (e: KeyboardEvent) => {
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      onCancel();
    }
  };
  return (
    <form
      className="ws-folder-form"
      onSubmit={submit}
      onKeyDown={onKey}
      onBlur={(e) => !e.currentTarget.contains(e.relatedTarget as Node | null) && !pending && onCancel()}
    >
      <div className="ws-rename-row">
        <input
          ref={input}
          className="input"
          aria-label={t("chat.nome_della_cartella")}
          placeholder={t("chat.nome_della_cartella")}
          aria-invalid={error ? true : undefined}
          value={value}
          maxLength={MAX_FOLDER_NAME}
          disabled={pending}
          onChange={(e) => {
            setValue(e.target.value);
            setError(null);
          }}
        />
        <IconButton type="submit" aria-label={submitLabel} icon="check" size={16} disabled={pending} />
        <IconButton aria-label={t("chat.annulla_la_modifica")} icon="close" size={16} onClick={onCancel} />
      </div>
      {error && <span className="field-error" role="alert">{error}</span>}
    </form>
  );
}

/**
 * The sessions column: new session (agent, optional git worktree), new folder, search, and the sessions
 * grouped by Pinned, flat folders, day buckets, and Archived.
 * In the simple interface this is the unified left sidebar: brand header, «Nuova», search with Ctrl K,
 * grouped chats, and a compact footer with Menu and the update trigger.
 */
export function SessionList({
  sessions, agents, teams = [], defaultAgent, simple = false, activeId, creating,
  query, onQueryChange, showArchived, onToggleArchived,
  onCreate, onSelect, onPin, onArchive, onBranch, onDeleted, onClose,
}: {
  sessions: UseQueryResult<Session[]>;
  agents: AgentProfile[];
  /** Teams are chosen like agents; their session agent id is `team:<id>`. */
  teams?: TeamDef[];
  defaultAgent: string;
  /** The simple interface: unified left sidebar with brand, «Nuova», Ctrl K, and Menu footer. */
  simple?: boolean;
  activeId: string | null;
  creating: boolean;
  query: string;
  onQueryChange: (q: string) => void;
  showArchived: boolean;
  onToggleArchived: () => void;
  onCreate: (input: NewSessionInput) => void;
  onSelect: (id: string) => void;
  onPin: (session: Session) => void;
  onArchive: (session: Session) => void;
  onBranch: (session: Session) => void;
  onDeleted: (id: string) => void;
  /** Present when the list is shown off-canvas. */
  onClose?: () => void;
}) {
  const [agent, setAgent] = useState(defaultAgent);
  const [isolated, setIsolated] = useState(false);
  const [renamingId, setRenamingId] = useState<string | null>(null);
  const [deleting, setDeleting] = useState<Session | null>(null);
  const [updating, setUpdating] = useState(false);
  const [creatingFolder, setCreatingFolder] = useState(false);
  const [renamingFolderId, setRenamingFolderId] = useState<string | null>(null);
  const [deletingFolder, setDeletingFolder] = useState<SessionFolder | null>(null);
  const [draggingSession, setDraggingSession] = useState<Session | null>(null);
  const [draggingFolderId, setDraggingFolderId] = useState<string | null>(null);
  const [dropTarget, setDropTarget] = useState<string | null>(null);

  const reflect = useReflect();
  const foldersQuery = useSessionFolders();
  const createFolder = useCreateSessionFolder();
  const updateFolder = useUpdateSessionFolder();
  const reorderFolders = useReorderSessionFolders();
  const moveSession = useMoveSessionToFolder();
  const { data: system } = useSystem();
  const update = useUpdateStatus().data?.available;
  const openProposals = useOpenProposalCount();
  const menuLabel = openProposals > 0
    ? `${t("shell.menu")} · ${openProposals === 1 ? t("inbox.1_proposta_in_attesa") : t("inbox.proposte_in_attesa", { n: openProposals })}`
    : t("shell.menu");

  // The agents arrive after the first render: preselect the default once they are known.
  useEffect(() => {
    if (!agents.some((a) => a.id === agent) && !teams.some((t) => teamAgentId(t.id) === agent)) setAgent(defaultAgent);
  }, [agents, teams, agent, defaultAgent]);

  // Ctrl+Shift+N / Cmd+Shift+N creates a new flat folder directly in the sidebar.
  useEffect(() => {
    const onKeyDown = (e: globalThis.KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.shiftKey && !e.altKey && e.key.toLowerCase() === "n") {
        if (document.querySelector('[role="dialog"]')) return;
        e.preventDefault();
        setCreatingFolder(true);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);

  const nameOf = useMemo(
    () => (id: string) => agents.find((a) => a.id === id)?.name ?? teams.find((t) => teamAgentId(t.id) === id)?.name,
    [agents, teams],
  );
  const agentName = nameOf;
  const list = sessions.data;
  const folders = useMemo(() => foldersQuery.data ?? [], [foldersQuery.data]);
  const searching = query.trim().length > 0;
  // Server-side FTS already filters `list` when `query` is set; keep all server hits intact.
  const shown = useMemo(() => list ?? [], [list]);
  const groups = useMemo(() => groupSessions(shown, undefined, { folders, searching }), [shown, folders, searching]);

  const newSessionPayload = (folderId?: string): NewSessionInput => (
    simple
      ? { agent_id: defaultAgent, isolation: "none", ...(folderId ? { folder_id: folderId } : {}) }
      : { agent_id: agent, isolation: isolated ? "worktree" : "none", ...(folderId ? { folder_id: folderId } : {}) }
  );

  const moveFolderOrder = (fromId: string, toIndex: number) => {
    const ids = folders.map((f) => f.id);
    const fromIndex = ids.indexOf(fromId);
    if (fromIndex < 0 || toIndex < 0 || toIndex >= ids.length || fromIndex === toIndex) return;
    ids.splice(fromIndex, 1);
    ids.splice(toIndex, 0, fromId);
    reorderFolders.mutate(ids);
  };

  const handleFolderDragOver = (e: DragEvent, folderId: string) => {
    const types = e.dataTransfer.types;
    if (draggingSession || types.includes(SESSION_DRAG_MIME) || draggingFolderId || types.includes(FOLDER_DRAG_MIME)) {
      e.preventDefault();
      e.dataTransfer.dropEffect = "move";
      if (dropTarget !== folderId) setDropTarget(folderId);
    }
  };

  const handleFolderDrop = (e: DragEvent, targetFolder: SessionFolder) => {
    e.preventDefault();
    setDropTarget(null);
    const draggedFid = e.dataTransfer.getData(FOLDER_DRAG_MIME) || draggingFolderId;
    if (draggedFid && draggedFid !== targetFolder.id) {
      const targetIdx = folders.findIndex((f) => f.id === targetFolder.id);
      if (targetIdx >= 0) moveFolderOrder(draggedFid, targetIdx);
      setDraggingFolderId(null);
      return;
    }
    const sid = e.dataTransfer.getData(SESSION_DRAG_MIME) || draggingSession?.id;
    if (sid) {
      if (targetFolder.collapsed) {
        updateFolder.mutate({ id: targetFolder.id, collapsed: false });
      }
      moveSession.mutate({ id: sid, folderId: targetFolder.id });
    }
    setDraggingSession(null);
  };

  const handleUngroupDragOver = (e: DragEvent) => {
    const types = e.dataTransfer.types;
    if (draggingSession || types.includes(SESSION_DRAG_MIME)) {
      e.preventDefault();
      e.dataTransfer.dropEffect = "move";
      if (dropTarget !== "__ungrouped__") setDropTarget("__ungrouped__");
    }
  };

  const handleUngroupDrop = (e: DragEvent) => {
    e.preventDefault();
    setDropTarget(null);
    const sid = e.dataTransfer.getData(SESSION_DRAG_MIME) || draggingSession?.id;
    if (sid) moveSession.mutate({ id: sid, folderId: null });
    setDraggingSession(null);
  };

  return (
    <div className="ws-sessions-in">
      {simple ? (
        <div className="ws-sessions-brand">
          <div className="brand">
            <div className="brand-mark"><Icon name="bolt" size={18} /></div>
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
          {onClose && <IconButton aria-label={tr("chat.chiudi_l_elenco_delle_sessioni")} icon="close" onClick={onClose} />}
        </div>
      ) : (
        <div className="ws-sessions-head">
          <h2 className="grow">{tr("chat.sessioni")}</h2>
          {list && list.length > 0 && <span className="faint text-xs num" aria-label={tr("chat.sessioni_2", { length: list.length })}>{list.length}</span>}
          <button
            type="button"
            className={`ws-archived-toggle${showArchived ? " is-on" : ""}`}
            aria-pressed={showArchived}
            title={tr("chat.mostra_archiviate")}
            onClick={onToggleArchived}
          >
            {tr("chat.archiviate")}
          </button>
          {onClose && <IconButton aria-label={tr("chat.chiudi_l_elenco_delle_sessioni")} icon="close" onClick={onClose} />}
        </div>
      )}

      <div className="ws-new">
        <div className="ws-new-row">
          {!simple && <Select aria-label={tr("chat.agente_della_nuova_sessione")} value={agent} onChange={(e) => setAgent(e.target.value)} disabled={agents.length === 0}>
            {teams.length > 0 ? (
              <>
                <optgroup label={tr("chat.agenti")}>{agents.map((a) => <option key={a.id} value={a.id}>{a.name}</option>)}</optgroup>
                <optgroup label={tr("chat.team")}>{teams.map((t) => <option key={t.id} value={teamAgentId(t.id)}>{t.name}</option>)}</optgroup>
              </>
            ) : agents.map((a) => <option key={a.id} value={a.id}>{a.name}</option>)}
          </Select>}
          <Button
            variant="primary" icon="plus" className={simple ? "grow" : undefined}
            disabled={!(simple ? defaultAgent : agent) || creating}
            onClick={() => onCreate(newSessionPayload())}
          >
            {tr("chat.nuova")}</Button>
          <IconButton
            aria-label={tr("chat.nuova_cartella")}
            title={tr("chat.nuova_cartella_hint")}
            icon="folderPlus"
            size={16}
            className="ws-new-folder-btn"
            onClick={() => setCreatingFolder(true)}
          />
        </div>
        {!simple && (
          <label className="ws-check" title={tr("chat.l_agente_lavora_su_un")}>
            <input type="checkbox" checked={isolated} onChange={(e) => setIsolated(e.target.checked)} />
            <Icon name="branch" size={14} /> {" "}{t("chat.isola_in_un_worktree_git")}</label>
        )}
      </div>

      <div className="ws-search">
        <Icon name="search" size={15} />
        <input
          type="search"
          className="ws-search-input"
          aria-label={tr("chat.cerca_nelle_sessioni")}
          placeholder={tr("chat.cerca_chat_e_messaggi")}
          value={query}
          onChange={(e) => onQueryChange(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Escape" && query) {
              e.stopPropagation();
              onQueryChange("");
            }
          }}
        />
        {simple && (
          <button
            type="button"
            className="ws-search-kbd"
            onClick={() => { onClose?.(); openPalette(); }}
            title={t("shell.cerca_e_comandi_ctrl_k")}
            aria-label={t("shell.cerca_nome_accessibile")}
          >
            <kbd>Ctrl K</kbd>
          </button>
        )}
      </div>

      {creatingFolder && (
        <div className="ws-folder-create">
          <FolderNameForm
            pending={createFolder.isPending}
            submitLabel={tr("chat.crea_cartella")}
            onSubmit={(name) => createFolder.mutate(name, { onSuccess: () => setCreatingFolder(false) })}
            onCancel={() => setCreatingFolder(false)}
          />
        </div>
      )}

      <div className="ws-sessions-scroll">
        <QueryState
          query={sessions}
          isEmpty={(l) => l.length === 0 && folders.length === 0 && !query.trim()}
          empty={<EmptyState className="ws-sessions-empty" icon="chat" title={tr("chat.nessuna_sessione")} description={simple ? tr("chat.crea_la_prima_sessione_per") : tr("chat.scegli_un_agente_qui_sopra")} />}
        >
          {() =>
            groups.length === 0 ? (
              <EmptyState
                className="ws-sessions-empty"
                icon="search"
                title={tr("chat.nessun_risultato")}
                description={<>{t("chat.nessuna_sessione_contiene", { query })}</>}
                action={<Button size="sm" onClick={() => onQueryChange("")}>{tr("chat.azzera_la_ricerca")}</Button>}
              />
            ) : (
              <nav aria-label={tr("chat.elenco_delle_sessioni")}>
                {draggingSession?.folder_id && (
                  <div
                    className={cx("ws-ungroup-dropzone", dropTarget === "__ungrouped__" && "is-drop-target")}
                    onDragOver={handleUngroupDragOver}
                    onDragLeave={() => setDropTarget((t) => (t === "__ungrouped__" ? null : t))}
                    onDrop={handleUngroupDrop}
                  >
                    {tr("chat.rilascia_per_rimuovere_dalla_cartella")}
                  </div>
                )}
                {groups.map((g) => {
                  if (g.folder) {
                    const folder = g.folder;
                    const folderIndex = folders.findIndex((f) => f.id === folder.id);
                    const collapsed = searching ? false : folder.collapsed;
                    const isRenaming = renamingFolderId === folder.id;
                    return (
                      <section
                        key={g.id}
                        aria-labelledby={`ws-group-${g.id}`}
                        className={cx("ws-folder", dropTarget === folder.id && "is-drop-target")}
                        onDragOver={(e) => handleFolderDragOver(e, folder.id)}
                        onDragLeave={(e) => {
                          if (!e.currentTarget.contains(e.relatedTarget as Node | null)) {
                            setDropTarget((t) => (t === folder.id ? null : t));
                          }
                        }}
                        onDrop={(e) => handleFolderDrop(e, folder)}
                      >
                        {isRenaming ? (
                          <FolderNameForm
                            initial={folder.name}
                            pending={updateFolder.isPending}
                            submitLabel={tr("chat.salva_nome_cartella")}
                            onSubmit={(name) => updateFolder.mutate({ id: folder.id, name }, { onSuccess: () => setRenamingFolderId(null) })}
                            onCancel={() => setRenamingFolderId(null)}
                          />
                        ) : (
                          <div
                            className="ws-folder-head"
                            draggable={!searching && folders.length > 1}
                            onDragStart={(e) => {
                              e.dataTransfer.setData(FOLDER_DRAG_MIME, folder.id);
                              e.dataTransfer.effectAllowed = "move";
                              setDraggingFolderId(folder.id);
                            }}
                            onDragEnd={() => {
                              setDraggingFolderId(null);
                              setDropTarget(null);
                            }}
                          >
                            <button
                              type="button"
                              className="ws-folder-toggle"
                              aria-expanded={!collapsed}
                              aria-label={collapsed ? tr("chat.espandi_cartella", { name: folder.name }) : tr("chat.comprimi_cartella", { name: folder.name })}
                              onClick={() => updateFolder.mutate({ id: folder.id, collapsed: !folder.collapsed })}
                            >
                              <Icon name="down" size={12} className={cx("ws-folder-chev", collapsed && "is-collapsed")} />
                              <Icon name="folder" size={14} className="ws-folder-icon" />
                              <h3 id={`ws-group-${g.id}`} className="ws-folder-name">{folder.name}</h3>
                              <span className="ws-folder-count num">{g.entries.length}</span>
                            </button>
                            <div className="ws-folder-actions">
                              <IconButton
                                aria-label={tr("chat.nuova_chat_in_cartella", { name: folder.name })}
                                title={tr("chat.nuova_chat_in_cartella", { name: folder.name })}
                                icon="plus"
                                size={13}
                                disabled={!(simple ? defaultAgent : agent) || creating}
                                onClick={() => {
                                  if (folder.collapsed) updateFolder.mutate({ id: folder.id, collapsed: false });
                                  onCreate(newSessionPayload(folder.id));
                                }}
                              />
                              {folders.length > 1 && (
                                <>
                                  <IconButton
                                    aria-label={tr("chat.sposta_cartella_su")}
                                    title={tr("chat.sposta_cartella_su")}
                                    icon="up"
                                    size={13}
                                    disabled={folderIndex <= 0 || reorderFolders.isPending}
                                    onClick={() => moveFolderOrder(folder.id, folderIndex - 1)}
                                  />
                                  <IconButton
                                    aria-label={tr("chat.sposta_cartella_giu")}
                                    title={tr("chat.sposta_cartella_giu")}
                                    icon="down"
                                    size={13}
                                    disabled={folderIndex < 0 || folderIndex >= folders.length - 1 || reorderFolders.isPending}
                                    onClick={() => moveFolderOrder(folder.id, folderIndex + 1)}
                                  />
                                </>
                              )}
                              <IconButton
                                aria-label={tr("chat.rinomina_cartella")}
                                title={tr("chat.rinomina_cartella")}
                                icon="edit"
                                size={13}
                                onClick={() => setRenamingFolderId(folder.id)}
                              />
                              <IconButton
                                aria-label={tr("chat.elimina_cartella")}
                                title={tr("chat.elimina_cartella")}
                                icon="trash"
                                size={13}
                                onClick={() => setDeletingFolder(folder)}
                              />
                            </div>
                          </div>
                        )}
                        {!collapsed && (
                          g.entries.length === 0 ? (
                            <p className="ws-folder-empty">{tr("chat.cartella_vuota")}</p>
                          ) : (
                            <ul className="ws-sessionlist ws-folder-list">
                              {g.entries.map(({ session: s, nested }) => (
                                <SessionItem
                                  key={s.id}
                                  session={s}
                                  agentName={agentName(s.agent_id) ?? s.agent_id}
                                  active={s.id === activeId}
                                  nested={nested}
                                  renaming={renamingId === s.id}
                                  reflecting={reflect.isPending && reflect.variables === s.id}
                                  folders={folders}
                                  onSelect={() => onSelect(s.id)}
                                  onPin={() => onPin(s)}
                                  onArchive={() => onArchive(s)}
                                  onBranch={() => onBranch(s)}
                                  onMoveToFolder={(fid) => moveSession.mutate({ id: s.id, folderId: fid })}
                                  onRename={() => setRenamingId(s.id)}
                                  onRenamed={() => setRenamingId(null)}
                                  onReflect={() => reflect.mutate(s.id)}
                                  onDelete={() => setDeleting(s)}
                                  onDragStartSession={setDraggingSession}
                                  onDragEndSession={() => {
                                    setDraggingSession(null);
                                    setDropTarget(null);
                                  }}
                                />
                              ))}
                            </ul>
                          )
                        )}
                      </section>
                    );
                  }

                  const isDateBucket = g.id === "today" || g.id === "yesterday" || g.id === "week" || g.id === "older";
                  return (
                    <section
                      key={g.id}
                      aria-labelledby={`ws-group-${g.id}`}
                      className={cx(isDateBucket && dropTarget === "__ungrouped__" && "ws-ungroup-target")}
                      onDragOver={isDateBucket ? handleUngroupDragOver : undefined}
                      onDrop={isDateBucket ? handleUngroupDrop : undefined}
                    >
                      <h3 id={`ws-group-${g.id}`} className="ws-group">{g.label}</h3>
                      <ul className="ws-sessionlist">
                        {g.entries.map(({ session: s, nested }) => (
                          <SessionItem
                            key={s.id}
                            session={s}
                            agentName={agentName(s.agent_id) ?? s.agent_id}
                            active={s.id === activeId}
                            nested={nested}
                            renaming={renamingId === s.id}
                            reflecting={reflect.isPending && reflect.variables === s.id}
                            folders={folders}
                            onSelect={() => onSelect(s.id)}
                            onPin={() => onPin(s)}
                            onArchive={() => onArchive(s)}
                            onBranch={() => onBranch(s)}
                            onMoveToFolder={(fid) => moveSession.mutate({ id: s.id, folderId: fid })}
                            onRename={() => setRenamingId(s.id)}
                            onRenamed={() => setRenamingId(null)}
                            onReflect={() => reflect.mutate(s.id)}
                            onDelete={() => setDeleting(s)}
                            onDragStartSession={setDraggingSession}
                            onDragEndSession={() => {
                              setDraggingSession(null);
                              setDropTarget(null);
                            }}
                          />
                        ))}
                      </ul>
                    </section>
                  );
                })}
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
              onClick={() => { onClose?.(); openMenu(); }}
              title={menuLabel}
              aria-label={t("shell.menu")}
            >
              <Icon name="more" size={16} />
              <span>{t("shell.menu")}</span>
            </button>
            <InboxBadge />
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
      {deletingFolder && <DeleteFolderDialog folder={deletingFolder} onClose={() => setDeletingFolder(null)} />}
      {updating && <UpdateDialog onClose={() => setUpdating(false)} />}
    </div>
  );
}
