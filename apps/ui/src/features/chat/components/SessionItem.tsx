import { type FormEvent, type KeyboardEvent, memo, useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import type { Session, SessionSearchHit } from "../../../shared/api/types";
import { t, t as tr } from "../../../shared/i18n";
import { cx } from "../../../shared/lib/cx";
import { relTime } from "../../../shared/lib/format";
import { HighlightedSnippet } from "../../../shared/lib/snippet";
import { FieldError, Icon, IconButton, Input, Led, type LedTone } from "../../../shared/ui";
import { useRenameSession } from "../api";
import { RUN_STATUS_LABEL } from "../model/labels";
import { MAX_TITLE, validateTitle } from "../model/sessions";
import { ExportChatMenu } from "./ExportChatMenu";

const CHANNEL_NAME = { telegram: "Telegram", slack: "Slack", email: "Email" } as const;

const ledTone = (s: Session): LedTone =>
  s.last_status === "failed"
    ? "crit"
    : s.last_status === "running"
      ? "run"
      : s.last_status === "cancelled"
        ? "warn"
        : s.last_status
          ? "ok"
          : "off";

/** Inline rename: Enter saves, Esc (or leaving the field) cancels. */
function RenameForm({ session, onDone }: { session: Session; onDone: (restoreFocus: boolean) => void }) {
  const rename = useRenameSession();
  const [value, setValue] = useState(session.title);
  const [error, setError] = useState<string | null>(null);
  const errorId = useId();
  const input = useRef<HTMLInputElement>(null);
  useEffect(() => {
    input.current?.focus();
    input.current?.select();
  }, []);

  const submit = (e?: FormEvent) => {
    e?.preventDefault();
    const v = validateTitle(value);
    if (!v.ok) return setError(v.error);
    if (v.title === session.title) return onDone(true);
    rename.mutate({ id: session.id, title: v.title }, { onSuccess: () => onDone(true) });
  };
  const onKey = (e: KeyboardEvent) => {
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      if (!rename.isPending) onDone(true);
    }
  };
  return (
    <form
      className="ws-rename"
      onSubmit={submit}
      onKeyDown={onKey}
      onBlur={(e) => !e.currentTarget.contains(e.relatedTarget as Node | null) && !rename.isPending && onDone(false)}
    >
      <div className="ws-rename-row">
        <Input
          ref={input}
          aria-label={t("chat.nuovo_titolo_della_sessione")}
          aria-invalid={error ? true : undefined}
          aria-describedby={error ? errorId : undefined}
          value={value}
          maxLength={MAX_TITLE}
          disabled={rename.isPending}
          onChange={(e) => {
            setValue(e.target.value);
            setError(null);
          }}
        />
        <IconButton
          type="submit"
          aria-label={t("chat.salva_il_titolo")}
          icon="check"
          size={16}
          disabled={rename.isPending}
        />
        <IconButton
          aria-label={t("chat.annulla_la_modifica")}
          icon="close"
          size={16}
          onClick={() => !rename.isPending && onDone(true)}
        />
      </div>
      {error && <FieldError id={errorId} message={error} />}
    </form>
  );
}

/** One session of the list: open it, pin/archive/branch/rename/reflect/delete it. */
export const SessionItem = memo(function SessionItem({
  session,
  agentName,
  active,
  nested = false,
  searchHit,
  renaming,
  reflecting,
  onSelect,
  onPin,
  onArchive,
  onBranch,
  onRename,
  onRenamed,
  onReflect,
  onDelete,
}: {
  session: Session;
  agentName: string;
  active: boolean;
  /** Rendered indented directly beneath its parent thread. */
  nested?: boolean;
  /** Best matching message excerpt when sidebar search is active. */
  searchHit?: SessionSearchHit;
  renaming: boolean;
  /** The agent is writing a lesson on this conversation. */
  reflecting: boolean;
  /** Opens the session, at the message found by the search when there is one. */
  onSelect: (id: string, messageId?: string) => void;
  onPin?: (session: Session) => void;
  onArchive?: (session: Session) => void;
  onBranch?: (session: Session) => void;
  onRename: (id: string) => void;
  onRenamed: () => void;
  onReflect: (id: string) => void;
  onDelete: (session: Session) => void;
}) {
  const titleId = useId();
  const renameButtonRef = useRef<HTMLButtonElement>(null);
  const mainButtonRef = useRef<HTMLButtonElement>(null);
  const restoreFocusRef = useRef(false);
  const status = session.last_status
    ? (RUN_STATUS_LABEL[session.last_status] ?? session.last_status)
    : tr("chat.nessun_run");
  const isPinned = !!session.pinned_at;
  const isArchived = !!session.archived_at;

  useLayoutEffect(() => {
    if (!renaming && restoreFocusRef.current) {
      restoreFocusRef.current = false;
      (renameButtonRef.current ?? mainButtonRef.current)?.focus();
    }
  }, [renaming]);

  const handleRenameDone = (restoreFocus: boolean) => {
    restoreFocusRef.current = restoreFocus;
    onRenamed();
  };

  return (
    <li className={cx("ws-session", active && "is-active", nested && "is-branch", isArchived && "is-archived")}>
      {renaming ? (
        <RenameForm session={session} onDone={handleRenameDone} />
      ) : (
        <>
          <button
            ref={mainButtonRef}
            type="button"
            className="ws-session-main"
            aria-current={active ? "true" : undefined}
            onClick={() => onSelect(session.id, searchHit?.message_id || undefined)}
          >
            <span className="ws-session-title-row">
              {nested && <Icon name="subbranch" size={13} className="ws-session-branch-icon" />}
              {!nested && isPinned && <Icon name="pin" size={12} className="ws-session-pin-icon" />}
              <span className="ws-session-title" id={titleId}>
                {session.title}
              </span>
              {searchHit && searchHit.match_count > 1 && (
                <span className="ws-session-match-count">
                  {t("chat.corrispondenze_ricerca", { n: searchHit.match_count })}
                </span>
              )}
            </span>
            {searchHit?.snippet && (
              <span className="ws-session-snippet">
                <HighlightedSnippet text={searchHit.snippet} />
              </span>
            )}
            {!nested && (
              <span className="ws-session-meta">
                <Led tone={ledTone(session)} small label={status} />
                <span className="ws-session-agent">{agentName}</span>
                <span aria-hidden="true">·</span>
                <time dateTime={session.updated_at}>{relTime(session.updated_at)}</time>
                {session.channel === "shared" ? (
                  <span className="pill neutral" title={t("channels.contesto_condiviso_titolo")}>
                    {t("channels.contesto_condiviso")}
                  </span>
                ) : (
                  session.channel && (
                    <span
                      className="pill neutral"
                      title={t("chat.conversazione_che_arriva_da", { p: CHANNEL_NAME[session.channel] })}
                    >
                      {CHANNEL_NAME[session.channel]}
                    </span>
                  )
                )}
                {(session.worktree || session.parent_id) && (
                  <span
                    title={
                      session.worktree
                        ? t("chat.worktree", { branch: session.worktree.branch })
                        : t("chat.crea_un_branch")
                    }
                    className="inline-flex"
                  >
                    <Icon name="branch" size={12} />
                    {session.worktree && <span className="sr-only">{t("chat.worktree_isolato_2")}</span>}
                  </span>
                )}
              </span>
            )}
          </button>
          <div className="ws-session-actions">
            {/* The title names the session; the buttons are described by it (their own names stay short). */}
            {onPin && !isArchived && (
              <IconButton
                aria-label={isPinned ? t("chat.rimuovi_fissaggio") : t("chat.fissa_la_sessione")}
                aria-describedby={titleId}
                aria-pressed={isPinned}
                icon="pin"
                size={14}
                title={isPinned ? t("chat.rimuovi_fissaggio") : t("chat.fissa_la_sessione")}
                onClick={() => onPin(session)}
              />
            )}
            {onBranch && !isArchived && (
              <IconButton
                aria-label={t("chat.crea_un_branch")}
                aria-describedby={titleId}
                icon="branch"
                size={14}
                title={t("chat.crea_un_branch")}
                onClick={() => onBranch(session)}
              />
            )}
            {onArchive && (
              <IconButton
                aria-label={isArchived ? t("chat.ripristina_dall_archivio") : t("chat.archivia_la_sessione")}
                aria-describedby={titleId}
                icon="archive"
                size={14}
                title={isArchived ? t("chat.ripristina_dall_archivio") : t("chat.archivia_la_sessione")}
                onClick={() => onArchive(session)}
              />
            )}
            <IconButton
              ref={renameButtonRef}
              aria-label={t("chat.rinomina_la_sessione")}
              aria-describedby={titleId}
              icon="edit"
              size={14}
              onClick={() => onRename(session.id)}
            />
            {!session.ephemeral && (
              <>
                <ExportChatMenu session={session} variant="icon" describedBy={titleId} />
                <IconButton
                  aria-label={t("chat.rifletti_su_questa_conversazione")}
                  aria-describedby={titleId}
                  icon="sparkle"
                  size={14}
                  disabled={reflecting || session.last_status === "running"}
                  title={
                    reflecting ? t("chat.l_agente_sta_scrivendo_una") : t("chat.rifletti_su_questa_conversazione_l")
                  }
                  onClick={() => onReflect(session.id)}
                />
              </>
            )}
            <IconButton
              aria-label={t("chat.elimina_la_sessione")}
              aria-describedby={titleId}
              icon="trash"
              size={14}
              onClick={() => onDelete(session)}
            />
          </div>
        </>
      )}
    </li>
  );
});
