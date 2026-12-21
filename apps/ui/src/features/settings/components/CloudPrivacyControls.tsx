import { useId } from "react";
import { t } from "../../../shared/i18n";
import { Segmented } from "../../../shared/ui";
import { useSetConfig } from "../api";
import { type CloudImagePolicy, type CloudMaskingMode, cloudImagePolicy, cloudMaskingMode } from "../model/privacy";

/**
 * Shared segmented controls for workspace-wide cloud masking and cloud image handling defaults.
 * Used in both `PrivacyPanel` (`/settings`) and the unified Privacy and cloud card in `MoreSheet`.
 */
export function CloudPrivacyControls({
  effective,
  disabled = false,
}: {
  effective: Record<string, unknown> | undefined;
  disabled?: boolean;
}) {
  const setConfig = useSetConfig();
  const maskingHintId = useId();
  const imagesHintId = useId();
  const masking = cloudMaskingMode(effective);
  const imagePolicy = cloudImagePolicy(effective);
  const isDisabled = disabled || setConfig.isPending;

  const setMasking = (value: CloudMaskingMode) => {
    if (isDisabled || value === masking) return;
    setConfig.mutate({
      layer: "global",
      key: "privacy.cloud_masking_mode",
      value,
      title: t("settings.privacy_cloud_masking"),
    });
  };

  const setImagePolicy = (value: CloudImagePolicy) => {
    if (isDisabled || value === imagePolicy) return;
    setConfig.mutate({
      layer: "global",
      key: "privacy.cloud_image_policy",
      value,
      title: t("settings.privacy_cloud_images"),
    });
  };

  return (
    <div className="set-privacy-controls">
      <div className="set-privacy-control">
        <div className="set-mode-text">
          <b>{t("settings.privacy_cloud_masking")}</b>
          <span id={maskingHintId} className="faint text-sm">
            {t("settings.privacy_cloud_masking_hint")}
          </span>
        </div>
        <Segmented
          className="seg-wrap"
          label={t("settings.privacy_cloud_masking")}
          aria-describedby={maskingHintId}
          value={masking}
          onChange={setMasking}
          options={[
            { id: "mask", label: t("settings.privacy_masking_mask"), disabled: isDisabled },
            { id: "strict", label: t("settings.privacy_masking_strict"), disabled: isDisabled },
            { id: "off", label: t("settings.privacy_masking_off"), disabled: isDisabled },
          ]}
        />
      </div>
      <div className="set-privacy-control">
        <div className="set-mode-text">
          <b>{t("settings.privacy_cloud_images")}</b>
          <span id={imagesHintId} className="faint text-sm">
            {t("settings.privacy_cloud_images_hint")}
          </span>
        </div>
        <Segmented
          className="seg-wrap"
          label={t("settings.privacy_cloud_images")}
          aria-describedby={imagesHintId}
          value={imagePolicy}
          onChange={setImagePolicy}
          options={[
            { id: "ask", label: t("settings.privacy_images_ask"), disabled: isDisabled },
            { id: "strip", label: t("settings.privacy_images_strip"), disabled: isDisabled },
            { id: "allow", label: t("settings.privacy_images_allow"), disabled: isDisabled },
            { id: "block", label: t("settings.privacy_images_block"), disabled: isDisabled },
          ]}
        />
      </div>
    </div>
  );
}
