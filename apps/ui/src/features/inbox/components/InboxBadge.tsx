import { t } from "../../../shared/i18n";
import { AccessibleText } from "../../../shared/ui";
import { useOpenProposalCount } from "../api";
/** The number of proposals waiting, next to the section's name; nothing when there are none. */
export function InboxBadge({ decorative = false }: { decorative?: boolean }) {
  const n = useOpenProposalCount();
  if (n === 0) return null;
  if (decorative) {
    return (
      <span className="nav-badge" aria-hidden="true">
        {n}
      </span>
    );
  }
  const label = n === 1 ? t("inbox.1_proposta_in_attesa") : t("inbox.proposte_in_attesa", { n });
  return (
    <AccessibleText className="nav-badge" label={label}>
      {n}
    </AccessibleText>
  );
}
