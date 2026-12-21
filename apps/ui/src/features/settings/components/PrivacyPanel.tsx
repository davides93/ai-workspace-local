import { t } from "../../../shared/i18n";
import { Icon, Pill, Toggle } from "../../../shared/ui";
import { useRuntimes } from "../../runtimes/api";
import { useConfig, useSetConfig } from "../api";
import { LAYER_LABEL, overriddenBy, WRITABLE, type WritableLayer, writeLayerFor } from "../model/config";
import { isLocalOnly, LOCAL_ONLY_ON, localOnlyWrites, privacyLines } from "../model/privacy";
import { CloudPrivacyControls } from "./CloudPrivacyControls";

/**
 * «Privacy e controllo»: what stays on the device, what can leave it, one switch («Solo locale») that blocks remote
 * cloud models and turns off web search, automatic update checks and web reading of the proactive assistant, and
 * workspace-wide defaults for cloud masking and cloud image handling.
 */
export function PrivacyPanel({
  layer = "global",
  simple = false,
  showLayerScope = false,
}: {
  layer?: WritableLayer;
  simple?: boolean;
  showLayerScope?: boolean;
} = {}) {
  const cfg = useConfig();
  const runtimes = useRuntimes();
  const setConfig = useSetConfig();
  const eff = cfg.data?.effective;
  if (!eff) return null;
  const on = isLocalOnly(eff);
  const lines = privacyLines(eff, runtimes.data);
  const apply = (next: boolean) => {
    for (const [key, value] of localOnlyWrites(next, eff)) {
      const targetLayer = simple ? writeLayerFor(cfg.data, key) : layer;
      setConfig.mutate({ layer: targetLayer, key, value, title: key, simple });
    }
  };
  const offlineOverriddenBy =
    !simple && cfg.data
      ? LOCAL_ONLY_ON.reduce<WritableLayer | null>((highest, [key]) => {
          const over = overriddenBy(cfg.data!, layer, key);
          if (!over) return highest;
          if (!highest || WRITABLE.indexOf(over) > WRITABLE.indexOf(highest)) return over;
          return highest;
        }, null)
      : null;

  return (
    <section className="panel set-privacy" aria-labelledby="privacy-title" data-testid="privacy-panel">
      <div className="set-privacy-head">
        <div className="set-mode-text">
          <div className="set-title-row">
            <b id="privacy-title">{t("settings.privacy_e_controllo")}</b>
            {showLayerScope && !simple && (
              <Pill tone="neutral">{t("settings.writes_to_layer", { layer: LAYER_LABEL[layer] })}</Pill>
            )}
          </div>
          <span className="faint text-sm">{t("settings.privacy_solo_locale_dettaglio")}</span>
        </div>
        <Toggle
          checked={on}
          onChange={apply}
          label={t("settings.privacy_solo_locale")}
          disabled={setConfig.isPending}
        />
      </div>
      {offlineOverriddenBy && (
        <p className="set-warn text-xs">
          <Icon name="alert" size={13} />
          <span>{t("settings.privacy_override_hint", { p: LAYER_LABEL[offlineOverriddenBy] })}</span>
        </p>
      )}
      <p className="set-privacy-state">
        <Pill tone={on ? "ok" : "neutral"}>
          {on ? t("settings.privacy_solo_locale_attivo") : t("settings.privacy_solo_locale_spento")}
        </Pill>
      </p>
      <CloudPrivacyControls
        effective={eff}
        view={cfg.data}
        layer={layer}
        simple={simple}
        disabled={setConfig.isPending}
      />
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
