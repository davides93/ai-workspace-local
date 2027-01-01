import { useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { type Feedback, MAX_FEEDBACK_NOTE_CHARS, type TurnVersionsResponse } from "../../../shared/api/types";
import { t, t as tr } from "../../../shared/i18n";
import { cx } from "../../../shared/lib/cx";
import { formatNumber } from "../../../shared/lib/format";
import { Button, Field, IconButton, LiveStatus, Textarea } from "../../../shared/ui";
import { ratingChange } from "../model/feedback";
import type { MessageStats } from "../model/items";
import { CopyMessage } from "./CopyMessage";
import { ReadAloud } from "./ReadAloud";

const formatTokens = (n: number) => (n >= 1000 ? `${formatNumber(n / 1000, 1)}k` : String(n));
const formatTtft = (ms: number) => (ms >= 1000 ? `${formatNumber(ms / 1000, 2)} s` : `${Math.round(ms)} ms`);

interface Props {
  messageId: string;
  text: string;
  /** Live per-message inference telemetry (absent on stored history). */
  stats?: MessageStats;
  /** Final answer of a turn: it can be rated. */
  rateable: boolean;
  rating?: Feedback;
  /** A rating of this message is on its way. */
  pending?: boolean;
  /** A run is currently active: disable mutating actions (regenerate, version switch). */
  busy?: boolean;
  onRate: (messageId: string, rating: 1 | -1, note?: string) => void;
  onClear: (messageId: string) => void;
  onBranch?: (messageId: string) => void;
  onRegenerate?: (messageId: string) => void;
  versions?: TurnVersionsResponse;
  /** Resolves to `false` when the version did not change. */
  onSwitchVersion?: (messageId: string, versionId: string) => Promise<boolean>;
}

/**
 * What can be done with a reply: copy it, read it aloud, regenerate it, switch between saved
 * versions, branch from it and, when it is the final answer of a turn, rate it. The row floats under
 * the reply and shows on hover or focus, except when the reply is rated or has multiple versions.
 */
export function MessageActions({
  messageId,
  text,
  stats,
  rateable,
  rating,
  pending,
  busy,
  onRate,
  onClear,
  onBranch,
  onRegenerate,
  versions,
  onSwitchVersion,
}: Props) {
  const [noteOpen, setNoteOpen] = useState(false);
  const [draft, setDraft] = useState("");
  const noteId = useId();
  const noteTriggerRef = useRef<HTMLButtonElement>(null);
  const thumbDownRef = useRef<HTMLButtonElement>(null);
  const restoreNoteFocusRef = useRef(false);
  const switcherRef = useRef<HTMLDivElement>(null);
  const prevVersionBtnRef = useRef<HTMLButtonElement>(null);
  const nextVersionBtnRef = useRef<HTMLButtonElement>(null);
  const pendingSwitchDirRef = useRef<"prev" | "next" | null>(null);
  const value = rating?.rating;

  // The rating was taken back or turned into a thumbs up (also from another client): the note has no place any more.
  useEffect(() => {
    if (value !== -1) {
      restoreNoteFocusRef.current = false;
      setNoteOpen(false);
    }
  }, [value]);

  // Another version of the reply is another message, with its own note.
  useEffect(() => {
    restoreNoteFocusRef.current = false;
    setNoteOpen(false);
  }, [messageId]);

  const closeNote = (restoreFocus: boolean) => {
    restoreNoteFocusRef.current = restoreFocus;
    setNoteOpen(false);
  };

  const click = (clicked: 1 | -1) => {
    const change = ratingChange(rating, clicked);
    if (change.kind === "clear") return onClear(messageId);
    onRate(messageId, change.rating);
    if (change.rating === -1) {
      setDraft("");
      setNoteOpen(true);
    }
  };
  const openNote = () => {
    setDraft(rating?.note ?? "");
    setNoteOpen((open) => !open);
  };
  const showNote = rateable && value === -1 && noteOpen;

  useLayoutEffect(() => {
    if (!showNote && restoreNoteFocusRef.current) {
      restoreNoteFocusRef.current = false;
      (noteTriggerRef.current ?? thumbDownRef.current)?.focus();
    }
  }, [showNote]);

  const tooLong = [...draft].length > MAX_FEEDBACK_NOTE_CHARS;
  const hasVersions = !!versions && versions.total > 1;
  const prevVersion =
    hasVersions && versions.active_index > 1 ? versions.versions[versions.active_index - 2] : undefined;
  const nextVersion =
    hasVersions && versions.active_index < versions.total ? versions.versions[versions.active_index] : undefined;

  const [versionAnnouncement, setVersionAnnouncement] = useState("");
  const prevActiveIndexRef = useRef<number | undefined>(hasVersions ? versions.active_index : undefined);

  useEffect(() => {
    if (!hasVersions) {
      prevActiveIndexRef.current = undefined;
      setVersionAnnouncement("");
      return;
    }
    if (prevActiveIndexRef.current === undefined) {
      prevActiveIndexRef.current = versions.active_index;
      return;
    }
    if (prevActiveIndexRef.current !== versions.active_index) {
      prevActiveIndexRef.current = versions.active_index;
      setVersionAnnouncement(tr("chat.versione_stato", { current: versions.active_index, total: versions.total }));
    }
  }, [hasVersions, versions?.active_index, versions?.total]);

  useLayoutEffect(() => {
    const dir = pendingSwitchDirRef.current;
    if (!dir || busy) return;
    pendingSwitchDirRef.current = null;
    const activeEl = document.activeElement;
    const focusInSwitcherOrLost = !activeEl || activeEl === document.body || switcherRef.current?.contains(activeEl);
    if (!focusInSwitcherOrLost) return;
    const clickedBtn = dir === "prev" ? prevVersionBtnRef.current : nextVersionBtnRef.current;
    const oppositeBtn = dir === "prev" ? nextVersionBtnRef.current : prevVersionBtnRef.current;
    if (clickedBtn && !clickedBtn.disabled) {
      if (activeEl !== clickedBtn) clickedBtn.focus();
    } else if (oppositeBtn && !oppositeBtn.disabled) {
      oppositeBtn.focus();
    }
  }, [versions?.active_index, versions?.total, busy]);

  const switchTo = async (dir: "prev" | "next", versionId: string) => {
    pendingSwitchDirRef.current = dir;
    // A failed switch changes nothing: without this the next run to end would take the focus.
    if ((await onSwitchVersion?.(messageId, versionId)) === false) pendingSwitchDirRef.current = null;
  };

  const statItems: { key: string; text: string; title: string; reason?: boolean }[] = [];
  if (stats) {
    if (stats.tokens_per_s !== undefined && stats.tokens_per_s > 0) {
      statItems.push({
        key: "tps",
        text: `${formatNumber(stats.tokens_per_s, 1)} tok/s`,
        title: t("chat.stat_speed_hint"),
      });
    }
    if (stats.ttft_ms !== undefined && stats.ttft_ms >= 0) {
      statItems.push({ key: "ttft", text: `TTFT ${formatTtft(stats.ttft_ms)}`, title: t("chat.stat_ttft_hint") });
    }
    if (stats.completion_tokens !== undefined && stats.completion_tokens > 0) {
      const outText = formatTokens(stats.completion_tokens);
      const tokenTitle =
        stats.prompt_tokens !== undefined && stats.prompt_tokens > 0
          ? tr("chat.stat_tokens_with_prompt_hint", { out: stats.completion_tokens, prompt: stats.prompt_tokens })
          : t("chat.stat_tokens_hint");
      statItems.push({ key: "tok", text: `${outText} tok`, title: tokenTitle });
    }
    if (stats.finish_reason) {
      statItems.push({
        key: "fr",
        text: stats.finish_reason,
        title: tr("chat.stat_stop_reason_hint", { reason: stats.finish_reason }),
        reason: true,
      });
    }
  }

  return (
    <>
      {statItems.length > 0 && (
        <div className="ws-msg-stats" role="group" aria-label={t("chat.stat_label")} data-testid="message-stats">
          {statItems.map((s) => (
            <span key={s.key} className={cx("ws-msg-stat", s.reason && "ws-msg-stat-reason")} title={s.title}>
              {s.text}
            </span>
          ))}
        </div>
      )}
      <div className={cx("ws-msg-tools", (rating || hasVersions) && "is-rated", showNote && "is-open")}>
        <CopyMessage text={text} />
        <ReadAloud text={text} />
        {onRegenerate && (
          <IconButton
            icon="refresh"
            size={15}
            disabled={busy}
            className={cx("ws-regen-btn", hasVersions && "has-versions")}
            aria-label={t("chat.rigenera_risposta")}
            title={t("chat.rigenera_risposta")}
            onClick={() => onRegenerate(messageId)}
          />
        )}
        {hasVersions && onSwitchVersion && (
          <div ref={switcherRef} className="ws-version-switcher" role="group" aria-label={t("chat.versioni_risposta")}>
            <button
              ref={prevVersionBtnRef}
              type="button"
              className="ws-ver-btn"
              disabled={busy || !prevVersion}
              aria-label={t("chat.versione_precedente")}
              title={t("chat.versione_precedente")}
              onClick={() => {
                if (!prevVersion) return;
                void switchTo("prev", prevVersion.id);
              }}
            >
              &lt;
            </button>
            <span className="ws-ver-count">
              {versions.active_index} / {versions.total}
            </span>
            <button
              ref={nextVersionBtnRef}
              type="button"
              className="ws-ver-btn"
              disabled={busy || !nextVersion}
              aria-label={t("chat.versione_successiva")}
              title={t("chat.versione_successiva")}
              onClick={() => {
                if (!nextVersion) return;
                void switchTo("next", nextVersion.id);
              }}
            >
              &gt;
            </button>
            <LiveStatus message={versionAnnouncement} />
          </div>
        )}
        {onBranch && (
          <IconButton
            icon="branch"
            size={15}
            aria-label={t("chat.branch_da_qui")}
            title={t("chat.branch_da_qui")}
            onClick={() => onBranch(messageId)}
          />
        )}
        {rateable && (
          <>
            <IconButton
              icon="thumbup"
              size={15}
              disabled={pending}
              aria-pressed={value === 1}
              aria-label={t("chat.risposta_utile")}
              title={value === 1 ? t("chat.valutata_utile_tocca_per_togliere") : t("chat.risposta_utile")}
              className={cx("ws-rate", value === 1 && "on")}
              onClick={() => click(1)}
            />
            <IconButton
              ref={thumbDownRef}
              icon="thumbdown"
              size={15}
              disabled={pending}
              aria-pressed={value === -1}
              aria-label={t("chat.risposta_da_migliorare")}
              title={value === -1 ? t("chat.valutata_da_migliorare_tocca_per") : t("chat.risposta_da_migliorare")}
              className={cx("ws-rate", value === -1 && "on")}
              onClick={() => click(-1)}
            />
            {value === -1 && (
              <IconButton
                ref={noteTriggerRef}
                icon="edit"
                size={15}
                aria-expanded={noteOpen}
                aria-controls={noteId}
                aria-label={rating?.note ? t("chat.modifica_la_nota") : t("chat.aggiungi_una_nota")}
                title={rating?.note ? t("chat.modifica_la_nota") : t("chat.aggiungi_una_nota")}
                onClick={openNote}
              />
            )}
          </>
        )}
      </div>
      {showNote && (
        <form
          id={noteId}
          className="ws-rate-note"
          onKeyDown={(e) => {
            if (e.key === "Escape") {
              e.preventDefault();
              e.stopPropagation();
              closeNote(true);
            }
          }}
          onSubmit={(e) => {
            e.preventDefault();
            if (tooLong) return;
            onRate(messageId, -1, draft.trim() || undefined);
            closeNote(true);
          }}
        >
          <Field
            label={t("chat.cosa_non_ha_funzionato_facoltativo")}
            htmlFor={`${noteId}-t`}
            error={tooLong ? tr("chat.la_nota_supera_i_caratteri", { max: MAX_FEEDBACK_NOTE_CHARS }) : undefined}
          >
            <Textarea id={`${noteId}-t`} rows={2} value={draft} autoFocus onChange={(e) => setDraft(e.target.value)} />
          </Field>
          <div className="ws-rate-note-actions">
            <Button size="sm" variant="primary" type="submit" disabled={tooLong || pending}>
              {t("chat.salva_nota")}
            </Button>
            <Button size="sm" variant="ghost" onClick={() => closeNote(true)}>
              {t("chat.chiudi")}
            </Button>
          </div>
        </form>
      )}
    </>
  );
}
