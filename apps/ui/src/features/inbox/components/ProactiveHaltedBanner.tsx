import { t } from "../../../shared/i18n";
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
}: {
  disabled: boolean;
  hasDisabledChannels?: boolean;
  onResume: () => void;
}) {
  return (
    <div className="ib-halted" role="status">
      <Icon name="alert" size={16} />
      <div className="ib-halted-body">
        <b>{t("inbox.proactive_halted_title")}</b>
        <span className="text-xs muted">{t("inbox.proactive_halted_hint")}</span>
        {hasDisabledChannels && (
          <span className="text-xs muted">{t("inbox.proactive_halted_channels_hint")}</span>
        )}
      </div>
      <Button size="sm" variant="primary" disabled={disabled} onClick={onResume}>
        {t("inbox.proactive_resume")}
      </Button>
    </div>
  );
}
