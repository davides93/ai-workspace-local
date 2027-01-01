import { useCallback, useRef, useState } from "react";
import { type AgentProfile, type Session, type SessionPatchInput, TEAM_PREFIX } from "../../../shared/api/types";
import { useSystem } from "../../../shared/query/system";
import { canSaveAssistants } from "../model/saveAsAssistant";
import type { SessionOverridesHandle } from "./SessionOverridesFields";
import { useSaveFeedback } from "./useSaveFeedback";

export type SessionControlActionKey = "profile" | "mode" | "reset";

export interface UseSessionControlActionsOptions {
  session?: Session | null;
  agent: AgentProfile | null;
  running: boolean;
  onPatchSession?: (patch: SessionPatchInput) => Promise<unknown> | void;
}

/**
 * Shared state and reset/dialog orchestration for chat session control panels
 * (`Inspector` in Developer mode and `ConversationOptions` in Simple mode).
 */
export function useSessionControlActions({ session, agent, running, onPatchSession }: UseSessionControlActionsOptions) {
  const fieldsRef = useRef<SessionOverridesHandle>(null);
  const feedback = useSaveFeedback<SessionControlActionKey>(session?.id);
  const [savingAssistant, setSavingAssistant] = useState(false);
  const { data: system } = useSystem();

  const isTeam = !!session?.agent_id.startsWith(TEAM_PREFIX);
  const showSaveAssistant = !isTeam && !!agent && canSaveAssistants(system);

  const openSaveAssistant = useCallback(() => setSavingAssistant(true), []);
  const closeSaveAssistant = useCallback(() => setSavingAssistant(false), []);

  const resetOverrides = (patch: SessionPatchInput) => {
    if (!session || !onPatchSession || running || feedback.pending.reset) return;
    const settle = fieldsRef.current?.beginReset();
    void feedback.runAction("reset", () => onPatchSession(patch)).then((ok) => settle?.(ok));
  };

  return {
    fieldsRef,
    feedback,
    isTeam,
    showSaveAssistant,
    savingAssistant,
    openSaveAssistant,
    closeSaveAssistant,
    resetOverrides,
  };
}
