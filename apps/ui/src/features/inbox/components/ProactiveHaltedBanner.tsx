import type { RefObject } from "react";
import { t } from "../../../shared/i18n";
import { useDismissFocus } from "../../../shared/lib/useDismissFocus";
import { Button, Icon } from "../../../shared/ui";
import "../inbox.css";

/**
 * Shared Kill Switch halt status banner rendered by `ProactiveControls` and `ProactiveDrawer`.
 * Accepts `disabled` and `onResume` so callers keep a single `useSetProactiveLevel` subscription.
 */
export function ProactiveHaltedBanner({
  disabled,
  hasDisabledChannels = false,
  onResume,
  fallbackRef,
  onFallback,
}: {
  disabled: boolean;
  hasDisabledChannels?: boolean;
  onResume: () => void;
  fallbackRef?: RefObject<HTMLElement | null>;
  onFallback?: () => void;
}) {
  const { regionRef, markDismissed } = useDismissFocus<HTMLDivElement>({
    fallbackRef,
    onFallback,
  });

  return (
    <div ref={regionRef} className="ib-halted" role="status">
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
  );
}
