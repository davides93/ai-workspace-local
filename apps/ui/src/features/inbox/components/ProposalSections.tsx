import type { UseQueryResult } from "@tanstack/react-query";
import { type ReactNode, useCallback, useRef } from "react";
import type { Proposal } from "../../../shared/api/types";
import { t } from "../../../shared/i18n";
import { relTime } from "../../../shared/lib/format";
import { useDismissFocus } from "../../../shared/lib/useDismissFocus";
import { useListRemovalFocus } from "../../../shared/lib/useListRemovalFocus";
import { Button, Panel, QueryState } from "../../../shared/ui";
import { decided, latestBriefing, waiting } from "../model/proposals";
import { DoneRow, ProposalCard } from "./ProposalCard";
import "../inbox.css";

const FOCUSABLE_FALLBACK = 'button:not(:disabled), a[href], [tabindex]:not([tabindex="-1"])';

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
  const containerRef = useRef<HTMLDivElement>(null);
  const list = proposals.data ?? [];
  const briefing = latestBriefing(list);
  const open = waiting(list);

  const focusContainerFallback = useCallback(() => {
    const container = containerRef.current;
    if (!container) return;
    const first = container.querySelector<HTMLElement>(FOCUSABLE_FALLBACK);
    if (first) {
      first.focus({ preventScroll: true });
      return;
    }
    container.focus({ preventScroll: true });
  }, []);

  const { listRef: openListRef, markRemoved: markOpenRemoved } = useListRemovalFocus<HTMLElement>(open.length, {
    selector: "[data-proposal-action]",
    onFallback: focusContainerFallback,
  });

  const { regionRef: briefingRef, markDismissed: markBriefingDismissed } = useDismissFocus<HTMLDivElement>({
    active: Boolean(briefing),
    onFallback: focusContainerFallback,
  });

  return (
    <div ref={containerRef} tabIndex={-1} className="stack stack-lg">
      <QueryState query={proposals}>
        {(readyList) => {
          const curBriefing = latestBriefing(readyList);
          const curOpen = waiting(readyList);
          const done = decided(readyList);

          if (variant === "drawer" && !curBriefing && curOpen.length === 0 && done.length === 0 && canShowEmpty) {
            return <>{emptyState}</>;
          }

          const openStack = (
            <section ref={openListRef} className="stack" aria-label={t("inbox.da_guardare")}>
              {curOpen.map((p, idx) => (
                <ProposalCard
                  key={p.id}
                  proposal={p}
                  busy={busyId === p.id}
                  onApprove={(instruction) => {
                    markOpenRemoved(idx);
                    onApprove(p.id, instruction);
                  }}
                  onDismiss={() => {
                    markOpenRemoved(idx);
                    onDismiss(p.id);
                  }}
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
                {curBriefing && (
                  <div ref={briefingRef}>
                    <article className="ib-briefing-card" aria-label={curBriefing.title}>
                      <header className="ib-head">
                        <b className="ib-title">{curBriefing.title}</b>
                        <time className="faint text-xs" dateTime={curBriefing.created_at}>
                          {relTime(curBriefing.created_at)}
                        </time>
                      </header>
                      <p className="text-sm ib-briefing-text">{curBriefing.noticed}</p>
                      <div className="ib-briefing-actions">
                        <Button
                          size="sm"
                          variant="ghost"
                          disabled={busyId === curBriefing.id}
                          onClick={() => {
                            markBriefingDismissed();
                            onDismiss(curBriefing.id);
                          }}
                        >
                          {t("inbox.fatto")}
                        </Button>
                      </div>
                    </article>
                  </div>
                )}

                {curOpen.length > 0 && openStack}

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
              {curBriefing && (
                <div ref={briefingRef}>
                  <Panel
                    title={curBriefing.title}
                    icon="bulb"
                    actions={
                      <Button
                        size="sm"
                        variant="ghost"
                        icon="close"
                        disabled={busyId === curBriefing.id}
                        onClick={() => {
                          markBriefingDismissed();
                          onDismiss(curBriefing.id);
                        }}
                      >
                        {t("inbox.fatto")}
                      </Button>
                    }
                  >
                    <p className="text-sm">{curBriefing.noticed}</p>
                  </Panel>
                </div>
              )}
              {curOpen.length === 0 ? emptyState : openStack}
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
    </div>
  );
}
