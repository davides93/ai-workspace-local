import { useEffect, useRef, useState } from "react";
import type {
  AgentProfile,
  InferenceOverrides,
  InferenceProfile,
  ResponseFormat,
  RuntimeInfo,
  Session,
  SessionPatchInput,
} from "../../../shared/api/types";
import { t } from "../../../shared/i18n";
import { errorMessage } from "../../../shared/lib/errors";
import { Icon, Segmented } from "../../../shared/ui";
import {
  DEFAULT_JSON_SCHEMA_TEMPLATE,
  MAX_SYSTEM_PROMPT_CHARS,
  responseFormatMode,
  type StructuredOutputMode,
  TEMP_MAX,
  TEMP_MIN,
  TOP_P_MAX,
  TOP_P_MIN,
  validatePositiveInt,
  validateResponseFormatSchema,
  validateSystemPrompt,
  validateTemperature,
  validateTopP,
} from "../model/sessionOverrides";

type FieldKey = "temperature" | "top_p" | "max_tokens" | "context" | "system_prompt" | "response_format";

function numStr(v?: number): string {
  return v === undefined ? "" : String(v);
}

function schemaTextFrom(rf?: ResponseFormat | null): string {
  if (rf?.type === "json_schema") {
    try {
      return JSON.stringify(rf.json_schema.schema, null, 2);
    } catch {
      return DEFAULT_JSON_SCHEMA_TEMPLATE;
    }
  }
  return "";
}

/** Equal as JSON: the server may give objects back with their keys in another order. */
function sameJson(a: unknown, b: unknown): boolean {
  if (a === b) return true;
  if (!a || !b || typeof a !== "object" || typeof b !== "object" || Array.isArray(a) !== Array.isArray(b)) return false;
  const left = a as Record<string, unknown>;
  const right = b as Record<string, unknown>;
  const keys = Object.keys(left);
  return keys.length === Object.keys(right).length && keys.every((k) => k in right && sameJson(left[k], right[k]));
}

function parseSchema(text: string): unknown {
  try {
    return JSON.parse(text);
  } catch {
    return undefined;
  }
}

/** "1.0" and "1" are the same number: what was typed is not rewritten for that. */
function sameNumber(typed: string, saved: string): boolean {
  return (typed.trim() ? String(Number(typed)) : "") === saved;
}

function sameOverrides(a?: InferenceOverrides, b?: InferenceOverrides): boolean {
  return (
    a?.temperature === b?.temperature &&
    a?.top_p === b?.top_p &&
    a?.max_tokens === b?.max_tokens &&
    a?.context === b?.context &&
    sameJson(a?.response_format, b?.response_format)
  );
}

/** The two values a save replaces; `null` is "nothing overridden". */
type Saved = Pick<SessionPatchInput, "inference_overrides" | "system_prompt">;

/** What of one chat is not settled with the server. Timers keep the one of the chat they were started in. */
interface Draft {
  id: string;
  /** Fields typed or chosen here that the server has not been seen to hold. */
  dirty: Set<FieldKey>;
  /** The answer format last chosen here; `undefined` leaves the assistant's own. */
  format?: ResponseFormat;
  saved: Saved;
  /** Sent and not answered yet: what a new edit is compared with. */
  sent: Saved;
  seq: Record<keyof Saved, number>;
}

function newDraft(session: Session): Draft {
  return {
    id: session.id,
    dirty: new Set(),
    format: session.inference_overrides?.response_format,
    saved: {
      inference_overrides: session.inference_overrides ?? null,
      system_prompt: session.system_prompt?.trim() ? session.system_prompt : null,
    },
    sent: {},
    seq: { inference_overrides: 0, system_prompt: 0 },
  };
}

/**
 * Shared editable sampling & system prompt override fields used in both the Developer Inspector
 * (`Session controls`) and Simple mode's `ConversationOptions` (`Advanced parameters` disclosure).
 */
export function SessionOverridesFields({
  session,
  profile,
  agent,
  runtime,
  running,
  idPrefix,
  onPatch,
}: {
  session: Session;
  profile: InferenceProfile | null;
  agent: AgentProfile | null;
  runtime?: RuntimeInfo | null;
  running: boolean;
  idPrefix: string;
  onPatch: (patch: SessionPatchInput) => Promise<unknown> | void;
}) {
  const [tempText, setTempText] = useState(() => numStr(session.inference_overrides?.temperature));
  const [topPText, setTopPText] = useState(() => numStr(session.inference_overrides?.top_p));
  const [maxTokensText, setMaxTokensText] = useState(() => numStr(session.inference_overrides?.max_tokens));
  const [contextText, setContextText] = useState(() => numStr(session.inference_overrides?.context));
  const [systemPromptText, setSystemPromptText] = useState(() => session.system_prompt ?? "");
  const [outputMode, setOutputMode] = useState<StructuredOutputMode>(() =>
    responseFormatMode(session.inference_overrides?.response_format),
  );
  const [schemaText, setSchemaText] = useState(() => schemaTextFrom(session.inference_overrides?.response_format));
  const [errors, setErrors] = useState<Partial<Record<FieldKey, string>>>({});
  const [serverError, setServerError] = useState<string | null>(null);
  const timerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const draftRef = useRef<Draft | null>(null);
  if (draftRef.current?.id !== session.id) draftRef.current = newDraft(session);
  const draft = draftRef.current;
  const textRef = useRef({ tempText, topPText, maxTokensText, contextText, systemPromptText, outputMode, schemaText });
  textRef.current = { tempText, topPText, maxTokensText, contextText, systemPromptText, outputMode, schemaText };

  const serverTemp = numStr(session.inference_overrides?.temperature);
  const serverTopP = numStr(session.inference_overrides?.top_p);
  const serverMaxTokens = numStr(session.inference_overrides?.max_tokens);
  const serverContext = numStr(session.inference_overrides?.context);
  const serverSystemPrompt = session.system_prompt ?? "";
  const serverResponseFormatJson = JSON.stringify(session.inference_overrides?.response_format ?? null);

  // Take what the server holds, field by field: what is being typed stays until it is saved, and a saved
  // value written differently ("1.0", compact JSON) stays as typed.
  useEffect(() => {
    const d = draftRef.current;
    if (!d) return;
    const typed = textRef.current;
    const rf = session.inference_overrides?.response_format;
    d.saved = {
      inference_overrides: session.inference_overrides ?? null,
      system_prompt: serverSystemPrompt.trim() ? serverSystemPrompt : null,
    };
    const settle = (key: FieldKey, same: boolean, take: () => void) => {
      if (same) d.dirty.delete(key);
      else if (!d.dirty.has(key)) take();
    };
    settle("temperature", sameNumber(typed.tempText, serverTemp), () => setTempText(serverTemp));
    settle("top_p", sameNumber(typed.topPText, serverTopP), () => setTopPText(serverTopP));
    settle("max_tokens", sameNumber(typed.maxTokensText, serverMaxTokens), () => setMaxTokensText(serverMaxTokens));
    settle("context", sameNumber(typed.contextText, serverContext), () => setContextText(serverContext));
    settle("system_prompt", typed.systemPromptText === serverSystemPrompt, () =>
      setSystemPromptText(serverSystemPrompt),
    );

    const mode = responseFormatMode(rf);
    const sameChoice = typed.outputMode === mode && sameJson(d.format, rf);
    const sameSchema = rf?.type === "json_schema" && sameJson(parseSchema(typed.schemaText), rf.json_schema.schema);
    if (!d.dirty.has("response_format") || (sameChoice && (mode !== "json_schema" || sameSchema))) {
      d.dirty.delete("response_format");
      d.format = rf;
      setOutputMode(mode);
      setSchemaText(sameSchema ? typed.schemaText : schemaTextFrom(rf));
    }

    setErrors((prev) => Object.fromEntries(Object.entries(prev).filter(([key]) => d.dirty.has(key as FieldKey))));
    setServerError(null);
  }, [
    session.id,
    serverTemp,
    serverTopP,
    serverMaxTokens,
    serverContext,
    serverSystemPrompt,
    serverResponseFormatJson,
  ]);

  useEffect(
    () => () => {
      if (timerRef.current) clearTimeout(timerRef.current);
    },
    [],
  );

  const send = (key: keyof Saved, patch: Saved) => {
    const n = ++draft.seq[key];
    Object.assign(draft.sent, patch);
    const answered = () => {
      if (draft.seq[key] !== n) return false;
      delete draft.sent[key];
      return true;
    };
    setServerError(null);
    Promise.resolve(onPatch(patch)).then(
      () => {
        if (answered()) Object.assign(draft.saved, patch);
      },
      (e) => {
        answered();
        if (draftRef.current === draft) setServerError(errorMessage(e));
      },
    );
  };

  const commitOverrides = (next: {
    tempText: string;
    topPText: string;
    maxTokensText: string;
    contextText: string;
    outputMode?: StructuredOutputMode;
    schemaText?: string;
  }) => {
    if (running) return;
    const mode = next.outputMode ?? outputMode;
    const rawSchema = next.schemaText ?? schemaText;
    const vTemp = validateTemperature(next.tempText);
    const vTopP = validateTopP(next.topPText);
    const vMax = validatePositiveInt(next.maxTokensText);
    const vCtx = validatePositiveInt(next.contextText);
    const vSchema = mode === "json_schema" ? validateResponseFormatSchema(rawSchema) : null;

    const nextErrors: Partial<Record<FieldKey, string>> = {};
    if (!vTemp.ok) nextErrors.temperature = vTemp.error;
    if (!vTopP.ok) nextErrors.top_p = vTopP.error;
    if (!vMax.ok) nextErrors.max_tokens = vMax.error;
    if (!vCtx.ok) nextErrors.context = vCtx.error;
    if (vSchema && !vSchema.ok) nextErrors.response_format = vSchema.error;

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
    // The format is what was last chosen: an edit of another parameter leaves it as it is.
    if (mode === "json_object") {
      draft.format = { type: "json_object" };
    } else if (mode === "json_schema" && vSchema?.ok && vSchema.value) {
      // Unchanged text keeps the saved name and strictness.
      if (!(draft.format?.type === "json_schema" && sameJson(draft.format.json_schema.schema, vSchema.value))) {
        draft.format = { type: "json_schema", json_schema: { name: "answer", schema: vSchema.value, strict: true } };
      }
    }
    if (draft.format) payload.response_format = draft.format;

    const normalized = Object.keys(payload).length > 0 ? payload : undefined;
    const baseline =
      "inference_overrides" in draft.sent ? draft.sent.inference_overrides : draft.saved.inference_overrides;
    if (sameOverrides(normalized, baseline ?? undefined)) return;

    send("inference_overrides", { inference_overrides: normalized ?? null });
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
    const baseline = "system_prompt" in draft.sent ? draft.sent.system_prompt : draft.saved.system_prompt;
    if (nextVal === baseline) return;

    send("system_prompt", { system_prompt: nextVal });
  };

  const scheduleOverrides = (next: {
    tempText: string;
    topPText: string;
    maxTokensText: string;
    contextText: string;
    outputMode?: StructuredOutputMode;
    schemaText?: string;
  }) => {
    if (timerRef.current) clearTimeout(timerRef.current);
    timerRef.current = setTimeout(() => commitOverrides(next), 300);
  };

  const handleOutputModeChange = (nextMode: StructuredOutputMode) => {
    if (running || nextMode === outputMode) return;
    if (timerRef.current) clearTimeout(timerRef.current);
    setOutputMode(nextMode);
    draft.dirty.add("response_format");
    // Off has to be said out loud only where the assistant has a format of its own.
    if (nextMode === "off") draft.format = agent?.output_schema ? { type: "text" } : undefined;
    if (nextMode === "json_schema") {
      const nextSchema = schemaText.trim() ? schemaText : DEFAULT_JSON_SCHEMA_TEMPLATE;
      setSchemaText(nextSchema);
      const res = validateResponseFormatSchema(nextSchema);
      setErrors((prev) => ({ ...prev, response_format: res.ok ? undefined : res.error }));
      if (res.ok) {
        commitOverrides({
          tempText,
          topPText,
          maxTokensText,
          contextText,
          outputMode: nextMode,
          schemaText: nextSchema,
        });
      }
      return;
    }
    setErrors((prev) => {
      if (!prev.response_format) return prev;
      const copy = { ...prev };
      delete copy.response_format;
      return copy;
    });
    commitOverrides({ tempText, topPText, maxTokensText, contextText, outputMode: nextMode, schemaText });
  };

  const supportsGrammar = runtime?.capabilities.includes("grammar") ?? false;
  const runtimeLabel = runtime?.id ?? profile?.runtime_id;
  const schemaValid =
    outputMode === "json_schema" && !errors.response_format && validateResponseFormatSchema(schemaText).ok;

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
              draft.dirty.add("temperature");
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
              draft.dirty.add("temperature");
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
              draft.dirty.add("top_p");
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
              draft.dirty.add("max_tokens");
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
            draft.dirty.add("context");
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
            draft.dirty.add("system_prompt");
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

      <hr className="ws-ctrl-divider" />

      <div className="ws-ctrl-field ws-ctrl-structured" data-testid={`${idPrefix}-structured-output`}>
        <span className="eyebrow">{t("chat.output_strutturato")}</span>
        <Segmented
          label={t("chat.output_strutturato")}
          className="ws-ctrl-seg"
          value={outputMode}
          onChange={handleOutputModeChange}
          options={[
            { id: "off", label: t("chat.output_strutturato_off"), disabled: running },
            { id: "json_object", label: t("chat.output_strutturato_json_object"), disabled: running },
            { id: "json_schema", label: t("chat.output_strutturato_json_schema"), disabled: running },
          ]}
        />
        {outputMode !== "off" && (
          <p className="faint text-xs ws-ctrl-hint" data-testid={`${idPrefix}-grammar-note`}>
            {supportsGrammar && runtimeLabel
              ? t("chat.output_strutturato_grammar_note", { runtime: runtimeLabel })
              : t("chat.output_strutturato_fallback_note")}
          </p>
        )}
        {outputMode === "json_schema" && (
          <div className="ws-ctrl-field">
            <label className="ws-ctrl-label" htmlFor={`${idPrefix}-response-schema`}>
              {t("chat.output_strutturato_schema_label")}
            </label>
            <textarea
              id={`${idPrefix}-response-schema`}
              aria-invalid={errors.response_format ? true : undefined}
              className="input ws-ctrl-textarea ws-ctrl-schema mono"
              rows={8}
              spellCheck={false}
              value={schemaText}
              disabled={running}
              placeholder={DEFAULT_JSON_SCHEMA_TEMPLATE}
              onChange={(e) => {
                const v = e.target.value;
                draft.dirty.add("response_format");
                setSchemaText(v);
                const res = validateResponseFormatSchema(v);
                setErrors((prev) => ({ ...prev, response_format: res.ok ? undefined : res.error }));
                if (res.ok) {
                  scheduleOverrides({
                    tempText,
                    topPText,
                    maxTokensText,
                    contextText,
                    outputMode: "json_schema",
                    schemaText: v,
                  });
                }
              }}
              onBlur={() => {
                if (timerRef.current) clearTimeout(timerRef.current);
                commitOverrides({
                  tempText,
                  topPText,
                  maxTokensText,
                  contextText,
                  outputMode: "json_schema",
                  schemaText,
                });
              }}
            />
            {errors.response_format ? (
              <span className="field-error" role="alert">
                {errors.response_format}
              </span>
            ) : (
              schemaValid && (
                <span className="ws-schema-valid" data-testid={`${idPrefix}-schema-valid`}>
                  <Icon name="check" size={13} />
                  {t("chat.output_strutturato_schema_valido")}
                </span>
              )
            )}
          </div>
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
