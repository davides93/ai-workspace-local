import { memo, type ReactNode, useCallback, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { ApprovalRequest, Feedback, TurnVersionsResponse } from "../../../shared/api/types";
import { t, useLocale } from "../../../shared/i18n";
import { cx } from "../../../shared/lib/cx";
import { useStoredUiMode } from "../../../shared/lib/uiMode";
import { Button, Icon, IconButton, Led, Markdown } from "../../../shared/ui";
import { ApprovalCard } from "../../approvals/components/ApprovalCard";
import { CloudEscalationCard } from "../../approvals/components/CloudEscalationCard";
import { QuestionCard } from "../../ask/QuestionCard";
import { SecretPrompt } from "../../ask/SecretPrompt";
import { type A2uiAction, A2uiSurface } from "../a2ui";
import { type Item, type KbCitation, privacyNoticeText, reasoningLabel } from "../model/items";
import { attachmentsNotice, describeRunError, errorDetail } from "../model/runNotice";
import { MessageAttachments } from "./Attachments";
import { MessageActions } from "./MessageActions";
import { RunNote } from "./RunNote";
import { SubagentCard } from "./SubagentCard";
import { ToolCard } from "./ToolCard";

interface Props {
  it: Item;
  /** The open session: where the attachments of a message are read from. */
  sessionId?: string;
  onRespond: (r: ApprovalRequest, d: "allow" | "deny", remember?: boolean) => void;
  onAction: (a: A2uiAction) => void;
  /** A run is going on: surfaces are read-only until it ends. */
  busy: boolean;
  /** Id of the confirmation whose answer is on its way. */
  respondingId?: string | null;
  /** Thumbs up/down: whether this row is a final answer, its rating and the actions on it. */
  rateable?: boolean;
  rating?: Feedback;
  ratePending?: boolean;
  onRate?: (messageId: string, rating: 1 | -1, note?: string) => void;
  onClear?: (messageId: string) => void;
  onBranch?: (messageId: string) => void;
  /** Opens the passage preview drawer for a clicked KB citation pill or source row. */
  onSelectCitation?: (citation: KbCitation) => void;
  onEdit?: (messageId: string, content: string) => Promise<boolean> | void;
  onRegenerate?: (messageId: string) => void;
  versions?: TurnVersionsResponse;
  onSwitchVersion?: (messageId: string, versionId: string) => Promise<boolean>;
  /** Far from the end when the conversation opened: its text is not laid out until it comes near the screen (chat.css). */
  cold?: boolean;
  /** Temporary highlight applied when deep-linking to this message from search. */
  highlighted?: boolean;
}

const noop = () => {};

const contextText = (ctx: Record<string, unknown>) =>
  Object.entries(ctx)
    .map(([k, v]) => `${k}=${typeof v === "string" ? v : JSON.stringify(v)}`)
    .join("  ");

/**
 * One row of the conversation. Memoized: the reducer keeps the identity of rows that did not
 * change, so while one message streams every other row is skipped.
 */
export const ItemView = memo(function ItemView({
  it,
  sessionId,
  onRespond,
  onAction,
  busy,
  respondingId,
  rateable,
  rating,
  ratePending,
  onRate,
  onClear,
  onBranch,
  onSelectCitation,
  onEdit,
  onRegenerate,
  versions,
  onSwitchVersion,
  cold,
  highlighted,
}: Props) {
  switch (it.kind) {
    case "surface":
      return (
        <div className="ws-msg ws-assistant">
          <A2uiSurface surface={it.surface} onAction={onAction} disabled={busy} />
        </div>
      );
    case "action":
      return (
        <div className="ws-msg ws-user">
          <div className="ws-action" title={t("chat.azione_inviata_dall_interfaccia")}>
            <Icon name="play" size={13} /> <b>{it.name}</b>
            {Object.keys(it.context).length > 0 && <span className="mono">{contextText(it.context)}</span>}
          </div>
        </div>
      );
    case "user":
      return (
        <UserMessageRow
          it={it}
          sessionId={sessionId}
          busy={busy}
          highlighted={highlighted}
          onBranch={onBranch}
          onEdit={onEdit}
        />
      );
    case "text": {
      return (
        <AssistantTextRow
          it={it}
          cold={cold}
          highlighted={highlighted}
          busy={busy}
          rateable={rateable}
          rating={rating}
          ratePending={ratePending}
          onRate={onRate}
          onClear={onClear}
          onBranch={onBranch}
          onSelectCitation={onSelectCitation}
          onRegenerate={onRegenerate}
          versions={versions}
          onSwitchVersion={onSwitchVersion}
        />
      );
    }
    case "reasoning":
      return (
        <div className="ws-msg ws-assistant">
          <details className="ws-reasoning" open={it.streaming || undefined}>
            <summary>
              {it.streaming && <Led tone="run" small decorative />}
              {reasoningLabel(it)}
            </summary>
            <div className="ws-reasoning-text">{it.text}</div>
          </details>
        </div>
      );
    case "tool":
      // The surface itself is shown; keep the card only when the call did not produce one.
      if (it.name === "render_ui" && it.status === "done") return null;
      return (
        <div className="ws-msg ws-assistant">
          <ToolCard tool={it} />
        </div>
      );
    case "approval": {
      const Card = it.req.tool === "cloud_escalation" ? CloudEscalationCard : ApprovalCard;
      return (
        <div className="ws-msg ws-assistant">
          <Card
            request={it.req}
            resolved={it.resolved}
            allowRemember
            afterExternal={it.afterExternal}
            pending={respondingId === it.req.id}
            onRespond={(decision, remember) => onRespond(it.req, decision, remember)}
          />
        </div>
      );
    }
    case "question":
      return (
        <div className="ws-msg ws-assistant">
          <QuestionCard it={it} />
        </div>
      );
    case "secret":
      return (
        <div className="ws-msg ws-assistant">
          <SecretPrompt it={it} />
        </div>
      );
    case "subagent":
      return (
        <div className="ws-msg ws-assistant">
          <SubagentCard
            it={it}
            renderItem={(row) => (
              <ItemView it={row} onRespond={onRespond} onAction={onAction} busy respondingId={null} />
            )}
          />
        </div>
      );
    case "model":
      return (
        <div className="ws-msg ws-assistant">
          <span className="ws-modelchip" title={it.title}>
            <Icon name="chip" size={12} /> {it.label}
          </span>
        </div>
      );
    case "route":
      return <RouteRow it={it} />;
    case "cloud_notice": {
      const target = it.model
        ? t("chat.cloud_escalated_with_model", { provider: it.provider, model: it.model })
        : t("chat.cloud_escalated", { provider: it.provider });
      return (
        <div className="ws-msg ws-assistant">
          <div className="ws-cloud-notice" role="status" data-testid="cloud-escalation-notice">
            <Icon name="cloud" size={14} />
            <span>{it.reason ? `${target} · ${it.reason}` : target}</span>
          </div>
        </div>
      );
    }
    case "note":
      return (
        <div className="ws-msg ws-assistant">
          <div className="ws-loopnote">
            <Icon name="refresh" size={14} /> {it.text}
          </div>
        </div>
      );
    case "privacy":
      return (
        <div className="ws-msg ws-assistant">
          <div className="ws-privacy-notice" role="status">
            <Icon name="shield" size={14} />
            <b>{t("chat.privacy_notice_title")}</b>
            <span className="ws-privacy-sep" aria-hidden="true">
              ·
            </span>
            <span>{privacyNoticeText(it.notice)}</span>
          </div>
        </div>
      );
    case "warning":
      return (
        <NoticeRow>
          <WarningNote />
        </NoticeRow>
      );
    case "error":
      return (
        <NoticeRow>
          <ErrorNote it={it} busy={busy} />
        </NoticeRow>
      );
  }
});

function UserMessageRow({
  it,
  sessionId,
  busy,
  highlighted,
  onBranch,
  onEdit,
}: {
  it: Extract<Item, { kind: "user" }>;
  sessionId?: string;
  busy: boolean;
  highlighted?: boolean;
  onBranch?: (messageId: string) => void;
  onEdit?: (messageId: string, content: string) => Promise<boolean> | void;
}) {
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState(it.text);
  const [saving, setSaving] = useState(false);
  const rowRef = useRef<HTMLDivElement>(null);
  const editButtonRef = useRef<HTMLButtonElement>(null);
  const branchButtonRef = useRef<HTMLButtonElement>(null);
  const restoreEditFocusRef = useRef(false);
  const persisted = !!it.id && !it.id.startsWith("u-");
  const canBranchUser = !!onBranch && persisted;
  const canEditUser = !!onEdit && persisted;
  const hasAttachments = !!it.attachments && it.attachments.length > 0;
  const canSubmit = !busy && !saving && (draft.trim().length > 0 || hasAttachments);

  const startEdit = () => {
    setDraft(it.text);
    setEditing(true);
  };
  const cancelEdit = () => {
    restoreEditFocusRef.current = true;
    setEditing(false);
    setDraft(it.text);
  };
  const submitEdit = async () => {
    if (!canSubmit || !onEdit) return;
    setSaving(true);
    try {
      const ok = await onEdit(it.id, draft);
      if (ok !== false) {
        restoreEditFocusRef.current = true;
        setEditing(false);
      }
    } finally {
      setSaving(false);
    }
  };

  useLayoutEffect(() => {
    if (editing || !restoreEditFocusRef.current) return;
    restoreEditFocusRef.current = false;
    const editBtn = editButtonRef.current;
    if (editBtn && !editBtn.disabled) {
      editBtn.focus();
      return;
    }
    const branchBtn = branchButtonRef.current;
    if (branchBtn && !branchBtn.disabled) {
      branchBtn.focus();
      return;
    }
    rowRef.current?.focus();
  }, [editing, busy]);

  return (
    <div
      ref={rowRef}
      tabIndex={-1}
      className={cx("ws-msg ws-user", highlighted && "is-jump-highlight")}
      data-message-id={it.id || undefined}
    >
      {hasAttachments && <MessageAttachments items={it.attachments!} sessionId={sessionId} />}
      {editing ? (
        <form
          className="ws-edit-card"
          onSubmit={(e) => {
            e.preventDefault();
            void submitEdit();
          }}
        >
          <textarea
            className="ws-edit-input"
            aria-label={t("chat.modifica_messaggio")}
            rows={Math.min(8, Math.max(2, draft.split("\n").length))}
            value={draft}
            autoFocus
            disabled={saving || busy}
            onChange={(e) => setDraft(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Escape") {
                e.preventDefault();
                cancelEdit();
              } else if ((e.metaKey || e.ctrlKey) && e.key === "Enter") {
                e.preventDefault();
                void submitEdit();
              }
            }}
          />
          <div className="ws-edit-actions">
            <Button size="sm" variant="ghost" type="button" disabled={saving} onClick={cancelEdit}>
              {t("chat.annulla")}
            </Button>
            <Button size="sm" variant="primary" type="submit" disabled={!canSubmit}>
              {t("chat.salva_e_invia")}
            </Button>
          </div>
        </form>
      ) : (
        <>
          {it.text && <div className="ws-bubble-user">{it.text}</div>}
          {(canEditUser || canBranchUser) && (
            <div className="ws-msg-tools ws-msg-tools-user">
              {canEditUser && (
                <IconButton
                  ref={editButtonRef}
                  icon="edit"
                  size={14}
                  disabled={busy}
                  aria-label={t("chat.modifica_messaggio")}
                  title={t("chat.modifica_messaggio")}
                  onClick={startEdit}
                />
              )}
              {canBranchUser && (
                <IconButton
                  ref={branchButtonRef}
                  icon="branch"
                  size={14}
                  aria-label={t("chat.branch_da_qui")}
                  title={t("chat.branch_da_qui")}
                  onClick={() => onBranch(it.id)}
                />
              )}
            </div>
          )}
        </>
      )}
    </div>
  );
}

const NoticeRow = ({ children }: { children: ReactNode }) => <div className="ws-msg ws-assistant">{children}</div>;

/** Assistant text reply with optional inline `[N]` citation pills and compact Sources strip. */
function AssistantTextRow({
  it,
  cold,
  highlighted,
  busy,
  rateable,
  rating,
  ratePending,
  onRate,
  onClear,
  onBranch,
  onSelectCitation,
  onRegenerate,
  versions,
  onSwitchVersion,
}: {
  it: Extract<Item, { kind: "text" }>;
  cold?: boolean;
  highlighted?: boolean;
  busy?: boolean;
  onRegenerate?: (messageId: string) => void;
  versions?: TurnVersionsResponse;
  onSwitchVersion?: (messageId: string, versionId: string) => Promise<boolean>;
  rateable?: boolean;
  rating?: Feedback;
  ratePending?: boolean;
  onRate?: (messageId: string, rating: 1 | -1, note?: string) => void;
  onClear?: (messageId: string) => void;
  onBranch?: (messageId: string) => void;
  onSelectCitation?: (citation: KbCitation) => void;
}) {
  const citations = it.citations;
  const byIndex = useMemo(() => {
    if (!citations || citations.length === 0) return null;
    const map = new Map<number, KbCitation>();
    for (const c of citations) {
      if (!map.has(c.index)) map.set(c.index, c);
    }
    return map;
  }, [citations]);

  const renderCitation = useCallback(
    (index: number) => {
      const c = byIndex?.get(index);
      if (!c) return null;
      const hint = [c.document_name, c.collection_name, t("chat.citation_part", { part: c.part })]
        .filter(Boolean)
        .join(" · ");
      return (
        <button
          type="button"
          className="ws-cite-pill"
          aria-label={t("chat.citation_open", { index: c.index, doc: c.document_name })}
          title={hint}
          onClick={() => onSelectCitation?.(c)}
        >
          {c.index}
        </button>
      );
    },
    [byIndex, onSelectCitation],
  );

  const hasCitations = !!citations && citations.length > 0;
  const persisted = !!it.id && !it.id.startsWith("m-");

  return (
    <div className={cx("ws-msg ws-assistant", highlighted && "is-jump-highlight")} data-message-id={it.id || undefined}>
      <div className="ws-bubble" data-cold={(cold && !highlighted) || undefined}>
        <Markdown text={it.text} streaming={it.streaming} renderCitation={hasCitations ? renderCitation : undefined} />
      </div>
      {hasCitations && (
        <div className="ws-sources" role="group" aria-label={t("chat.sources_label")}>
          <span className="ws-sources-label">
            <Icon name="book" size={12} />
            {t("chat.sources_label")}
          </span>
          <ul className="ws-sources-list">
            {citations.map((c) => (
              <li key={`${c.chunk_id}-${c.index}`}>
                <button
                  type="button"
                  className="ws-source-btn"
                  aria-label={t("chat.citation_open", { index: c.index, doc: c.document_name })}
                  onClick={() => onSelectCitation?.(c)}
                >
                  <span className="ws-source-idx">{c.index}</span>
                  <span className="ws-source-doc">{c.document_name}</span>
                  {c.collection_name && <span className="ws-source-col">{c.collection_name}</span>}
                </button>
              </li>
            ))}
          </ul>
        </div>
      )}
      {!it.streaming && it.text && (
        <MessageActions
          messageId={it.id}
          text={it.text}
          stats={it.stats}
          rateable={!!rateable && !!onRate && !!onClear}
          rating={rating}
          pending={ratePending}
          busy={busy}
          onRate={onRate ?? noop}
          onClear={onClear ?? noop}
          onBranch={onBranch && persisted ? onBranch : undefined}
          onRegenerate={onRegenerate && persisted ? onRegenerate : undefined}
          versions={persisted ? versions : undefined}
          onSwitchVersion={onSwitchVersion && persisted ? onSwitchVersion : undefined}
        />
      )}
    </div>
  );
}

/** The note under a message whose images the model cannot see (its action depends on the interface mode). */
function WarningNote() {
  return <RunNote live info={attachmentsNotice(useStoredUiMode() === "simple")} />;
}

/** How a run ended badly (its actions depend on the interface mode). */
function ErrorNote({ it, busy }: { it: Extract<Item, { kind: "error" }>; busy?: boolean }) {
  useLocale();
  return (
    <RunNote
      live={!it.stored}
      busy={busy}
      info={describeRunError(it.code, useStoredUiMode() === "simple")}
      message={errorDetail(it.code, it.message, it.params)}
    />
  );
}

/** Which runtime the router chose and why: details for Developer mode, nothing in Simple mode. */
function RouteRow({ it }: { it: Extract<Item, { kind: "route" }> }) {
  const developer = useStoredUiMode() === "developer";
  if (!developer) return null;
  return (
    <div className="ws-msg ws-assistant">
      <details className="ws-routeinfo">
        <summary>
          <span className="ws-modelchip">
            <Icon name="chip" size={12} /> {it.label}
          </span>
        </summary>
        <ul>
          {it.lines.map((l, i) => (
            <li key={i}>{l}</li>
          ))}
        </ul>
      </details>
    </div>
  );
}
