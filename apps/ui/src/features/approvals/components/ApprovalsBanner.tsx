import type { ApprovalRequest } from "../../../shared/api/types";
import { t } from "../../../shared/i18n";
import { Icon, Pill } from "../../../shared/ui";
import { pendingLabel } from "../model/shortcuts";
import "../approvals.css";

export function ApprovalsBanner({ items, onOpen }: { items: ApprovalRequest[]; onOpen: () => void }) {
  const high = items.filter((a) => a.risk === "high").length;
  return (
    <button type="button" className="banner banner-action apv-banner" onClick={onOpen} aria-haspopup="dialog">
      <Icon name="shield" size={16} />
      <span className="apv-banner-text">
        <b>{pendingLabel(items.length)}</b>
        <span className="apv-banner-reason"> · {items[0].reason}</span>
      </span>
      {high > 0 && (
        <Pill tone="crit">
          {high === 1 ? t("approvals.1_ad_alto_rischio") : t("approvals.ad_alto_rischio", { high })}
        </Pill>
      )}
      <span className="btn sm primary banner-cta" aria-hidden="true">
        {t("approvals.rivedi")}
      </span>
    </button>
  );
}
