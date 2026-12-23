import { type Dispatch, type Ref, type SetStateAction, useEffect, useImperativeHandle, useRef, useState } from "react";
import { useOptionalApi } from "../../../shared/api/context";
import type { Transport } from "../../../shared/api/transport";
import type {
  AgentProfile,
  InferenceOverrides,
  InferenceProfile,
  Session,
  SessionPatchInput,
} from "../../../shared/api/types";
import { t } from "../../../shared/i18n";
import { errorMessage, isNotFound } from "../../../shared/lib/errors";
import { toast } from "../../../shared/lib/toast";
import {
  MAX_SYSTEM_PROMPT_CHARS,
  TEMP_MAX,
  TEMP_MIN,
  TOP_P_MAX,
  TOP_P_MIN,
  validatePositiveInt,
  validateSystemPrompt,
  validateTemperature,
  validateTopP,
} from "../model/sessionOverrides";
import type { SaveFeedbackState } from "./useSaveFeedback";

type FieldKey = "temperature" | "top_p" | "max_tokens" | "context" | "system_prompt";
type NumericFieldKey = Exclude<FieldKey, "system_prompt">;
type Draft = Record<FieldKey, string>;
/** The two values a PATCH replaces as a whole: the four numbers together, and the prompt. */
type Group = "numeric" | "prompt";
type OnPatch = (patch: SessionPatchInput) => Promise<unknown> | void;

const NUMERIC_FIELDS = ["temperature", "top_p", "max_tokens", "context"] as const;
const GROUP_KEY = { numeric: "inference_overrides", prompt: "system_prompt" } as const;
const EMPTY_DRAFT: Draft = { temperature: "", top_p: "", max_tokens: "", context: "", system_prompt: "" };
const EMPTY_DIRTY: Record<FieldKey, boolean> = {
  temperature: false,
  top_p: false,
  max_tokens: false,
  context: false,
  system_prompt: false,
};

/** What is known about the chat being edited. A new one per chat, so a late answer never touches the next one. */
interface Tracker {
  session: Session;
  running: boolean;
  onPatch: OnPatch;
  draft: Draft;
  dirty: Record<FieldKey, boolean>;
  /** Per group: the number of the latest save, its value while unanswered, and the value that failed. */
  seq: Record<Group, number>;
  sent: { numeric?: InferenceOverrides | null; prompt?: string | null };
  failed: { numeric?: InferenceOverrides | null; prompt?: string | null };
  resetting: boolean;
  /** The panel showing this chat. Null once it is closed or moved on: failures are then announced with a toast, once. */
  view: View | null;
  announced: boolean;
  /** A loop is waiting for the reply to end (see `hold`); `wake` makes it look again now. */
  waiting: boolean;
  wake?: () => void;
}

interface View {
  setDraft: (draft: Draft) => void;
  setServerErrors: Dispatch<SetStateAction<Partial<Record<Group, string>>>>;
  notify: (state: SaveFeedbackState) => void;
  commit: () => void;
}

/**
 * Chats with edits that could not be sent because a reply was running. They outlive the panel, so that the edits
 * reach their own chat when the reply ends, and a panel opened meanwhile shows them. In memory only.
 */
type Held = Map<string, Tracker>;
const heldByApi = new WeakMap<Transport, Held>();
const RUN_CHECK_MS = 1000;

function heldFor(api: Transport): Held {
  const held = heldByApi.get(api) ?? new Map<string, Tracker>();
  heldByApi.set(api, held);
  return held;
}

export interface SessionOverridesHandle {
  /** Call when "Reset to defaults" is sent; call the returned function with its outcome. */
  beginReset: () => (ok: boolean) => void;
}

function numStr(v?: number): string {
  return v === undefined ? "" : String(v);
}

function serverDraft(session: Session): Draft {
  const ov = session.inference_overrides;
  return {
    temperature: numStr(ov?.temperature),
    top_p: numStr(ov?.top_p),
    max_tokens: numStr(ov?.max_tokens),
    context: numStr(ov?.context),
    system_prompt: session.system_prompt ?? "",
  };
}

function createTracker(session: Session, running: boolean, onPatch: OnPatch): Tracker {
  return {
    session,
    running,
    onPatch,
    draft: serverDraft(session),
    dirty: { ...EMPTY_DIRTY },
    seq: { numeric: 0, prompt: 0 },
    sent: {},
    failed: {},
    resetting: false,
    view: null,
    announced: false,
    waiting: false,
  };
}

/** Fields with no unsaved edit follow the server. */
function followServer(tr: Tracker, server: Draft) {
  const next = { ...tr.draft };
  for (const f of Object.keys(server) as FieldKey[]) {
    // The same number written differently ("1.0" for 1) stays as typed: the caret may still be there.
    const sameNumber = f !== "system_prompt" && next[f] !== "" && Number(next[f]) === Number(server[f] || Number.NaN);
    if (!tr.dirty[f] && !sameNumber) next[f] = server[f];
  }
  tr.draft = next;
  return next;
}

function sameOverrides(a?: InferenceOverrides | null, b?: InferenceOverrides | null): boolean {
  return (
    a?.temperature === b?.temperature &&
    a?.top_p === b?.top_p &&
    a?.max_tokens === b?.max_tokens &&
    a?.context === b?.context
  );
}

function validateNumericDraft(draft: Draft) {
  const vTemp = validateTemperature(draft.temperature);
  const vTopP = validateTopP(draft.top_p);
  const vMax = validatePositiveInt(draft.max_tokens);
  const vCtx = validatePositiveInt(draft.context);

  const nextErrors: Partial<Record<NumericFieldKey, string>> = {};
  if (!vTemp.ok) nextErrors.temperature = vTemp.error;
  if (!vTopP.ok) nextErrors.top_p = vTopP.error;
  if (!vMax.ok) nextErrors.max_tokens = vMax.error;
  if (!vCtx.ok) nextErrors.context = vCtx.error;

  if (Object.keys(nextErrors).length > 0) {
    return { ok: false as const, errors: nextErrors };
  }

  const payload: InferenceOverrides = {};
  if (vTemp.ok && vTemp.value !== undefined) payload.temperature = vTemp.value;
  if (vTopP.ok && vTopP.value !== undefined) payload.top_p = vTopP.value;
  if (vMax.ok && vMax.value !== undefined) payload.max_tokens = vMax.value;
  if (vCtx.ok && vCtx.value !== undefined) payload.context = vCtx.value;

  const normalized = Object.keys(payload).length > 0 ? payload : null;
  return { ok: true as const, normalized };
}

const numericDirty = (tr: Tracker) => NUMERIC_FIELDS.some((f) => tr.dirty[f]);

function clearNumericDirty(tr: Tracker) {
  for (const f of NUMERIC_FIELDS) tr.dirty[f] = false;
}

/** What the server holds once every queued write has run: the reset's target, the unanswered save, or the session. */
function numericBaseline(tr: Tracker): InferenceOverrides | null | undefined {
  if (tr.resetting) return null;
  return tr.sent.numeric !== undefined ? tr.sent.numeric : tr.session.inference_overrides;
}

function promptBaseline(tr: Tracker): string | null {
  if (tr.resetting) return null;
  if (tr.sent.prompt !== undefined) return tr.sent.prompt;
  return tr.session.system_prompt?.trim() ? tr.session.system_prompt : null;
}

/** Whether this value of the group already failed to save: it was shown then. */
function failedBefore(tr: Tracker, group: Group, patch: SessionPatchInput): boolean {
  if (tr.failed[group] === undefined) return false;
  return group === "numeric"
    ? sameOverrides(tr.failed.numeric, patch.inference_overrides)
    : tr.failed.prompt === patch.system_prompt;
}

/** The valid drafts not yet sent. */
function pendingPatch(tr: Tracker): SessionPatchInput {
  const patch: SessionPatchInput = {};

  const res = validateNumericDraft(tr.draft);
  if (numericDirty(tr) && res.ok && !sameOverrides(res.normalized, numericBaseline(tr))) {
    patch.inference_overrides = res.normalized;
  }

  if (tr.dirty.system_prompt) {
    const vPrompt = validateSystemPrompt(tr.draft.system_prompt);
    if (vPrompt.ok) {
      const nextVal = vPrompt.value ?? null;
      if (nextVal !== promptBaseline(tr)) patch.system_prompt = nextVal;
    }
  }

  // A value that already failed was announced: it is not sent again on its own.
  for (const group of ["numeric", "prompt"] as const) {
    if (failedBefore(tr, group, patch)) delete patch[GROUP_KEY[group]];
  }
  return patch;
}

const hasSent = (tr: Tracker) => tr.sent.numeric !== undefined || tr.sent.prompt !== undefined;

/** Something still has to be sent. While a reset is unanswered, what it will be is not known yet. */
const hasPending = (tr: Tracker) =>
  Object.keys(pendingPatch(tr)).length > 0 || (tr.resetting && Object.values(tr.dirty).some(Boolean));

const isHeld = (held: Held, tr: Tracker) => held.get(tr.session.id) === tr;

function send(held: Held, tr: Tracker, patch: SessionPatchInput) {
  const saves = (["numeric", "prompt"] as const)
    .filter((group) => patch[GROUP_KEY[group]] !== undefined)
    .map((group) => {
      Object.assign(tr.sent, { [group]: patch[GROUP_KEY[group]] });
      delete tr.failed[group];
      return { group, seq: ++tr.seq[group] };
    });
  // Only the latest save of a value speaks for it: an older answer changes nothing.
  const latest = () => saves.filter(({ group, seq }) => tr.seq[group] === seq).map(({ group }) => group);

  tr.view?.setServerErrors((prev) => ({
    ...prev,
    ...Object.fromEntries(saves.map(({ group }) => [group, undefined])),
  }));
  tr.view?.notify("saving");

  new Promise((resolve) => resolve(tr.onPatch(patch))).then(
    () => {
      const groups = latest();
      for (const group of groups) {
        delete tr.sent[group];
        // A closed panel gets no new `session`: what was just saved is what the server holds.
        tr.session = { ...tr.session, [GROUP_KEY[group]]: patch[GROUP_KEY[group]] ?? undefined };
      }
      if (groups.length === 0) return;
      // Fields still holding what was saved are clean again and follow the server.
      const res = validateNumericDraft(tr.draft);
      if (groups.includes("numeric") && res.ok && sameOverrides(res.normalized, patch.inference_overrides)) {
        clearNumericDirty(tr);
      }
      const prompt = validateSystemPrompt(tr.draft.system_prompt);
      if (groups.includes("prompt") && prompt.ok && (prompt.value ?? null) === (patch.system_prompt ?? null)) {
        tr.dirty.system_prompt = false;
      }
      if (isHeld(held, tr) && !hasPending(tr)) held.delete(tr.session.id);
      if (!hasSent(tr) && !isHeld(held, tr)) tr.view?.notify("saved");
    },
    (e) => {
      const groups = latest();
      if (groups.length === 0) return;
      for (const group of groups) {
        delete tr.sent[group];
        Object.assign(tr.failed, { [group]: patch[GROUP_KEY[group]] });
      }
      if (tr.view) {
        tr.view.setServerErrors((prev) => ({
          ...prev,
          ...Object.fromEntries(groups.map((g) => [g, errorMessage(e)])),
        }));
        // With another write still waiting, the badge must not be free to say "Saved".
        tr.view.notify(hasSent(tr) || (isHeld(held, tr) && hasPending(tr)) ? "saving" : "error");
      } else if (!tr.announced) {
        tr.announced = true;
        toast(errorMessage(e), "crit");
      }
    },
  );
}

/** Keeps what was edited while a reply is running, and saves it to its own chat once the reply is over. */
function hold(api: Transport | null, held: Held, tr: Tracker) {
  if (!hasPending(tr)) return;
  held.set(tr.session.id, tr);
  tr.view?.notify("saving");
  if (!tr.waiting) void saveAfterRun(api, held, tr);
}

async function saveAfterRun(api: Transport | null, held: Held, tr: Tracker) {
  const id = tr.session.id;
  // An open panel knows that a reply is running; a reset still unanswered decides what the edits sit on.
  const free = () => !tr.resetting && !(tr.view && tr.running);
  tr.waiting = true;
  while (held.get(id) === tr) {
    if (free()) {
      // Null: no reply is running. Undefined: not known, so it may still be running.
      const run = api ? await api.activeRun(id).catch((e) => (isNotFound(e) ? null : undefined)) : null;
      if (run === null && free() && held.get(id) === tr) {
        held.delete(id);
        const patch = pendingPatch(tr);
        // A chat that is not found is sent too: the save then reports why it could not be made.
        if (Object.keys(patch).length > 0) send(held, tr, patch);
        else if (!hasSent(tr)) tr.view?.notify("idle");
      }
    }
    if (held.get(id) !== tr) break;
    await new Promise<void>((resolve) => {
      tr.wake = resolve;
      setTimeout(resolve, RUN_CHECK_MS);
    });
  }
  tr.waiting = false;
}

/**
 * Shared editable sampling & system prompt override fields used in both the Developer Inspector
 * (`Session controls`) and Simple mode's `ConversationOptions` (`Advanced parameters` disclosure).
 *
 * Fields stay writable while a save is in flight. `onPatch` calls must run in the order they are made
 * (see `usePatchSession`), so the latest value always wins.
 */
export function SessionOverridesFields({
  session,
  profile,
  agent,
  running,
  idPrefix,
  mode = "developer",
  ref,
  onPatch,
  onSaveStateChange,
}: {
  session: Session;
  profile: InferenceProfile | null;
  agent: AgentProfile | null;
  running: boolean;
  idPrefix: string;
  mode?: "developer" | "simple";
  ref?: Ref<SessionOverridesHandle>;
  onPatch: OnPatch;
  onSaveStateChange?: (state: SaveFeedbackState) => void;
}) {
  const {
    temperature: serverTemp,
    top_p: serverTopP,
    max_tokens: serverMaxTokens,
    context: serverContext,
    system_prompt: serverSystemPrompt,
  } = serverDraft(session);

  const api = useOptionalApi();
  const ownHeld = useRef<Held>(new Map());
  const held = api ? heldFor(api) : ownHeld.current;

  // Keep session/onPatch pinned to the active session.id until the session-switch cleanup flushes.
  const trackerRef = useRef<Tracker | null>(null);
  trackerRef.current ??= held.get(session.id) ?? createTracker(session, running, onPatch);
  if (trackerRef.current.session.id === session.id) {
    Object.assign(trackerRef.current, { session, running, onPatch });
  }
  const tracker = () => trackerRef.current as Tracker;

  const [draft, setDraft] = useState(() => tracker().draft);
  const [errors, setErrors] = useState<Partial<Record<FieldKey, string>>>({});
  const [serverErrors, setServerErrors] = useState<Partial<Record<Group, string>>>({});

  const timerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const onSaveStateChangeRef = useRef(onSaveStateChange);
  onSaveStateChangeRef.current = onSaveStateChange;

  const clearTimer = () => {
    if (timerRef.current) clearTimeout(timerRef.current);
    timerRef.current = null;
  };

  const commitOverrides = () => {
    clearTimer();
    const tr = tracker();
    if (tr.running) return hold(api, held, tr);

    const res = validateNumericDraft(tr.draft);
    if (!res.ok) {
      setErrors((prev) => ({
        ...res.errors,
        ...(prev.system_prompt ? { system_prompt: prev.system_prompt } : {}),
      }));
      return;
    }

    setErrors((prev) => (prev.system_prompt ? { system_prompt: prev.system_prompt } : {}));

    // Edits made while a reset is in flight wait for its outcome.
    if (tr.resetting || !numericDirty(tr)) return;
    if (sameOverrides(res.normalized, numericBaseline(tr))) {
      if (tr.sent.numeric === undefined) clearNumericDirty(tr);
      return;
    }
    send(held, tr, { inference_overrides: res.normalized });
  };

  const commitSystemPrompt = () => {
    const tr = tracker();
    if (tr.running) return hold(api, held, tr);
    const vPrompt = validateSystemPrompt(tr.draft.system_prompt);
    if (!vPrompt.ok) {
      setErrors((prev) => ({ ...prev, system_prompt: vPrompt.error }));
      return;
    }
    setErrors((prev) => {
      if (!prev.system_prompt) return prev;
      const copy = { ...prev };
      delete copy.system_prompt;
      return copy;
    });
    if (tr.resetting || !tr.dirty.system_prompt) return;
    const nextVal = vPrompt.value ?? null;
    if (nextVal === promptBaseline(tr)) {
      if (tr.sent.prompt === undefined) tr.dirty.system_prompt = false;
      return;
    }
    send(held, tr, { system_prompt: nextVal });
  };

  /** The panel stops showing this chat: what is not sent yet goes now, or after the reply if one is running. */
  const leave = (tr: Tracker) => {
    if (tr.running || isHeld(held, tr)) return hold(api, held, tr);
    const patch = pendingPatch(tr);
    if (Object.keys(patch).length > 0) send(held, tr, patch);
  };

  useImperativeHandle(ref, () => ({
    beginReset: () => {
      clearTimer();
      const tr = tracker();
      Object.assign(tr, {
        resetting: true,
        draft: EMPTY_DRAFT,
        dirty: { ...EMPTY_DIRTY },
        seq: { numeric: tr.seq.numeric + 1, prompt: tr.seq.prompt + 1 },
        sent: {},
        failed: {},
      });
      // The reset discards what was waiting for the reply to end.
      if (isHeld(held, tr)) held.delete(tr.session.id);
      setDraft(tr.draft);
      setErrors({});
      setServerErrors({});
      // The saves made before the reset no longer report their outcome.
      onSaveStateChangeRef.current?.("idle");
      return (ok) => {
        // A closed panel still holding edits needs the outcome: they are saved on top of it.
        if (!tr.view && !isHeld(held, tr)) return;
        tr.resetting = false;
        if (ok) tr.session = { ...tr.session, inference_overrides: undefined, system_prompt: undefined };
        // Fields not touched since the click show the outcome; the others are saved on top of it.
        const next = serverDraft(tr.session);
        for (const f of Object.keys(next) as FieldKey[]) if (tr.dirty[f]) next[f] = tr.draft[f];
        tr.draft = next;
        tr.view?.setDraft(next);
        tr.view?.commit();
        tr.wake?.();
      };
    },
  }));

  // Re-sync only clean fields whenever persisted server overrides update within the same session.
  useEffect(() => {
    const tr = tracker();
    if (tr.session.id !== session.id || tr.resetting) return;
    const server: Draft = {
      temperature: serverTemp,
      top_p: serverTopP,
      max_tokens: serverMaxTokens,
      context: serverContext,
      system_prompt: serverSystemPrompt,
    };
    setDraft(followServer(tr, server));
  }, [session.id, serverTemp, serverTopP, serverMaxTokens, serverContext, serverSystemPrompt]);

  // Flush valid pending edits on session switch and unmount, then show the new session (with its held edits).
  // Keyed strictly on session.id.
  useEffect(() => {
    if (tracker().session.id !== session.id) {
      const next = held.get(session.id) ?? createTracker(session, running, onPatch);
      Object.assign(next, { session, running, onPatch });
      if (!next.resetting) followServer(next, serverDraft(session));
      trackerRef.current = next;
      setDraft(next.draft);
      setErrors({});
      setServerErrors({});
    }
    const tr = tracker();
    tr.view = {
      setDraft,
      setServerErrors,
      notify: (state) => onSaveStateChangeRef.current?.(state),
      commit: () => {
        commitOverrides();
        commitSystemPrompt();
      },
    };
    tr.announced = false;
    if (isHeld(held, tr)) tr.view.notify("saving");
    return () => {
      clearTimer();
      tr.view = null;
      leave(tr);
      // Gone fields will not report an outcome: do not leave the badge on "Saving".
      if (hasSent(tr) || isHeld(held, tr)) onSaveStateChangeRef.current?.("idle");
    };
  }, [session.id]);

  // A reply starting over an unsent edit (the field may still have the focus) holds it; a reply ending saves it.
  useEffect(() => {
    const tr = tracker();
    if (tr.session.id !== session.id) return;
    if (running) hold(api, held, tr);
    else tr.wake?.();
  }, [running, session.id]);

  const edit = (field: FieldKey, value: string) => {
    const tr = tracker();
    tr.dirty[field] = true;
    tr.draft = { ...tr.draft, [field]: value };
    setDraft(tr.draft);
  };

  const scheduleOverrides = () => {
    clearTimer();
    timerRef.current = setTimeout(commitOverrides, 300);
  };

  const editNumber = (field: NumericFieldKey, value: string) => {
    edit(field, value);
    const validate =
      field === "temperature" ? validateTemperature : field === "top_p" ? validateTopP : validatePositiveInt;
    const res = validate(value);
    setErrors((prev) => ({ ...prev, [field]: res.ok ? undefined : res.error }));
    if (res.ok) scheduleOverrides();
  };

  const commitOnEnter = (e: React.KeyboardEvent) => {
    if (e.key === "Enter") commitOverrides();
  };

  const isSimple = mode === "simple";
  const parsedTemp = validateTemperature(draft.temperature);
  const sliderTemp =
    parsedTemp.ok && parsedTemp.value !== undefined ? parsedTemp.value : (profile?.params.temperature ?? 0.7);
  const sliderPct = Math.max(0, Math.min(100, (sliderTemp / TEMP_MAX) * 100));

  const tempLabel = isSimple ? t("chat.creativita") : t("chat.temperatura");
  const promptLabel = isSimple ? t("chat.istruzioni_personalizzate") : t("chat.prompt_di_sistema");

  const tempPlaceholder = profile?.params.temperature !== undefined ? String(profile.params.temperature) : "0.7";
  const topPPlaceholder = profile?.params.top_p !== undefined ? String(profile.params.top_p) : "0.95";
  const maxTokensPlaceholder = profile?.params.max_tokens !== undefined ? String(profile.params.max_tokens) : "4096";
  const contextPlaceholder = profile?.params.context !== undefined ? String(profile.params.context) : "32768";
  const promptPlaceholder = agent?.system_prompt?.trim()
    ? agent.system_prompt.trim().slice(0, 120)
    : t("chat.prompt_di_sistema_placeholder");

  const technicalFields = (
    <>
      <div className="ws-ctrl-grid">
        <div className="ws-ctrl-field">
          <label className="ws-ctrl-label" htmlFor={`${idPrefix}-top-p`}>
            {t("chat.top_p")}
          </label>
          <input
            id={`${idPrefix}-top-p`}
            aria-invalid={errors.top_p ? true : undefined}
            className="input ws-ctrl-num mono"
            type="number"
            min={TOP_P_MIN}
            max={TOP_P_MAX}
            step={0.05}
            placeholder={topPPlaceholder}
            value={draft.top_p}
            disabled={running}
            onChange={(e) => editNumber("top_p", e.target.value)}
            onBlur={commitOverrides}
            onKeyDown={commitOnEnter}
          />
          {errors.top_p && (
            <span className="field-error" role="alert">
              {errors.top_p}
            </span>
          )}
        </div>

        <div className="ws-ctrl-field">
          <label className="ws-ctrl-label" htmlFor={`${idPrefix}-max-tokens`}>
            {t("chat.max_token")}
          </label>
          <input
            id={`${idPrefix}-max-tokens`}
            aria-invalid={errors.max_tokens ? true : undefined}
            className="input ws-ctrl-num mono"
            type="number"
            min={1}
            step={256}
            placeholder={maxTokensPlaceholder}
            value={draft.max_tokens}
            disabled={running}
            onChange={(e) => editNumber("max_tokens", e.target.value)}
            onBlur={commitOverrides}
            onKeyDown={commitOnEnter}
          />
          {errors.max_tokens && (
            <span className="field-error" role="alert">
              {errors.max_tokens}
            </span>
          )}
        </div>
      </div>

      <div className="ws-ctrl-field">
        <label className="ws-ctrl-label" htmlFor={`${idPrefix}-context`}>
          {t("chat.lunghezza_contesto")}
        </label>
        <input
          id={`${idPrefix}-context`}
          aria-invalid={errors.context ? true : undefined}
          className="input ws-ctrl-num mono"
          type="number"
          min={1}
          step={1024}
          placeholder={contextPlaceholder}
          value={draft.context}
          disabled={running}
          onChange={(e) => editNumber("context", e.target.value)}
          onBlur={commitOverrides}
          onKeyDown={commitOnEnter}
        />
        {errors.context && (
          <span className="field-error" role="alert">
            {errors.context}
          </span>
        )}
      </div>
    </>
  );

  const systemPromptField = (
    <div className="ws-ctrl-field">
      <label className="ws-ctrl-label" htmlFor={`${idPrefix}-system-prompt`}>
        {promptLabel}
      </label>
      {isSimple && <p className="ws-ctrl-helper">{t("chat.istruzioni_personalizzate_hint")}</p>}
      <textarea
        id={`${idPrefix}-system-prompt`}
        aria-invalid={errors.system_prompt ? true : undefined}
        className="input ws-ctrl-textarea"
        rows={3}
        maxLength={MAX_SYSTEM_PROMPT_CHARS + 100}
        placeholder={promptPlaceholder}
        value={draft.system_prompt}
        disabled={running}
        onChange={(e) => {
          const v = e.target.value;
          edit("system_prompt", v);
          const res = validateSystemPrompt(v);
          setErrors((prev) => ({ ...prev, system_prompt: res.ok ? undefined : res.error }));
        }}
        onBlur={commitSystemPrompt}
      />
      {errors.system_prompt && (
        <span className="field-error" role="alert">
          {errors.system_prompt}
        </span>
      )}
    </div>
  );

  return (
    <div className="ws-ctrl-fields">
      <div className="ws-ctrl-field">
        <label className="ws-ctrl-label" htmlFor={`${idPrefix}-temp`}>
          {tempLabel}
        </label>
        <div className="ws-ctrl-slider-row">
          <input
            id={`${idPrefix}-temp-range`}
            aria-label={tempLabel}
            className="ws-ctrl-range"
            type="range"
            min={TEMP_MIN}
            max={TEMP_MAX}
            step={0.1}
            value={sliderTemp}
            disabled={running}
            style={{ "--slider-pct": `${sliderPct}%` } as React.CSSProperties}
            onChange={(e) => {
              edit("temperature", e.target.value);
              scheduleOverrides();
            }}
            onPointerUp={(e) => {
              edit("temperature", (e.target as HTMLInputElement).value);
              commitOverrides();
            }}
          />
          <input
            id={`${idPrefix}-temp`}
            aria-label={tempLabel}
            aria-invalid={errors.temperature ? true : undefined}
            className="input ws-ctrl-num ws-ctrl-temp-input mono"
            type="number"
            min={TEMP_MIN}
            max={TEMP_MAX}
            step={0.1}
            placeholder={tempPlaceholder}
            value={draft.temperature}
            disabled={running}
            onChange={(e) => editNumber("temperature", e.target.value)}
            onBlur={commitOverrides}
            onKeyDown={commitOnEnter}
          />
        </div>
        {isSimple && <p className="ws-ctrl-helper">{t("chat.creativita_hint")}</p>}
        {errors.temperature && (
          <span className="field-error" role="alert">
            {errors.temperature}
          </span>
        )}
      </div>

      {isSimple ? (
        <>
          {systemPromptField}
          <details className="ws-tech-params" data-testid="conv-technical-params">
            <summary className="ws-tech-summary">{t("chat.parametri_tecnici_campionamento")}</summary>
            <div className="ws-tech-body">{technicalFields}</div>
          </details>
        </>
      ) : (
        <>
          {technicalFields}
          {systemPromptField}
        </>
      )}

      {running && <span className="faint text-xs">{t("chat.controlli_bloccati_in_esecuzione")}</span>}
      {[...new Set(Object.values(serverErrors).filter(Boolean))].map((message) => (
        <span key={message} className="field-error" role="alert">
          {message}
        </span>
      ))}
    </div>
  );
}
