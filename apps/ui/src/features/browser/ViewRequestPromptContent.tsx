import type { BrowserViewRequests } from "../../shared/api/types";
import { Button, Sheet } from "../../shared/ui";
import "./browser.css";
import { minutesLeft, useViewDecision } from "./view";

import { t } from "../../shared/i18n";

export function ViewRequestPromptContent({
  first,
  viewers,
}: {
  first?: BrowserViewRequests["requests"][number];
  viewers: string[];
}) {
  const { decide, revoke } = useViewDecision();
  return (
    <>
      {first && (
        <Sheet
          title={t("browser.ask_title")}
          onClose={() => decide.mutate({ id: first.id, approve: false })}
          footer={
            <>
              <Button variant="primary" disabled={decide.isPending} onClick={() => decide.mutate({ id: first.id, approve: true })}>{t("browser.ask_allow")}</Button>
              <Button disabled={decide.isPending} onClick={() => decide.mutate({ id: first.id, approve: false })}>{t("browser.ask_deny")}</Button>
            </>
          }
        >
          <div className="stack">
            <p>{t("browser.ask_body", { device: first.device })}</p>
            <p className="muted">{t("browser.ask_hint", { left: minutesLeft(first.expires_in_s) })}</p>
          </div>
        </Sheet>
      )}
      {viewers.length > 0 && (
        <div className="view-bar" role="status">
          <span>{t("browser.viewing_now", { devices: viewers.join(", ") })}</span>
          <Button size="sm" variant="danger" disabled={revoke.isPending} onClick={() => revoke.mutate()}>{t("browser.viewing_stop")}</Button>
        </div>
      )}
    </>
  );
}
