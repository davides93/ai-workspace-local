import { type FocusEvent, type KeyboardEvent, useRef } from "react";
import { createPortal } from "react-dom";
import { t } from "../i18n";
import { dismissToast, pauseToast, resumeToast, type ToastItem, useToasts } from "../lib/toast";
import { IconButton } from "./Button";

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
 * Renders the toast queue. Normal messages sit in a polite live region, failures in an
 * assertive one (`role="alert"`) so screen readers announce them at once.
 */
export function ToastHost() {
  const toasts = useToasts();
  return createPortal(
    <div className="toasts">
      <div role="status" aria-live="polite" aria-atomic="true">
        {toasts
          .filter((item) => !item.tone)
          .map((item) => (
            <ToastCard key={item.id} item={item} />
          ))}
      </div>
      <div role="alert" aria-live="assertive" aria-atomic="true">
        {toasts
          .filter((item) => item.tone)
          .map((item) => (
            <ToastCard key={item.id} item={item} />
          ))}
      </div>
    </div>,
    document.body,
  );
}
