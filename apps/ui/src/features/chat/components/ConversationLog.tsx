import { forwardRef, useImperativeHandle, useRef, type ReactNode } from "react";
import { ErrorState, Icon, SkeletonLines } from "../../../shared/ui";
import type { A2uiAction } from "../a2ui";
import type { ApprovalRequest } from "../../../shared/api/types";
import { itemKey, type Item } from "../model/items";
import { coldBefore, tailSignature } from "../model/scroll";
import type { RunNoticeInfo } from "../model/runNotice";
import type { FeedbackController } from "../useFeedback";
import { ItemView } from "./ItemView";
import { RunNote } from "./RunNote";
import { useStickToBottom } from "./useStickToBottom";

import { t, t as tr } from "../../../shared/i18n";
export interface ConversationLogHandle {
  scrollToBottom: () => void;
}

export interface RoutingBannerInfo {
  title: string;
  messageId?: string;
  reason?: string;
  splitting?: boolean;
  onSplit: () => void;
}

interface Props {
  items: Item[];
  /** `loading` while the history is fetched, `error` when that failed. */
  state: { status: "loading" | "ready" | "error"; error?: unknown; title?: string };
  onRetry: () => void;
  busy: boolean;
  respondingId?: string | null;
  onRespond: (r: ApprovalRequest, d: "allow" | "deny", remember?: boolean) => void;
  onAction: (a: A2uiAction) => void;
  /** Note under a history that ends with a stopped or failed run. */
  notice: RunNoticeInfo | null;
  /** Inline routing divider shown when the single-stream inbox auto-routed a message. */
  routingBanner?: RoutingBannerInfo | null;
  /** Shown when the conversation is empty. */
  empty: ReactNode;
  /** A different conversation: the view starts at its end. */
  sessionKey: string | null;
  /** Thumbs up/down on the final answers. */
  feedback?: FeedbackController;
  /** Something that belongs to the conversation after its last row (a proposal waiting for an answer). */
  footer?: ReactNode;
}

function RoutingDivider({ banner }: { banner: RoutingBannerInfo }) {
  return (
    <div className="ws-route-banner" role="status">
      <span className="ws-route-line" aria-hidden="true" />
      <span className="ws-route-pill">
        <Icon name="route" size={14} />
        <span className="ws-route-label">{tr("chat.indirizzato_a")}</span>
        <strong className="ws-route-target">{banner.title}</strong>
        <span className="ws-route-sep" aria-hidden="true">|</span>
        <button type="button" className="ws-route-split" disabled={banner.splitting} onClick={banner.onSplit}>
          {tr("chat.sposta_in_nuovo_thread")}
        </button>
      </span>
      <span className="ws-route-line" aria-hidden="true" />
    </div>
  );
}

/**
 * The scrolling list of rows. It follows the end of the conversation only while the reader is
 * there; otherwise a "Nuovi messaggi" pill appears. Announces nothing token by token: the live
 * region of the view tells when a reply starts and ends.
 */
export const ConversationLog = forwardRef<ConversationLogHandle, Props>(function ConversationLog(
  { items, state, onRetry, busy, respondingId, onRespond, onAction, notice, routingBanner, empty, sessionKey, feedback, footer },
  ref,
) {
  const scrollRef = useRef<HTMLDivElement>(null);
  const contentRef = useRef<HTMLDivElement>(null);
  // The rows that are far from the end when the conversation opens (see `coldBefore`); the boundary stays where it was while rows arrive.
  const opened = useRef<{ key: string | null; count: number } | null>(null);
  if (state.status !== "ready") opened.current = null;
  else if (!opened.current || opened.current.key !== sessionKey) opened.current = { key: sessionKey, count: items.length };
  const cold = opened.current ? coldBefore(opened.current.count) : 0;
  const { unseen, scrollToBottom } = useStickToBottom(scrollRef, contentRef, sessionKey, tailSignature(items, { notice: !!notice, footer: !!footer }));
  useImperativeHandle(ref, () => ({ scrollToBottom }), [scrollToBottom]);

  // Place the inline routing divider right before the routed (or last) user turn.
  const bannerIndex = (() => {
    if (!routingBanner || items.length === 0) return -1;
    if (routingBanner.messageId) {
      const exact = items.findIndex((it) => it.kind === "user" && it.id === routingBanner.messageId);
      if (exact >= 0) return exact;
    }
    for (let i = items.length - 1; i >= 0; i--) {
      if (items[i].kind === "user") return i;
    }
    return items.length;
  })();

  return (
    <div className="ws-log-wrap">
      <div className="ws-log" ref={scrollRef} role="log" aria-label={t("chat.conversazione")} aria-live="off" tabIndex={0}>
        <div className="ws-log-inner" ref={contentRef}>
          {state.status === "loading" && <SkeletonLines lines={5} />}
          {state.status === "error" && <ErrorState title={state.title ?? t("chat.impossibile_caricare_la_conversazione")} error={state.error} onRetry={onRetry} />}
          {state.status === "ready" && items.length === 0 && empty}
          {state.status === "ready" && items.map((it, i) => (
            <div key={itemKey(it, i)} className="ws-log-entry">
              {routingBanner && i === bannerIndex && <RoutingDivider banner={routingBanner} />}
              <ItemView
                it={it} cold={i < cold} sessionId={sessionKey ?? undefined} onRespond={onRespond} onAction={onAction} busy={busy} respondingId={respondingId}
                {...(it.kind === "text" && feedback
                  ? {
                      rateable: feedback.rateable.has(it.id), rating: feedback.ratings.get(it.id), ratePending: feedback.pendingId === it.id,
                      onRate: feedback.onRate, onClear: feedback.onClear,
                    }
                  : {})}
              />
            </div>
          ))}
          {state.status === "ready" && routingBanner && bannerIndex === items.length && <RoutingDivider banner={routingBanner} />}
          {state.status === "ready" && notice && <RunNote info={notice} />}
          {state.status === "ready" && footer}
        </div>
      </div>
      {unseen && (
        <button type="button" className="ws-newmsg" onClick={scrollToBottom}>
          <Icon name="down" size={14} /> {" "}{tr("chat.nuovi_messaggi")}</button>
      )}
    </div>
  );
});
