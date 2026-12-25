import { memo } from "react";
import { t } from "../../../shared/i18n";
import { Icon } from "../../../shared/ui";
import { looksLikeSecret } from "../model/secretPattern";
import { useDraft } from "../useLayout";
/**
 * Warns, while someone types, that what is in the message box looks like a secret: it would stay in the conversation
 * (or leave the device when `remote` is true), so it is better entered in the protected field the assistant can ask for.
 * It never blocks sending. The live region is always there (only its text comes and goes), so that assistive technology
 * announces the warning when it appears.
 * The button that takes the text out and asks for the protected field is there only when `onAskProtectedField` is given: the
 * session's agent has to be able to ask for it (`canRequestSecret`); the warning is always shown.
 */
export const SecretWarning = memo(function SecretWarning({
  text: textProp,
  draftKey = null,
  remote = false,
  hybrid = false,
  maskingActive = false,
  onAskProtectedField,
}: {
  text?: string;
  draftKey?: string | null;
  remote?: boolean;
  hybrid?: boolean;
  maskingActive?: boolean;
  onAskProtectedField?: () => void;
}) {
  const [draftText] = useDraft(textProp === undefined ? draftKey : null);
  const text = textProp ?? draftText;
  const on = looksLikeSecret(text);
  const cloudAware = remote || hybrid;
  const message = remote
    ? maskingActive
      ? t("chat.segreto_avviso_cloud_masked")
      : t("chat.segreto_avviso_cloud")
    : hybrid
      ? maskingActive
        ? t("chat.segreto_avviso_hybrid_masked")
        : t("chat.segreto_avviso_hybrid")
      : t("chat.segreto_avviso");
  return (
    <div
      className="ws-secret"
      data-on={on ? "" : undefined}
      data-remote={cloudAware ? "" : undefined}
      data-masked={cloudAware && maskingActive ? "" : undefined}
    >
      {on && <Icon name={cloudAware && maskingActive ? "shield" : "alert"} size={15} className="ws-secret-icon" />}
      <p role="status" className="ws-secret-text">
        {on ? message : ""}
      </p>
      {on && onAskProtectedField && (
        <button type="button" className="btn sm" onClick={onAskProtectedField}>
          {t("chat.segreto_chiedi_il_campo")}
        </button>
      )}
    </div>
  );
});
