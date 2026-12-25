import { useEffect, useLayoutEffect, useRef, useState } from "react";
import type { ApprovalRequest } from "../../../shared/api/types";
import { t, tNode } from "../../../shared/i18n";
import { isTypingTarget } from "../../../shared/lib/keyboard";
import { useLiveAnnouncement } from "../../../shared/lib/liveStatus";
import { RISK_LABEL } from "../../../shared/lib/risk";
import { useListRemovalFocus } from "../../../shared/lib/useListRemovalFocus";
import { Drawer, LiveStatus } from "../../../shared/ui";
import { CLOUD_IMAGE_CONSENT_TOOL } from "../../chat/model/items";
import { useRespondApproval } from "../api";
import { approvalShortcut, moveSelection, pendingLabel } from "../model/shortcuts";
import { ApprovalCard } from "./ApprovalCard";

function approvalCardTitle(request: ApprovalRequest): string {
  if (request.tool === "cloud_escalation") return t("approvals.cloud_title");
  if (request.tool === CLOUD_IMAGE_CONSENT_TOOL) return t("chat.privacy_image_consent_title");
  return request.tool;
}

function formatApprovalAnnouncement(request: ApprovalRequest, index: number, total: number): string {
  return t("approvals.selected_announcement", {
    pos: index + 1,
    total,
    title: approvalCardTitle(request),
    risk: t("approvals.rischio", { p: RISK_LABEL[request.risk] }),
    pending: pendingLabel(total),
  });
}

/**
 * Side drawer with every pending confirmation. Alt+Shift+A allows and Alt+Shift+N denies the
 * highlighted request (the first one to begin with), ↑/↓ change it, so a queue is cleared from the keyboard.
 */
export function ApprovalDrawer({ items, onClose }: { items: ApprovalRequest[]; onClose: () => void }) {
  const respond = useRespondApproval();
  const [selected, setSelected] = useState(0);
  const index = Math.min(selected, Math.max(0, items.length - 1));
  const busyId = respond.isPending ? respond.variables?.request.id : undefined;

  const { listRef, fallbackRef, markRemoved, clearRemoved } = useListRemovalFocus<HTMLDivElement, HTMLDivElement>(
    items.length,
    { selector: "[data-approval-card]" },
  );
  const live = useLiveAnnouncement();
  const pendingArrowFocusRef = useRef<number | null>(null);
  const pendingRemovalAnnouncementRef = useRef<number | null>(null);
  const prevCountRef = useRef(items.length);

  // Move DOM focus to the selected card only on ArrowUp/ArrowDown so clicking or Tabbing into
  // a card's button or details summary does not pull focus back to the <article>.
  useLayoutEffect(() => {
    const targetIndex = pendingArrowFocusRef.current;
    if (targetIndex === null) return;
    pendingArrowFocusRef.current = null;
    const card = listRef.current?.querySelectorAll<HTMLElement>("[data-approval-card]")?.[targetIndex];
    if (card) {
      card.focus();
      card.scrollIntoView?.({ block: "nearest" });
    }
  }, [selected, listRef]);

  // Announce the newly focused card after a resolved card unmounts, or the updated pending count
  // when a background poll changes the queue size.
  useEffect(() => {
    const prevCount = prevCountRef.current;
    prevCountRef.current = items.length;
    const removedIndex = pendingRemovalAnnouncementRef.current;
    if (removedIndex !== null && items.length < prevCount) {
      pendingRemovalAnnouncementRef.current = null;
      if (items.length === 0) {
        live.announce(pendingLabel(0));
      } else {
        const targetIndex = Math.max(0, removedIndex < items.length ? removedIndex : items.length - 1);
        live.announce(formatApprovalAnnouncement(items[targetIndex], targetIndex, items.length));
      }
    } else if (items.length !== prevCount) {
      pendingRemovalAnnouncementRef.current = null;
      live.announce(pendingLabel(items.length));
    }
  }, [items, live.announce]);

  const submitDecision = (request: ApprovalRequest, decision: "allow" | "deny", itemIndex: number) => {
    markRemoved(itemIndex);
    pendingRemovalAnnouncementRef.current = itemIndex;
    respond.mutate(
      { request, decision },
      {
        onError: () => {
          clearRemoved();
          pendingRemovalAnnouncementRef.current = null;
        },
      },
    );
  };

  // The handler always sees the latest list without re-subscribing on every poll.
  const latest = useRef({ items, index, busyId, announce: live.announce, submitDecision });
  latest.current = { items, index, busyId, announce: live.announce, submitDecision };
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const { items: list, index: cur, busyId: busy, announce, submitDecision: submit } = latest.current;
      const cmd = approvalShortcut(e, { count: list.length, typing: isTypingTarget(e.target) });
      if (!cmd) return;
      e.preventDefault();
      if (cmd === "prev" || cmd === "next") {
        const nextIndex = moveSelection(cur, list.length, cmd);
        pendingArrowFocusRef.current = nextIndex;
        setSelected(nextIndex);
        announce(formatApprovalAnnouncement(list[nextIndex], nextIndex, list.length));
        return;
      }
      const target = list[cur];
      if (target && !busy) submit(target, cmd, cur);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
    // `latest` keeps the listener stable without re-subscribing on every poll.
  }, []);

  return (
    <Drawer
      title={t("approvals.conferme_in_attesa", { length: items.length })}
      subtitle={t("approvals.gli_agenti_e_i_workflow")}
      onClose={onClose}
      footer={
        <p className="apv-hints" aria-label={t("approvals.scorciatoie_da_tastiera")}>
          <span>{tNode("approvals.consenti", { kbd: <kbd>{t("approvals.a")}</kbd> })}</span>
          <span>{tNode("approvals.nega", { kbd: <kbd>{t("approvals.n")}</kbd> })}</span>
          {items.length > 1 && (
            <span>{tNode("approvals.cambia_richiesta", { kbd: <kbd>↑</kbd>, kbd2: <kbd>↓</kbd> })}</span>
          )}
          <span>{tNode("approvals.chiudi", { kbd: <kbd>{t("approvals.esc")}</kbd> })}</span>
        </p>
      }
    >
      <div ref={fallbackRef} tabIndex={-1}>
        <LiveStatus message={live.message} className="apv-status" />
        <div ref={listRef} className="apv-list">
          {items.map((a, i) => (
            <ApprovalCard
              key={a.id}
              request={a}
              selected={i === index}
              showShortcuts={i === index}
              pending={busyId === a.id}
              onSelect={() => setSelected(i)}
              onRespond={(decision) => submitDecision(a, decision, i)}
            />
          ))}
        </div>
      </div>
    </Drawer>
  );
}
