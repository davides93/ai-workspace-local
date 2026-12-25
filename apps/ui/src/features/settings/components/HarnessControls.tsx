import { useState } from "react";
import type { ConfigView } from "../../../shared/api/types";
import { t } from "../../../shared/i18n";
import { useLiveAnnouncement } from "../../../shared/lib/liveStatus";
import { isCloudModelsBlocked } from "../../../shared/lib/routing";
import { Button, LiveStatus, Pill } from "../../../shared/ui";
import { useProactiveTick } from "../../inbox/api";
import type { WritableLayer } from "../model/config";
import { HarnessVersions } from "./HarnessVersions";

interface Props {
  view: ConfigView;
  layer: WritableLayer;
  pending: boolean;
  commit: (key: string, title: string, value: unknown) => void;
}

/** All actions go through the engine. A tick produces proposals and never approves them. */
export function HarnessControls({ view, layer, pending, commit }: Props) {
  const tick = useProactiveTick();
  const [versionsOpen, setVersionsOpen] = useState(false);
  const [activeAction, setActiveAction] = useState<"local" | "hybrid" | "level" | null>(null);
  const values = view.effective;
  const mode = values["routing.mode"] ?? "local_only";
  const level = values["proactive.level"] ?? "off";
  const local = mode === "local_only";
  const restricted = isCloudModelsBlocked(view);
  const hybridBlocked = restricted || layer === "workspace" || mode === "hybrid_ask";
  const checkBlocked = level === "off";
  const busy = pending || tick.isPending;
  const result = tick.data;
  const resultText = result
    ? [
        result.reason ?? result.model_skipped ?? t("settings.h_count", { count: result.proposals.length }),
        result.delegated_to,
      ]
        .filter(Boolean)
        .join(" ")
    : "";
  const tickAnnouncement = useLiveAnnouncement(tick.isPending ? "" : resultText, { delay: 0 });
  const runCommit = (action: "local" | "hybrid" | "level", key: string, value: unknown) => {
    if (busy) return;
    setActiveAction(action);
    commit(key, "Harness 2", value);
  };
  return (
    <div className="panel set-bg" id="harness">
      <LiveStatus message={tickAnnouncement.message} />
      <h3 className="set-bg-title">Harness 2 · {t("settings.assistente_proattivo")}</h3>
      <p className="set-bg-line">
        <Pill tone={local || restricted ? "ok" : "info"}>
          {local || restricted ? t("settings.h_local") : String(mode)}
        </Pill>
        <span>
          {String(values["proactive.agent"] ?? "operator")} · {String(values["proactive.interval_minutes"] ?? 30)} min ·{" "}
          {String(values["proactive.daily_budget_minutes"] ?? 15)} min/{t("settings.h_day")}
        </span>
      </p>
      <p className="set-hint">{t("settings.h_review")}</p>
      <div className="set-bg-actions">
        <Button
          disabled={local}
          pending={pending && activeAction === "local"}
          aria-disabled={!local && busy ? true : undefined}
          onClick={() => runCommit("local", "routing.mode", "local_only")}
        >
          {t("settings.h_local")}
        </Button>
        <Button
          disabled={hybridBlocked}
          pending={pending && activeAction === "hybrid"}
          aria-disabled={!hybridBlocked && busy ? true : undefined}
          onClick={() => runCommit("hybrid", "routing.mode", "hybrid_ask")}
        >
          {t("settings.h_hybrid")}
        </Button>
        <Button
          pending={pending && activeAction === "level"}
          aria-disabled={busy ? true : undefined}
          onClick={() => runCommit("level", "proactive.level", level === "off" ? "propose" : "off")}
        >
          {level === "off" ? t("settings.h_enable") : t("settings.h_pause")}
        </Button>
        <Button
          variant="primary"
          disabled={checkBlocked}
          pending={tick.isPending}
          aria-disabled={!checkBlocked && busy ? true : undefined}
          onClick={() => {
            if (!busy) tick.mutate();
          }}
        >
          {t("settings.h_check")}
        </Button>
      </div>
      {restricted && <p className="set-hint">{t("settings.h_restricted")}</p>}
      {result && (
        <p className="set-bg-line">
          {result.reason ?? result.model_skipped ?? t("settings.h_count", { count: result.proposals.length })}
          {result.delegated_to && <Pill>{result.delegated_to}</Pill>}
        </p>
      )}
      <details className="hv-details" onToggle={(event) => setVersionsOpen(event.currentTarget.open)}>
        <summary className="hv-summary">{t("settings.h_versions")}</summary>
        {versionsOpen && <HarnessVersions />}
      </details>
    </div>
  );
}
