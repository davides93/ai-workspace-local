import { useEffect, useId, useRef, useState, type DragEvent, type FormEvent, type KeyboardEvent } from "react";
import { cx } from "../../../shared/lib/cx";
import { relTime } from "../../../shared/lib/format";
import { Icon, IconButton, Led, type LedTone } from "../../../shared/ui";
import type { Session, SessionFolder } from "../../../shared/api/types";
import { RUN_STATUS_LABEL } from "../model/labels";
import { MAX_TITLE, validateTitle } from "../model/sessions";
import { useRenameSession } from "../api";

import { t, t as tr } from "../../../shared/i18n";
const CHANNEL_NAME = { telegram: "Telegram", slack: "Slack", email: "Email" } as const;
export const SESSION_DRAG_MIME = "application/x-aiw-session-id";

const ledTone = (s: Session): LedTone => (s.last_status === "failed" ? "crit" : s.last_status === "running" ? "run" : s.last_status === "cancelled" ? "warn" : s.last_status ? "ok" : "off");

/** Inline rename: Enter saves, Esc (or leaving the field) cancels. */
function RenameForm({ session, onDone }: { session: Session; onDone: () => void }) {
  const rename = useRenameSession();
  const [value, setValue] = useState(session.title);
  const [error, setError] = useState<string | null>(null);
  const input = useRef<HTMLInputElement>(null);
  useEffect(() => {
    input.current?.focus();
    input.current?.select();
  }, []);

  const submit = (e?: FormEvent) => {
    e?.preventDefault();
    const v = validateTitle(value);
    if (!v.ok) return setError(v.error);
    if (v.title === session.title) return onDone();
    rename.mutate({ id: session.id, title: v.title }, { onSuccess: onDone });
  };
  const onKey = (e: KeyboardEvent) => {
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      onDone();
    }
  };
  return (
    <form className="ws-rename" onSubmit={submit} onKeyDown={onKey} onBlur={(e) => !e.currentTarget.contains(e.relatedTarget as Node | null) && !rename.isPending && onDone()}>
      <div className="ws-rename-row">
        <input
          ref={input}
          className="input"
          aria-label={t("chat.nuovo_titolo_della_sessione")}
          aria-invalid={error ? true : undefined}
          value={value}
          maxLength={MAX_TITLE}
          disabled={rename.isPending}
          onChange={(e) => {
            setValue(e.target.value);
            setError(null);
          }}
        />
        <IconButton type="submit" aria-label={t("chat.salva_il_titolo")} icon="check" size={16} disabled={rename.isPending} />
        <IconButton aria-label={t("chat.annulla_la_modifica")} icon="close" size={16} onClick={onDone} />
      </div>
      {error && <span className="field-error" role="alert">{error}</span>}
    </form>
  );
}

/** Accessible popover menu to assign a session to a flat folder or return it to ungrouped chats. */
function MoveToFolderMenu({
  session,
  folders,
  titleId,
  onMove,
}: {
  session: Session;
  folders: readonly SessionFolder[];
  titleId: string;
  onMove: (folderId: string | null) => void;
}) {
  const [open, setOpen] = useState(false);
  const wrapRef = useRef<HTMLDivElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const menuRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open) return;
    const first = menuRef.current?.querySelector<HTMLButtonElement>('[role="menuitemradio"]');
    first?.focus();
    const onPointerDown = (e: MouseEvent) => {
      if (!wrapRef.current?.contains(e.target as Node)) setOpen(false);
    };
    document.addEventListener("mousedown", onPointerDown);
    return () => document.removeEventListener("mousedown", onPointerDown);
  }, [open]);

  const close = () => {
    setOpen(false);
    triggerRef.current?.focus();
  };

  const onMenuKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      close();
      return;
    }
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      const items = Array.from(menuRef.current?.querySelectorAll<HTMLButtonElement>('[role="menuitemradio"]') ?? []);
      if (items.length === 0) return;
      const idx = items.indexOf(document.activeElement as HTMLButtonElement);
      const next = e.key === "ArrowDown" ? (idx + 1) % items.length : (idx - 1 + items.length) % items.length;
      items[next]?.focus();
    }
  };

  return (
    <div ref={wrapRef} className="ws-folder-menu-wrap">
      <IconButton
        ref={triggerRef}
        aria-label={t("chat.sposta_in_cartella")}
        aria-describedby={titleId}
        aria-haspopup="menu"
        aria-expanded={open}
        icon="folder"
        size={14}
        title={t("chat.sposta_in_cartella")}
        onClick={(e) => {
          e.stopPropagation();
          setOpen((v) => !v);
        }}
      />
      {open && (
        <div
          ref={menuRef}
          className="ws-folder-menu"
          role="menu"
          aria-label={t("chat.sposta_in_cartella")}
          onKeyDown={onMenuKeyDown}
        >
          {folders.map((f) => {
            const checked = session.folder_id === f.id;
            return (
              <button
                key={f.id}
                type="button"
                role="menuitemradio"
                aria-checked={checked}
                className={cx("ws-folder-menu-item", checked && "is-selected")}
                onClick={() => {
                  setOpen(false);
                  if (!checked) onMove(f.id);
                }}
              >
                <Icon name="folder" size={13} />
                <span className="ws-folder-menu-label">{f.name}</span>
                {checked && <Icon name="check" size={13} className="ws-folder-menu-check" />}
              </button>
            );
          })}
          {session.folder_id && (
            <button
              type="button"
              role="menuitemradio"
              aria-checked={false}
              className="ws-folder-menu-item ws-folder-menu-clear"
              onClick={() => {
                setOpen(false);
                onMove(null);
              }}
            >
              <Icon name="close" size={13} />
              <span className="ws-folder-menu-label">{t("chat.rimuovi_dalla_cartella")}</span>
            </button>
          )}
        </div>
      )}
    </div>
  );
}

/** One session of the list: open it, pin/archive/branch/move/rename/reflect/delete it. */
export function SessionItem({
  session, agentName, active, nested = false, renaming, reflecting, folders = [],
  onSelect, onPin, onArchive, onBranch, onMoveToFolder, onRename, onRenamed, onReflect, onDelete,
  onDragStartSession, onDragEndSession,
}: {
  session: Session;
  agentName: string;
  active: boolean;
  /** Rendered indented directly beneath its parent thread. */
  nested?: boolean;
  renaming: boolean;
  /** The agent is writing a lesson on this conversation. */
  reflecting: boolean;
  folders?: readonly SessionFolder[];
  onSelect: () => void;
  onPin?: () => void;
  onArchive?: () => void;
  onBranch?: () => void;
  onMoveToFolder?: (folderId: string | null) => void;
  onRename: () => void;
  onRenamed: () => void;
  onReflect: () => void;
  onDelete: () => void;
  onDragStartSession?: (session: Session) => void;
  onDragEndSession?: () => void;
}) {
  const titleId = useId();
  const status = session.last_status ? RUN_STATUS_LABEL[session.last_status] ?? session.last_status : tr("chat.nessun_run");
  const isPinned = !!session.pinned_at;
  const isArchived = !!session.archived_at;
  const canDrag = !renaming && !isArchived && !!onMoveToFolder;
  const showFolderMenu = !!onMoveToFolder && !isArchived && (folders.length > 0 || !!session.folder_id);

  const handleDragStart = (e: DragEvent<HTMLLIElement>) => {
    if (!canDrag) return;
    e.dataTransfer.setData(SESSION_DRAG_MIME, session.id);
    e.dataTransfer.setData("text/plain", session.id);
    e.dataTransfer.effectAllowed = "move";
    onDragStartSession?.(session);
  };

  return (
    <li
      className={cx("ws-session", active && "is-active", nested && "is-branch", isArchived && "is-archived")}
      draggable={canDrag}
      onDragStart={handleDragStart}
      onDragEnd={onDragEndSession}
    >
      {renaming ? (
        <RenameForm session={session} onDone={onRenamed} />
      ) : (
        <>
          <button type="button" className="ws-session-main" aria-current={active ? "true" : undefined} onClick={onSelect}>
            <span className="ws-session-title-row">
              {nested && <Icon name="subbranch" size={13} className="ws-session-branch-icon" />}
              {!nested && isPinned && <Icon name="pin" size={12} className="ws-session-pin-icon" />}
              <span className="ws-session-title" id={titleId}>{session.title}</span>
            </span>
            {!nested && (
              <span className="ws-session-meta">
                <Led tone={ledTone(session)} small />
                <span className="sr-only">{status}. </span>
                <span className="ws-session-agent">{agentName}</span>
                <span aria-hidden="true">·</span>
                <time dateTime={session.updated_at}>{relTime(session.updated_at)}</time>
                {session.channel === "shared" ? (
                  <span className="pill neutral" title={t("channels.contesto_condiviso_titolo")}>{t("channels.contesto_condiviso")}</span>
                ) : session.channel && <span className="pill neutral" title={t("chat.conversazione_che_arriva_da", { p: CHANNEL_NAME[session.channel] })}>{CHANNEL_NAME[session.channel]}</span>}
                {(session.worktree || session.parent_id) && (
                  <span title={session.worktree ? t("chat.worktree", { branch: session.worktree.branch }) : t("chat.crea_un_branch")} className="inline-flex">
                    <Icon name="branch" size={12} />
                    {session.worktree && <span className="sr-only">{t("chat.worktree_isolato_2")}</span>}
                  </span>
                )}
              </span>
            )}
          </button>
          <div className="ws-session-actions">
            {/* The title names the session; the buttons are described by it (their own names stay short). */}
            {showFolderMenu && (
              <MoveToFolderMenu
                session={session}
                folders={folders}
                titleId={titleId}
                onMove={onMoveToFolder}
              />
            )}
            {onPin && !isArchived && (
              <IconButton
                aria-label={isPinned ? t("chat.rimuovi_fissaggio") : t("chat.fissa_la_sessione")}
                aria-describedby={titleId}
                aria-pressed={isPinned}
                icon="pin"
                size={14}
                title={isPinned ? t("chat.rimuovi_fissaggio") : t("chat.fissa_la_sessione")}
                onClick={onPin}
              />
            )}
            {onBranch && !isArchived && (
              <IconButton
                aria-label={t("chat.crea_un_branch")}
                aria-describedby={titleId}
                icon="branch"
                size={14}
                title={t("chat.crea_un_branch")}
                onClick={onBranch}
              />
            )}
            {onArchive && (
              <IconButton
                aria-label={isArchived ? t("chat.ripristina_dall_archivio") : t("chat.archivia_la_sessione")}
                aria-describedby={titleId}
                icon="archive"
                size={14}
                title={isArchived ? t("chat.ripristina_dall_archivio") : t("chat.archivia_la_sessione")}
                onClick={onArchive}
              />
            )}
            <IconButton aria-label={t("chat.rinomina_la_sessione")} aria-describedby={titleId} icon="edit" size={14} onClick={onRename} />
            <IconButton
              aria-label={t("chat.rifletti_su_questa_conversazione")} aria-describedby={titleId} icon="sparkle" size={14} disabled={reflecting || session.last_status === "running"}
              title={reflecting ? t("chat.l_agente_sta_scrivendo_una") : t("chat.rifletti_su_questa_conversazione_l")} onClick={onReflect}
            />
            <IconButton aria-label={t("chat.elimina_la_sessione")} aria-describedby={titleId} icon="trash" size={14} onClick={onDelete} />
          </div>
        </>
      )}
    </li>
  );
}
