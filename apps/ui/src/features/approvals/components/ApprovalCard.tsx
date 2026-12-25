import { useId } from "react";
import { Link } from "../../../app/router";
import type { ApprovalRequest } from "../../../shared/api/types";
import { prettyJson, summarizeArgs } from "../../../shared/lib/args";
import { cx } from "../../../shared/lib/cx";
import { RISK_LABEL, RISK_TONE } from "../../../shared/lib/risk";
import { chatPathForRun } from "../../../shared/lib/runIndex";
import { Button, CodeBlock, Icon, Pill } from "../../../shared/ui";
import { isManagementTool } from "../../ask/model";
import { CLOUD_IMAGE_CONSENT_TOOL } from "../../chat/model/items";
import { APPROVAL_SHORTCUT_ALLOW, APPROVAL_SHORTCUT_DENY } from "../model/shortcuts";
import { CloudEscalationCard } from "./CloudEscalationCard";
import "../approvals.css";

import { t, t as tr } from "../../../shared/i18n";
export interface ApprovalCardProps {
  request: ApprovalRequest;
  /** The decision already taken (`true` = allowed). While undefined the card offers the buttons. */
  resolved?: boolean;
  /** `compact` is for narrow spaces (inspector, overview): smaller buttons, no run line. */
  variant?: "full" | "compact";
  /** A response to this request is on its way. */
  pending?: boolean;
  onRespond?: (decision: "allow" | "deny", remember?: boolean) => void;
  /**
   * Offers "Consenti per la sessione" (only meaningful inside a chat session). Never for the management tools of the
   * Assistente (`aiw_*`): each of their requests is decided on its own, whatever the caller asks.
   */
  allowRemember?: boolean;
  /** The turn had read content from outside (web, browser, mail, MCP, a sub-agent) before this request: say so. */
  afterExternal?: boolean;
  /** The request the drawer shortcuts act on. */
  selected?: boolean;
  /** Shows the Alt+Shift+A / Alt+Shift+N key hints on the buttons. */
  showShortcuts?: boolean;
  onSelect?: () => void;
}

/**
 * THE confirmation card: shown inline in the chat, in the run inspector, on the overview and in the
 * confirmation drawer. Tool, risk, reason, the arguments (one line, full JSON on demand) and the
 * decision buttons, or the decision once it is taken.
 */
export function ApprovalCard(props: ApprovalCardProps) {
  const id = useId();
  if (props.request.tool === "cloud_escalation") {
    return <CloudEscalationCard {...props} />;
  }
  const {
    request,
    resolved,
    variant = "full",
    pending,
    onRespond,
    allowRemember,
    afterExternal,
    selected,
    showShortcuts,
    onSelect,
  } = props;
  const decided = resolved !== undefined;
  const compact = variant === "compact";
  const size = compact ? "sm" : "md";

  if (request.tool === CLOUD_IMAGE_CONSENT_TOOL) {
    const args = (request.args && typeof request.args === "object" ? request.args : {}) as Record<string, unknown>;
    const imageCount = typeof args.image_count === "number" && args.image_count > 0 ? Math.floor(args.image_count) : 1;
    const runtime =
      typeof args.runtime_name === "string" && args.runtime_name
        ? args.runtime_name
        : typeof args.runtime === "string" && args.runtime
          ? args.runtime
          : "cloud";
    const model = typeof args.model === "string" && args.model ? args.model : "";
    const target = model ? `${runtime} (${model})` : runtime;
    return (
      <article
        className={cx(
          "apv",
          `apv-${variant}`,
          "apv-risk-medium",
          "apv-privacy",
          decided ? "is-decided" : "is-open",
          onSelect && "is-selectable",
          selected && "is-selected",
        )}
        aria-labelledby={`${id}-tool`}
        aria-current={selected || undefined}
        tabIndex={onSelect ? -1 : undefined}
        data-approval-card={onSelect ? "" : undefined}
        onFocusCapture={onSelect}
        onClick={onSelect}
      >
        <header className="apv-head">
          <Icon name="shield" size={16} />
          <b id={`${id}-tool`} className="apv-tool">
            {t("chat.privacy_image_consent_title")}
          </b>
          {decided && (
            <Pill tone={resolved ? "ok" : "neutral"}>
              <Icon name={resolved ? "check" : "shield"} size={12} />
              {resolved ? t("chat.privacy_image_allowed") : t("chat.privacy_image_kept_stripped")}
            </Pill>
          )}
        </header>
        <p className="apv-reason">{t("chat.privacy_image_consent_body", { n: imageCount, target })}</p>
        {!decided && onRespond && (
          <div className="apv-actions">
            <Button
              variant="primary"
              size={size}
              icon="check"
              disabled={pending}
              aria-keyshortcuts={showShortcuts ? APPROVAL_SHORTCUT_ALLOW : undefined}
              onClick={() => onRespond("allow")}
            >
              {t("chat.privacy_allow_image_once")}
              {showShortcuts && <kbd aria-hidden="true">{t("approvals.a")}</kbd>}
            </Button>
            <Button
              size={size}
              disabled={pending}
              aria-keyshortcuts={showShortcuts ? APPROVAL_SHORTCUT_DENY : undefined}
              onClick={() => onRespond("deny")}
            >
              {t("chat.privacy_keep_stripped")}
              {showShortcuts && <kbd aria-hidden="true">{t("approvals.n")}</kbd>}
            </Button>
          </div>
        )}
      </article>
    );
  }

  const summary = summarizeArgs(request.args, 400);
  const chatPath = chatPathForRun(request.run_id);
  return (
    <article
      className={cx(
        "apv",
        `apv-${variant}`,
        `apv-risk-${request.risk}`,
        decided ? "is-decided" : "is-open",
        onSelect && "is-selectable",
        selected && "is-selected",
      )}
      aria-labelledby={`${id}-tool`}
      aria-current={selected || undefined}
      tabIndex={onSelect ? -1 : undefined}
      data-approval-card={onSelect ? "" : undefined}
      onFocusCapture={onSelect}
      onClick={onSelect}
    >
      {!decided && !compact && !onSelect && <span className="apv-eyebrow">{t("approvals.serve_la_tua_conferma")}</span>}
      <header className="apv-head">
        <Icon name="shield" size={16} />
        <b id={`${id}-tool`} className="apv-tool mono">
          {request.tool}
        </b>
        <Pill tone={RISK_TONE[request.risk]}>{t("approvals.rischio", { p: RISK_LABEL[request.risk] })}</Pill>
        {decided && (
          <Pill tone={resolved ? "ok" : "crit"}>
            <Icon name={resolved ? "check" : "close"} size={12} />
            {resolved ? t("approvals.consentito") : t("approvals.negato")}
          </Pill>
        )}
      </header>
      <p className="apv-reason">{request.reason}</p>
      {afterExternal && !decided && (
        <p className="apv-external">
          <Icon name="alert" size={14} />
          <span>
            <b>{t("ask.dopo_contenuti_esterni")}</b> {t("ask.dopo_contenuti_esterni_hint")}
          </span>
        </p>
      )}
      {summary && (
        <details className="apv-args">
          <summary>
            <code className="apv-summary">{summary}</code>
            <span className="apv-more">{t("approvals.argomenti")}</span>
          </summary>
          <CodeBlock code={prettyJson(request.args)} title={t("approvals.argomenti")} lang="json" />
        </details>
      )}
      {!decided && onRespond && (
        <div className="apv-actions">
          <Button
            variant="primary"
            size={size}
            icon="check"
            disabled={pending}
            aria-keyshortcuts={showShortcuts ? APPROVAL_SHORTCUT_ALLOW : undefined}
            onClick={() => onRespond("allow")}
          >
            {t("approvals.allow")}
            {showShortcuts && <kbd aria-hidden="true">{t("approvals.a")}</kbd>}
          </Button>
          {allowRemember && !isManagementTool(request.tool) && (
            <Button
              size={size}
              disabled={pending}
              onClick={() => onRespond("allow", true)}
              title={tr("approvals.non_chiedere_piu_conferma_per")}
            >
              {t("approvals.consenti_per_la_sessione")}
            </Button>
          )}
          <Button
            variant="danger"
            size={size}
            disabled={pending}
            aria-keyshortcuts={showShortcuts ? APPROVAL_SHORTCUT_DENY : undefined}
            onClick={() => onRespond("deny")}
          >
            {t("approvals.deny")}
            {showShortcuts && <kbd aria-hidden="true">{t("approvals.n")}</kbd>}
          </Button>
        </div>
      )}
      {!compact && (
        <footer className="apv-meta">
          <span>
            {t("approvals.run_label")} <code>{request.run_id}</code>
          </span>
          {chatPath && (
            <Link to={chatPath} className="apv-link">
              {t("approvals.apri_la_sessione")} <Icon name="forward" size={12} />
            </Link>
          )}
        </footer>
      )}
    </article>
  );
}
