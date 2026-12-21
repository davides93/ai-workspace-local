import type { ConfigView } from "../../../shared/api/types";
import { t } from "../../../shared/i18n";
import { Icon, Segmented } from "../../../shared/ui";
import { useSetConfig } from "../api";
import { hasOwn, LAYER_LABEL, overriddenBy, type WritableLayer, writeLayerFor } from "../model/config";
import { type CloudImagePolicy, type CloudMaskingMode, cloudImagePolicy, cloudMaskingMode } from "../model/privacy";

/**
 * Shared segmented controls for workspace-wide cloud masking and cloud image handling defaults.
 * Used in both `PrivacyPanel` (`/settings`) and the unified Privacy and cloud card in `MoreSheet`.
 */
export function CloudPrivacyControls({
  effective,
  view,
  layer = "global",
  simple = false,
  disabled = false,
}: {
  effective: Record<string, unknown> | undefined;
  view?: ConfigView;
  layer?: WritableLayer;
  simple?: boolean;
  disabled?: boolean;
}) {
  const setConfig = useSetConfig();
  const masking = cloudMaskingMode(effective);
  const imagePolicy = cloudImagePolicy(effective);
  const isDisabled = disabled || setConfig.isPending;

  const maskingOptions: { id: CloudMaskingMode; label: string; disabled: boolean }[] = [
    { id: "mask", label: t("settings.privacy_masking_mask"), disabled: isDisabled },
    { id: "strict", label: t("settings.privacy_masking_strict"), disabled: isDisabled },
    { id: "off", label: t("settings.privacy_masking_off"), disabled: isDisabled },
  ];
  const imageOptions: { id: CloudImagePolicy; label: string; disabled: boolean }[] = [
    { id: "ask", label: t("settings.privacy_images_ask"), disabled: isDisabled },
    { id: "strip", label: t("settings.privacy_images_strip"), disabled: isDisabled },
    { id: "allow", label: t("settings.privacy_images_allow"), disabled: isDisabled },
    { id: "block", label: t("settings.privacy_images_block"), disabled: isDisabled },
  ];

  const maskingOverriddenBy = !simple && view ? overriddenBy(view, layer, "privacy.cloud_masking_mode") : null;
  const imagesOverriddenBy = !simple && view ? overriddenBy(view, layer, "privacy.cloud_image_policy") : null;

  const setMasking = (value: CloudMaskingMode) => {
    if (isDisabled || value === masking) return;
    const targetLayer = simple ? writeLayerFor(view, "privacy.cloud_masking_mode") : layer;
    setConfig.mutate({
      layer: targetLayer,
      key: "privacy.cloud_masking_mode",
      value,
      title: t("settings.privacy_cloud_masking"),
      simple,
    });
  };

  const setImagePolicy = (value: CloudImagePolicy) => {
    if (isDisabled || value === imagePolicy) return;
    const targetLayer = simple ? writeLayerFor(view, "privacy.cloud_image_policy") : layer;
    setConfig.mutate({
      layer: targetLayer,
      key: "privacy.cloud_image_policy",
      value,
      title: t("settings.privacy_cloud_images"),
      simple,
    });
  };

  const maskingLabel = maskingOptions.find((o) => o.id === masking)?.label ?? masking;
  const imagesLabel = imageOptions.find((o) => o.id === imagePolicy)?.label ?? imagePolicy;

  return (
    <div className="set-privacy-controls">
      <div className="set-privacy-control">
        <div className="set-mode-text">
          <b>{t("settings.privacy_cloud_masking")}</b>
          <span className="faint text-sm">{t("settings.privacy_cloud_masking_hint")}</span>
        </div>
        <Segmented
          className="seg-wrap"
          label={t("settings.privacy_cloud_masking")}
          value={masking}
          onChange={setMasking}
          options={maskingOptions}
        />
      </div>
      {maskingOverriddenBy && view && (
        <p className="set-warn text-xs">
          <Icon name="alert" size={13} />
          <span>
            {hasOwn(view, layer, "privacy.cloud_masking_mode")
              ? t("settings.lo_strato_lo_sovrascrive", { p: LAYER_LABEL[maskingOverriddenBy] })
              : t("settings.lo_strato_definisce_gia_un", { p: LAYER_LABEL[maskingOverriddenBy] })}
            {t("settings.il_valore_effettivo_resta")}
            <b>{maskingLabel}</b>.
          </span>
        </p>
      )}
      <div className="set-privacy-control">
        <div className="set-mode-text">
          <b>{t("settings.privacy_cloud_images")}</b>
          <span className="faint text-sm">{t("settings.privacy_cloud_images_hint")}</span>
        </div>
        <Segmented
          className="seg-wrap"
          label={t("settings.privacy_cloud_images")}
          value={imagePolicy}
          onChange={setImagePolicy}
          options={imageOptions}
        />
      </div>
      {imagesOverriddenBy && view && (
        <p className="set-warn text-xs">
          <Icon name="alert" size={13} />
          <span>
            {hasOwn(view, layer, "privacy.cloud_image_policy")
              ? t("settings.lo_strato_lo_sovrascrive", { p: LAYER_LABEL[imagesOverriddenBy] })
              : t("settings.lo_strato_definisce_gia_un", { p: LAYER_LABEL[imagesOverriddenBy] })}
            {t("settings.il_valore_effettivo_resta")}
            <b>{imagesLabel}</b>.
          </span>
        </p>
      )}
    </div>
  );
}
