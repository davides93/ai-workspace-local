import { t } from "../../../shared/i18n";
import { Pill, Segmented, Toggle } from "../../../shared/ui";
import { useRuntimes } from "../../runtimes/api";
import { useConfig, useSetConfig } from "../api";
import {
  type CloudImagePolicy,
  type CloudMaskingMode,
  cloudImagePolicy,
  cloudMaskingMode,
  isLocalOnly,
  localOnlyWrites,
  privacyLines,
} from "../model/privacy";

/**
 * «Privacy e controllo»: what stays on the device, what can leave it, one switch («Solo locale») that blocks remote
 * cloud models and turns off web search, automatic update checks and web reading of the proactive assistant, and
 * workspace-wide defaults for cloud masking and cloud image handling.
 */
export function PrivacyPanel() {
  const cfg = useConfig();
  const runtimes = useRuntimes();
  const setConfig = useSetConfig();
  const eff = cfg.data?.effective;
  if (!eff) return null;
  const on = isLocalOnly(eff);
  const masking = cloudMaskingMode(eff);
  const imagePolicy = cloudImagePolicy(eff);
  const lines = privacyLines(eff, runtimes.data);
  const apply = (next: boolean) => {
    for (const [key, value] of localOnlyWrites(next, eff))
      setConfig.mutate({ layer: "global", key, value, title: key });
  };
  const setMasking = (value: CloudMaskingMode) =>
    setConfig.mutate({
      layer: "global",
      key: "privacy.cloud_masking_mode",
      value,
      title: t("settings.privacy_cloud_masking"),
    });
  const setImagePolicy = (value: CloudImagePolicy) =>
    setConfig.mutate({
      layer: "global",
      key: "privacy.cloud_image_policy",
      value,
      title: t("settings.privacy_cloud_images"),
    });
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
          disabled={setConfig.isPending}
        />
      </div>
      <p className="set-privacy-state">
        <Pill tone={on ? "ok" : "neutral"}>
          {on ? t("settings.privacy_solo_locale_attivo") : t("settings.privacy_solo_locale_spento")}
        </Pill>
      </p>
      <div className="set-privacy-controls">
        <div className="set-privacy-control">
          <div className="set-mode-text">
            <b>{t("settings.privacy_cloud_masking")}</b>
            <span className="faint text-sm">{t("settings.privacy_cloud_masking_hint")}</span>
          </div>
          <Segmented
            label={t("settings.privacy_cloud_masking")}
            value={masking}
            onChange={setMasking}
            options={[
              { id: "mask", label: t("settings.privacy_masking_mask") },
              { id: "strict", label: t("settings.privacy_masking_strict") },
              { id: "off", label: t("settings.privacy_masking_off") },
            ]}
          />
        </div>
        <div className="set-privacy-control">
          <div className="set-mode-text">
            <b>{t("settings.privacy_cloud_images")}</b>
            <span className="faint text-sm">{t("settings.privacy_cloud_images_hint")}</span>
          </div>
          <Segmented
            label={t("settings.privacy_cloud_images")}
            value={imagePolicy}
            onChange={setImagePolicy}
            options={[
              { id: "ask", label: t("settings.privacy_images_ask") },
              { id: "strip", label: t("settings.privacy_images_strip") },
              { id: "allow", label: t("settings.privacy_images_allow") },
              { id: "block", label: t("settings.privacy_images_block") },
            ]}
          />
        </div>
      </div>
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
