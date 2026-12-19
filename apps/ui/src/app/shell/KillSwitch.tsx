import { Icon } from "../../shared/ui";

import { t } from "../../shared/i18n";
/** Emergency stop trigger. Opens the shared confirmation modal from the rail, MoreSheet, or palette. */
export function KillSwitch({ variant = "rail", onTrigger }: { variant?: "rail" | "sheet"; onTrigger: () => void }) {
  return (
    <button
      type="button"
      className={`kill ${variant === "sheet" ? "kill-lg" : ""}`}
      aria-haspopup="dialog"
      onClick={onTrigger}
      title={t("shell.interrompe_run_addestramenti_runtime_gestiti")}
      aria-label={t("shell.kill_switch_interrompi_run_e")}
    >
      <Icon name="power" />
      <span className="nav-text">{t("shell.kill_switch")}</span>
    </button>
  );
}
