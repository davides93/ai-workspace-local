import { t } from "../../../shared/i18n";
import { Pill, Toggle } from "../../../shared/ui";
import { useRuntimes } from "../../runtimes/api";
import { useConfig, useSetConfigBatch } from "../api";
import { activeUserLayer } from "../model/config";
import { isLocalOnly, localOnlyWrites, privacyLines } from "../model/privacy";
import { CloudPrivacyControls } from "./CloudPrivacyControls";

/**
 * «Privacy e controllo»: what stays on the device, what can leave it, one switch («Solo locale») that blocks remote
 * cloud models and turns off web search, automatic update checks and web reading of the proactive assistant, and
 * workspace-wide defaults for cloud masking and cloud image handling.
 */
export function PrivacyPanel() {
  const cfg = useConfig();
  const runtimes = useRuntimes();
  const setConfigBatch = useSetConfigBatch();
  const eff = cfg.data?.effective;
  if (!eff) return null;
  const on = isLocalOnly(eff);
  const lines = privacyLines(eff, runtimes.data);
  const apply = (next: boolean) => {
    setConfigBatch.mutate({
      entries: localOnlyWrites(next, eff).map(([key, value]) => ({
        layer: activeUserLayer(cfg.data, key),
        key,
        value,
      })),
      title: t("settings.privacy_solo_locale"),
    });
  };
  return (
    <section className="panel set-privacy" aria-labelledby="privacy-title" data-testid="privacy-panel">
      <div className="set-privacy-head">
        <div className="set-mode-text">
          <b id="privacy-title">{t("settings.privacy_e_controllo")}</b>
          <span className="faint text-sm">{t("settings.privacy_solo_locale_dettaglio")}</span>
        </div>
        <Toggle
          checked={on}
          onChange={apply}
          label={t("settings.privacy_solo_locale")}
          disabled={setConfigBatch.isPending}
        />
      </div>
      <p className="set-privacy-state">
        <Pill tone={on ? "ok" : "neutral"}>
          {on ? t("settings.privacy_solo_locale_attivo") : t("settings.privacy_solo_locale_spento")}
        </Pill>
      </p>
      <CloudPrivacyControls config={cfg.data} effective={eff} disabled={setConfigBatch.isPending} />
      <ul className="set-privacy-list" aria-label={t("settings.privacy_cosa_esce")}>
        {lines.map((l) => (
          <li key={l.id} data-leaves={l.leaves ? "yes" : "no"}>
            {l.text}
          </li>
        ))}
      </ul>
      <p className="set-hint">{t("settings.privacy_non_blocca")}</p>
    </section>
  );
}
