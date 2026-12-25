import { type RefObject, useEffect, useState } from "react";
import { useApi } from "../../../shared/api/context";
import type { AttachmentKind } from "../../../shared/api/types";
import { t } from "../../../shared/i18n";
import { humanSize } from "../../../shared/lib/attachments";
import { downloadBase64 } from "../../../shared/lib/download";
import { errorMessage, isNotFound } from "../../../shared/lib/errors";
import { toast } from "../../../shared/lib/toast";
import { useListRemovalFocus } from "../../../shared/lib/useListRemovalFocus";
import { Icon, IconButton } from "../../../shared/ui";
import { useAttachmentData } from "../api";
import type { UserAttachment } from "../model/items";
import type { PendingFile } from "../model/pending";
import { ImageThumb } from "./ImageThumb";

const iconFor = (kind: AttachmentKind) => (kind === "image" ? "image" : "file");

/** A temporary address for a chosen file, released when the chip goes away. */
function useObjectUrl(file: File, enabled: boolean): string | undefined {
  const [url, setUrl] = useState<string>();
  useEffect(() => {
    if (!enabled || typeof URL.createObjectURL !== "function") return;
    const u = URL.createObjectURL(file);
    setUrl(u);
    return () => URL.revokeObjectURL(u);
  }, [file, enabled]);
  return url;
}

function PendingChip({ item, onRemove }: { item: PendingFile; onRemove: () => void }) {
  const preview = useObjectUrl(item.file, item.kind === "image");
  const tooltip = item.sourceUrl ? `${item.name} — ${item.sourceUrl}` : item.name;
  return (
    <li className="ws-att-chip">
      {preview ? (
        <img className="ws-att-thumb" src={preview} alt="" />
      ) : (
        <span className="ws-att-icon" aria-hidden="true">
          <Icon name={item.sourceUrl ? "globe" : iconFor(item.kind)} size={16} />
        </span>
      )}
      <span className="ws-att-name" title={tooltip}>
        {item.name}
      </span>
      <span className="ws-att-size">{humanSize(item.size)}</span>
      <IconButton
        icon="close"
        size={14}
        className="ws-att-remove"
        data-chip-remove=""
        aria-label={t("chat.rimuovi_l_allegato", { name: item.name })}
        onClick={onRemove}
      />
    </li>
  );
}

/** The files chosen for the message being written, above the box. */
export function PendingAttachments({
  items,
  onRemove,
  fallbackRef,
}: {
  items: PendingFile[];
  onRemove: (key: string) => void;
  fallbackRef?: RefObject<HTMLElement | null>;
}) {
  const { listRef, markRemoved } = useListRemovalFocus<HTMLUListElement>(items.length, {
    selector: "[data-chip-remove]",
    onFallback: () => fallbackRef?.current?.focus({ preventScroll: true }),
  });

  if (items.length === 0) return null;
  return (
    <ul ref={listRef} className="ws-att-chips" aria-label={t("chat.allegati_del_messaggio")}>
      {items.map((f, idx) => (
        <PendingChip
          key={f.key}
          item={f}
          onRemove={() => {
            markRemoved(idx);
            onRemove(f.key);
          }}
        />
      ))}
    </ul>
  );
}

/** Image of a message: the bytes it was sent with, or the ones the backend kept. */
function MessageImage({ sessionId, att }: { sessionId?: string; att: UserAttachment }) {
  const stored = useAttachmentData(sessionId, att.id, !att.data);
  const data = att.data ?? stored.data?.data;
  if (data) return <ImageThumb image={{ mime: att.mime, data }} label={att.name} filename={att.name} />;
  return (
    <span className="ws-att-chip ws-att-loading" role={stored.isError ? undefined : "status"}>
      <span className="ws-att-icon" aria-hidden="true">
        <Icon name="image" size={16} />
      </span>
      <span className="ws-att-name">{att.name}</span>
      <span className="ws-att-size">{stored.isError ? t("chat.non_disponibile") : t("chat.carico")}</span>
    </span>
  );
}

function MessageFile({ sessionId, att }: { sessionId?: string; att: UserAttachment }) {
  const api = useApi();
  const [busy, setBusy] = useState(false);
  const save = async () => {
    setBusy(true);
    try {
      const d = att.data
        ? { name: att.name, mime: att.mime, data: att.data }
        : sessionId
          ? await api.getAttachment(sessionId, att.id)
          : null;
      if (d) downloadBase64(d.name, d.data, d.mime);
    } catch (e) {
      toast(
        isNotFound(e)
          ? t("chat.il_file_non_c_e", { name: att.name })
          : t("chat.non_riesco_a_scaricare", { name: att.name, p: errorMessage(e) }),
        "crit",
      );
    } finally {
      setBusy(false);
    }
  };
  return (
    <button
      type="button"
      className="ws-att-chip ws-att-file"
      onClick={() => void save()}
      disabled={busy}
      aria-label={t("chat.scarica", { name: att.name, p: humanSize(att.size) })}
    >
      <span className="ws-att-icon" aria-hidden="true">
        <Icon name={iconFor(att.kind)} size={16} />
      </span>
      <span className="ws-att-name">{att.name}</span>
      <span className="ws-att-size">{humanSize(att.size)}</span>
      <Icon name="download" size={14} />
    </button>
  );
}

/** The attachments of a user message: thumbnails that open larger, chips that download the file. */
export function MessageAttachments({ items, sessionId }: { items: UserAttachment[]; sessionId?: string }) {
  return (
    <div className="ws-user-atts" role="group" aria-label={t("chat.allegati_del_messaggio")}>
      {items.map((a) =>
        a.kind === "image" ? (
          <MessageImage key={a.id} sessionId={sessionId} att={a} />
        ) : (
          <MessageFile key={a.id} sessionId={sessionId} att={a} />
        ),
      )}
    </div>
  );
}
