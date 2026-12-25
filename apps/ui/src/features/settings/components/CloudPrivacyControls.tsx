import { useId } from "react";
import type { ConfigView } from "../../../shared/api/types";
import { t } from "../../../shared/i18n";
import { Icon, Segmented } from "../../../shared/ui";
import { useConfig, useSetConfig } from "../api";
import { activeUserLayer, hasOwn, LAYER_LABEL, overriddenBy, type WritableLayer } from "../model/config";
import {
  type CloudImagePolicy,
  type CloudMaskingMode,
  cloudImageLabel,
  cloudImagePolicy,
  cloudMaskingLabel,
  cloudMaskingMode,
  isCloudImagePolicyBlocked,
  isCloudMaskingBlocked,
  workspaceCloudImageCeiling,
  workspaceCloudMaskingCeiling,
} from "../model/privacy";

/**
 * Shared segmented controls for workspace-wide cloud masking and cloud image handling defaults.
 * Used in both `PrivacyPanel` (`/settings`) and the unified Privacy and cloud card in `MoreSheet`.
 * With `layer` (Developer settings) they write to that layer; without it, or in Simple mode, to the
 * person's own active layer and never to the workspace.
 */
export function CloudPrivacyControls({
  config,
  effective,
  layer,
  simple = false,
  disabled = false,
}: {
  config?: ConfigView;
  effective: Record<string, unknown> | undefined;
  layer?: WritableLayer;
  simple?: boolean;
  disabled?: boolean;
}) {
  const cfg = useConfig();
  const view = config ?? cfg.data;
  const setConfig = useSetConfig();
  const maskingHintId = useId();
  const imagesHintId = useId();
  const masking = cloudMaskingMode(effective);
  const imagePolicy = cloudImagePolicy(effective);
  const chosenLayer = simple ? undefined : layer;
  // The workspace's own value limits the other layers, not an edit of the workspace itself.
  const editsWorkspace = chosenLayer === "workspace";
  const maskingCeiling = editsWorkspace ? null : workspaceCloudMaskingCeiling(view);
  const imageCeiling = editsWorkspace ? null : workspaceCloudImageCeiling(view);
  const maskingRestricted = maskingCeiling !== null && maskingCeiling !== "off";
  const imageRestricted = imageCeiling !== null && imageCeiling !== "allow";
  const isDisabled = disabled || setConfig.isPending;
  const targetLayer = (key: string) => chosenLayer ?? activeUserLayer(view, key);
  const shadowing = (key: string, restricted: boolean) => {
    const over = chosenLayer && view ? overriddenBy(view, chosenLayer, key) : null;
    // A stricter workspace already has its own notice.
    return over === "workspace" && restricted ? null : over;
  };
  const maskingOverriddenBy = shadowing("privacy.cloud_masking_mode", maskingRestricted);
  const imagesOverriddenBy = shadowing("privacy.cloud_image_policy", imageRestricted);

  const setMasking = (value: CloudMaskingMode) => {
    if (isDisabled || value === masking || isCloudMaskingBlocked(value, maskingCeiling)) return;
    setConfig.mutate({
      layer: targetLayer("privacy.cloud_masking_mode"),
      key: "privacy.cloud_masking_mode",
      value,
      title: t("settings.privacy_cloud_masking"),
      simple,
    });
  };

  const setImagePolicy = (value: CloudImagePolicy) => {
    if (isDisabled || value === imagePolicy || isCloudImagePolicyBlocked(value, imageCeiling)) return;
    setConfig.mutate({
      layer: targetLayer("privacy.cloud_image_policy"),
      key: "privacy.cloud_image_policy",
      value,
      title: t("settings.privacy_cloud_images"),
      simple,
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
            {
              id: "mask",
              label: t("settings.privacy_masking_mask"),
              disabled: isDisabled || isCloudMaskingBlocked("mask", maskingCeiling),
            },
            {
              id: "strict",
              label: t("settings.privacy_masking_strict"),
              disabled: isDisabled || isCloudMaskingBlocked("strict", maskingCeiling),
            },
            {
              id: "off",
              label: t("settings.privacy_masking_off"),
              disabled: isDisabled || isCloudMaskingBlocked("off", maskingCeiling),
            },
          ]}
        />
        {maskingRestricted && maskingCeiling && (
          <div className="ws-note ws-note-warn" role="status" data-testid="cloud-masking-workspace-notice">
            <Icon name="lock" size={15} />
            <span>
              {t("settings.privacy_cloud_masking_workspace_restricted", {
                mode: cloudMaskingLabel(maskingCeiling),
              })}
            </span>
          </div>
        )}
      </div>
      {maskingOverriddenBy && (
        <OverrideHint
          own={view && chosenLayer ? hasOwn(view, chosenLayer, "privacy.cloud_masking_mode") : false}
          by={maskingOverriddenBy}
        >
          {cloudMaskingLabel(masking)}
        </OverrideHint>
      )}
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
            {
              id: "ask",
              label: t("settings.privacy_images_ask"),
              disabled: isDisabled || isCloudImagePolicyBlocked("ask", imageCeiling),
            },
            {
              id: "strip",
              label: t("settings.privacy_images_strip"),
              disabled: isDisabled || isCloudImagePolicyBlocked("strip", imageCeiling),
            },
            {
              id: "allow",
              label: t("settings.privacy_images_allow"),
              disabled: isDisabled || isCloudImagePolicyBlocked("allow", imageCeiling),
            },
            {
              id: "block",
              label: t("settings.privacy_images_block"),
              disabled: isDisabled || isCloudImagePolicyBlocked("block", imageCeiling),
            },
          ]}
        />
        {imageRestricted && imageCeiling && (
          <div className="ws-note ws-note-warn" role="status" data-testid="cloud-images-workspace-notice">
            <Icon name="lock" size={15} />
            <span>
              {t("settings.privacy_cloud_images_workspace_restricted", {
                policy: cloudImageLabel(imageCeiling),
              })}
            </span>
          </div>
        )}
      </div>
      {imagesOverriddenBy && (
        <OverrideHint
          own={view && chosenLayer ? hasOwn(view, chosenLayer, "privacy.cloud_image_policy") : false}
          by={imagesOverriddenBy}
        >
          {cloudImageLabel(imagePolicy)}
        </OverrideHint>
      )}
    </div>
  );
}

/** Says that a stronger layer decides the value, so writing in the chosen one does not change it. */
function OverrideHint({ own, by, children }: { own: boolean; by: WritableLayer; children: string }) {
  return (
    <p className="set-warn text-xs">
      <Icon name="alert" size={13} />
      <span>
        {own
          ? t("settings.lo_strato_lo_sovrascrive", { p: LAYER_LABEL[by] })
          : t("settings.lo_strato_definisce_gia_un", { p: LAYER_LABEL[by] })}
        {t("settings.il_valore_effettivo_resta")}
        <b>{children}</b>.
      </span>
    </p>
  );
}
