import { t as tr } from "../../../shared/i18n";
import { Button, Icon } from "../../../shared/ui";
import type { StreamStatus } from "../useConversation";

/**
 * Concise connection-status banner shown above the composer when a live run stream is
 * reconnecting or has lost its connection, offering manual Retry and Reload recovery actions.
 */
export function StreamStatusBanner({
  status,
  onRetry,
  onReload,
}: {
  status: StreamStatus;
  onRetry: () => void;
  onReload: () => void;
}) {
  if (status !== "reconnecting" && status !== "disconnected") return null;
  const disconnected = status === "disconnected";
  return (
    <div
      className={`ws-stream-bar${disconnected ? " is-disconnected" : " is-reconnecting"}`}
      role={disconnected ? "alert" : "status"}
    >
      <Icon name={disconnected ? "alert" : "refresh"} size={14} className="ws-stream-bar-icon" />
      <span className="ws-stream-bar-text">
        {tr(disconnected ? "chat.stream_disconnected" : "chat.stream_reconnecting")}
      </span>
      <div className="ws-stream-bar-actions">
        <Button size="sm" variant="default" onClick={onRetry}>
          {tr("chat.stream_retry")}
        </Button>
        <Button size="sm" variant="ghost" onClick={onReload}>
          {tr("chat.stream_reload")}
        </Button>
      </div>
    </div>
  );
}
