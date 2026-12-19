import { useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { type Feedback, MAX_FEEDBACK_NOTE_CHARS } from "../../../shared/api/types";
import { t, t as tr } from "../../../shared/i18n";
import { cx } from "../../../shared/lib/cx";
import { Button, Field, IconButton, Textarea } from "../../../shared/ui";
import { ratingChange } from "../model/feedback";
import { CopyMessage } from "./CopyMessage";
import { ReadAloud } from "./ReadAloud";

interface Props {
  messageId: string;
  text: string;
  /** Final answer of a turn: it can be rated. */
  rateable: boolean;
  rating?: Feedback;
  /** A rating of this message is on its way. */
  pending?: boolean;
  onRate: (messageId: string, rating: 1 | -1, note?: string) => void;
  onClear: (messageId: string) => void;
  onBranch?: (messageId: string) => void;
}

/**
 * What can be done with a reply: copy it, read it aloud, branch from it and, when it is the final answer of a turn, rate it. The row floats under
 * the reply and shows on hover or focus, except when the reply is rated (the choice stays visible). A thumb pressed
 * again takes the rating back; a thumbs down offers an optional note on what went wrong.
 */
export function MessageActions({ messageId, text, rateable, rating, pending, onRate, onClear, onBranch }: Props) {
  const [noteOpen, setNoteOpen] = useState(false);
  const [draft, setDraft] = useState("");
  const noteId = useId();
  const noteTriggerRef = useRef<HTMLButtonElement>(null);
  const thumbDownRef = useRef<HTMLButtonElement>(null);
  const restoreNoteFocusRef = useRef(false);
  const value = rating?.rating;

  // The rating was taken back or turned into a thumbs up (also from another client): the note has no place any more.
  useEffect(() => {
    if (value !== -1) {
      restoreNoteFocusRef.current = false;
      setNoteOpen(false);
    }
  }, [value]);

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

  return (
    <>
      <div className={cx("ws-msg-tools", rating && "is-rated", showNote && "is-open")}>
        <CopyMessage text={text} />
        <ReadAloud text={text} />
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
