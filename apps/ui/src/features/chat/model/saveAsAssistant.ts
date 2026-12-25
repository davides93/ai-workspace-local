import type { AgentProfile, InferenceOverrides, PolicyMode, Session, SystemInfo } from "../../../shared/api/types";
import { cleanInferenceOverrides, idForNew, normalizeAgent } from "../../agents/model/agents";

/**
 * Saving an agent (`PUT /api/agents/{id}`) requires the owner's `FULL` scope.
 * In daemon mode, `GET /api/system` only exposes `pairing_code` to local owner requests;
 * paired remote devices (`DEVICE` scope) receive `pairing_code: undefined`.
 */
export function canSaveAssistants(system?: SystemInfo | null): boolean {
  if (!system) return true;
  if (system.mode !== "daemon") return true;
  return system.pairing_code !== undefined;
}

/** From the most restrictive to the most permissive (same order as `mode_rank` in the engine). */
const MODE_ORDER: readonly PolicyMode[] = ["plan", "ask", "auto-edit", "auto", "yolo"];

/**
 * The approval mode a new assistant gets: the chat's mode only when it is stricter than the agent's.
 * A looser mode chosen for one chat never becomes a default.
 */
export function assistantMode(baseAgent: AgentProfile, session: Session): PolicyMode {
  const chat = session.mode ?? baseAgent.mode;
  return MODE_ORDER.indexOf(chat) < MODE_ORDER.indexOf(baseAgent.mode) ? chat : baseAgent.mode;
}

/**
 * Clones the session's active `AgentProfile`, applies any per-session profile, stricter approval
 * mode, system prompt, and sampling overrides, generates a unique slug id, and normalizes the result.
 * An `own` harness belongs to the base agent's id, so the copy drops it and keeps `harnessPrompt`
 * (the prompt the harness gave the base agent) unless the chat has its own prompt.
 */
export function buildAssistantFromSession(
  baseAgent: AgentProfile,
  session: Session,
  name: string,
  existingAgents: readonly AgentProfile[],
  harnessPrompt?: string,
): AgentProfile {
  const trimmedName = name.trim();
  const mergedOverrides: InferenceOverrides | undefined = cleanInferenceOverrides({
    ...baseAgent.inference_overrides,
    ...session.inference_overrides,
  });

  const draft: AgentProfile = {
    ...structuredClone(baseAgent),
    id: idForNew(trimmedName, existingAgents),
    name: trimmedName,
    inference_profile: session.profile || baseAgent.inference_profile,
    mode: assistantMode(baseAgent, session),
    system_prompt: baseAgent.system_prompt,
    inference_overrides: mergedOverrides,
  };
  if (baseAgent.harness?.mode === "own") {
    delete draft.harness;
    if (harnessPrompt?.trim()) draft.system_prompt = harnessPrompt;
  }
  if (session.system_prompt?.trim()) draft.system_prompt = session.system_prompt;

  return normalizeAgent(draft);
}
