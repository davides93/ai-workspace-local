import { t } from "../../../shared/i18n";

export interface SaveStatusBadgeProps {
  status: "idle" | "saving" | "saved";
  testId: string;
}

/** Transient Saving / Saved badge shared by Developer and Simple session control panels. */
export function SaveStatusBadge({ status, testId }: SaveStatusBadgeProps) {
  if (status === "idle") return null;
  return (
    <span className={`ws-save-status ${status}`} role="status" data-testid={testId}>
      {status === "saving" ? t("chat.salvataggio_in_corso") : t("chat.salvato")}
    </span>
  );
}
