import { useQueryClient } from "@tanstack/react-query";
import {
  type FocusEvent,
  type FormEvent,
  type KeyboardEvent,
  lazy,
  type Ref,
  type RefObject,
  Suspense,
  useId,
  useRef,
  useState,
} from "react";
import { useApi } from "../../shared/api/context";
import type { Question, QuestionReply } from "../../shared/api/types";
import { cx } from "../../shared/lib/cx";
import { errorMessage, isNotFound } from "../../shared/lib/errors";
import { isTypingTarget } from "../../shared/lib/keyboard";
import { qk } from "../../shared/query/keys";
import { Button, Field, Icon, Input, mergeDescribedBy, Select, SkeletonLines } from "../../shared/ui";
import type { QuestionItem } from "../chat/model/items";
import type { FormValues } from "../mcp/model";
import {
  type ChoiceState,
  choiceCount,
  choiceReply,
  closedText,
  confirmReply,
  digitChoice,
  emptyChoice,
  formReply,
  initialFormValues,
  pickChoice,
  questionTitle,
  typeOther,
} from "./model";
import { useAnnounce, useFocusOnClose, useFocusOnOpen } from "./useAskFocus";
import "./ask.css";

import { t } from "../../shared/i18n";

// The card of a request for help in the browser carries the live view: loaded only when one is asked for.
const HandoverCard = lazy(() => import("../browser/HandoverCard").then((m) => ({ default: m.HandoverCard })));

/**
 * A question of the agent, as a row of the conversation: a card to answer while it waits, one quiet line with the answer once
 * it is closed (also when the conversation is loaded again from the stored messages).
 */
export function QuestionCard({ it }: { it: QuestionItem }) {
  const closed = it.outcome !== undefined;
  const hadFocus = useRef(false);
  const closedRef = useRef<HTMLDivElement>(null);
  useFocusOnClose(closed, hadFocus, closedRef);

  if (it.outcome !== undefined) return <ClosedQuestion ref={closedRef} it={it} outcome={it.outcome} />;
  if (it.q.kind === "handover") {
    return (
      <Suspense
        fallback={
          <div className="ask ask-open" aria-busy="true">
            <SkeletonLines lines={3} />
          </div>
        }
      >
        <HandoverCard q={it.q} />
      </Suspense>
    );
  }
  return <OpenQuestion q={it.q} hadFocus={hadFocus} />;
}

function ClosedQuestion({
  it,
  outcome,
  ref,
}: {
  it: QuestionItem;
  outcome: NonNullable<QuestionItem["outcome"]>;
  ref?: Ref<HTMLDivElement>;
}) {
  // A request for help in the browser is named by what was asked: the engine's title is the same every time, and always Italian.
  const heading = it.q.kind === "handover" ? it.q.message : it.q.title?.trim() || it.q.message;
  return (
    <div ref={ref} tabIndex={-1} className={cx("ask ask-closed", outcome === "answered" && "is-ok")}>
      <Icon name={outcome === "answered" ? "check" : "close"} size={15} />
      <div className="ask-closed-text">
        <span className="ask-closed-q">{heading}</span>
        <span className="ask-closed-a">{closedText(it.q, outcome, it.answer ?? null)}</span>
      </div>
    </div>
  );
}

type Sending = { status: "idle" } | { status: "sending" } | { status: "sent" } | { status: "gone" };

function OpenQuestion({ q, hadFocus }: { q: Question; hadFocus: RefObject<boolean> }) {
  const api = useApi();
  const qc = useQueryClient();
  const uid = useId();
  const root = useRef<HTMLFormElement>(null);
  const inputs = useRef<(HTMLInputElement | null)[]>([]);
  const busyRef = useRef(false);
  const [choice, setChoice] = useState<ChoiceState>(emptyChoice);
  const [values, setValues] = useState<FormValues>(() => initialFormValues(q.fields));
  const [state, setState] = useState<Sending>({ status: "idle" });
  const [error, setError] = useState<string | null>(null);
  const [errorField, setErrorField] = useState<string | null>(null);
  const said = useAnnounce(t("ask.l_assistente_ha_una_domanda_testo", { message: q.message }));
  useFocusOnOpen(root);
  const busy = state.status !== "idle";
  const titleId = `${uid}-t`;
  const messageId = `${uid}-m`;
  const hintId = `${uid}-h`;
  const errorId = `${uid}-e`;

  const clearError = () => {
    setError(null);
    setErrorField(null);
  };

  const clearErrorFor = (field: string) => {
    if (errorField === field) clearError();
  };

  const selectChoice = (index: number) => {
    const next = pickChoice(q, choice, index);
    setChoice(next);
    if (errorField === "choice" || (errorField === "other" && !next.otherOn)) clearError();
  };

  /** Sends a reply; a refused answer keeps the question open with the reason, an answer that arrived after the end says so. */
  const send = async (reply: QuestionReply) => {
    if (busy) return;
    busyRef.current = true;
    clearError();
    setState({ status: "sending" });
    try {
      await api.answerQuestion(q.id, reply);
      // The row closes when the engine says so (`aiw.question_resolved`); until then the card stays, disabled.
      setState({ status: "sent" });
    } catch (e) {
      if (isNotFound(e)) {
        setState({ status: "gone" });
        setError(t("ask.domanda_gia_chiusa"));
      } else {
        busyRef.current = false;
        setState({ status: "idle" });
        setError(t("ask.risposta_non_inviata", { error: errorMessage(e) }));
      }
    } finally {
      void qc.invalidateQueries({ queryKey: qk.questions() });
    }
  };

  const submit = () => {
    if (q.kind === "confirm") return;
    const built = q.kind === "form" ? formReply(q, values) : choiceReply(q, choice);
    if (!built.ok) {
      setError(built.error);
      setErrorField(built.field ?? null);
      return;
    }
    void send(built.reply);
  };

  const onFocus = () => {
    hadFocus.current = true;
  };

  const onBlur = (e: FocusEvent<HTMLFormElement>) => {
    const next = e.relatedTarget as Node | null;
    if (next && e.currentTarget.contains(next)) return;
    // Disabling the focused control while sending drops focus to body; keep hadFocus so close can restore it.
    if (!next && busyRef.current) return;
    hadFocus.current = false;
  };

  const onKeyDown = (e: KeyboardEvent<HTMLFormElement>) => {
    if (e.nativeEvent.isComposing || e.altKey || e.ctrlKey || e.metaKey) return;
    const target = e.target as HTMLElement;
    // 1-9 pick an option while the focus is on the options, not while a field is being typed in.
    if (q.kind === "choice" && !busy && !isTypingTarget(target)) {
      const i = digitChoice(e.key, q);
      if (i !== null) {
        e.preventDefault();
        selectChoice(i);
        inputs.current[i]?.focus();
        return;
      }
    }
    // Enter sends, from an option or a field; on a button it does what the button does.
    if (e.key === "Enter" && !e.shiftKey && target.tagName === "INPUT") {
      e.preventDefault();
      submit();
    }
  };

  const onSubmit = (e: FormEvent) => {
    e.preventDefault();
    submit();
  };

  const count = choiceCount(q);
  const choiceInvalid = Boolean(error && errorField === "choice");
  const otherInvalid = Boolean(error && errorField === "other");
  return (
    <form
      ref={root}
      className="ask ask-open"
      aria-labelledby={titleId}
      aria-busy={state.status === "sending" || undefined}
      onFocus={onFocus}
      onBlur={onBlur}
      onSubmit={onSubmit}
      onKeyDown={onKeyDown}
      noValidate
    >
      <p className="sr-only" role="status">
        {said}
      </p>
      <span className="ask-eyebrow" aria-hidden="true">
        {t("ask.l_assistente_ha_una_domanda")}
      </span>
      <header className="ask-head">
        <Icon name="chat" size={16} />
        <strong id={titleId} className="ask-title">
          {questionTitle(q)}
        </strong>
      </header>
      <p id={messageId} className="ask-message">
        {q.message}
      </p>

      {q.kind === "choice" && (
        <>
          <div
            role={q.multiple ? "group" : "radiogroup"}
            aria-labelledby={messageId}
            aria-describedby={mergeDescribedBy(count > 1 ? hintId : undefined, choiceInvalid ? errorId : undefined)}
            aria-invalid={choiceInvalid || undefined}
            className="ask-options"
          >
            {q.options.map((o, i) => {
              const on = choice.selected.includes(o.id);
              const labelId = `${uid}-o${i}`;
              return (
                <label key={o.id} className={cx("ask-opt", on && "is-on")}>
                  <input
                    ref={(el) => {
                      inputs.current[i] = el;
                    }}
                    type={q.multiple ? "checkbox" : "radio"}
                    name={`${uid}-c`}
                    value={o.id}
                    checked={on}
                    disabled={busy}
                    data-ask-first={i === 0 || undefined}
                    aria-labelledby={labelId}
                    aria-describedby={mergeDescribedBy(
                      o.description ? `${labelId}-d` : undefined,
                      choiceInvalid ? errorId : undefined,
                    )}
                    aria-invalid={choiceInvalid || undefined}
                    aria-keyshortcuts={i < 9 ? String(i + 1) : undefined}
                    onChange={() => selectChoice(i)}
                  />
                  <span className="ask-opt-body">
                    <span id={labelId}>{o.label}</span>
                    {o.description && (
                      <span id={`${labelId}-d`} className="ask-opt-desc">
                        {o.description}
                      </span>
                    )}
                  </span>
                  {i < 9 && <kbd aria-hidden="true">{i + 1}</kbd>}
                </label>
              );
            })}
            {q.allow_other && (
              <div className={cx("ask-opt ask-opt-other", choice.otherOn && "is-on")}>
                <label className="ask-opt-pick">
                  <input
                    ref={(el) => {
                      inputs.current[q.options.length] = el;
                    }}
                    type={q.multiple ? "checkbox" : "radio"}
                    name={`${uid}-c`}
                    checked={choice.otherOn}
                    disabled={busy}
                    data-ask-first={q.options.length === 0 || undefined}
                    aria-describedby={choiceInvalid ? errorId : undefined}
                    aria-invalid={choiceInvalid || undefined}
                    aria-keyshortcuts={q.options.length < 9 ? String(q.options.length + 1) : undefined}
                    onChange={() => selectChoice(q.options.length)}
                  />
                  <span className="ask-opt-body">{t("ask.altro")}</span>
                  {q.options.length < 9 && <kbd aria-hidden="true">{q.options.length + 1}</kbd>}
                </label>
                <Input
                  type="text"
                  aria-label={t("ask.altro_testo")}
                  aria-describedby={otherInvalid ? errorId : undefined}
                  aria-invalid={otherInvalid || undefined}
                  autoComplete="off"
                  disabled={busy}
                  value={choice.otherText}
                  onFocus={() => {
                    if (!choice.otherOn) selectChoice(q.options.length);
                  }}
                  onChange={(e) => {
                    setChoice(typeOther(q, choice, e.target.value));
                    if (errorField === "other" || errorField === "choice") clearError();
                  }}
                />
              </div>
            )}
          </div>
          {count > 1 && (
            <p id={hintId} className="ask-hint">
              {t("ask.scorciatoia_cifre", { keys: count > 9 ? "1–9" : `1–${count}` })}
            </p>
          )}
        </>
      )}

      {q.kind === "form" && (
        <div className="ask-form">
          {q.fields.map((f, i) => {
            const id = `${uid}-f-${f.name}`;
            const label = f.label + (f.required ? " *" : "");
            const first = i === 0 || undefined;
            const fieldErrorId = error && errorField === f.name ? errorId : undefined;
            if (f.type === "boolean") {
              return (
                <label key={f.name} className="ask-check">
                  <input
                    id={id}
                    type="checkbox"
                    checked={values[f.name] === true}
                    disabled={busy}
                    data-ask-first={first}
                    aria-describedby={fieldErrorId}
                    aria-invalid={fieldErrorId ? true : undefined}
                    onChange={(e) => {
                      setValues({ ...values, [f.name]: e.target.checked });
                      clearErrorFor(f.name);
                    }}
                  />
                  <span>{f.label}</span>
                </label>
              );
            }
            return (
              <Field key={f.name} label={label} htmlFor={id} externalErrorId={fieldErrorId}>
                {f.type === "enum" ? (
                  <Select
                    id={id}
                    value={String(values[f.name] ?? "")}
                    disabled={busy}
                    data-ask-first={first}
                    aria-required={f.required || undefined}
                    onChange={(e) => {
                      setValues({ ...values, [f.name]: e.target.value });
                      clearErrorFor(f.name);
                    }}
                  >
                    {(f.options ?? []).map((o) => (
                      <option key={o} value={o}>
                        {o}
                      </option>
                    ))}
                  </Select>
                ) : (
                  <Input
                    id={id}
                    value={String(values[f.name] ?? "")}
                    placeholder={f.placeholder ?? undefined}
                    disabled={busy}
                    data-ask-first={first}
                    aria-required={f.required || undefined}
                    inputMode={f.type === "string" ? undefined : f.type === "integer" ? "numeric" : "decimal"}
                    autoComplete="off"
                    onChange={(e) => {
                      setValues({ ...values, [f.name]: e.target.value });
                      clearErrorFor(f.name);
                    }}
                  />
                )}
              </Field>
            );
          })}
        </div>
      )}

      {error && (
        <p id={errorId} className="ask-error" role="alert">
          {error}
        </p>
      )}

      <div className="ask-actions">
        {q.kind === "confirm" ? (
          <>
            <Button
              variant="primary"
              icon="check"
              disabled={busy}
              data-ask-first
              onClick={() => void send(confirmReply(true))}
            >
              {q.confirm_label?.trim() || t("ask.conferma")}
            </Button>
            <Button disabled={busy} onClick={() => void send(confirmReply(false))}>
              {q.deny_label?.trim() || t("ask.no")}
            </Button>
          </>
        ) : (
          <Button type="submit" variant="primary" icon="send" disabled={busy}>
            {state.status === "sending" ? t("ask.invio_in_corso") : t("ask.invia")}
          </Button>
        )}
        <Button variant="ghost" disabled={busy} onClick={() => void send({ action: "decline" })}>
          {t("ask.non_ora")}
        </Button>
      </div>
    </form>
  );
}
