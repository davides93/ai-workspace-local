import { describe, expect, it, vi } from "vitest";
import { appendDraft, getDraft, setDraft, subscribeDraft, subscribeDrafts } from "./drafts";

describe("drafts external store", () => {
  it("notifies per-key and global listeners only when value changes", () => {
    const key = "__test_draft_store_1__";
    const other = "__test_draft_store_2__";
    setDraft(key, "");
    setDraft(other, "");

    const onKey = vi.fn();
    const onOther = vi.fn();
    const onAny = vi.fn();
    const unsubKey = subscribeDraft(key, onKey);
    const unsubOther = subscribeDraft(other, onOther);
    const unsubAny = subscribeDrafts(onAny);

    setDraft(key, "hello");
    expect(getDraft(key)).toBe("hello");
    expect(onKey).toHaveBeenCalledTimes(1);
    expect(onOther).toHaveBeenCalledTimes(0);
    expect(onAny).toHaveBeenCalledTimes(1);

    // Setting the same value is a no-op.
    setDraft(key, "hello");
    expect(onKey).toHaveBeenCalledTimes(1);
    expect(onAny).toHaveBeenCalledTimes(1);

    // appendDraft appends with separator or sets directly when empty.
    expect(appendDraft(key, "world", " ")).toBe("hello world");
    expect(getDraft(key)).toBe("hello world");
    expect(onKey).toHaveBeenCalledTimes(2);

    expect(appendDraft(other, "first", "\n\n")).toBe("first");
    expect(onOther).toHaveBeenCalledTimes(1);
    expect(onAny).toHaveBeenCalledTimes(3);

    // Unsubscribing stops notifications.
    unsubKey();
    unsubOther();
    unsubAny();
    setDraft(key, "");
    setDraft(other, "");
    expect(onKey).toHaveBeenCalledTimes(2);
    expect(onOther).toHaveBeenCalledTimes(1);
    expect(onAny).toHaveBeenCalledTimes(3);
  });

  it("handles null session keys safely", () => {
    const listener = vi.fn();
    const unsub = subscribeDraft(null, listener);
    expect(getDraft(null)).toBe("");
    setDraft(null, "ignored");
    expect(getDraft(null)).toBe("");
    expect(listener).not.toHaveBeenCalled();
    unsub();
  });
});
