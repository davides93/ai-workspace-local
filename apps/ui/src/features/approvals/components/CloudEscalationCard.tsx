import { useId } from "react";
import { prettyJson } from "../../../shared/lib/args";
import { cx } from "../../../shared/lib/cx";
import { Button, CodeBlock, Icon, Pill } from "../../../shared/ui";
import { APPROVAL_SHORTCUT_ALLOW, APPROVAL_SHORTCUT_DENY } from "../model/shortcuts";
import type { ApprovalCardProps } from "./ApprovalCard";
import "../approvals.css";

import { t } from "../../../shared/i18n";

export type CloudPrivacyMode = "mask" | "strict" | "off";
export type CloudImagePolicy = "ask" | "strip" | "block" | "allow";

export interface CloudEscalationDetails {
  model: string;
  provider: string;
  reason: string;
  privacyMode?: CloudPrivacyMode;
  imagePolicy?: CloudImagePolicy;
}

const PRIVACY_MODE_KEYS: Record<
  CloudPrivacyMode,
  "approvals.cloud_masking_mask" | "approvals.cloud_masking_strict" | "approvals.cloud_masking_off"
> = {
  mask: "approvals.cloud_masking_mask",
  strict: "approvals.cloud_masking_strict",
  off: "approvals.cloud_masking_off",
};

const IMAGE_POLICY_KEYS: Record<
  CloudImagePolicy,
  | "approvals.cloud_images_ask"
  | "approvals.cloud_images_strip"
  | "approvals.cloud_images_block"
  | "approvals.cloud_images_allow"
> = {
  ask: "approvals.cloud_images_ask",
  strip: "approvals.cloud_images_strip",
  block: "approvals.cloud_images_block",
  allow: "approvals.cloud_images_allow",
};

/** Extracts structured fields from a `cloud_escalation` approval request's JSON arguments. */
export function parseCloudEscalationArgs(args: unknown, fallbackReason: string): CloudEscalationDetails {
  const obj = args && typeof args === "object" && !Array.isArray(args) ? (args as Record<string, unknown>) : {};
  const str = (v: unknown) => (typeof v === "string" && v.trim() ? v.trim() : "");
  const model = str(obj.model) || "—";
  const provider = str(obj.runtime_name) || str(obj.runtime) || "—";
  const reason = str(obj.reason) || fallbackReason || "—";
  const rawPrivacyMode = str(obj.privacy_mode);
  const privacyMode = rawPrivacyMode in PRIVACY_MODE_KEYS ? (rawPrivacyMode as CloudPrivacyMode) : undefined;
  const rawImagePolicy = str(obj.image_policy);
  const imagePolicy = rawImagePolicy in IMAGE_POLICY_KEYS ? (rawImagePolicy as CloudImagePolicy) : undefined;
  return { model, provider, reason, privacyMode, imagePolicy };
}

/**
 * Dedicated confirmation card for `cloud_escalation` requests in `hybrid_ask` mode.
 * Displays structured Model / Provider / Reason fields, a clear data-leaves-device notice,
 * and `Send once` / `Allow for this chat` / `Keep local` actions; raw JSON stays collapsed.
 */
export function CloudEscalationCard({
  request,
  resolved,
  variant = "full",
  pending,
  onRespond,
  allowRemember,
  selected,
  showShortcuts,
  onSelect,
}: ApprovalCardProps) {
  const id = useId();
  const decided = resolved !== undefined;
  const compact = variant === "compact";
  const size = compact ? "sm" : "md";
  const details = parseCloudEscalationArgs(request.args, request.reason);

  return (
    <article
      className={cx(
        "apv",
        "apv-cloud",
        `apv-${variant}`,
        decided ? "is-decided" : "is-open",
        onSelect && "is-selectable",
        selected && "is-selected",
      )}
      aria-labelledby={`${id}-title`}
      aria-current={selected || undefined}
      tabIndex={onSelect ? -1 : undefined}
      data-approval-card={onSelect ? "" : undefined}
      onFocusCapture={onSelect}
      onClick={onSelect}
      data-testid="cloud-escalation-card"
    >
      <header className="apv-cloud-head">
        <span className="apv-cloud-badge" aria-hidden="true">
          <Icon name="shield" size={16} />
        </span>
        <div className="apv-cloud-titles">
          {!decided && <span className="apv-cloud-eyebrow">{t("approvals.cloud_eyebrow")}</span>}
          <h3 id={`${id}-title`} className="apv-cloud-title">
            {t("approvals.cloud_title")}
          </h3>
        </div>
        {decided && (
          <Pill tone={resolved ? "ok" : "neutral"}>
            <Icon name={resolved ? "check" : "lock"} size={12} />
            {resolved ? t("approvals.cloud_sent") : t("approvals.cloud_kept_local")}
          </Pill>
        )}
      </header>

      <dl className="apv-cloud-rows">
        <div className="apv-cloud-row">
          <dt>{t("approvals.cloud_model")}</dt>
          <dd className="mono">{details.model}</dd>
        </div>
        <div className="apv-cloud-row">
          <dt>{t("approvals.cloud_provider")}</dt>
          <dd>{details.provider}</dd>
        </div>
        <div className="apv-cloud-row">
          <dt>{t("approvals.cloud_reason")}</dt>
          <dd>{details.reason}</dd>
        </div>
        {details.privacyMode && (
          <div className="apv-cloud-row">
            <dt>{t("approvals.cloud_masking")}</dt>
            <dd>{t(PRIVACY_MODE_KEYS[details.privacyMode])}</dd>
          </div>
        )}
        {details.imagePolicy && (
          <div className="apv-cloud-row">
            <dt>{t("approvals.cloud_images")}</dt>
            <dd>{t(IMAGE_POLICY_KEYS[details.imagePolicy])}</dd>
          </div>
        )}
      </dl>

      <p className="apv-cloud-privacy">{t("approvals.cloud_privacy")}</p>

      {!decided && onRespond && (
        <div className="apv-cloud-actions">
          <div className="apv-actions">
            <Button
              variant="primary"
              size={size}
              disabled={pending}
              aria-keyshortcuts={showShortcuts ? APPROVAL_SHORTCUT_ALLOW : undefined}
              onClick={() => onRespond("allow")}
            >
              {t("approvals.cloud_send_once")}
              {showShortcuts && <kbd aria-hidden="true">{t("approvals.a")}</kbd>}
            </Button>
            {allowRemember && (
              <Button
                size={size}
                disabled={pending}
                aria-describedby={`${id}-chat-hint`}
                onClick={() => onRespond("allow", true)}
              >
                {t("approvals.cloud_allow_chat")}
              </Button>
            )}
            <Button
              variant="ghost"
              size={size}
              disabled={pending}
              aria-keyshortcuts={showShortcuts ? APPROVAL_SHORTCUT_DENY : undefined}
              onClick={() => onRespond("deny")}
            >
              {t("approvals.cloud_keep_local")}
              {showShortcuts && <kbd aria-hidden="true">{t("approvals.n")}</kbd>}
            </Button>
          </div>
          {allowRemember && (
            <p id={`${id}-chat-hint`} className="apv-cloud-hint">
              {t("approvals.cloud_allow_chat_hint")}
            </p>
          )}
        </div>
      )}

      {request.args !== undefined && (
        <details className="apv-args apv-cloud-details">
          <summary>
            <span className="apv-more">{t("approvals.cloud_details")}</span>
          </summary>
          <CodeBlock code={prettyJson(request.args)} title={t("approvals.cloud_details")} lang="json" />
        </details>
      )}
    </article>
  );
}
