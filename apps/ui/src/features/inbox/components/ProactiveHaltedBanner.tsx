import type { RefObject } from "react";
import { t } from "../../../shared/i18n";
import { useDismissFocus } from "../../../shared/lib/useDismissFocus";
import { Button, Icon, LiveStatus } from "../../../shared/ui";
import "../inbox.css";

/**
 * Shared Kill Switch halt status banner rendered by `ProactiveControls`, `ProactiveDrawer`, and `InboxView`.
 * Accepts `disabled` and `onResume` so callers keep a single `useSetProactiveLevel` subscription, and
 * accepts `halted` so callers can keep the companion `LiveStatus` region persistently mounted.
 */
export function ProactiveHaltedBanner({
  halted = true,
  disabled,
  hasDisabledChannels = false,
  onResume,
  fallbackRef,
  onFallback,
}: {
  halted?: boolean;
  disabled: boolean;
  hasDisabledChannels?: boolean;
  onResume: () => void;
  fallbackRef?: RefObject<HTMLElement | null>;
  onFallback?: () => void;
}) {
  const announcement = halted
    ? [
        t("inbox.proactive_halted_title"),
        t("inbox.proactive_halted_hint"),
        hasDisabledChannels ? t("inbox.proactive_halted_channels_hint") : "",
      ]
        .filter(Boolean)
        .join(" ")
    : "";
  const { regionRef, markDismissed } = useDismissFocus<HTMLDivElement>({
    active: halted,
    fallbackRef,
    onFallback,
  });

  return (
    <>
      <LiveStatus message={announcement} />
      {halted && (
        <div ref={regionRef} className="ib-halted">
          <Icon name="alert" size={16} />
          <div className="ib-halted-body">
            <b>{t("inbox.proactive_halted_title")}</b>
            <span className="text-xs muted">{t("inbox.proactive_halted_hint")}</span>
            {hasDisabledChannels && <span className="text-xs muted">{t("inbox.proactive_halted_channels_hint")}</span>}
          </div>
          <Button
            size="sm"
            variant="primary"
            disabled={disabled}
            onClick={() => {
              markDismissed();
              onResume();
            }}
          >
            {t("inbox.proactive_resume")}
          </Button>
        </div>
      )}
    </>
  );
}
