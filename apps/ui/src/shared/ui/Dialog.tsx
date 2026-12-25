import type { ReactNode } from "react";
import { t } from "../i18n";
import { IconButton } from "./Button";
import { ModalShell } from "./modal";
/** Centered modal dialog (confirmations, short forms). */
export function Dialog({
  title,
  onClose,
  children,
  footer,
  size = "md",
  dismissible = true,
}: {
  title: string;
  onClose: () => void;
  children: ReactNode;
  footer?: ReactNode;
  size?: "sm" | "md" | "lg";
  /** Allow closing via the header close button, Escape key, or backdrop click (default: true). */
  dismissible?: boolean;
}) {
  return (
    <ModalShell variant="dialog" title={title} onClose={onClose} className={`dialog-${size}`} dismissible={dismissible}>
      <div className="overlay-head">
        <h2 className="grow">{title}</h2>
        <IconButton
          aria-label={t("ui.chiudi")}
          icon="close"
          onClick={dismissible ? onClose : undefined}
          disabled={!dismissible}
        />
      </div>
      <div className="overlay-body">{children}</div>
      {footer && <div className="overlay-foot">{footer}</div>}
    </ModalShell>
  );
}

/** Side panel (details, long forms). Same behaviour as Dialog: focus trap, Esc, focus restore, aria-modal. */
export function Drawer({
  id,
  title,
  subtitle,
  actions,
  onClose,
  children,
  footer,
}: {
  id?: string;
  title: string;
  subtitle?: string;
  actions?: ReactNode;
  onClose: () => void;
  children: ReactNode;
  footer?: ReactNode;
}) {
  return (
    <ModalShell id={id} variant="drawer" title={title} onClose={onClose}>
      <div className="overlay-head">
        <div className="grow">
          <h2>{title}</h2>
          {subtitle && <div className="muted text-sm">{subtitle}</div>}
        </div>
        {actions}
        <IconButton aria-label={t("ui.chiudi")} icon="close" onClick={onClose} />
      </div>
      <div className="overlay-body">{children}</div>
      {footer && <div className="overlay-foot">{footer}</div>}
    </ModalShell>
  );
}

/** Bottom sheet on phones, centered dialog on wider screens. */
export function Sheet({
  title,
  titleAside,
  onClose,
  children,
  footer,
  restoreFocus,
}: {
  title: string;
  titleAside?: ReactNode;
  onClose: () => void;
  children: ReactNode;
  footer?: ReactNode;
  restoreFocus?: boolean;
}) {
  return (
    <ModalShell variant="sheet" title={title} onClose={onClose} restoreFocus={restoreFocus}>
      <div className="sheet-grip" aria-hidden="true" />
      <div className="overlay-head">
        {titleAside ? (
          <div className="overlay-head-title grow">
            <h2>{title}</h2>
            {titleAside}
          </div>
        ) : (
          <h2 className="grow">{title}</h2>
        )}
        <IconButton aria-label={t("ui.chiudi")} icon="close" onClick={onClose} />
      </div>
      <div className="overlay-body">{children}</div>
      {footer && <div className="overlay-foot overlay-foot-stack">{footer}</div>}
    </ModalShell>
  );
}
