import { Drawer, Icon, Pill } from "../../../shared/ui";
import type { KbCitation } from "../model/items";
import { t } from "../../../shared/i18n";

/**
 * Passage preview drawer opened when clicking an inline `[N]` citation pill or a source chip.
 * Displays the document name, collection, part number, optional score, and exact retrieved excerpt.
 */
export function CitationDrawer({ citation, onClose }: { citation: KbCitation; onClose: () => void }) {
  const subtitle = [
    citation.collection_name,
    t("chat.citation_part", { part: citation.part }),
  ].filter(Boolean).join(" · ");

  return (
    <Drawer title={citation.document_name} subtitle={subtitle} onClose={onClose}>
      <div className="ws-cite-drawer" data-testid="citation-drawer">
        <div className="ws-cite-meta">
          <Pill tone="neutral">[{citation.index}]</Pill>
          {citation.collection_name && (
            <Pill tone="info">
              <Icon name="book" size={12} />
              {citation.collection_name}
            </Pill>
          )}
          <Pill tone="neutral">{t("chat.citation_part", { part: citation.part })}</Pill>
          {citation.score !== undefined && citation.score > 0 && (
            <Pill tone="neutral">{t("chat.citation_score", { score: citation.score.toFixed(3) })}</Pill>
          )}
        </div>
        <div className="ws-cite-section">
          <h3 className="ws-cite-heading">{t("chat.citation_drawer_excerpt")}</h3>
          <blockquote className="ws-cite-excerpt">{citation.text}</blockquote>
        </div>
      </div>
    </Drawer>
  );
}
