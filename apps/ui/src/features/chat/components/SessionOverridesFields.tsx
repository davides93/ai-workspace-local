import { useEffect, useRef, useState } from "react";
import type {
  AgentProfile,
  InferenceOverrides,
  InferenceProfile,
  Session,
  SessionPatchInput,
} from "../../../shared/api/types";
import { t } from "../../../shared/i18n";
import { errorMessage } from "../../../shared/lib/errors";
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

const EMPTY_DIRTY: Record<FieldKey, boolean> = {
  temperature: false,
  top_p: false,
  max_tokens: false,
  context: false,
  system_prompt: false,
};

function numStr(v?: number): string {
  return v === undefined ? "" : String(v);
}

function sameOverrides(a?: InferenceOverrides, b?: InferenceOverrides): boolean {
  return (
    a?.temperature === b?.temperature &&
    a?.top_p === b?.top_p &&
    a?.max_tokens === b?.max_tokens &&
    a?.context === b?.context
  );
}

interface DraftSnapshot {
  tempText: string;
  topPText: string;
  maxTokensText: string;
  contextText: string;
  systemPromptText: string;
}

function validateNumericDraft(draft: Pick<DraftSnapshot, "tempText" | "topPText" | "maxTokensText" | "contextText">) {
  const vTemp = validateTemperature(draft.tempText);
  const vTopP = validateTopP(draft.topPText);
  const vMax = validatePositiveInt(draft.maxTokensText);
  const vCtx = validatePositiveInt(draft.contextText);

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

  const normalized = Object.keys(payload).length > 0 ? payload : undefined;
  return { ok: true as const, normalized };
}

/**
 * Shared editable sampling & system prompt override fields used in both the Developer Inspector
 * (`Session controls`) and Simple mode's `ConversationOptions` (`Advanced parameters` disclosure).
 */
export function SessionOverridesFields({
  session,
  profile,
  agent,
  running,
  idPrefix,
  mode = "developer",
  resetTick = 0,
  onPatch,
  onSaveStateChange,
}: {
  session: Session;
  profile: InferenceProfile | null;
  agent: AgentProfile | null;
  running: boolean;
  idPrefix: string;
  mode?: "developer" | "simple";
  /** Incremented by parent reset actions to clear local dirty flags and re-sync from server. */
  resetTick?: number;
  onPatch: (patch: SessionPatchInput) => Promise<unknown> | void;
  onSaveStateChange?: (state: SaveFeedbackState) => void;
}) {
  const serverTemp = numStr(session.inference_overrides?.temperature);
  const serverTopP = numStr(session.inference_overrides?.top_p);
  const serverMaxTokens = numStr(session.inference_overrides?.max_tokens);
  const serverContext = numStr(session.inference_overrides?.context);
  const serverSystemPrompt = session.system_prompt ?? "";

  const [tempText, setTempText] = useState(serverTemp);
  const [topPText, setTopPText] = useState(serverTopP);
  const [maxTokensText, setMaxTokensText] = useState(serverMaxTokens);
  const [contextText, setContextText] = useState(serverContext);
  const [systemPromptText, setSystemPromptText] = useState(serverSystemPrompt);
  const [errors, setErrors] = useState<Partial<Record<FieldKey, string>>>({});
  const [serverError, setServerError] = useState<string | null>(null);
  const [savingNumeric, setSavingNumeric] = useState(false);
  const [savingPrompt, setSavingPrompt] = useState(false);

  const timerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const dirtyRef = useRef<Record<FieldKey, boolean>>({ ...EMPTY_DIRTY });
  const draftRef = useRef<DraftSnapshot>({
    tempText: serverTemp,
    topPText: serverTopP,
    maxTokensText: serverMaxTokens,
    contextText: serverContext,
    systemPromptText: serverSystemPrompt,
  });
  const dispatchedRef = useRef<{ numeric?: string; prompt?: string | null }>({});
  const mountedRef = useRef(true);
  const onSaveStateChangeRef = useRef(onSaveStateChange);
  onSaveStateChangeRef.current = onSaveStateChange;

  // Keep session/onPatch pinned to the active session.id until the session-switch cleanup flushes.
  const sessionRef = useRef({ session, running, onPatch });
  if (sessionRef.current.session.id === session.id) {
    sessionRef.current = { session, running, onPatch };
  }

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  // Re-sync only clean fields whenever persisted server overrides update within the same session.
  useEffect(() => {
    if (sessionRef.current.session.id !== session.id) return;
    if (!dirtyRef.current.temperature) {
      setTempText(serverTemp);
      draftRef.current.tempText = serverTemp;
    }
    if (!dirtyRef.current.top_p) {
      setTopPText(serverTopP);
      draftRef.current.topPText = serverTopP;
    }
    if (!dirtyRef.current.max_tokens) {
      setMaxTokensText(serverMaxTokens);
      draftRef.current.maxTokensText = serverMaxTokens;
    }
    if (!dirtyRef.current.context) {
      setContextText(serverContext);
      draftRef.current.contextText = serverContext;
    }
    if (!dirtyRef.current.system_prompt) {
      setSystemPromptText(serverSystemPrompt);
      draftRef.current.systemPromptText = serverSystemPrompt;
    }
  }, [session.id, serverTemp, serverTopP, serverMaxTokens, serverContext, serverSystemPrompt]);

  // Clear local drafts and dirty flags when a parent reset completes.
  const lastResetTickRef = useRef(resetTick);
  useEffect(() => {
    if (resetTick === lastResetTickRef.current) return;
    lastResetTickRef.current = resetTick;
    if (timerRef.current) {
      clearTimeout(timerRef.current);
      timerRef.current = null;
    }
    dirtyRef.current = { ...EMPTY_DIRTY };
    dispatchedRef.current = {};
    draftRef.current = {
      tempText: serverTemp,
      topPText: serverTopP,
      maxTokensText: serverMaxTokens,
      contextText: serverContext,
      systemPromptText: serverSystemPrompt,
    };
    setTempText(serverTemp);
    setTopPText(serverTopP);
    setMaxTokensText(serverMaxTokens);
    setContextText(serverContext);
    setSystemPromptText(serverSystemPrompt);
    setErrors({});
    setServerError(null);
  }, [resetTick, serverTemp, serverTopP, serverMaxTokens, serverContext, serverSystemPrompt]);

  // Flush valid pending edits on session switch and unmount, then reset state for the new session.
  // biome-ignore lint/correctness/useExhaustiveDependencies: flush/reset is keyed strictly on session.id.
  useEffect(() => {
    if (sessionRef.current.session.id !== session.id) {
      sessionRef.current = { session, running, onPatch };
      dirtyRef.current = { ...EMPTY_DIRTY };
      dispatchedRef.current = {};
      draftRef.current = {
        tempText: serverTemp,
        topPText: serverTopP,
        maxTokensText: serverMaxTokens,
        contextText: serverContext,
        systemPromptText: serverSystemPrompt,
      };
      setTempText(serverTemp);
      setTopPText(serverTopP);
      setMaxTokensText(serverMaxTokens);
      setContextText(serverContext);
      setSystemPromptText(serverSystemPrompt);
      setErrors({});
      setServerError(null);
      setSavingNumeric(false);
      setSavingPrompt(false);
    }

    return () => {
      const hadTimer = timerRef.current !== null;
      if (timerRef.current) {
        clearTimeout(timerRef.current);
        timerRef.current = null;
      }

      const prev = sessionRef.current;
      if (prev.running) return;

      const dirty = dirtyRef.current;
      const draft = draftRef.current;
      const patch: SessionPatchInput = {};

      const numericDirty = hadTimer || dirty.temperature || dirty.top_p || dirty.max_tokens || dirty.context;
      if (numericDirty) {
        const res = validateNumericDraft(draft);
        if (res.ok && !sameOverrides(res.normalized, prev.session.inference_overrides)) {
          const nextValue = res.normalized ?? null;
          const key = JSON.stringify(nextValue);
          if (dispatchedRef.current.numeric !== key) {
            patch.inference_overrides = nextValue;
            dispatchedRef.current.numeric = key;
          }
        }
      }

      if (dirty.system_prompt) {
        const vPrompt = validateSystemPrompt(draft.systemPromptText);
        if (vPrompt.ok) {
          const nextVal = vPrompt.value ?? null;
          const currentVal = prev.session.system_prompt?.trim() ? prev.session.system_prompt : null;
          if (nextVal !== currentVal && dispatchedRef.current.prompt !== nextVal) {
            patch.system_prompt = nextVal;
            dispatchedRef.current.prompt = nextVal;
          }
        }
      }

      if (Object.keys(patch).length > 0) {
        Promise.resolve(prev.onPatch(patch)).catch(() => {});
      }
    };
  }, [session.id]);

  const commitOverrides = (next: {
    tempText: string;
    topPText: string;
    maxTokensText: string;
    contextText: string;
  }) => {
    const activeSession = sessionRef.current.session;
    if (sessionRef.current.running) return;

    const res = validateNumericDraft(next);
    if (!res.ok) {
      setErrors((prev) => ({
        ...res.errors,
        ...(prev.system_prompt ? { system_prompt: prev.system_prompt } : {}),
      }));
      return;
    }

    setErrors((prev) => (prev.system_prompt ? { system_prompt: prev.system_prompt } : {}));

    if (sameOverrides(res.normalized, activeSession.inference_overrides)) {
      if (draftRef.current.tempText === next.tempText) dirtyRef.current.temperature = false;
      if (draftRef.current.topPText === next.topPText) dirtyRef.current.top_p = false;
      if (draftRef.current.maxTokensText === next.maxTokensText) dirtyRef.current.max_tokens = false;
      if (draftRef.current.contextText === next.contextText) dirtyRef.current.context = false;
      return;
    }

    const nextValue = res.normalized ?? null;
    dispatchedRef.current.numeric = JSON.stringify(nextValue);
    setServerError(null);
    setSavingNumeric(true);
    onSaveStateChangeRef.current?.("saving");

    const committedSessionId = activeSession.id;
    Promise.resolve(sessionRef.current.onPatch({ inference_overrides: nextValue }))
      .then(() => {
        if (!mountedRef.current || sessionRef.current.session.id !== committedSessionId) return;
        if (draftRef.current.tempText === next.tempText) dirtyRef.current.temperature = false;
        if (draftRef.current.topPText === next.topPText) dirtyRef.current.top_p = false;
        if (draftRef.current.maxTokensText === next.maxTokensText) dirtyRef.current.max_tokens = false;
        if (draftRef.current.contextText === next.contextText) dirtyRef.current.context = false;
        setSavingNumeric(false);
        onSaveStateChangeRef.current?.("saved");
      })
      .catch((e) => {
        if (!mountedRef.current || sessionRef.current.session.id !== committedSessionId) return;
        setSavingNumeric(false);
        setServerError(errorMessage(e));
        onSaveStateChangeRef.current?.("error");
      });
  };

  const commitSystemPrompt = (nextPrompt: string) => {
    const activeSession = sessionRef.current.session;
    if (sessionRef.current.running) return;
    const vPrompt = validateSystemPrompt(nextPrompt);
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
    const nextVal = vPrompt.value ?? null;
    const currentVal = activeSession.system_prompt?.trim() ? activeSession.system_prompt : null;
    if (nextVal === currentVal) {
      if (draftRef.current.systemPromptText === nextPrompt) dirtyRef.current.system_prompt = false;
      return;
    }

    dispatchedRef.current.prompt = nextVal;
    setServerError(null);
    setSavingPrompt(true);
    onSaveStateChangeRef.current?.("saving");

    const committedSessionId = activeSession.id;
    Promise.resolve(sessionRef.current.onPatch({ system_prompt: nextVal }))
      .then(() => {
        if (!mountedRef.current || sessionRef.current.session.id !== committedSessionId) return;
        if (draftRef.current.systemPromptText === nextPrompt) dirtyRef.current.system_prompt = false;
        setSavingPrompt(false);
        onSaveStateChangeRef.current?.("saved");
      })
      .catch((e) => {
        if (!mountedRef.current || sessionRef.current.session.id !== committedSessionId) return;
        setSavingPrompt(false);
        setServerError(errorMessage(e));
        onSaveStateChangeRef.current?.("error");
      });
  };

  const scheduleOverrides = (next: {
    tempText: string;
    topPText: string;
    maxTokensText: string;
    contextText: string;
  }) => {
    if (timerRef.current) clearTimeout(timerRef.current);
    timerRef.current = setTimeout(() => {
      timerRef.current = null;
      commitOverrides(next);
    }, 300);
  };

  const isSimple = mode === "simple";
  const numericDisabled = running || savingNumeric;
  const promptDisabled = running || savingPrompt;

  const parsedTemp = validateTemperature(tempText);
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
            value={topPText}
            disabled={numericDisabled}
            onChange={(e) => {
              const v = e.target.value;
              dirtyRef.current.top_p = true;
              dispatchedRef.current.numeric = undefined;
              draftRef.current.topPText = v;
              setTopPText(v);
              const res = validateTopP(v);
              setErrors((prev) => ({ ...prev, top_p: res.ok ? undefined : res.error }));
              if (res.ok) scheduleOverrides({ tempText, topPText: v, maxTokensText, contextText });
            }}
            onBlur={() => {
              if (timerRef.current) {
                clearTimeout(timerRef.current);
                timerRef.current = null;
              }
              commitOverrides({ tempText, topPText, maxTokensText, contextText });
            }}
            onKeyDown={(e) => {
              if (e.key === "Enter") {
                if (timerRef.current) {
                  clearTimeout(timerRef.current);
                  timerRef.current = null;
                }
                commitOverrides({ tempText, topPText, maxTokensText, contextText });
              }
            }}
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
            value={maxTokensText}
            disabled={numericDisabled}
            onChange={(e) => {
              const v = e.target.value;
              dirtyRef.current.max_tokens = true;
              dispatchedRef.current.numeric = undefined;
              draftRef.current.maxTokensText = v;
              setMaxTokensText(v);
              const res = validatePositiveInt(v);
              setErrors((prev) => ({ ...prev, max_tokens: res.ok ? undefined : res.error }));
              if (res.ok) scheduleOverrides({ tempText, topPText, maxTokensText: v, contextText });
            }}
            onBlur={() => {
              if (timerRef.current) {
                clearTimeout(timerRef.current);
                timerRef.current = null;
              }
              commitOverrides({ tempText, topPText, maxTokensText, contextText });
            }}
            onKeyDown={(e) => {
              if (e.key === "Enter") {
                if (timerRef.current) {
                  clearTimeout(timerRef.current);
                  timerRef.current = null;
                }
                commitOverrides({ tempText, topPText, maxTokensText, contextText });
              }
            }}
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
          value={contextText}
          disabled={numericDisabled}
          onChange={(e) => {
            const v = e.target.value;
            dirtyRef.current.context = true;
            dispatchedRef.current.numeric = undefined;
            draftRef.current.contextText = v;
            setContextText(v);
            const res = validatePositiveInt(v);
            setErrors((prev) => ({ ...prev, context: res.ok ? undefined : res.error }));
            if (res.ok) scheduleOverrides({ tempText, topPText, maxTokensText, contextText: v });
          }}
          onBlur={() => {
            if (timerRef.current) {
              clearTimeout(timerRef.current);
              timerRef.current = null;
            }
            commitOverrides({ tempText, topPText, maxTokensText, contextText });
          }}
          onKeyDown={(e) => {
            if (e.key === "Enter") {
              if (timerRef.current) {
                clearTimeout(timerRef.current);
                timerRef.current = null;
              }
              commitOverrides({ tempText, topPText, maxTokensText, contextText });
            }
          }}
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
        value={systemPromptText}
        disabled={promptDisabled}
        onChange={(e) => {
          const v = e.target.value;
          dirtyRef.current.system_prompt = true;
          dispatchedRef.current.prompt = undefined;
          draftRef.current.systemPromptText = v;
          setSystemPromptText(v);
          const res = validateSystemPrompt(v);
          setErrors((prev) => ({ ...prev, system_prompt: res.ok ? undefined : res.error }));
        }}
        onBlur={() => commitSystemPrompt(systemPromptText)}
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
            disabled={numericDisabled}
            style={{ "--slider-pct": `${sliderPct}%` } as React.CSSProperties}
            onChange={(e) => {
              const v = e.target.value;
              dirtyRef.current.temperature = true;
              dispatchedRef.current.numeric = undefined;
              draftRef.current.tempText = v;
              setTempText(v);
              scheduleOverrides({ tempText: v, topPText, maxTokensText, contextText });
            }}
            onPointerUp={(e) => {
              if (timerRef.current) {
                clearTimeout(timerRef.current);
                timerRef.current = null;
              }
              const v = (e.target as HTMLInputElement).value;
              draftRef.current.tempText = v;
              commitOverrides({ tempText: v, topPText, maxTokensText, contextText });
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
            value={tempText}
            disabled={numericDisabled}
            onChange={(e) => {
              const v = e.target.value;
              dirtyRef.current.temperature = true;
              dispatchedRef.current.numeric = undefined;
              draftRef.current.tempText = v;
              setTempText(v);
              const res = validateTemperature(v);
              setErrors((prev) => ({ ...prev, temperature: res.ok ? undefined : res.error }));
              if (res.ok) scheduleOverrides({ tempText: v, topPText, maxTokensText, contextText });
            }}
            onBlur={() => {
              if (timerRef.current) {
                clearTimeout(timerRef.current);
                timerRef.current = null;
              }
              commitOverrides({ tempText, topPText, maxTokensText, contextText });
            }}
            onKeyDown={(e) => {
              if (e.key === "Enter") {
                if (timerRef.current) {
                  clearTimeout(timerRef.current);
                  timerRef.current = null;
                }
                commitOverrides({ tempText, topPText, maxTokensText, contextText });
              }
            }}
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
      {serverError && (
        <span className="field-error" role="alert">
          {serverError}
        </span>
      )}
    </div>
  );
}
