import { type KeyboardEvent as ReactKeyboardEvent, useCallback, useEffect, useId, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { useOptionalApi } from "../../../shared/api/context";
import type { ChatExportFormat, Session } from "../../../shared/api/types";
import { t } from "../../../shared/i18n";
import { downloadFile } from "../../../shared/lib/download";
import { errorMessage } from "../../../shared/lib/errors";
import { toast } from "../../../shared/lib/toast";
import { Button, IconButton, useModal } from "../../../shared/ui";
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
  const menuId = useId();
  const triggerRef = useRef<HTMLDivElement>(null);
  const triggerButtonRef = useRef<HTMLButtonElement>(null);
  const menuRef = useRef<HTMLDivElement>(null);
  const initialFocusRef = useRef<"first" | "last">("first");

  const closeMenu = useCallback(() => setOpen(false), []);

  useModal(menuRef, closeMenu, {
    enabled: open,
    isolateBackground: false,
    autoFocus: false,
    trapFocus: false,
    fallbackFocus: () => triggerButtonRef.current,
  });

  const getMenuItems = useCallback(
    () => Array.from(menuRef.current?.querySelectorAll<HTMLButtonElement>('[role="menuitem"]:not([disabled])') ?? []),
    [],
  );

  useEffect(() => {
    if (!open) return;
    const rect = triggerRef.current?.getBoundingClientRect();
    if (rect) {
      const menuWidth = 210;
      const left = Math.max(8, Math.min(rect.right - menuWidth, window.innerWidth - menuWidth - 8));
      const top = Math.min(rect.bottom + 4, window.innerHeight - 170);
      setPos({ top: Math.max(8, top), left });
    }
    const items = getMenuItems();
    const target = initialFocusRef.current === "last" ? items[items.length - 1] : items[0];
    target?.focus({ preventScroll: true });

    const onPointerDown = (e: MouseEvent) => {
      const targetNode = e.target as Node | null;
      if (menuRef.current?.contains(targetNode) || triggerRef.current?.contains(targetNode)) return;
      setOpen(false);
    };
    window.addEventListener("mousedown", onPointerDown);
    return () => {
      window.removeEventListener("mousedown", onPointerDown);
    };
  }, [open, getMenuItems]);

  const handleTriggerKeyDown = (e: ReactKeyboardEvent<HTMLButtonElement>) => {
    if (busy) {
      if (e.key === "Enter" || e.key === " " || e.key === "ArrowDown" || e.key === "ArrowUp") {
        e.preventDefault();
      }
      return;
    }
    if (e.key === "ArrowDown") {
      e.preventDefault();
      initialFocusRef.current = "first";
      setOpen(true);
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      initialFocusRef.current = "last";
      setOpen(true);
    }
  };

  const handleMenuKeyDown = (e: ReactKeyboardEvent<HTMLDivElement>) => {
    if (e.key === "Tab") {
      e.preventDefault();
      setOpen(false);
      return;
    }
    const items = getMenuItems();
    if (items.length === 0) return;
    const activeIndex = items.indexOf(document.activeElement as HTMLButtonElement);
    if (e.key === "ArrowDown") {
      e.preventDefault();
      const nextIndex = activeIndex >= 0 ? (activeIndex + 1) % items.length : 0;
      items[nextIndex]?.focus();
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      const prevIndex = activeIndex >= 0 ? (activeIndex - 1 + items.length) % items.length : items.length - 1;
      items[prevIndex]?.focus();
    } else if (e.key === "Home") {
      e.preventDefault();
      items[0]?.focus();
    } else if (e.key === "End") {
      e.preventDefault();
      items[items.length - 1]?.focus();
    }
  };

  const exportFormat = async (format: ChatExportFormat) => {
    setOpen(false);
    if (busy || !api) return;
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
    if (busy || !api) return;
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
          ref={triggerButtonRef}
          aria-label={t("chat.esporta_la_sessione")}
          aria-describedby={describedBy}
          aria-haspopup="menu"
          aria-expanded={open}
          aria-controls={open ? menuId : undefined}
          aria-disabled={busy || undefined}
          aria-busy={busy || undefined}
          icon="download"
          size={14}
          title={t("chat.esporta_la_sessione")}
          onClick={(e) => {
            e.stopPropagation();
            if (busy) return;
            initialFocusRef.current = "first";
            setOpen((v) => !v);
          }}
          onKeyDown={handleTriggerKeyDown}
        />
      ) : (
        <Button
          ref={triggerButtonRef}
          icon="download"
          aria-haspopup="menu"
          aria-expanded={open}
          aria-controls={open ? menuId : undefined}
          aria-disabled={busy || undefined}
          aria-busy={busy || undefined}
          onClick={() => {
            if (busy) return;
            initialFocusRef.current = "first";
            setOpen((v) => !v);
          }}
          onKeyDown={handleTriggerKeyDown}
        >
          {t("chat.esporta_chat")}
        </Button>
      )}
      {open &&
        createPortal(
          <div
            ref={menuRef}
            id={menuId}
            role="menu"
            aria-label={t("chat.esporta_la_sessione")}
            className="ws-export-menu"
            style={{ top: pos.top, left: pos.left }}
            onKeyDown={handleMenuKeyDown}
          >
            <button
              type="button"
              role="menuitem"
              tabIndex={-1}
              className="ws-export-item"
              onClick={() => void exportFormat("json")}
            >
              {t("chat.esporta_json")}
            </button>
            <button
              type="button"
              role="menuitem"
              tabIndex={-1}
              className="ws-export-item"
              onClick={() => void exportFormat("md")}
            >
              {t("chat.esporta_markdown")}
            </button>
            <button
              type="button"
              role="menuitem"
              tabIndex={-1}
              className="ws-export-item"
              onClick={() => void exportFormat("txt")}
            >
              {t("chat.esporta_testo")}
            </button>
            <button
              type="button"
              role="menuitem"
              tabIndex={-1}
              className="ws-export-item"
              onClick={() => void exportPdf()}
            >
              {t("chat.esporta_pdf")}
            </button>
          </div>,
          document.body,
        )}
    </div>
  );
}
