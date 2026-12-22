import { type FormEvent, useId, useState } from "react";
import type { AgentProfile, Session } from "../../../shared/api/types";
import { t } from "../../../shared/i18n";
import { errorMessage } from "../../../shared/lib/errors";
import { setSelectedAgent } from "../../../shared/lib/selectedAgent";
import { Button, Dialog, Input } from "../../../shared/ui";
import { useAgents, useSaveAgent } from "../../agents/api";
import { buildAssistantFromSession } from "../model/saveAsAssistant";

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

  const submit = (e: FormEvent) => {
    e.preventDefault();
    const trimmed = name.trim();
    if (!trimmed) {
      setError(t("chat.salva_come_assistente_nome_obbligatorio"));
      return;
    }
    setError(null);
    const nextAgent = buildAssistantFromSession(agent, session, trimmed, existingAgents);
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
          <Button onClick={onClose} disabled={save.isPending}>
            {t("ui.annulla")}
          </Button>
          <Button variant="primary" icon="bookmarkPlus" type="submit" form={inputId} disabled={save.isPending}>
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
          disabled={save.isPending}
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
      </form>
    </Dialog>
  );
}
