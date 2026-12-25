import type { Session } from "../../../shared/api/types";
import { t, tNode } from "../../../shared/i18n";
import { DecisionDialog } from "../../../shared/ui";
import { useDeleteSession } from "../api";
/** Asks before a session and its conversation are removed for good. */
export function DeleteSessionDialog({
  session,
  onClose,
  onDeleted,
}: {
  session: Session;
  onClose: () => void;
  onDeleted: (id: string) => void;
}) {
  const del = useDeleteSession();
  return (
    <DecisionDialog
      title={t("chat.elimina_la_sessione")}
      confirmLabel={t("chat.elimina")}
      pendingLabel={t("chat.elimino")}
      cancelLabel={t("chat.annulla")}
      icon="trash"
      onCancel={onClose}
      onConfirm={async () => {
        await del.mutateAsync(session.id);
        onDeleted(session.id);
        onClose();
      }}
    >
      <p>{tNode("chat.vuoi_eliminare_la_conversazione", { title: <b>{session.title}</b> })}</p>
      {session.worktree && (
        <p className="muted text-sm">
          {tNode("chat.la_sessione_lavora_nel_worktree", { branch: <code>{session.worktree.branch}</code> })}
        </p>
      )}
      {session.last_status === "running" && <p className="muted text-sm">{t("chat.l_ultimo_run_di_questa")}</p>}
    </DecisionDialog>
  );
}
