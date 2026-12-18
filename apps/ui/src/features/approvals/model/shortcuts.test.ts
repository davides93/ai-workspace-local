import { describe, expect, it } from "vitest";
import {
  APPROVAL_SHORTCUT_ALLOW,
  APPROVAL_SHORTCUT_DENY,
  approvalShortcut,
  isTypingTarget,
  moveSelection,
  pendingLabel,
} from "./shortcuts";

const key = (k: string, extra: Partial<Parameters<typeof approvalShortcut>[0]> = {}) => ({
  key: k,
  ctrlKey: false,
  metaKey: false,
  altKey: false,
  shiftKey: false,
  ...extra,
});

describe("approval shortcuts", () => {
  it("maps Alt+Shift+A to allow and Alt+Shift+N to deny, in either case", () => {
    expect(approvalShortcut(key("a", { altKey: true, shiftKey: true }), { count: 1, typing: false })).toBe("allow");
    expect(approvalShortcut(key("A", { altKey: true, shiftKey: true }), { count: 1, typing: false })).toBe("allow");
    expect(approvalShortcut(key("n", { altKey: true, shiftKey: true }), { count: 1, typing: false })).toBe("deny");
    expect(approvalShortcut(key("N", { altKey: true, shiftKey: true }), { count: 2, typing: false })).toBe("deny");
    expect(
      approvalShortcut(key("A", { code: "KeyA", altKey: true, shiftKey: true }), { count: 1, typing: false }),
    ).toBe("allow");
    expect(
      approvalShortcut(key("N", { code: "KeyN", altKey: true, shiftKey: true }), { count: 1, typing: false }),
    ).toBe("deny");
  });
  it("matches macOS Option+Shift composed keys via e.code", () => {
    expect(
      approvalShortcut(key("Å", { code: "KeyA", altKey: true, shiftKey: true }), { count: 1, typing: false }),
    ).toBe("allow");
    expect(
      approvalShortcut(key("ˆ", { code: "KeyN", altKey: true, shiftKey: true }), { count: 1, typing: false }),
    ).toBe("deny");
  });
  it("ignores unmodified letters, wrong modifiers, typing, or already handled events", () => {
    expect(approvalShortcut(key("a"), { count: 1, typing: false })).toBeNull();
    expect(approvalShortcut(key("A"), { count: 1, typing: false })).toBeNull();
    expect(approvalShortcut(key("n"), { count: 1, typing: false })).toBeNull();
    expect(approvalShortcut(key("N"), { count: 1, typing: false })).toBeNull();
    expect(approvalShortcut(key("a", { altKey: true }), { count: 1, typing: false })).toBeNull();
    expect(approvalShortcut(key("A", { shiftKey: true }), { count: 1, typing: false })).toBeNull();
    expect(approvalShortcut(key("a", { ctrlKey: true }), { count: 1, typing: false })).toBeNull();
    expect(approvalShortcut(key("n", { metaKey: true }), { count: 1, typing: false })).toBeNull();
    expect(
      approvalShortcut(key("A", { code: "KeyA", ctrlKey: true, altKey: true, shiftKey: true }), {
        count: 1,
        typing: false,
      }),
    ).toBeNull();
    expect(
      approvalShortcut(key("N", { code: "KeyN", metaKey: true, altKey: true, shiftKey: true }), {
        count: 1,
        typing: false,
      }),
    ).toBeNull();
    expect(
      approvalShortcut(key("A", { code: "KeyA", altKey: true, shiftKey: true }), { count: 1, typing: true }),
    ).toBeNull();
    expect(
      approvalShortcut(key("A", { code: "KeyA", altKey: true, shiftKey: true, defaultPrevented: true }), {
        count: 1,
        typing: false,
      }),
    ).toBeNull();
    expect(
      approvalShortcut(key("x", { code: "KeyX", altKey: true, shiftKey: true }), { count: 1, typing: false }),
    ).toBeNull();
  });
  it("uses the arrows only when unmodified and there is something to move to", () => {
    expect(approvalShortcut(key("ArrowDown"), { count: 1, typing: false })).toBeNull();
    expect(approvalShortcut(key("ArrowDown"), { count: 3, typing: false })).toBe("next");
    expect(approvalShortcut(key("ArrowUp"), { count: 3, typing: false })).toBe("prev");
    expect(approvalShortcut(key("ArrowDown", { altKey: true }), { count: 3, typing: false })).toBeNull();
    expect(approvalShortcut(key("ArrowUp", { shiftKey: true }), { count: 3, typing: false })).toBeNull();
  });
  it("wraps the selection", () => {
    expect(moveSelection(0, 3, "prev")).toBe(2);
    expect(moveSelection(2, 3, "next")).toBe(0);
    expect(moveSelection(1, 3, "next")).toBe(2);
    expect(moveSelection(0, 0, "next")).toBe(0);
  });
  it("recognizes fields where letters are text", () => {
    expect(isTypingTarget({ tagName: "INPUT" } as unknown as EventTarget)).toBe(true);
    expect(isTypingTarget({ tagName: "TEXTAREA" } as unknown as EventTarget)).toBe(true);
    expect(isTypingTarget({ tagName: "DIV", isContentEditable: true } as unknown as EventTarget)).toBe(true);
    expect(isTypingTarget({ tagName: "BUTTON" } as unknown as EventTarget)).toBe(false);
    expect(isTypingTarget(null)).toBe(false);
  });
  it("exports Alt+Shift+A and Alt+Shift+N shortcut constants", () => {
    expect(APPROVAL_SHORTCUT_ALLOW).toBe("Alt+Shift+A");
    expect(APPROVAL_SHORTCUT_DENY).toBe("Alt+Shift+N");
  });
  it("words the pending count in Italian", () => {
    expect(pendingLabel(1)).toBe("1 conferma in attesa");
    expect(pendingLabel(4)).toBe("4 conferme in attesa");
  });
});
