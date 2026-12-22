import type { AgentProfile, InferenceOverrides, Session, SystemInfo } from "../../../shared/api/types";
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

/**
 * Clones the session's active `AgentProfile`, applies any per-session profile, approval mode,
 * system prompt, and sampling overrides, generates a unique slug id, and normalizes the result.
 */
export function buildAssistantFromSession(
  baseAgent: AgentProfile,
  session: Session,
  name: string,
  existingAgents: readonly AgentProfile[],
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
    mode: session.mode ?? baseAgent.mode,
    system_prompt: session.system_prompt?.trim() ? session.system_prompt : baseAgent.system_prompt,
    inference_overrides: mergedOverrides,
  };

  return normalizeAgent(draft);
}
