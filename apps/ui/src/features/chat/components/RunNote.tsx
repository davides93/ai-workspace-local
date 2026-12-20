import { Link } from "../../../app/router";
import { cx } from "../../../shared/lib/cx";
import { Icon } from "../../../shared/ui";
import { runNoticeAction, useChatActions } from "../ChatActions";
import type { RunNoticeInfo } from "../model/runNotice";

/**
 * How a run ended, when it did not end well: stopped by the user (neutral), runtime failure
 * (critical, with a way to the runtimes), blocked by a hook (warning). `live` announces it to
 * assistive technology; a note rebuilt from history is read in order instead. In the simple interface the
 * link is replaced by buttons (`info.actions`): ask the assistant, or show every section.
 */
export function RunNote({
  info,
  message,
  live = false,
  busy = false,
}: {
  info: RunNoticeInfo;
  message?: string;
  live?: boolean;
  busy?: boolean;
}) {
  const chat = useChatActions();
  const hasActions = !!chat && !!info.actions && info.actions.length > 0;
  const hasControls = hasActions || !!info.link;
  return (
    <div
      className={cx("ws-note", `ws-note-${info.tone}`)}
      role={live ? (info.tone === "crit" ? "alert" : "status") : undefined}
    >
      <Icon name={info.icon} size={18} />
      <div className="ws-note-body">
        <b>{info.title}</b>
        {message && <span className="ws-note-msg">{message}</span>}
        {info.hint && <span className="ws-note-hint">{info.hint}</span>}
      </div>
      {hasControls && (
        <div className="ws-note-controls">
          {hasActions &&
            info.actions!.map((a) =>
              a.kind === "retry" ? (
                <button
                  key={a.kind}
                  type="button"
                  className="ws-note-retry"
                  disabled={busy}
                  onClick={() => runNoticeAction(a, chat)}
                >
                  <Icon name="refresh" size={13} />
                  <span>{a.label}</span>
                </button>
              ) : (
                <button key={a.kind} type="button" className="ws-note-link" onClick={() => runNoticeAction(a, chat)}>
                  {a.label} <Icon name="forward" size={12} />
                </button>
              ),
            )}
          {info.link && (
            <Link to={info.link.to} className="ws-note-link">
              {info.link.label} <Icon name="forward" size={12} />
            </Link>
          )}
        </div>
      )}
    </div>
  );
}
