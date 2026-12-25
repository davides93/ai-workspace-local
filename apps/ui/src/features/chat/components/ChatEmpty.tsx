import type { AgentProfile, SavedPrompt } from "../../../shared/api/types";
import { t, tList } from "../../../shared/i18n";
import { Icon } from "../../../shared/ui";

const SUGGESTIONS = tList([
  "chat.riordina_i_pdf_in_downloads",
  "chat.confronta_i_preventivi_nella_cartella",
  "chat.apri_il_sito_del_comune",
]);

/** What the simple chat offers to start from: tasks of everyday life, each with a one-line hint and the text it puts in the message box. */
const TASKS = [
  {
    id: "posta",
    title: "chat.compito_posta_titolo",
    hint: "chat.compito_posta_dettaglio",
    text: "chat.compito_posta_testo",
  },
  {
    id: "giornata",
    title: "chat.compito_giornata_titolo",
    hint: "chat.compito_giornata_dettaglio",
    text: "chat.compito_giornata_testo",
  },
  {
    id: "documenti",
    title: "chat.compito_documenti_titolo",
    hint: "chat.compito_documenti_dettaglio",
    text: "chat.compito_documenti_testo",
  },
  {
    id: "bozza",
    title: "chat.compito_bozza_titolo",
    hint: "chat.compito_bozza_dettaglio",
    text: "chat.compito_bozza_testo",
  },
  {
    id: "pdf",
    title: "chat.compito_pdf_titolo",
    hint: "chat.compito_pdf_dettaglio",
    text: "chat.riordina_i_pdf_in_downloads",
  },
  {
    id: "memoria",
    title: "chat.suggerimento_cosa_sai_di_me",
    hint: "chat.compito_memoria_dettaglio",
    text: "chat.suggerimento_cosa_sai_di_me",
  },
] as const;

/** A session with no messages yet: what the agent does and a few prompts to start from (`simple`: tasks of everyday life as cards). */
export function ChatEmpty({
  agent,
  onPick,
  pinnedPrompts = [],
  onPickPrompt,
  simple = false,
  hasDocuments = true,
  onOpenDocuments,
  onPickDocuments,
}: {
  /** Active or selected assistant for this empty state. */
  agent?: AgentProfile | null;
  onPick: (text: string) => void;
  pinnedPrompts?: SavedPrompt[];
  onPickPrompt?: (prompt: SavedPrompt) => void;
  simple?: boolean;
  /** Whether at least one saved document exists in the Knowledge Base. */
  hasDocuments?: boolean;
  /** Opens the inline Documents drawer when the user clicks "Search my documents" with an empty archive. */
  onOpenDocuments?: () => void;
  /** Inserts the starter prompt and opens the collection picker when documents already exist. */
  onPickDocuments?: (text: string) => void;
}) {
  const pickSaved = (p: SavedPrompt) => {
    if (onPickPrompt) onPickPrompt(p);
    else onPick(p.body);
  };
  if (simple) {
    return (
      <div className="ws-hero">
        <h2>{t("chat.compiti_cosa_vuoi_fare")}</h2>
        {agent && agent.id !== "assistant" && (
          <p className="muted text-sm" data-testid="chat-empty-agent">
            {agent.name}
            {agent.description ? ` · ${agent.description}` : ""}
          </p>
        )}
        {pinnedPrompts.length > 0 && (
          <div className="ws-pinned-section">
            <h3 className="ws-pinned-heading">{t("chat.prompts_pinned_heading")}</h3>
            <ul className="ws-tasks ws-pinned-tasks" aria-label={t("chat.prompts_pinned_heading")}>
              {pinnedPrompts.map((p) => (
                <li key={p.id}>
                  <button type="button" className="ws-task ws-task-pinned" onClick={() => pickSaved(p)}>
                    <span className="ws-task-title">
                      <Icon name="pin" size={12} className="ws-prompt-pin-icon" />{" "}
                      <span className="mono ws-task-slug">/{p.slug}</span> · {p.title}
                    </span>
                    <span className="ws-task-hint">{p.description || p.body}</span>
                  </button>
                </li>
              ))}
            </ul>
          </div>
        )}
        <ul className="ws-tasks" aria-label={t("chat.idee_per_iniziare")}>
          {TASKS.map((k) => (
            <li key={k.id}>
              <button
                type="button"
                className="ws-task"
                onClick={() => {
                  if (k.id === "documenti") {
                    if (!hasDocuments && onOpenDocuments) return onOpenDocuments();
                    if (hasDocuments && onPickDocuments) return onPickDocuments(t(k.text));
                  }
                  onPick(t(k.text));
                }}
              >
                <span className="ws-task-title">{t(k.title)}</span>
                <span className="ws-task-hint">{t(k.hint)}</span>
              </button>
            </li>
          ))}
        </ul>
        <p className="muted ws-tasks-note">{t("chat.compiti_nota")}</p>
      </div>
    );
  }
  return (
    <div className="ws-hero">
      <h2>{t("chat.cosa_facciamo_in_locale")}</h2>
      <p className="muted">{t("chat.l_agente_lavora_con_i")}</p>
      {pinnedPrompts.length > 0 && (
        <div className="ws-pinned-section">
          <h3 className="ws-pinned-heading">{t("chat.prompts_pinned_heading")}</h3>
          <ul className="ws-suggestions" aria-label={t("chat.prompts_pinned_heading")}>
            {pinnedPrompts.map((p) => (
              <li key={p.id}>
                <button type="button" className="btn ws-suggestion-pinned" onClick={() => pickSaved(p)}>
                  <Icon name="pin" size={12} className="ws-prompt-pin-icon" />
                  <span className="mono">/{p.slug}</span>
                  <span>{p.title}</span>
                </button>
              </li>
            ))}
          </ul>
        </div>
      )}
      <ul className="ws-suggestions" aria-label={t("chat.idee_per_iniziare")}>
        {SUGGESTIONS.map((s) => (
          <li key={s}>
            <button type="button" className="btn" onClick={() => onPick(s)}>
              {s}
            </button>
          </li>
        ))}
      </ul>
    </div>
  );
}
