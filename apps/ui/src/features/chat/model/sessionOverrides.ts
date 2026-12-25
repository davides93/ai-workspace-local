import type { AgentProfile, InferenceOverrides, ResponseFormat, Session } from "../../../shared/api/types";
import { t } from "../../../shared/i18n";
import { validateJsonSchema } from "../../../shared/lib/jsonSchema";

export const TEMP_MIN = 0;
export const TEMP_MAX = 2;
export const TOP_P_MIN = 0;
export const TOP_P_MAX = 1;
export const MAX_SYSTEM_PROMPT_CHARS = 32_000;

export type StructuredOutputMode = "off" | "json_object" | "json_schema";

export const DEFAULT_JSON_SCHEMA_TEMPLATE = JSON.stringify(
  {
    type: "object",
    properties: {},
    required: [],
  },
  null,
  2,
);

export type OverrideValidation<T> = { ok: true; value: T | undefined } | { ok: false; error: string };

export function validateResponseFormatSchema(raw: string): OverrideValidation<Record<string, unknown>> {
  const s = raw.trim();
  if (!s) return { ok: false, error: t("chat.output_strutturato_schema_vuoto") };
  let parsed: unknown;
  try {
    parsed = JSON.parse(s);
  } catch (e) {
    const detail = e instanceof Error ? e.message : String(e);
    return { ok: false, error: t("chat.err_json_non_valido", { detail }) };
  }
  const err = validateJsonSchema(parsed);
  if (err) return { ok: false, error: err };
  return { ok: true, value: parsed as Record<string, unknown> };
}

export function responseFormatMode(rf?: ResponseFormat | null): StructuredOutputMode {
  if (!rf || rf.type === "text") return "off";
  if (rf.type === "json_object") return "json_object";
  return "json_schema";
}

/** Effective structured output mode active for a session (session override wins over agent output_schema). */
export function effectiveStructuredOutputMode(
  session?: Session | null,
  agent?: AgentProfile | null,
): Exclude<StructuredOutputMode, "off"> | null {
  const rf = session?.inference_overrides?.response_format;
  if (rf) {
    if (rf.type === "text") return null;
    return rf.type;
  }
  if (agent?.output_schema && typeof agent.output_schema === "object") {
    return "json_schema";
  }
  return null;
}

export function validateTemperature(raw: string): OverrideValidation<number> {
  const s = raw.trim();
  if (!s) return { ok: true, value: undefined };
  const n = Number(s);
  if (!Number.isFinite(n) || n < TEMP_MIN || n > TEMP_MAX) {
    return { ok: false, error: t("chat.err_temperatura") };
  }
  return { ok: true, value: n };
}

export function validateTopP(raw: string): OverrideValidation<number> {
  const s = raw.trim();
  if (!s) return { ok: true, value: undefined };
  const n = Number(s);
  if (!Number.isFinite(n) || n < TOP_P_MIN || n > TOP_P_MAX) {
    return { ok: false, error: t("chat.err_top_p") };
  }
  return { ok: true, value: n };
}

export function validatePositiveInt(raw: string): OverrideValidation<number> {
  const s = raw.trim();
  if (!s) return { ok: true, value: undefined };
  const n = Number(s);
  if (!Number.isInteger(n) || n <= 0) {
    return { ok: false, error: t("chat.err_intero_positivo") };
  }
  return { ok: true, value: n };
}

export function validateSystemPrompt(raw: string): OverrideValidation<string> {
  if (!raw.trim()) return { ok: true, value: undefined };
  if ([...raw].length > MAX_SYSTEM_PROMPT_CHARS) {
    return { ok: false, error: t("chat.err_prompt_lungo", { max: MAX_SYSTEM_PROMPT_CHARS }) };
  }
  return { ok: true, value: raw };
}

/** Returns `true` when any sampling, context, or structured output override is set. */
export function hasInferenceOverrides(ov?: InferenceOverrides | null): boolean {
  if (!ov) return false;
  return (
    ov.temperature !== undefined ||
    ov.top_p !== undefined ||
    ov.max_tokens !== undefined ||
    ov.context !== undefined ||
    ov.response_format !== undefined
  );
}

/** Returns `true` when any per-session control (profile, mode, sampling params, or system prompt) is customized. */
export function hasSessionOverrides(session?: Session | null): boolean {
  if (!session) return false;
  return (
    session.profile !== undefined ||
    session.mode !== undefined ||
    hasInferenceOverrides(session.inference_overrides) ||
    (session.system_prompt !== undefined && session.system_prompt.trim().length > 0)
  );
}

/** Returns `true` when sampling parameters or system prompt overrides are set (used for Simple mode's Advanced parameters). */
export function hasAdvancedOverrides(session?: Session | null): boolean {
  if (!session) return false;
  return (
    hasInferenceOverrides(session.inference_overrides) ||
    (session.system_prompt !== undefined && session.system_prompt.trim().length > 0)
  );
}
