import type { AgentProfile, InferenceProfile, RunState, Session } from "../../../shared/api/types";

export const CONTEXT_WARN_THRESHOLD = 0.7;
export const CONTEXT_CRIT_THRESHOLD = 0.85;

export interface ContextUsageInput {
  usage?: RunState["usage"] | null;
  profile?: InferenceProfile | null;
  session?: Session | null;
  agent?: AgentProfile | null;
}

export interface ContextUsage {
  ctxUsed: number;
  ctxMax: number | undefined;
  ctxPct: number;
  tone: "warn" | "crit" | undefined;
}

/**
 * Computes context window usage and warning/critical meter tone.
 * Callers may optionally pass `session` and `agent` to include their `inference_overrides.context`
 * fallback chain before `profile?.params.context`.
 */
export function computeContextUsage({ usage, profile, session, agent }: ContextUsageInput): ContextUsage {
  const ctxUsed = usage?.context_used ?? 0;
  const ctxMax =
    usage?.context_max ??
    session?.inference_overrides?.context ??
    agent?.inference_overrides?.context ??
    profile?.params.context;
  const ctxPct = ctxMax && ctxMax > 0 ? ctxUsed / ctxMax : 0;
  const tone: ContextUsage["tone"] =
    ctxPct > CONTEXT_CRIT_THRESHOLD ? "crit" : ctxPct > CONTEXT_WARN_THRESHOLD ? "warn" : undefined;

  return { ctxUsed, ctxMax, ctxPct, tone };
}
