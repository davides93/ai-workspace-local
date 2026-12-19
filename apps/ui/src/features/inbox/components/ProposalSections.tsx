import type { UseQueryResult } from "@tanstack/react-query";
import type { ReactNode } from "react";
import type { Proposal } from "../../../shared/api/types";
import { t } from "../../../shared/i18n";
import { relTime } from "../../../shared/lib/format";
import { Button, Panel, QueryState } from "../../../shared/ui";
import { decided, latestBriefing, waiting } from "../model/proposals";
import { DoneRow, ProposalCard } from "./ProposalCard";
import "../inbox.css";

export interface ProposalSectionsProps {
  proposals: UseQueryResult<Proposal[]>;
  variant: "page" | "drawer";
  doneLimit: number;
  busyId: string | undefined;
  onApprove: (id: string, instruction?: string) => void;
  onDismiss: (id: string) => void;
  emptyState: ReactNode;
  /** For `variant="drawer"`, whether the outer caller has no additional content blocking the empty state. */
  canShowEmpty?: boolean;
  middleSlot?: ReactNode;
  onNavigate?: () => void;
}

/**
 * Shared briefing, open proposal cards, optional middle slot, and recent decisions list used by
 * both `InboxView` (`variant="page"`) and `ProactiveDrawer` (`variant="drawer"`).
 */
export function ProposalSections({
  proposals,
  variant,
  doneLimit,
  busyId,
  onApprove,
  onDismiss,
  emptyState,
  canShowEmpty = true,
  middleSlot,
  onNavigate,
}: ProposalSectionsProps) {
  return (
    <QueryState query={proposals}>
      {(list) => {
        const briefing = latestBriefing(list);
        const open = waiting(list);
        const done = decided(list);

        if (variant === "drawer" && !briefing && open.length === 0 && done.length === 0 && canShowEmpty) {
          return <>{emptyState}</>;
        }

        const openStack = (
          <section className="stack" aria-label={t("inbox.da_guardare")}>
            {open.map((p) => (
              <ProposalCard
                key={p.id}
                proposal={p}
                busy={busyId === p.id}
                onApprove={(instruction) => onApprove(p.id, instruction)}
                onDismiss={() => onDismiss(p.id)}
              />
            ))}
          </section>
        );

        const doneItems = done
          .slice(0, doneLimit)
          .map((p) => <DoneRow key={p.id} proposal={p} onNavigate={onNavigate} />);

        if (variant === "drawer") {
          return (
            <div className="stack stack-lg">
              {briefing && (
                <article className="ib-briefing-card" aria-label={briefing.title}>
                  <header className="ib-head">
                    <b className="ib-title">{briefing.title}</b>
                    <time className="faint text-xs" dateTime={briefing.created_at}>
                      {relTime(briefing.created_at)}
                    </time>
                  </header>
                  <p className="text-sm ib-briefing-text">{briefing.noticed}</p>
                  <div className="ib-briefing-actions">
                    <Button
                      size="sm"
                      variant="ghost"
                      disabled={busyId === briefing.id}
                      onClick={() => onDismiss(briefing.id)}
                    >
                      {t("inbox.fatto")}
                    </Button>
                  </div>
                </article>
              )}

              {open.length > 0 && openStack}

              {middleSlot}

              {done.length > 0 && (
                <section className="ib-drawer-section" aria-label={t("inbox.fatte")}>
                  <h3 className="ib-drawer-heading ib-drawer-heading-muted">{t("inbox.fatte")}</h3>
                  <ul className="ib-done-list ib-drawer-done-list">{doneItems}</ul>
                </section>
              )}
            </div>
          );
        }

        return (
          <>
            {briefing && (
              <Panel
                title={briefing.title}
                icon="bulb"
                actions={
                  <Button
                    size="sm"
                    variant="ghost"
                    icon="close"
                    disabled={busyId === briefing.id}
                    onClick={() => onDismiss(briefing.id)}
                  >
                    {t("inbox.fatto")}
                  </Button>
                }
              >
                <p className="text-sm">{briefing.noticed}</p>
              </Panel>
            )}
            {open.length === 0 ? emptyState : openStack}
            {middleSlot}
            {done.length > 0 && (
              <Panel title={t("inbox.fatte")} icon="check">
                <ul className="ib-done-list">{doneItems}</ul>
              </Panel>
            )}
          </>
        );
      }}
    </QueryState>
  );
}
