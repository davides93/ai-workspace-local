import { t } from "../../../shared/i18n";
// Keyboard shortcuts of the confirmation drawer: Alt+Shift+A allows, Alt+Shift+N denies, ↑/↓ move between requests.

export type ApprovalCommand = "allow" | "deny" | "prev" | "next";

export const APPROVAL_SHORTCUT_ALLOW = "Alt+Shift+A";
export const APPROVAL_SHORTCUT_DENY = "Alt+Shift+N";

export interface KeyLike {
  key: string;
  code?: string;
  ctrlKey: boolean;
  metaKey: boolean;
  altKey: boolean;
  shiftKey?: boolean;
  defaultPrevented?: boolean;
}

/** The command a key press stands for, or null (typing in a field, wrong modifiers, one request only for the arrows). */
export function approvalShortcut(e: KeyLike, opts: { count: number; typing: boolean }): ApprovalCommand | null {
  if (opts.typing || e.defaultPrevented || e.ctrlKey || e.metaKey) return null;
  if (!e.altKey && !e.shiftKey) {
    if (e.key === "ArrowUp") return opts.count > 1 ? "prev" : null;
    if (e.key === "ArrowDown") return opts.count > 1 ? "next" : null;
    return null;
  }
  if (e.altKey && e.shiftKey) {
    if (e.code === "KeyA") return "allow";
    if (e.code === "KeyN") return "deny";
    if (!e.code) {
      const lower = e.key.toLowerCase();
      if (lower === "a") return "allow";
      if (lower === "n") return "deny";
    }
  }
  return null;
}

/** Selection after an arrow key (wraps around). */
export function moveSelection(index: number, count: number, cmd: "prev" | "next"): number {
  if (count <= 0) return 0;
  return cmd === "next" ? (index + 1) % count : (index - 1 + count) % count;
}

/** Is the event target a field where letters are text, not shortcuts? */
export function isTypingTarget(t: EventTarget | null): boolean {
  const el = t as { tagName?: string; isContentEditable?: boolean } | null;
  if (!el?.tagName) return false;
  const tag = el.tagName.toLowerCase();
  return tag === "input" || tag === "textarea" || tag === "select" || el.isContentEditable === true;
}

/** "1 conferma in attesa" / "3 conferme in attesa". */
export const pendingLabel = (n: number): string => t("approvals.pending_count", { n });
