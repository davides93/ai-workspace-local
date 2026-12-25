import { act, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useStickToBottom } from "./useStickToBottom";

class FakeResizeObserver {
  static instances: FakeResizeObserver[] = [];
  observed: Element[] = [];
  private cb: ResizeObserverCallback;
  constructor(cb: ResizeObserverCallback) {
    this.cb = cb;
    FakeResizeObserver.instances.push(this);
  }
  observe(el: Element) {
    this.observed.push(el);
  }
  unobserve() {}
  disconnect() {}
  trigger() {
    this.cb([], this as unknown as ResizeObserver);
  }
}

function makeScrollEl(initialHeight: number, initialClientHeight: number) {
  const el = document.createElement("div");
  let scrollHeight = initialHeight;
  let clientHeight = initialClientHeight;
  let scrollTop = Math.max(0, initialHeight - clientHeight);
  Object.defineProperty(el, "clientHeight", { get: () => clientHeight, configurable: true });
  Object.defineProperty(el, "scrollHeight", {
    get: () => scrollHeight,
    set: (v: number) => {
      scrollHeight = v;
    },
    configurable: true,
  });
  Object.defineProperty(el, "scrollTop", {
    get: () => scrollTop,
    set: (v: number) => {
      scrollTop = Math.max(0, Math.min(v, Math.max(0, scrollHeight - clientHeight)));
    },
    configurable: true,
  });
  return {
    el,
    setScrollHeight: (h: number) => {
      scrollHeight = h;
    },
    setClientHeight: (ch: number) => {
      clientHeight = ch;
    },
  };
}

describe("useStickToBottom", () => {
  const origRO = globalThis.ResizeObserver;

  beforeEach(() => {
    FakeResizeObserver.instances = [];
    globalThis.ResizeObserver = FakeResizeObserver as unknown as typeof ResizeObserver;
  });

  afterEach(() => {
    globalThis.ResizeObserver = origRO;
    vi.restoreAllMocks();
  });

  it("keeps following when a programmatic scroll event fires after content grows > 64px and before ResizeObserver", () => {
    const { el, setScrollHeight } = makeScrollEl(1000, 500);
    const content = document.createElement("div");
    const scrollRef = { current: el };
    const contentRef = { current: content };

    const { result, rerender } = renderHook(({ tail }) => useStickToBottom(scrollRef, contentRef, "ses_1", tail), {
      initialProps: { tail: "1|text|10|00" },
    });

    // Programmatic jump to end (e.g. on send) followed by a 75px message append before the
    // queued `scroll` event fires in the next animation frame.
    act(() => {
      result.current.scrollToBottom();
    });
    expect(el.scrollTop).toBe(500);

    setScrollHeight(1075);
    act(() => {
      el.dispatchEvent(new Event("scroll"));
    });

    // Tail updates for the appended message; unseen pill must not appear.
    rerender({ tail: "2|user||00" });
    expect(result.current.unseen).toBe(false);

    // ResizeObserver runs later in the same frame and follows the new bottom.
    act(() => {
      for (const ro of FakeResizeObserver.instances) ro.trigger();
    });
    expect(el.scrollTop).toBe(575);
    expect(result.current.unseen).toBe(false);
  });

  it("stops following and shows the unseen pill when the reader scrolls up", () => {
    const { el, setScrollHeight } = makeScrollEl(1000, 500);
    const content = document.createElement("div");
    const scrollRef = { current: el };
    const contentRef = { current: content };

    const { result, rerender } = renderHook(({ tail }) => useStickToBottom(scrollRef, contentRef, "ses_1", tail), {
      initialProps: { tail: "1|text|10|00" },
    });

    act(() => {
      result.current.scrollToBottom();
    });

    // Reader scrolls up away from the end.
    act(() => {
      el.scrollTop = 100;
      el.dispatchEvent(new Event("scroll"));
    });

    setScrollHeight(1200);
    rerender({ tail: "2|text|40|00" });
    expect(result.current.unseen).toBe(true);

    // ResizeObserver must not pull the reader back down.
    act(() => {
      for (const ro of FakeResizeObserver.instances) ro.trigger();
    });
    expect(el.scrollTop).toBe(100);
  });

  it("stays pinned to the bottom when the scroll viewport shrinks", () => {
    const { el, setClientHeight } = makeScrollEl(1000, 500);
    const content = document.createElement("div");
    const scrollRef = { current: el };
    const contentRef = { current: content };

    renderHook(() => useStickToBottom(scrollRef, contentRef, "ses_1", "1|text|10|00"));
    expect(FakeResizeObserver.instances[0].observed).toContain(el);
    expect(FakeResizeObserver.instances[0].observed).toContain(content);

    setClientHeight(456);
    act(() => {
      for (const ro of FakeResizeObserver.instances) ro.trigger();
    });
    expect(el.scrollTop).toBe(544);
  });
});
