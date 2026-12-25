import { type FocusEvent, type KeyboardEvent, useEffect, useRef } from "react";
import { createPortal } from "react-dom";
import { t } from "../i18n";
import { useLiveAnnouncement } from "../lib/liveStatus";
import { dismissToast, pauseToast, resumeToast, type ToastItem, useToasts } from "../lib/toast";
import { IconButton } from "./Button";
import { LiveAlert, LiveStatus } from "./LiveStatus";

function ToastCard({ item }: { item: ToastItem }) {
  const hovered = useRef(false);
  const focused = useRef(false);

  const onMouseEnter = () => {
    hovered.current = true;
    pauseToast(item.id);
  };

  const onMouseLeave = () => {
    hovered.current = false;
    if (!focused.current) resumeToast(item.id);
  };

  const onFocus = () => {
    focused.current = true;
    pauseToast(item.id);
  };

  const onBlur = (e: FocusEvent<HTMLDivElement>) => {
    if (!e.currentTarget.contains(e.relatedTarget as Node | null)) {
      focused.current = false;
      if (!hovered.current) resumeToast(item.id);
    }
  };

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    if (e.key === "Escape") {
      e.stopPropagation();
      dismissToast(item.id);
    }
  };

  return (
    <div
      className={item.tone ? `toast ${item.tone}` : "toast"}
      data-own-keys=""
      onMouseEnter={onMouseEnter}
      onMouseLeave={onMouseLeave}
      onFocus={onFocus}
      onBlur={onBlur}
      onKeyDown={onKeyDown}
    >
      <span className="toast-text">{item.text}</span>
      <IconButton
        icon="close"
        size={14}
        className="toast-close"
        aria-label={t("ui.chiudi")}
        onClick={() => dismissToast(item.id)}
      />
    </div>
  );
}

/**
 * Renders the toast queue. Visual toast cards stay outside live containers so close buttons are
 * never read as part of status broadcasts, while two persistent screen-reader-only live regions
 * announce only newly enqueued polite and critical toast messages.
 */
export function ToastHost() {
  const toasts = useToasts();
  const politeLive = useLiveAnnouncement();
  const assertiveLive = useLiveAnnouncement();
  const seenIdsRef = useRef<Set<number>>(new Set());

  const politeToasts = toasts.filter((item) => !item.tone);
  const critToasts = toasts.filter((item) => Boolean(item.tone));

  useEffect(() => {
    const newPolite: string[] = [];
    const newCrit: string[] = [];
    for (const item of toasts) {
      if (seenIdsRef.current.has(item.id)) continue;
      if (item.tone) newCrit.push(item.text);
      else newPolite.push(item.text);
    }
    seenIdsRef.current = new Set(toasts.map((item) => item.id));

    if (newPolite.length > 0) {
      politeLive.announce(newPolite.join(". "));
    } else if (toasts.every((item) => Boolean(item.tone))) {
      politeLive.clear();
    }

    if (newCrit.length > 0) {
      assertiveLive.announce(newCrit.join(". "));
    } else if (toasts.every((item) => !item.tone)) {
      assertiveLive.clear();
    }
  }, [toasts, politeLive.announce, politeLive.clear, assertiveLive.announce, assertiveLive.clear]);

  return createPortal(
    <section className="toasts" aria-label={t("settings.notifiche")}>
      <LiveStatus message={politeLive.message} />
      <LiveAlert message={assertiveLive.message} />
      <div>
        {politeToasts.map((item) => (
          <ToastCard key={item.id} item={item} />
        ))}
      </div>
      <div>
        {critToasts.map((item) => (
          <ToastCard key={item.id} item={item} />
        ))}
      </div>
    </section>,
    document.body,
  );
}
