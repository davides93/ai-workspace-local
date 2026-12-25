import { useState } from "react";
import { useInlineFocus } from "../../shared/lib/useInlineFocus";
import { Button, EmptyState, Page, PageHeader, QueryState } from "../../shared/ui";
import { useAgents } from "../agents/api";
import { useChannels } from "./api";
import { AddChannel } from "./components/AddChannel";
import { ChannelCard } from "./components/ChannelCard";
import { ContextsPanel } from "./components/ContextsPanel";
import { DraftsPanel } from "./components/DraftsPanel";
import { alwaysOnNote } from "./model/channels";
import "./channels.css";

import { t } from "../../shared/i18n";
/**
 * `#/channels` — "Canali": talk to the assistant from Telegram, Slack or email. Off by default; only the people
 * on the list are heard; by default the assistant can only read.
 */
export function ChannelsView() {
  const channels = useChannels();
  const agents = useAgents();
  const [adding, setAdding] = useState(false);
  const { triggerRef: addTriggerRef, targetRef: addPanelRef } = useInlineFocus<HTMLButtonElement, HTMLDivElement>(
    adding,
  );
  return (
    <Page>
      <PageHeader
        eyebrow={t("nav.group_work")}
        title={t("channels.canali")}
        subtitle={t("channels.parla_con_l_assistente_da")}
        actions={
          !adding && (
            <Button ref={addTriggerRef} variant="primary" icon="plus" onClick={() => setAdding(true)}>
              {t("channels.aggiungi_un_canale")}
            </Button>
          )
        }
      />
      <p className="muted text-sm">{alwaysOnNote()}</p>
      {adding && <AddChannel panelRef={addPanelRef} onDone={() => setAdding(false)} />}
      <QueryState query={channels}>
        {(list) =>
          list.length === 0 && !adding ? (
            <EmptyState
              headingLevel={2}
              icon="send"
              title={t("channels.nessun_canale_collegato")}
              description={t("channels.collega_telegram_slack_o_una")}
              action={
                <Button variant="primary" onClick={() => setAdding(true)}>
                  {t("channels.aggiungi_un_canale")}
                </Button>
              }
            />
          ) : (
            <div className="stack stack-lg">
              {list.map((c) => (
                <ChannelCard key={c.id} channel={c} agents={agents.data ?? []} />
              ))}
            </div>
          )
        }
      </QueryState>
      <ChannelsExtras />
    </Page>
  );
}

/** The two panels that depend on the channels: linked conversations and email drafts. */
function ChannelsExtras() {
  const channels = useChannels();
  const list = channels.data ?? [];
  if (list.length === 0) return null;
  return (
    <>
      <ContextsPanel channels={list} />
      <DraftsPanel channels={list} />
    </>
  );
}
