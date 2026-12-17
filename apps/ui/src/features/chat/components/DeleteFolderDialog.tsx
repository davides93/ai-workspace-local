import { Button, Dialog } from "../../../shared/ui";
import type { SessionFolder } from "../../../shared/api/types";
import { useDeleteSessionFolder } from "../api";

import { t, tNode } from "../../../shared/i18n";

/** Confirms deleting a flat folder while reassuring the user that member chats stay ungrouped. */
export function DeleteFolderDialog({ folder, onClose }: { folder: SessionFolder; onClose: () => void }) {
  const del = useDeleteSessionFolder();
  return (
    <Dialog
      title={t("chat.elimina_cartella")}
      size="sm"
      onClose={onClose}
      footer={
        <>
          <Button onClick={onClose} data-autofocus>{t("chat.annulla")}</Button>
          <Button
            variant="danger"
            icon="trash"
            disabled={del.isPending}
            onClick={() => del.mutate(folder.id, { onSuccess: onClose })}
          >
            {del.isPending ? t("chat.elimino") : t("chat.elimina")}
          </Button>
        </>
      }
    >
      <p>{tNode("chat.vuoi_eliminare_la_cartella", { name: <b>{folder.name}</b> })}</p>
      <p className="muted text-sm">{t("chat.elimina_cartella_nota")}</p>
    </Dialog>
  );
}
