import { type FormEvent, useId, useState } from "react";
import { useApi } from "../../../shared/api/context";
import type { AgentProfile, Session } from "../../../shared/api/types";
import { t } from "../../../shared/i18n";
import { errorMessage } from "../../../shared/lib/errors";
import { setSelectedAgent } from "../../../shared/lib/selectedAgent";
import { Button, Dialog, Input } from "../../../shared/ui";
import { useAgents, useSaveAgent } from "../../agents/api";
import { modeInfo } from "../model/labels";
import { assistantMode, buildAssistantFromSession } from "../model/saveAsAssistant";

/**
 * Modal dialog to save the current conversation's model, system prompt, and sampling overrides
 * as a reusable custom assistant.
 */
export function SaveAsAssistantDialog({
  agent,
  session,
  onClose,
  onSaved,
}: {
  agent: AgentProfile;
  session: Session;
  onClose: () => void;
  onSaved?: (saved: AgentProfile) => void;
}) {
  const { data: existingAgents = [] } = useAgents();
  const save = useSaveAgent();
  const [name, setName] = useState("");
  const [error, setError] = useState<string | null>(null);
  const inputId = useId();
  const errorId = useId();
  const api = useApi();
  const [reading, setReading] = useState(false);
  const busy = reading || save.isPending;
  const mode = assistantMode(agent, session);

  // The prompt an `own` harness gives the agent; same conditions as `effective_prompt` in the engine.
  const ownHarnessPrompt = async (): Promise<string | undefined> => {
    if (agent.harness?.mode !== "own" || session.system_prompt?.trim()) return undefined;
    const harness = (await api.harnesses()).find((h) => h.id === agent.harness?.harness_id);
    if (harness?.scope !== "agent" || harness.agent_id !== agent.id || harness.active === null) return undefined;
    return (await api.harnessVersion(harness.id, harness.active)).files["prompt.md"];
  };

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (busy) return;
    const trimmed = name.trim();
    if (!trimmed) {
      setError(t("chat.salva_come_assistente_nome_obbligatorio"));
      return;
    }
    setError(null);
    setReading(true);
    let harnessPrompt: string | undefined;
    try {
      harnessPrompt = await ownHarnessPrompt();
    } catch (err) {
      setError(errorMessage(err));
      return;
    } finally {
      setReading(false);
    }
    const nextAgent = buildAssistantFromSession(agent, session, trimmed, existingAgents, harnessPrompt);
    save.mutate(nextAgent, {
      onSuccess: (saved) => {
        setSelectedAgent(saved.id);
        onSaved?.(saved);
        onClose();
      },
      onError: (err) => {
        setError(errorMessage(err));
      },
    });
  };

  return (
    <Dialog
      title={t("chat.salva_come_assistente_titolo")}
      onClose={onClose}
      size="sm"
      footer={
        <>
          <Button onClick={onClose} disabled={busy}>
            {t("ui.annulla")}
          </Button>
          <Button variant="primary" icon="bookmarkPlus" type="submit" form={inputId} disabled={busy}>
            {t("chat.salva_come_assistente_conferma")}
          </Button>
        </>
      }
    >
      <form id={inputId} className="stack stack-sm" data-own-keys="" onSubmit={submit}>
        <p className="muted text-sm">{t("chat.salva_come_assistente_desc", { base: agent.name })}</p>
        <label className="eyebrow" htmlFor={`${inputId}-name`}>
          {t("chat.salva_come_assistente_nome")}
        </label>
        <Input
          id={`${inputId}-name`}
          placeholder={t("chat.salva_come_assistente_placeholder")}
          value={name}
          maxLength={80}
          disabled={busy}
          autoFocus
          aria-invalid={error ? true : undefined}
          aria-describedby={error ? errorId : undefined}
          onChange={(e) => {
            setName(e.target.value);
            if (error) setError(null);
          }}
        />
        {error && (
          <span id={errorId} className="field-error" role="alert">
            {error}
          </span>
        )}
        <p className="muted text-sm" data-testid="save-assistant-mode">
          {t("chat.salva_come_assistente_modo", { mode: modeInfo(mode).label })}
          {session.mode && session.mode !== mode && (
            <> {t("chat.salva_come_assistente_modo_ristretto", { chat: modeInfo(session.mode).label })}</>
          )}
        </p>
      </form>
    </Dialog>
  );
}
