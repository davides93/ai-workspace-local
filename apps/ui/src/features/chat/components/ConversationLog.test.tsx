import { createRef } from "react";
import { describe, expect, it, vi } from "vitest";
import type { TurnVersionsResponse } from "../../../shared/api/types";
import { renderIn, screen, within } from "../../../test-utils/render";
import { type Item, itemKeys } from "../model/items";
import { ConversationLog, type ConversationLogHandle } from "./ConversationLog";

// Which replies are marked cold (chat.css skips their layout) depends on the conversation as it was when it opened, not on how long
// it is now: a row that turned cold while the reader was at the end would change height above the screen and the view would
// stop following the end.
const items = (n: number, from = 0): Item[] =>
  Array.from(
    { length: n },
    (_, i): Item => ({ kind: "text", id: `a${from + i}`, text: `risposta ${from + i}`, streaming: false }),
  );
const props = {
  state: { status: "ready" as const },
  onRetry: vi.fn(),
  busy: false,
  onRespond: vi.fn(),
  onAction: vi.fn(),
  notice: null,
  empty: <p>vuota</p>,
};
const cold = (c: HTMLElement) => [...c.querySelectorAll(".ws-bubble")].map((b) => b.hasAttribute("data-cold"));

describe("ConversationLog: rows far from the end", () => {
  it("marks the replies before the last 40 of an opened conversation, and none of a short one", () => {
    const long = renderIn(<ConversationLog {...props} items={items(100)} sessionKey="s1" />);
    const flags = cold(long.container);
    expect(flags).toHaveLength(100);
    expect(flags.slice(0, 60).every(Boolean)).toBe(true);
    expect(flags.slice(60).some(Boolean)).toBe(false);
    long.unmount();
    const short = renderIn(<ConversationLog {...props} items={items(40)} sessionKey="s2" />);
    expect(cold(short.container).some(Boolean)).toBe(false);
  });

  it("does not move the boundary when rows arrive: the new ones, and the 40 before them, stay as they are", () => {
    const { container, rerender } = renderIn(<ConversationLog {...props} items={items(100)} sessionKey="s1" />);
    const before = cold(container);
    rerender(<ConversationLog {...props} items={items(130)} sessionKey="s1" />);
    const after = cold(container);
    expect(after).toHaveLength(130);
    expect(after.slice(0, 100)).toEqual(before);
    expect(after.slice(100).some(Boolean)).toBe(false);
  });

  it("a conversation that opens with nothing and grows has no cold rows however long it gets", () => {
    const { container, rerender } = renderIn(<ConversationLog {...props} items={[]} sessionKey="s1" />);
    rerender(<ConversationLog {...props} items={items(200)} sessionKey="s1" />);
    expect(cold(container).some(Boolean)).toBe(false);
  });

  it("another conversation takes its own boundary, and a conversation that is still loading marks nothing", () => {
    const { container, rerender } = renderIn(<ConversationLog {...props} items={items(100)} sessionKey="s1" />);
    rerender(<ConversationLog {...props} items={items(60)} sessionKey="s2" />);
    expect(cold(container).filter(Boolean)).toHaveLength(20);
    rerender(<ConversationLog {...props} state={{ status: "loading" }} items={[]} sessionKey="s3" />);
    expect(container.querySelectorAll(".ws-bubble")).toHaveLength(0);
    rerender(<ConversationLog {...props} items={items(50)} sessionKey="s3" />);
    expect(cold(container).filter(Boolean)).toHaveLength(10);
  });

  it("the log keeps its name and its keyboard stop whatever the length", () => {
    const { getByRole } = renderIn(<ConversationLog {...props} items={items(100)} sessionKey="s1" />);
    const log = getByRole("log", { name: "Conversazione" });
    expect(log).toHaveAttribute("tabindex", "0");
    expect(log).toHaveAttribute("aria-live", "off");
  });

  it("exposes scrollToBottom via the ref prop", () => {
    const ref = createRef<ConversationLogHandle>();
    renderIn(<ConversationLog ref={ref} {...props} items={items(5)} sessionKey="s1" />);
    expect(ref.current).not.toBeNull();
    expect(typeof ref.current?.scrollToBottom).toBe("function");
    expect(() => ref.current?.scrollToBottom()).not.toThrow();
  });
});

// Every version of a reply is a message with its own id, and a version can have more rows than another.
describe("ConversationLog: switching the version of a reply", () => {
  const turn = (...rows: Item[]): Item[] => [{ kind: "user", id: "msg_u", text: "domanda" }, ...rows];
  const text = (id: string): Item => ({ kind: "text", id, text: `testo ${id}`, streaming: false });
  const versionsOf = (active: number, ...ids: string[]): Record<string, TurnVersionsResponse> => {
    const info: TurnVersionsResponse = {
      anchor_message_id: "msg_u",
      active_index: active,
      total: 2,
      versions: [1, 2].map((n) => ({ id: `ver_${n}`, index: n, created_at: "", active: n === active })),
    };
    return Object.fromEntries(["msg_u", ...ids].map((id) => [id, info]));
  };

  it("keeps the same buttons, moves the focus to the one that still works and announces the version", async () => {
    const onSwitchVersion = vi.fn(async () => true);
    const first = versionsOf(2, "msg_b");
    const second = versionsOf(1, "msg_a0", "msg_a1");
    const log = (items: Item[], versions: Record<string, TurnVersionsResponse>) => (
      <ConversationLog {...props} {...{ items, versions, onSwitchVersion }} sessionKey="s1" />
    );
    const { user, rerender } = renderIn(log(turn(text("msg_b")), first));
    const switcher = screen.getByRole("group", { name: "Versioni della risposta" });
    await user.click(within(switcher).getByRole("button", { name: "Versione precedente" }));
    expect(onSwitchVersion).toHaveBeenCalledWith("msg_b", "ver_1");

    rerender(log(turn(text("msg_a0"), text("msg_a1")), second));
    expect(screen.getAllByRole("group", { name: "Versioni della risposta" }).at(-1)).toBe(switcher);
    expect(within(switcher).getByRole("button", { name: "Versione successiva" })).toHaveFocus();
    expect(within(switcher).getByRole("status")).toHaveTextContent("Versione 1 di 2");
  });

  it("gives every row its own key, also when several rows belong to the same versioned turn", () => {
    const rows = [...turn(text("msg_a0"), text("msg_a1")), { ...turn()[0], id: "msg_v" } as Item, text("msg_c")];
    const keys = itemKeys(rows, versionsOf(1, "msg_a0", "msg_a1"));
    expect(new Set(keys).size).toBe(rows.length);
    expect(itemKeys(turn(text("msg_b")), versionsOf(2, "msg_b"))[1]).toBe(keys[2]);
  });
});
