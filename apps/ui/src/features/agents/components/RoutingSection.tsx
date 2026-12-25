import { useState } from "react";
import type { AgentProfile, InferenceProfile } from "../../../shared/api/types";
import { t, tNode } from "../../../shared/i18n";
import { errorMessage } from "../../../shared/lib/errors";
import { formatFixed } from "../../../shared/lib/format";
import { Button, DecisionDialog, Pill } from "../../../shared/ui";
import { useAgentRouting, useResetRouting } from "../api";

/** "0,75" for a reward mean; "—" while nothing was rewarded. */
const meanText = (m: number | undefined): string => (m === undefined ? "—" : formatFixed(m, 2));

interface Props {
  agent: AgentProfile;
  /** The agent as saved: the statistics only exist for it. `undefined` for a new agent. */
  savedAgent: AgentProfile | undefined;
  profiles: InferenceProfile[];
  onChange: (patch: Partial<AgentProfile>) => void;
}

/**
 * The candidate profiles of an agent. With the setting `routing.bandit` on, each run takes the one that
 * earned the most thumbs up and passed evaluation tasks so far (UCB1: a profile never tried goes first).
 */
export function RoutingSection({ agent, savedAgent, profiles, onChange }: Props) {
  const candidates = agent.candidate_profiles ?? [];
  const hasSaved = (savedAgent?.candidate_profiles ?? []).length > 0;
  const stats = useAgentRouting(agent.id, hasSaved);
  const reset = useResetRouting();
  const [confirmReset, setConfirmReset] = useState(false);
  const toggle = (id: string) =>
    onChange({
      candidate_profiles: candidates.includes(id) ? candidates.filter((c) => c !== id) : [...candidates, id],
    });
  const rows = stats.data?.candidates ?? [];
  return (
    <div className="form-grid">
      <p className="faint text-sm">
        {tNode("agents.facoltativo_elenca_i_profili_tra", { span: <span className="mono">routing.bandit</span> })}
      </p>
      <fieldset className="tr-sources">
        <legend className="field-label">{t("agents.profili_candidati")}</legend>
        {profiles.map((p) => (
          <label key={p.id}>
            <input type="checkbox" checked={candidates.includes(p.id)} onChange={() => toggle(p.id)} /> {p.name}{" "}
            <span className="faint text-xs mono">{p.model || p.runtime_id}</span>
          </label>
        ))}
      </fieldset>
      {hasSaved && (
        <div>
          <div className="row mb-2">
            <b className="text-sm">{t("agents.cosa_ha_imparato_finora")}</b>
            {stats.data && (
              <Pill tone={stats.data.enabled ? "ok" : "neutral"}>
                {stats.data.enabled ? t("agents.router_attivo") : t("agents.router_spento")}
              </Pill>
            )}
            <Button
              size="sm"
              variant="danger"
              onClick={() => setConfirmReset(true)}
              disabled={reset.isPending || rows.every((r) => r.n === 0)}
            >
              {t("agents.azzera")}
            </Button>
          </div>
          {stats.isError && (
            <p className="tr-error" role="alert">
              {errorMessage(stats.error)}
            </p>
          )}
          {rows.length > 0 && (
            <table className="table text-sm" aria-label={t("agents.statistiche_del_router")}>
              <thead>
                <tr>
                  <th>{t("agents.profilo")}</th>
                  <th className="num">{t("agents.valutazioni")}</th>
                  <th className="num">{t("agents.reward_media")}</th>
                </tr>
              </thead>
              <tbody>
                {rows.map((r) => (
                  <tr key={r.profile}>
                    <td className="mono">{r.profile}</td>
                    <td className="num">{r.n}</td>
                    <td className="num">{meanText(r.mean)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
          <p className="faint text-xs mt-2">{t("agents.le_statistiche_riguardano_l_agente")}</p>
        </div>
      )}
      {confirmReset && (
        <DecisionDialog
          title={t("agents.azzera_router_titolo")}
          confirmLabel={t("agents.azzera")}
          onCancel={() => setConfirmReset(false)}
          onConfirm={async () => {
            await reset.mutateAsync(agent.id);
            setConfirmReset(false);
          }}
        >
          <p>{tNode("agents.azzera_router_corpo", { name: <b>{savedAgent?.name || agent.name || agent.id}</b> })}</p>
        </DecisionDialog>
      )}
    </div>
  );
}
