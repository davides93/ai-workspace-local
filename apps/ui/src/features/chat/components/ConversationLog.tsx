import {
  Fragment,
  memo,
  type ReactNode,
  type Ref,
  useEffect,
  useImperativeHandle,
  useMemo,
  useRef,
  useState,
} from "react";
import type { ApprovalRequest, CompareGroup, TurnVersionsResponse } from "../../../shared/api/types";
import { t, t as tr } from "../../../shared/i18n";
import { isUnauthorized } from "../../../shared/lib/errors";
import { useConnection } from "../../../shared/query/system";
import { ErrorState, Icon, OfflineState, SkeletonLines } from "../../../shared/ui";
import type { A2uiAction } from "../a2ui";
import { type Item, itemKeys, type KbCitation } from "../model/items";
import type { RunNoticeInfo } from "../model/runNotice";
import { coldBefore, tailSignature } from "../model/scroll";
import type { FeedbackController } from "../useFeedback";
import { CompareTurnCard } from "./CompareTurnCard";
import { ItemView } from "./ItemView";
import { RunNote } from "./RunNote";
import { useStickToBottom } from "./useStickToBottom";
export interface ConversationLogHandle {
  scrollToBottom: () => void;
}

const JUMP_HIGHLIGHT_MS = 2_400;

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
  /** Shown when the conversation is empty. */
  empty: ReactNode;
  /** A different conversation: the view starts at its end. */
  sessionKey: string | null;
  /** Deep-linked message ID (`?message=<id>`) to scroll into view and highlight. */
  targetMessageId?: string | null;
  /** Thumbs up/down on the final answers. */
  feedback?: FeedbackController;
  /** Fork a new thread starting at this message. */
  onBranch?: (messageId: string) => void;
  /** Opens the passage preview drawer for a clicked KB citation. */
  onSelectCitation?: (citation: KbCitation) => void;
  /** Edit a persisted user message in place. */
  onEdit?: (messageId: string, content: string) => Promise<boolean> | void;
  /** Regenerate an assistant reply in place. */
  onRegenerate?: (messageId: string) => void;
  /** Turn version metadata keyed by message ID. */
  versions?: Record<string, TurnVersionsResponse>;
  /** Switch a turn to a saved version snapshot. */
  onSwitchVersion?: (messageId: string, versionId: string) => Promise<boolean>;
  /** Unresolved multi-model compare groups for this conversation. */
  compares?: CompareGroup[];
  /** Currently resolving compare group (promoting a candidate or merging). */
  compareResolving?: { groupId: string; candidateId?: string; merging?: boolean } | null;
  onStopCompareCandidate?: (runId: string) => void;
  onSelectCompareCandidate?: (groupId: string, candidateId: string) => void;
  onMergeCompare?: (groupId: string) => void;
  /** Something that belongs to the conversation after its last row (a proposal waiting for an answer). */
  footer?: ReactNode;
  ref?: Ref<ConversationLogHandle>;
}

/**
 * The scrolling list of rows. It follows the end of the conversation only while the reader is
 * there; otherwise a "Nuovi messaggi" pill appears. Announces nothing token by token: the live
 * region of the view tells when a reply starts and ends.
 */
export const ConversationLog = memo(function ConversationLog({
  items,
  state,
  onRetry,
  busy,
  respondingId,
  onRespond,
  onAction,
  notice,
  empty,
  sessionKey,
  targetMessageId,
  feedback,
  onBranch,
  onSelectCitation,
  onEdit,
  onRegenerate,
  versions,
  onSwitchVersion,
  compares,
  compareResolving,
  onStopCompareCandidate,
  onSelectCompareCandidate,
  onMergeCompare,
  footer,
  ref,
}: Props) {
  const { lost } = useConnection();
  const scrollRef = useRef<HTMLDivElement>(null);
  const contentRef = useRef<HTMLDivElement>(null);
  const [highlightedId, setHighlightedId] = useState<string | null>(null);
  const jumpedRef = useRef<string | null>(null);
  const keys = useMemo(() => itemKeys(items, versions), [items, versions]);
  const unresolvedCompares = useMemo(
    () => (compares ?? []).filter((g) => g.status !== "selected" && g.status !== "merged"),
    [compares],
  );
  const { byAnchor, trailingCompares } = useMemo(() => {
    const map = new Map<string, CompareGroup[]>();
    const trailing: CompareGroup[] = [];
    const userIds = new Set(items.filter((it) => it.kind === "user").map((it) => it.id));
    for (const g of unresolvedCompares) {
      if (userIds.has(g.anchor_message_id)) {
        const list = map.get(g.anchor_message_id);
        if (list) list.push(g);
        else map.set(g.anchor_message_id, [g]);
      } else {
        trailing.push(g);
      }
    }
    return { byAnchor: map, trailingCompares: trailing };
  }, [items, unresolvedCompares]);
  // The rows that are far from the end when the conversation opens (see `coldBefore`); the boundary stays where it was while rows arrive.
  const opened = useRef<{ key: string | null; count: number } | null>(null);
  if (state.status !== "ready") opened.current = null;
  else if (!opened.current || opened.current.key !== sessionKey)
    opened.current = { key: sessionKey, count: items.length };
  const cold = opened.current ? coldBefore(opened.current.count) : 0;
  const { unseen, scrollToBottom, pauseStick } = useStickToBottom(
    scrollRef,
    contentRef,
    sessionKey,
    tailSignature(items, { notice: !!notice, footer: !!footer || unresolvedCompares.length > 0 }),
    !!targetMessageId,
  );
  useImperativeHandle(ref, () => ({ scrollToBottom }), [scrollToBottom]);

  useEffect(() => {
    if (!targetMessageId) {
      jumpedRef.current = null;
      setHighlightedId(null);
      return;
    }
    if (state.status !== "ready") return;
    const jumpKey = `${sessionKey ?? ""}::${targetMessageId}`;
    if (jumpedRef.current === jumpKey) return;
    const container = scrollRef.current;
    if (!container) return;
    const selector = `[data-message-id="${typeof CSS !== "undefined" && CSS.escape ? CSS.escape(targetMessageId) : targetMessageId.replace(/"/g, '\\"')}"]`;
    const target = container.querySelector<HTMLElement>(selector);
    if (!target) return;

    jumpedRef.current = jumpKey;
    pauseStick();
    const reduceMotion =
      typeof window !== "undefined" && window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
    if (typeof target.scrollIntoView === "function") {
      target.scrollIntoView({ block: "center", behavior: reduceMotion ? "auto" : "smooth" });
    }
    setHighlightedId(targetMessageId);
    const timer = setTimeout(() => {
      setHighlightedId((cur) => (cur === targetMessageId ? null : cur));
    }, JUMP_HIGHLIGHT_MS);
    return () => clearTimeout(timer);
  }, [sessionKey, targetMessageId, state.status, items.length, pauseStick]);

  const renderCompare = (g: CompareGroup) => (
    <CompareTurnCard
      key={g.id}
      group={g}
      resolving={compareResolving?.groupId === g.id}
      selectingId={compareResolving?.groupId === g.id ? (compareResolving.candidateId ?? null) : null}
      merging={compareResolving?.groupId === g.id && !!compareResolving.merging}
      onStopCandidate={onStopCompareCandidate}
      onSelectCandidate={onSelectCompareCandidate}
      onMerge={onMergeCompare}
    />
  );

  return (
    <div className="ws-log-wrap">
      <div
        className="ws-log"
        ref={scrollRef}
        role="log"
        aria-label={t("chat.conversazione")}
        aria-live="off"
        tabIndex={0}
      >
        <div className="ws-log-inner" ref={contentRef}>
          {state.status === "loading" && <SkeletonLines lines={5} />}
          {state.status === "error" &&
            (lost && !isUnauthorized(state.error) ? (
              <OfflineState />
            ) : (
              <ErrorState
                title={state.title ?? t("chat.impossibile_caricare_la_conversazione")}
                error={state.error}
                onRetry={onRetry}
              />
            ))}
          {state.status === "ready" && items.length === 0 && unresolvedCompares.length === 0 && empty}
          {state.status === "ready" &&
            items.map((it, i) => {
              const rowId = it.kind === "user" || it.kind === "text" ? it.id : undefined;
              const isTarget = !!targetMessageId && rowId === targetMessageId;
              const isHighlighted = !!highlightedId && rowId === highlightedId;
              return (
                <Fragment key={keys[i]}>
                  <ItemView
                    it={it}
                    cold={i < cold && !isTarget}
                    highlighted={isHighlighted}
                    sessionId={sessionKey ?? undefined}
                    onRespond={onRespond}
                    onAction={onAction}
                    busy={busy}
                    respondingId={respondingId}
                    onBranch={onBranch}
                    onSelectCitation={onSelectCitation}
                    onEdit={onEdit}
                    onRegenerate={onRegenerate}
                    versions={it.kind === "text" ? versions?.[it.id] : undefined}
                    onSwitchVersion={onSwitchVersion}
                    {...(it.kind === "text" && feedback
                      ? {
                          rateable: feedback.rateable.has(it.id),
                          rating: feedback.ratings.get(it.id),
                          ratePending: feedback.pendingId === it.id,
                          onRate: feedback.onRate,
                          onClear: feedback.onClear,
                        }
                      : {})}
                  />
                  {it.kind === "user" && byAnchor.get(it.id)?.map(renderCompare)}
                </Fragment>
              );
            })}
          {state.status === "ready" && trailingCompares.map(renderCompare)}
          {state.status === "ready" && notice && <RunNote info={notice} busy={busy} />}
          {state.status === "ready" && footer}
        </div>
      </div>
      {unseen && (
        <button type="button" className="ws-newmsg" onClick={scrollToBottom}>
          <Icon name="down" size={14} /> {tr("chat.nuovi_messaggi")}
        </button>
      )}
    </div>
  );
});
