import { type ReactNode, useState } from "react";
import type { AgentProfile, SavedPrompt } from "../../../shared/api/types";
import { t } from "../../../shared/i18n";
import { Button, EmptyState, Icon, SkeletonLines } from "../../../shared/ui";
import { SimpleFirstRunPanel } from "../../home/components/SimpleFirstRun";
import { useSimpleFirstRun } from "../../home/useSimpleFirstRun";
import { useProactiveStatus } from "../../inbox/api";
import { useSetProactiveLevel } from "../../inbox/useSetProactiveLevel";
import { useConfig } from "../../settings/api";
import { ChatEmpty } from "./ChatEmpty";

const PROACTIVE_OPTIN_KEY = "aiw.simple.proactive_optin";

function readOptInDismissed(): boolean {
  try {
    return localStorage.getItem(PROACTIVE_OPTIN_KEY) === "dismissed";
  } catch {
    return false;
  }
}

function ProactiveOptIn() {
  const cfg = useConfig();
  const status = useProactiveStatus();
  const { setLevel, isPending } = useSetProactiveLevel();
  const [dismissed, setDismissed] = useState(readOptInDismissed);

  const level = status.data?.level ?? cfg.data?.effective["proactive.level"];
  if (dismissed || level !== "off") return null;

  const dismiss = () => {
    setDismissed(true);
    try {
      localStorage.setItem(PROACTIVE_OPTIN_KEY, "dismissed");
    } catch {
      /* storage unavailable: stays hidden for this session */
    }
  };

  return (
    <section className="ws-proactive-optin" aria-label={t("inbox.proactive_optin_title")}>
      <div className="ws-proactive-optin-head">
        <Icon name="bulb" size={16} />
        <b>{t("inbox.proactive_optin_title")}</b>
      </div>
      <p className="muted text-sm">{t("inbox.proactive_optin_body")}</p>
      <div className="ws-proactive-optin-actions">
        <Button size="sm" variant="primary" disabled={isPending} onClick={() => setLevel("propose")}>
          {t("inbox.proactive_optin_enable")}
        </Button>
        <Button size="sm" variant="ghost" disabled={isPending} onClick={dismiss}>
          {t("inbox.proactive_optin_dismiss")}
        </Button>
      </div>
    </section>
  );
}

/**
 * What the simple chat shows where an empty conversation (or no conversation at all) would be: the «Per iniziare» panel
 * while nothing can answer yet (no model, no engine, no session to start from), else the usual starting ideas. It is
 * the one way out that does not need the assistant, together with «Mostra tutte le sezioni».
 *
 * With no session at all the panel is shown whatever the state is: its button («Inizia una chat») creates the first one.
 * `fallback` is the plain empty state to use if the data it needs could not be read.
 */
export function SimpleEmpty({
  noSession,
  agent,
  selectedAgentId,
  onPick,
  pinnedPrompts,
  onPickPrompt,
  hasDocuments,
  onOpenDocuments,
  onPickDocuments,
  fallback,
}: {
  noSession: boolean;
  agent?: AgentProfile | null;
  selectedAgentId?: string;
  onPick: (text: string) => void;
  pinnedPrompts?: SavedPrompt[];
  onPickPrompt?: (prompt: SavedPrompt) => void;
  hasDocuments?: boolean;
  onOpenDocuments?: () => void;
  onPickDocuments?: (text: string) => void;
  fallback?: ReactNode;
}) {
  const first = useSimpleFirstRun();
  if (!first.state) {
    if (first.failed) {
      return (
        <>
          {fallback ?? (
            <ChatEmpty
              simple
              agent={agent}
              onPick={onPick}
              pinnedPrompts={pinnedPrompts}
              onPickPrompt={onPickPrompt}
              hasDocuments={hasDocuments}
              onOpenDocuments={onOpenDocuments}
              onPickDocuments={onPickDocuments}
            />
          )}
        </>
      );
    }
    return (
      <div className="ws-firstrun" role="status" aria-label={t("chat.carico_la_conversazione")}>
        <SkeletonLines lines={3} />
      </div>
    );
  }
  if (noSession || first.state.kind !== "chat") {
    return (
      <div className="ws-firstrun">
        <SimpleFirstRunPanel
          state={first.state}
          models={first.models}
          runtimes={first.runtimes}
          profile={first.profile}
          device={first.device}
          followsAdviser={first.followsAdviser}
          selectedAgentId={selectedAgentId}
        />
      </div>
    );
  }
  return (
    <>
      <ChatEmpty
        simple
        agent={agent}
        onPick={onPick}
        pinnedPrompts={pinnedPrompts}
        onPickPrompt={onPickPrompt}
        hasDocuments={hasDocuments}
        onOpenDocuments={onOpenDocuments}
        onPickDocuments={onPickDocuments}
      />
      <ProactiveOptIn />
    </>
  );
}

/** The plain empty state of a chat with no session, for when the first-run data cannot be read (the button creates the first session). */
export function NoSessionState({ action }: { action: ReactNode }) {
  return (
    <EmptyState
      icon="chat"
      title={t("chat.nessuna_sessione")}
      description={t("chat.crea_la_prima_sessione_per")}
      action={action}
    />
  );
}
