import { type ReactNode, useEffect, useRef, useState } from "react";
import { t } from "../i18n";
import { errorMessage } from "../lib/errors";
import { Button } from "./Button";
import { Dialog } from "./Dialog";
import { Icon } from "./Icon";
/**
 * Confirmation of an action that cannot be undone (delete, discard). Supports both controlled
 * `pending`/`error` props and an async `onConfirm` handler. While pending, dismissal (close button,
 * Escape, backdrop, Cancel) is locked; on failure the dialog stays open with an inline `role="alert"`
 * banner and an enabled retry button.
 */
export function DecisionDialog({
  title,
  children,
  confirmLabel,
  pendingLabel,
  retryLabel = t("ui.riprova"),
  cancelLabel = t("ui.annulla"),
  tone = "danger",
  icon,
  pending,
  error,
  onConfirm,
  onCancel,
}: {
  title: string;
  children: ReactNode;
  confirmLabel: string;
  pendingLabel?: string;
  retryLabel?: string;
  cancelLabel?: string;
  tone?: "danger" | "primary";
  icon?: string;
  pending?: boolean;
  error?: unknown;
  onConfirm: () => void | Promise<unknown>;
  onCancel: () => void;
}) {
  const [internalPending, setInternalPending] = useState(false);
  const [internalError, setInternalError] = useState<unknown>(undefined);
  const mountedRef = useRef(true);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  const isPending = Boolean(pending || internalPending);
  const activeError = error !== undefined && error !== null ? error : internalError;
  const hasError = activeError !== undefined && activeError !== null;

  const handleCancel = () => {
    if (isPending) return;
    setInternalError(undefined);
    onCancel();
  };

  const handleConfirm = () => {
    if (isPending) return;
    setInternalError(undefined);
    try {
      const result = onConfirm();
      if (result && typeof (result as PromiseLike<unknown>).then === "function") {
        setInternalPending(true);
        Promise.resolve(result).then(
          () => {
            if (mountedRef.current) setInternalPending(false);
          },
          (err) => {
            if (mountedRef.current) {
              setInternalPending(false);
              setInternalError(err);
            }
          },
        );
      }
    } catch (err) {
      setInternalError(err);
    }
  };

  return (
    <Dialog
      title={title}
      size="sm"
      onClose={handleCancel}
      dismissible={!isPending}
      footer={
        <>
          <Button onClick={handleCancel} disabled={isPending} data-autofocus>
            {cancelLabel}
          </Button>
          <Button
            variant={tone}
            icon={hasError ? "refresh" : icon}
            pending={isPending}
            pendingLabel={pendingLabel}
            onClick={handleConfirm}
          >
            {hasError ? retryLabel : confirmLabel}
          </Button>
        </>
      }
    >
      {children}
      {hasError && (
        <div className="decision-error" role="alert">
          <Icon name="alert" size={16} />
          <span>{errorMessage(activeError)}</span>
        </div>
      )}
    </Dialog>
  );
}
