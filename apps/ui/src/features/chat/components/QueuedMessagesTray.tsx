import { memo, type RefObject, useEffect, useRef, useState } from "react";
import type { QueuedMessage } from "../../../shared/api/types";
import { t } from "../../../shared/i18n";
import { useListRemovalFocus } from "../../../shared/lib/useListRemovalFocus";

export interface QueuedMessagesTrayProps {
  items: QueuedMessage[];
  /** True when the open session is temporary (in-memory only). */
  ephemeral?: boolean;
  /** Item ID currently executing an async queue action (`Send now`, `Edit`, `Delete`). */
  busyId?: string | null;
  /** Composer textarea ref for focus recovery when the last queued item is removed. */
  fallbackRef?: RefObject<HTMLTextAreaElement | null>;
  onSendNow: (id: string) => void;
  onEdit: (id: string, input: string) => Promise<boolean> | boolean;
  onDelete: (id: string) => void;
}

function previewFor(item: QueuedMessage): string {
  const trimmed = item.input.trim();
  if (trimmed) return trimmed.length > 60 ? `${trimmed.slice(0, 60)}…` : trimmed;
  const first = item.attachments?.[0]?.name;
  return first ?? t("chat.coda_allegati_n", { n: item.attachments?.length ?? 0 });
}

export const QueuedMessagesTray = memo(function QueuedMessagesTray({
  items,
  ephemeral = false,
  busyId = null,
  fallbackRef,
  onSendNow,
  onEdit,
  onDelete,
}: QueuedMessagesTrayProps) {
  const [editingId, setEditingId] = useState<string | null>(null);
  const [draft, setDraft] = useState("");
  const [saving, setSaving] = useState(false);
  const editorRef = useRef<HTMLTextAreaElement>(null);
  const restoreEditIdRef = useRef<string | null>(null);

  const { listRef, markRemoved } = useListRemovalFocus<HTMLOListElement>(items.length, {
    selector: "[data-queue-delete]",
    onFallback: () => fallbackRef?.current?.focus({ preventScroll: true }),
  });

  // Exit edit mode if the edited item disappears (e.g., auto-drained or deleted).
  useEffect(() => {
    if (editingId && !items.some((it) => it.id === editingId)) {
      setEditingId(null);
      setDraft("");
      setSaving(false);
    }
  }, [editingId, items]);

  useEffect(() => {
    if (editingId) {
      editorRef.current?.focus({ preventScroll: true });
      editorRef.current?.setSelectionRange(editorRef.current.value.length, editorRef.current.value.length);
    } else if (restoreEditIdRef.current) {
      const targetId = restoreEditIdRef.current;
      restoreEditIdRef.current = null;
      const btn = listRef.current?.querySelector<HTMLButtonElement>(`[data-queue-edit="${CSS.escape(targetId)}"]`);
      btn?.focus({ preventScroll: true });
    }
  }, [editingId]);

  if (items.length === 0) return null;

  const startEdit = (item: QueuedMessage) => {
    setEditingId(item.id);
    setDraft(item.input);
  };

  const cancelEdit = (id: string) => {
    restoreEditIdRef.current = id;
    setEditingId(null);
    setDraft("");
  };

  const submitEdit = async (item: QueuedMessage) => {
    const trimmed = draft.trim();
    const hasFiles = (item.attachments?.length ?? 0) > 0;
    if (!trimmed && !hasFiles) return;
    setSaving(true);
    try {
      const ok = await onEdit(item.id, draft);
      if (ok) {
        restoreEditIdRef.current = item.id;
        setEditingId(null);
        setDraft("");
      }
    } finally {
      setSaving(false);
    }
  };

  return (
    <section className="ws-queue-tray" aria-label={t("chat.coda_regione")}>
      <div className="ws-queue-tray-head">
        <span className="ws-queue-tray-title">{t("chat.messaggi_in_coda", { n: items.length })}</span>
        <span className="ws-queue-tray-scope">
          {ephemeral ? t("chat.coda_sessione_temporanea") : t("chat.coda_salvata_sessione")}
        </span>
      </div>
      <ol className="ws-queue-list" ref={listRef}>
        {items.map((item, idx) => {
          const isEditing = editingId === item.id;
          const rowBusy = busyId !== null || saving;
          const preview = previewFor(item);
          const attCount = item.attachments?.length ?? 0;
          const canSave = draft.trim() !== "" || attCount > 0;

          return (
            <li key={item.id} className={`ws-queue-row${isEditing ? " is-editing" : ""}`} data-queue-id={item.id}>
              {isEditing ? (
                <div className="ws-queue-edit-form">
                  <span className="ws-queue-index" aria-hidden="true">
                    {idx + 1}
                  </span>
                  <textarea
                    ref={editorRef}
                    className="ws-queue-edit-input"
                    aria-label={t("chat.coda_editor_etichetta")}
                    rows={2}
                    value={draft}
                    disabled={saving}
                    onChange={(e) => setDraft(e.target.value)}
                    onKeyDown={(e) => {
                      if (e.key === "Escape") {
                        e.preventDefault();
                        cancelEdit(item.id);
                      } else if (e.key === "Enter" && !e.shiftKey && !e.ctrlKey && !e.metaKey && !e.altKey) {
                        e.preventDefault();
                        if (canSave && !saving) void submitEdit(item);
                      }
                    }}
                  />
                  <div className="ws-queue-row-actions">
                    <button
                      type="button"
                      className="ws-queue-action is-primary"
                      disabled={!canSave || saving}
                      onClick={() => void submitEdit(item)}
                    >
                      {t("chat.coda_salva")}
                    </button>
                    <button
                      type="button"
                      className="ws-queue-action"
                      disabled={saving}
                      onClick={() => cancelEdit(item.id)}
                    >
                      {t("chat.coda_annulla")}
                    </button>
                  </div>
                </div>
              ) : (
                <>
                  <div className="ws-queue-row-main">
                    <span className="ws-queue-index" aria-hidden="true">
                      {idx + 1}
                    </span>
                    <span className="ws-queue-text" title={item.input || preview}>
                      {item.input.trim() || preview}
                    </span>
                    {attCount > 0 && (
                      <span className="ws-queue-att-badge">{t("chat.coda_allegati_n", { n: attCount })}</span>
                    )}
                  </div>
                  <div className="ws-queue-row-actions">
                    <button
                      type="button"
                      className="ws-queue-action is-primary"
                      disabled={rowBusy}
                      aria-label={t("chat.coda_invia_ora_di", { preview })}
                      onClick={() => onSendNow(item.id)}
                    >
                      {t("chat.coda_invia_ora")}
                    </button>
                    <button
                      type="button"
                      className="ws-queue-action"
                      data-queue-edit={item.id}
                      disabled={rowBusy}
                      aria-label={t("chat.coda_modifica_di", { preview })}
                      onClick={() => startEdit(item)}
                    >
                      {t("chat.coda_modifica")}
                    </button>
                    <button
                      type="button"
                      className="ws-queue-action is-danger"
                      data-queue-delete=""
                      disabled={rowBusy}
                      aria-label={t("chat.coda_elimina_di", { preview })}
                      onClick={() => {
                        markRemoved(idx);
                        onDelete(item.id);
                      }}
                    >
                      {t("chat.coda_elimina")}
                    </button>
                  </div>
                </>
              )}
            </li>
          );
        })}
      </ol>
    </section>
  );
});
