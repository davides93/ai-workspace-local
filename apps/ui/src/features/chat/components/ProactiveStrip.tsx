import { t } from "../../../shared/i18n";
import { Button, Icon } from "../../../shared/ui";
import { useProactiveStatus, useProposals } from "../../inbox/api";
import { latestBriefing, waiting } from "../../inbox/model/proposals";
import { useSetProactiveLevel } from "../../inbox/useSetProactiveLevel";

/**
 * Simple interface: ambient strip directly above the composer when an unseen morning briefing,
 * an open proposal, or a Kill Switch halt exists. Completely hidden when calm.
 */
export function ProactiveStrip({ onOpenDrawer }: { onOpenDrawer: () => void }) {
  const proposals = useProposals();
  const status = useProactiveStatus();
  const { resume, isPending: resuming } = useSetProactiveLevel();

  const list = proposals.data ?? [];
  const briefing = latestBriefing(list);
  const openCount = waiting(list).length;
  const killed = status.data?.stopped_by_kill_switch === true;

  if (!briefing && openCount === 0 && !killed) return null;

  if (killed) {
    return (
      <section className="ws-proactive" aria-label={t("inbox.proactive_strip_region")}>
        <div className="ws-proactive-bar is-halted" role="status">
          <div className="ws-proactive-text">
            <Icon name="alert" size={15} />
            <span className="ws-proactive-main">{t("inbox.proactive_halted_title")}</span>
          </div>
          <div className="ws-proactive-actions">
            {(briefing || openCount > 0) && (
              <Button size="sm" variant="ghost" aria-haspopup="dialog" onClick={onOpenDrawer}>
                {t("inbox.proactive_review")}
              </Button>
            )}
            <Button size="sm" variant="primary" disabled={resuming} onClick={() => resume(status.data?.level)}>
              {t("inbox.proactive_resume")}
            </Button>
          </div>
        </div>
      </section>
    );
  }

  return (
    <section className="ws-proactive" aria-label={t("inbox.proactive_strip_region")}>
      <div className="ws-proactive-bar">
        <div className="ws-proactive-text">
          <Icon name="bulb" size={15} />
          {briefing && <span className="ws-proactive-main">{t("inbox.proactive_briefing_ready")}</span>}
          {briefing && openCount > 0 && <span className="ws-proactive-sep" aria-hidden="true">·</span>}
          {openCount > 0 && (
            <span className={briefing ? "ws-proactive-sub" : "ws-proactive-main"}>
              {t("inbox.proactive_proposals_waiting", { n: openCount })}
            </span>
          )}
        </div>
        <Button size="sm" aria-haspopup="dialog" onClick={onOpenDrawer}>
          {t("inbox.proactive_review")}
        </Button>
      </div>
    </section>
  );
}
