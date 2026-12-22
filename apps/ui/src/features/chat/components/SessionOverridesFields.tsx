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

type FieldKey = "temperature" | "top_p" | "max_tokens" | "context" | "system_prompt";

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
  onPatch,
}: {
  session: Session;
  profile: InferenceProfile | null;
  agent: AgentProfile | null;
  running: boolean;
  idPrefix: string;
  onPatch: (patch: SessionPatchInput) => Promise<unknown> | void;
}) {
  const [tempText, setTempText] = useState(() => numStr(session.inference_overrides?.temperature));
  const [topPText, setTopPText] = useState(() => numStr(session.inference_overrides?.top_p));
  const [maxTokensText, setMaxTokensText] = useState(() => numStr(session.inference_overrides?.max_tokens));
  const [contextText, setContextText] = useState(() => numStr(session.inference_overrides?.context));
  const [systemPromptText, setSystemPromptText] = useState(() => session.system_prompt ?? "");
  const [errors, setErrors] = useState<Partial<Record<FieldKey, string>>>({});
  const [serverError, setServerError] = useState<string | null>(null);
  const timerRef = useRef<ReturnType<typeof setTimeout> | null>(null);

  const serverTemp = numStr(session.inference_overrides?.temperature);
  const serverTopP = numStr(session.inference_overrides?.top_p);
  const serverMaxTokens = numStr(session.inference_overrides?.max_tokens);
  const serverContext = numStr(session.inference_overrides?.context);
  const serverSystemPrompt = session.system_prompt ?? "";

  // Re-sync local draft state whenever the active session or persisted server overrides change.
  useEffect(() => {
    setTempText(serverTemp);
    setTopPText(serverTopP);
    setMaxTokensText(serverMaxTokens);
    setContextText(serverContext);
    setSystemPromptText(serverSystemPrompt);
    setErrors({});
    setServerError(null);
  }, [session.id, serverTemp, serverTopP, serverMaxTokens, serverContext, serverSystemPrompt]);

  useEffect(
    () => () => {
      if (timerRef.current) clearTimeout(timerRef.current);
    },
    [],
  );

  const commitOverrides = (next: {
    tempText: string;
    topPText: string;
    maxTokensText: string;
    contextText: string;
  }) => {
    if (running) return;
    const vTemp = validateTemperature(next.tempText);
    const vTopP = validateTopP(next.topPText);
    const vMax = validatePositiveInt(next.maxTokensText);
    const vCtx = validatePositiveInt(next.contextText);

    const nextErrors: Partial<Record<FieldKey, string>> = {};
    if (!vTemp.ok) nextErrors.temperature = vTemp.error;
    if (!vTopP.ok) nextErrors.top_p = vTopP.error;
    if (!vMax.ok) nextErrors.max_tokens = vMax.error;
    if (!vCtx.ok) nextErrors.context = vCtx.error;

    setErrors((prev) => ({
      ...nextErrors,
      ...(prev.system_prompt ? { system_prompt: prev.system_prompt } : {}),
    }));
    if (Object.keys(nextErrors).length > 0) return;

    const payload: InferenceOverrides = {};
    if (vTemp.ok && vTemp.value !== undefined) payload.temperature = vTemp.value;
    if (vTopP.ok && vTopP.value !== undefined) payload.top_p = vTopP.value;
    if (vMax.ok && vMax.value !== undefined) payload.max_tokens = vMax.value;
    if (vCtx.ok && vCtx.value !== undefined) payload.context = vCtx.value;

    const normalized = Object.keys(payload).length > 0 ? payload : undefined;
    if (sameOverrides(normalized, session.inference_overrides)) return;

    setServerError(null);
    Promise.resolve(onPatch({ inference_overrides: normalized ?? null })).catch((e) => {
      setServerError(errorMessage(e));
    });
  };

  const commitSystemPrompt = (nextPrompt: string) => {
    if (running) return;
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
    const currentVal = session.system_prompt?.trim() ? session.system_prompt : null;
    if (nextVal === currentVal) return;

    setServerError(null);
    Promise.resolve(onPatch({ system_prompt: nextVal })).catch((e) => {
      setServerError(errorMessage(e));
    });
  };

  const scheduleOverrides = (next: {
    tempText: string;
    topPText: string;
    maxTokensText: string;
    contextText: string;
  }) => {
    if (timerRef.current) clearTimeout(timerRef.current);
    timerRef.current = setTimeout(() => commitOverrides(next), 300);
  };

  const defaultTemp = agent?.inference_overrides?.temperature ?? profile?.params.temperature;
  const defaultTopP = agent?.inference_overrides?.top_p ?? profile?.params.top_p;
  const defaultMaxTokens = agent?.inference_overrides?.max_tokens ?? profile?.params.max_tokens;
  const defaultContext = agent?.inference_overrides?.context ?? profile?.params.context;

  const parsedTemp = validateTemperature(tempText);
  const sliderTemp = parsedTemp.ok && parsedTemp.value !== undefined ? parsedTemp.value : (defaultTemp ?? 0.7);
  const sliderPct = Math.max(0, Math.min(100, (sliderTemp / TEMP_MAX) * 100));

  const tempPlaceholder = defaultTemp !== undefined ? String(defaultTemp) : "0.7";
  const topPPlaceholder = defaultTopP !== undefined ? String(defaultTopP) : "0.95";
  const maxTokensPlaceholder = defaultMaxTokens !== undefined ? String(defaultMaxTokens) : "4096";
  const contextPlaceholder = defaultContext !== undefined ? String(defaultContext) : "32768";
  const promptPlaceholder = agent?.system_prompt?.trim()
    ? agent.system_prompt.trim().slice(0, 120)
    : t("chat.prompt_di_sistema_placeholder");

  return (
    <div className="ws-ctrl-fields">
      <div className="ws-ctrl-field">
        <label className="ws-ctrl-label" htmlFor={`${idPrefix}-temp`}>
          {t("chat.temperatura")}
        </label>
        <div className="ws-ctrl-slider-row">
          <input
            id={`${idPrefix}-temp-range`}
            aria-label={t("chat.temperatura")}
            className="ws-ctrl-range"
            type="range"
            min={TEMP_MIN}
            max={TEMP_MAX}
            step={0.1}
            value={sliderTemp}
            disabled={running}
            style={{ "--slider-pct": `${sliderPct}%` } as React.CSSProperties}
            onChange={(e) => {
              const v = e.target.value;
              setTempText(v);
              scheduleOverrides({ tempText: v, topPText, maxTokensText, contextText });
            }}
            onPointerUp={(e) => {
              if (timerRef.current) clearTimeout(timerRef.current);
              commitOverrides({ tempText: (e.target as HTMLInputElement).value, topPText, maxTokensText, contextText });
            }}
          />
          <input
            id={`${idPrefix}-temp`}
            aria-label={t("chat.temperatura")}
            aria-invalid={errors.temperature ? true : undefined}
            className="input ws-ctrl-num ws-ctrl-temp-input mono"
            type="number"
            min={TEMP_MIN}
            max={TEMP_MAX}
            step={0.1}
            placeholder={tempPlaceholder}
            value={tempText}
            disabled={running}
            onChange={(e) => {
              const v = e.target.value;
              setTempText(v);
              const res = validateTemperature(v);
              setErrors((prev) => ({ ...prev, temperature: res.ok ? undefined : res.error }));
              if (res.ok) scheduleOverrides({ tempText: v, topPText, maxTokensText, contextText });
            }}
            onBlur={() => {
              if (timerRef.current) clearTimeout(timerRef.current);
              commitOverrides({ tempText, topPText, maxTokensText, contextText });
            }}
            onKeyDown={(e) => {
              if (e.key === "Enter") {
                if (timerRef.current) clearTimeout(timerRef.current);
                commitOverrides({ tempText, topPText, maxTokensText, contextText });
              }
            }}
          />
        </div>
        {errors.temperature && (
          <span className="field-error" role="alert">
            {errors.temperature}
          </span>
        )}
      </div>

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
            disabled={running}
            onChange={(e) => {
              const v = e.target.value;
              setTopPText(v);
              const res = validateTopP(v);
              setErrors((prev) => ({ ...prev, top_p: res.ok ? undefined : res.error }));
              if (res.ok) scheduleOverrides({ tempText, topPText: v, maxTokensText, contextText });
            }}
            onBlur={() => {
              if (timerRef.current) clearTimeout(timerRef.current);
              commitOverrides({ tempText, topPText, maxTokensText, contextText });
            }}
            onKeyDown={(e) => {
              if (e.key === "Enter") {
                if (timerRef.current) clearTimeout(timerRef.current);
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
            disabled={running}
            onChange={(e) => {
              const v = e.target.value;
              setMaxTokensText(v);
              const res = validatePositiveInt(v);
              setErrors((prev) => ({ ...prev, max_tokens: res.ok ? undefined : res.error }));
              if (res.ok) scheduleOverrides({ tempText, topPText, maxTokensText: v, contextText });
            }}
            onBlur={() => {
              if (timerRef.current) clearTimeout(timerRef.current);
              commitOverrides({ tempText, topPText, maxTokensText, contextText });
            }}
            onKeyDown={(e) => {
              if (e.key === "Enter") {
                if (timerRef.current) clearTimeout(timerRef.current);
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
          disabled={running}
          onChange={(e) => {
            const v = e.target.value;
            setContextText(v);
            const res = validatePositiveInt(v);
            setErrors((prev) => ({ ...prev, context: res.ok ? undefined : res.error }));
            if (res.ok) scheduleOverrides({ tempText, topPText, maxTokensText, contextText: v });
          }}
          onBlur={() => {
            if (timerRef.current) clearTimeout(timerRef.current);
            commitOverrides({ tempText, topPText, maxTokensText, contextText });
          }}
          onKeyDown={(e) => {
            if (e.key === "Enter") {
              if (timerRef.current) clearTimeout(timerRef.current);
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

      <div className="ws-ctrl-field">
        <label className="ws-ctrl-label" htmlFor={`${idPrefix}-system-prompt`}>
          {t("chat.prompt_di_sistema")}
        </label>
        <textarea
          id={`${idPrefix}-system-prompt`}
          aria-invalid={errors.system_prompt ? true : undefined}
          className="input ws-ctrl-textarea"
          rows={3}
          maxLength={MAX_SYSTEM_PROMPT_CHARS + 100}
          placeholder={promptPlaceholder}
          value={systemPromptText}
          disabled={running}
          onChange={(e) => {
            const v = e.target.value;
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

      {running && <span className="faint text-xs">{t("chat.controlli_bloccati_in_esecuzione")}</span>}
      {serverError && (
        <span className="field-error" role="alert">
          {serverError}
        </span>
      )}
    </div>
  );
}
