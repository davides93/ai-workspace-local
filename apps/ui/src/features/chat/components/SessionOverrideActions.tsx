import { t } from "../../../shared/i18n";
import { Icon } from "../../../shared/ui";

export interface SessionOverrideActionsProps {
  show: boolean;
  className: string;
  showSaveAssistant: boolean;
  running: boolean;
  resetPending: boolean;
  resetError?: string;
  onSaveAsAssistant: () => void;
  onReset: () => void;
}

/** Layout-neutral Save-as-Assistant and Reset-to-defaults action row with inline reset error alert. */
export function SessionOverrideActions({
  show,
  className,
  showSaveAssistant,
  running,
  resetPending,
  resetError,
  onSaveAsAssistant,
  onReset,
}: SessionOverrideActionsProps) {
  return (
    <>
      {show && (
        <div className={className}>
          {showSaveAssistant && (
            <button type="button" className="ws-save-assistant-btn" disabled={running} onClick={onSaveAsAssistant}>
              <Icon name="bookmarkPlus" size={14} />
              {t("chat.salva_come_assistente")}
            </button>
          )}
          <button type="button" className="ws-reset-btn" disabled={running || resetPending} onClick={onReset}>
            {resetPending ? t("chat.salvataggio_in_corso") : t("chat.ripristina_predefiniti")}
          </button>
        </div>
      )}
      {resetError && (
        <span className="field-error" role="alert">
          {resetError}
        </span>
      )}
    </>
  );
}
