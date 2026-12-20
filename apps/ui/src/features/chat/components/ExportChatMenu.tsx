import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { useOptionalApi } from "../../../shared/api/context";
import type { ChatExportFormat, Session } from "../../../shared/api/types";
import { t } from "../../../shared/i18n";
import { downloadFile } from "../../../shared/lib/download";
import { errorMessage } from "../../../shared/lib/errors";
import { toast } from "../../../shared/lib/toast";
import { Button, IconButton } from "../../../shared/ui";
import { printChatAsPdf } from "../model/exportChat";

/**
 * Compact, accessible export menu for a single conversation: JSON, Markdown, Plain text, or Print / PDF.
 * Renders its menu in a portal so sidebar scroll containers and sheets never clip it.
 */
export function ExportChatMenu({
  session,
  variant = "icon",
  describedBy,
}: {
  session: Session;
  variant?: "icon" | "button";
  describedBy?: string;
}) {
  const api = useOptionalApi();
  const [open, setOpen] = useState(false);
  const [busy, setBusy] = useState(false);
  const [pos, setPos] = useState<{ top: number; left: number }>({ top: 0, left: 0 });
  const triggerRef = useRef<HTMLDivElement>(null);
  const menuRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open) return;
    const rect = triggerRef.current?.getBoundingClientRect();
    if (rect) {
      const menuWidth = 210;
      const left = Math.max(8, Math.min(rect.right - menuWidth, window.innerWidth - menuWidth - 8));
      const top = Math.min(rect.bottom + 4, window.innerHeight - 170);
      setPos({ top: Math.max(8, top), left });
    }
    const onPointerDown = (e: MouseEvent) => {
      const target = e.target as Node | null;
      if (menuRef.current?.contains(target) || triggerRef.current?.contains(target)) return;
      setOpen(false);
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        setOpen(false);
      }
    };
    window.addEventListener("mousedown", onPointerDown);
    window.addEventListener("keydown", onKeyDown, true);
    return () => {
      window.removeEventListener("mousedown", onPointerDown);
      window.removeEventListener("keydown", onKeyDown, true);
    };
  }, [open]);

  const exportFormat = async (format: ChatExportFormat) => {
    setOpen(false);
    if (!api) return;
    setBusy(true);
    try {
      const file = await api.exportSession(session.id, format);
      downloadFile(file.file_name, file.content, file.mime_type);
      toast(t("chat.esportazione_completata", { file: file.file_name }));
    } catch (e) {
      toast(errorMessage(e), "crit");
    } finally {
      setBusy(false);
    }
  };

  const exportPdf = async () => {
    setOpen(false);
    if (!api) return;
    setBusy(true);
    try {
      const msgs = await api.messages(session.id);
      printChatAsPdf(session, msgs);
    } catch (e) {
      toast(errorMessage(e), "crit");
    } finally {
      setBusy(false);
    }
  };

  return (
    <div ref={triggerRef} className="ws-export-wrap">
      {variant === "icon" ? (
        <IconButton
          aria-label={t("chat.esporta_la_sessione")}
          aria-describedby={describedBy}
          aria-haspopup="menu"
          aria-expanded={open}
          icon="download"
          size={14}
          disabled={busy}
          title={t("chat.esporta_la_sessione")}
          onClick={(e) => {
            e.stopPropagation();
            setOpen((v) => !v);
          }}
        />
      ) : (
        <Button
          icon="download"
          disabled={busy}
          aria-haspopup="menu"
          aria-expanded={open}
          onClick={() => setOpen((v) => !v)}
        >
          {t("chat.esporta_chat")}
        </Button>
      )}
      {open &&
        createPortal(
          <div
            ref={menuRef}
            role="menu"
            aria-label={t("chat.esporta_la_sessione")}
            className="ws-export-menu"
            style={{ top: pos.top, left: pos.left }}
          >
            <button type="button" role="menuitem" className="ws-export-item" onClick={() => void exportFormat("json")}>
              {t("chat.esporta_json")}
            </button>
            <button type="button" role="menuitem" className="ws-export-item" onClick={() => void exportFormat("md")}>
              {t("chat.esporta_markdown")}
            </button>
            <button type="button" role="menuitem" className="ws-export-item" onClick={() => void exportFormat("txt")}>
              {t("chat.esporta_testo")}
            </button>
            <button type="button" role="menuitem" className="ws-export-item" onClick={() => void exportPdf()}>
              {t("chat.esporta_pdf")}
            </button>
          </div>,
          document.body,
        )}
    </div>
  );
}
