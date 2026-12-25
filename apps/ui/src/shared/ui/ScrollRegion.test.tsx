import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { UpdatePanel } from "../../features/settings/components/UpdatePanel";
import { renderIn } from "../../test-utils/render";
import { MockTransport } from "../api/mock";
import { forceLocale } from "../i18n";
import { loadKatex, Markdown } from "./Markdown";
import { ScrollRegion } from "./ScrollRegion";

type Dimensions = {
  clientWidth?: number;
  scrollWidth?: number;
  clientHeight?: number;
  scrollHeight?: number;
};

function setElementDimensions(el: HTMLElement, dims: Dimensions) {
  for (const [key, value] of Object.entries(dims)) {
    if (value === undefined) continue;
    Object.defineProperty(el, key, { value, configurable: true });
  }
}

class FakeResizeObserver {
  static instances: FakeResizeObserver[] = [];
  readonly callback: ResizeObserverCallback;
  readonly observed = new Set<Element>();

  constructor(callback: ResizeObserverCallback) {
    this.callback = callback;
    FakeResizeObserver.instances.push(this);
  }

  observe(target: Element) {
    this.observed.add(target);
  }

  unobserve(target: Element) {
    this.observed.delete(target);
  }

  disconnect() {
    this.observed.clear();
  }

  trigger() {
    this.callback([], this as unknown as ResizeObserver);
  }
}

const originalResizeObserver = globalThis.ResizeObserver;

afterEach(() => {
  cleanup();
  FakeResizeObserver.instances = [];
  if (originalResizeObserver === undefined) {
    delete (globalThis as { ResizeObserver?: typeof ResizeObserver }).ResizeObserver;
  } else {
    globalThis.ResizeObserver = originalResizeObserver;
  }
  forceLocale("it");
});

describe("ScrollRegion", () => {
  it("omits tabIndex, role, and aria-label when content does not overflow", () => {
    globalThis.ResizeObserver = FakeResizeObserver as unknown as typeof ResizeObserver;
    const { container } = render(
      <ScrollRegion label="Tabella" className="md-table">
        <div>Short content</div>
      </ScrollRegion>,
    );

    const region = container.querySelector(".scroll-region.md-table") as HTMLElement;
    expect(region).toBeInTheDocument();
    expect(region).not.toHaveAttribute("tabindex");
    expect(region).not.toHaveAttribute("role");
    expect(region).not.toHaveAttribute("aria-label");
  });

  it("enables keyboard focus and region semantics on horizontal and vertical overflow via ResizeObserver", () => {
    globalThis.ResizeObserver = FakeResizeObserver as unknown as typeof ResizeObserver;
    const { container } = render(
      <ScrollRegion label="Tabella" className="md-table">
        <table>
          <tbody>
            <tr>
              <td>Wide</td>
            </tr>
          </tbody>
        </table>
      </ScrollRegion>,
    );

    const region = container.querySelector(".scroll-region") as HTMLElement;
    expect(region).not.toHaveAttribute("tabindex");

    // Horizontal overflow
    setElementDimensions(region, { clientWidth: 300, scrollWidth: 640, clientHeight: 120, scrollHeight: 120 });
    act(() => {
      for (const ro of FakeResizeObserver.instances) ro.trigger();
    });

    expect(region).toHaveAttribute("tabindex", "0");
    expect(region).toHaveAttribute("role", "region");
    expect(region).toHaveAttribute("aria-label", "Tabella");

    // Remove horizontal overflow -> no longer focusable
    setElementDimensions(region, { clientWidth: 640, scrollWidth: 640, clientHeight: 120, scrollHeight: 120 });
    act(() => {
      for (const ro of FakeResizeObserver.instances) ro.trigger();
    });

    expect(region).not.toHaveAttribute("tabindex");
    expect(region).not.toHaveAttribute("role");
    expect(region).not.toHaveAttribute("aria-label");

    // Vertical overflow
    setElementDimensions(region, { clientWidth: 640, scrollWidth: 640, clientHeight: 200, scrollHeight: 450 });
    act(() => {
      for (const ro of FakeResizeObserver.instances) ro.trigger();
    });

    expect(region).toHaveAttribute("tabindex", "0");
    expect(region).toHaveAttribute("role", "region");
    expect(region).toHaveAttribute("aria-label", "Tabella");
  });

  it("retains focus and region attributes if overflow disappears while focused, then clears on blur (WCAG F55)", () => {
    globalThis.ResizeObserver = FakeResizeObserver as unknown as typeof ResizeObserver;
    const { container } = render(
      <ScrollRegion label="Note di rilascio" className="upd-notes">
        <div>Long release notes</div>
      </ScrollRegion>,
    );

    const region = container.querySelector(".scroll-region") as HTMLElement;
    setElementDimensions(region, { clientHeight: 200, scrollHeight: 500, clientWidth: 400, scrollWidth: 400 });
    act(() => {
      for (const ro of FakeResizeObserver.instances) ro.trigger();
    });

    expect(region).toHaveAttribute("tabindex", "0");
    fireEvent.focus(region);
    expect(region).toHaveAttribute("tabindex", "0");

    // Layout widens/grows so overflow disappears while the region still holds focus
    setElementDimensions(region, { clientHeight: 500, scrollHeight: 500, clientWidth: 400, scrollWidth: 400 });
    act(() => {
      for (const ro of FakeResizeObserver.instances) ro.trigger();
    });

    // Must keep tabIndex and region role until blur so focus is not abruptly lost
    expect(region).toHaveAttribute("tabindex", "0");
    expect(region).toHaveAttribute("role", "region");
    expect(region).toHaveAttribute("aria-label", "Note di rilascio");

    // Once focus leaves, tabIndex and region attributes are removed
    fireEvent.blur(region);
    expect(region).not.toHaveAttribute("tabindex");
    expect(region).not.toHaveAttribute("role");
    expect(region).not.toHaveAttribute("aria-label");
  });

  it("does not treat descendant focus as direct focus on the scroll region", () => {
    globalThis.ResizeObserver = FakeResizeObserver as unknown as typeof ResizeObserver;
    const { container } = render(
      <ScrollRegion label="Tabella">
        <a href="https://example.com">Link</a>
      </ScrollRegion>,
    );

    const region = container.querySelector(".scroll-region") as HTMLElement;
    const link = screen.getByRole("link", { name: "Link" });
    setElementDimensions(region, { clientWidth: 200, scrollWidth: 400, clientHeight: 100, scrollHeight: 100 });
    act(() => {
      for (const ro of FakeResizeObserver.instances) ro.trigger();
    });

    fireEvent.focus(link);
    setElementDimensions(region, { clientWidth: 400, scrollWidth: 400, clientHeight: 100, scrollHeight: 100 });
    act(() => {
      for (const ro of FakeResizeObserver.instances) ro.trigger();
    });

    expect(region).not.toHaveAttribute("tabindex");
    expect(region).not.toHaveAttribute("role");
  });

  it("falls back safely when ResizeObserver is unavailable in jsdom", async () => {
    delete (globalThis as { ResizeObserver?: typeof ResizeObserver }).ResizeObserver;
    const { container, rerender } = render(
      <ScrollRegion label="Formula matematica" className="md-math-block md-math-fallback">
        <span>a + b</span>
      </ScrollRegion>,
    );

    const region = container.querySelector(".scroll-region") as HTMLElement;
    expect(region).not.toHaveAttribute("tabindex");

    setElementDimensions(region, { clientWidth: 240, scrollWidth: 520, clientHeight: 40, scrollHeight: 40 });
    await act(async () => {
      rerender(
        <ScrollRegion label="Formula matematica" className="md-math-block md-math-fallback">
          <span>a + b + c + d + e + f + g</span>
        </ScrollRegion>,
      );
      await Promise.resolve();
    });

    expect(region).toHaveAttribute("tabindex", "0");
    expect(region).toHaveAttribute("role", "region");
    expect(region).toHaveAttribute("aria-label", "Formula matematica");
  });
});

describe("ScrollRegion integrations", () => {
  it("applies localized labels to overflowing Markdown tables in Italian and English", () => {
    globalThis.ResizeObserver = FakeResizeObserver as unknown as typeof ResizeObserver;
    const tableMd = "| Col 1 | Col 2 | Col 3 |\n|---|---|---|\n| A | B | C |";

    forceLocale("it");
    const { container, unmount } = render(<Markdown text={tableMd} />);
    const itWrap = container.querySelector(".md-table") as HTMLElement;
    expect(itWrap).toHaveClass("scroll-region");
    expect(itWrap).not.toHaveAttribute("tabindex");

    setElementDimensions(itWrap, { clientWidth: 300, scrollWidth: 720, clientHeight: 100, scrollHeight: 100 });
    act(() => {
      for (const ro of FakeResizeObserver.instances) ro.trigger();
    });
    expect(itWrap).toHaveAttribute("tabindex", "0");
    expect(itWrap).toHaveAttribute("role", "region");
    expect(itWrap).toHaveAttribute("aria-label", "Tabella");
    unmount();

    forceLocale("en");
    const { container: enContainer } = render(<Markdown text={tableMd} />);
    const enWrap = enContainer.querySelector(".md-table") as HTMLElement;
    setElementDimensions(enWrap, { clientWidth: 300, scrollWidth: 720, clientHeight: 100, scrollHeight: 100 });
    act(() => {
      for (const ro of FakeResizeObserver.instances) ro.trigger();
    });
    expect(enWrap).toHaveAttribute("tabindex", "0");
    expect(enWrap).toHaveAttribute("role", "region");
    expect(enWrap).toHaveAttribute("aria-label", "Table");
  });

  it("re-measures display math blocks after KaTeX renders and uses localized labels", async () => {
    globalThis.ResizeObserver = FakeResizeObserver as unknown as typeof ResizeObserver;
    await loadKatex();

    forceLocale("it");
    const mathMd = "$$\n\\int_0^\\infty e^{-x^2}\\,dx = \\frac{\\sqrt{\\pi}}{2}\n$$";
    const { container, unmount } = render(<Markdown text={mathMd} />);
    const itMath = container.querySelector(".md-math-block") as HTMLElement;
    expect(itMath).toHaveClass("scroll-region");
    expect(itMath.querySelector("math")).not.toBeNull();
    expect(itMath).not.toHaveAttribute("tabindex");

    setElementDimensions(itMath, { clientWidth: 260, scrollWidth: 540, clientHeight: 48, scrollHeight: 48 });
    act(() => {
      for (const ro of FakeResizeObserver.instances) ro.trigger();
    });
    expect(itMath).toHaveAttribute("tabindex", "0");
    expect(itMath).toHaveAttribute("role", "region");
    expect(itMath).toHaveAttribute("aria-label", "Formula matematica");
    unmount();

    forceLocale("en");
    const { container: enContainer } = render(<Markdown text={mathMd} />);
    const enMath = enContainer.querySelector(".md-math-block") as HTMLElement;
    setElementDimensions(enMath, { clientWidth: 260, scrollWidth: 540, clientHeight: 48, scrollHeight: 48 });
    act(() => {
      for (const ro of FakeResizeObserver.instances) ro.trigger();
    });
    expect(enMath).toHaveAttribute("tabindex", "0");
    expect(enMath).toHaveAttribute("role", "region");
    expect(enMath).toHaveAttribute("aria-label", "Math formula");
  });

  it("wraps UpdatePanel release notes in an overflow-aware ScrollRegion with localized labels", async () => {
    globalThis.ResizeObserver = FakeResizeObserver as unknown as typeof ResizeObserver;
    const makeApi = () => {
      const api = new MockTransport();
      vi.spyOn(api, "updateStatus").mockResolvedValue({
        current: "0.5.0-beta.15",
        channel: "beta",
        configured: "auto",
        state: "idle",
        checked_at: "2026-12-19T05:00:00Z",
        received: 0,
        total: 0,
        available: {
          tag: "v0.5.0-beta.16",
          version: "0.5.0-beta.16",
          channel: "beta",
          page: "https://example.com/releases/0.5.0-beta.16",
          notes: "## Changes\n\n- Item 1\n- Item 2\n- Item 3\n- Item 4\n- Item 5",
        },
        releases: [],
      });
      return api;
    };

    forceLocale("it");
    const { container, unmount } = renderIn(<UpdatePanel />, makeApi());
    const itNotes = await waitFor(() => {
      const el = container.querySelector(".upd-notes") as HTMLElement | null;
      expect(el).not.toBeNull();
      return el!;
    });
    expect(itNotes).toHaveClass("scroll-region");
    expect(itNotes).not.toHaveAttribute("tabindex");

    setElementDimensions(itNotes, { clientHeight: 224, scrollHeight: 480, clientWidth: 500, scrollWidth: 500 });
    act(() => {
      for (const ro of FakeResizeObserver.instances) ro.trigger();
    });
    expect(itNotes).toHaveAttribute("tabindex", "0");
    expect(itNotes).toHaveAttribute("role", "region");
    expect(itNotes).toHaveAttribute("aria-label", "Note di rilascio");
    unmount();

    forceLocale("en");
    const { container: enContainer } = renderIn(<UpdatePanel />, makeApi());
    const enNotes = await waitFor(() => {
      const el = enContainer.querySelector(".upd-notes") as HTMLElement | null;
      expect(el).not.toBeNull();
      return el!;
    });
    setElementDimensions(enNotes, { clientHeight: 224, scrollHeight: 480, clientWidth: 500, scrollWidth: 500 });
    act(() => {
      for (const ro of FakeResizeObserver.instances) ro.trigger();
    });
    expect(enNotes).toHaveAttribute("tabindex", "0");
    expect(enNotes).toHaveAttribute("role", "region");
    expect(enNotes).toHaveAttribute("aria-label", "Release notes");
  });

  it("applies localized labels to overflowing Markdown code blocks without a language title", () => {
    globalThis.ResizeObserver = FakeResizeObserver as unknown as typeof ResizeObserver;
    const codeMd = "```\nconst veryLongLine = 1234567890;\n```";

    forceLocale("it");
    const { container, unmount } = render(<Markdown text={codeMd} />);
    const itCode = container.querySelector(".codeblock-scroll") as HTMLElement;
    expect(itCode).toHaveClass("scroll-region");
    expect(itCode).not.toHaveAttribute("tabindex");
    expect(container.querySelector("pre")).not.toHaveAttribute("tabindex");

    setElementDimensions(itCode, { clientWidth: 240, scrollWidth: 640, clientHeight: 60, scrollHeight: 60 });
    act(() => {
      for (const ro of FakeResizeObserver.instances) ro.trigger();
    });
    expect(itCode).toHaveAttribute("tabindex", "0");
    expect(itCode).toHaveAttribute("role", "region");
    expect(itCode).toHaveAttribute("aria-label", "Blocco di codice");
    unmount();

    forceLocale("en");
    const { container: enContainer } = render(<Markdown text={codeMd} />);
    const enCode = enContainer.querySelector(".codeblock-scroll") as HTMLElement;
    setElementDimensions(enCode, { clientWidth: 240, scrollWidth: 640, clientHeight: 60, scrollHeight: 60 });
    act(() => {
      for (const ro of FakeResizeObserver.instances) ro.trigger();
    });
    expect(enCode).toHaveAttribute("tabindex", "0");
    expect(enCode).toHaveAttribute("role", "region");
    expect(enCode).toHaveAttribute("aria-label", "Code block");
  });
});
