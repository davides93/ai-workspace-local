import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { forceLocale } from "../i18n";
import { CodeBlock, CopyButton, CopyField } from "./CodeBlock";
import * as codePreview from "./codePreview";
import { loadHighlighter } from "./highlight/useHighlight";
import { Markdown } from "./Markdown";

class FakeResizeObserver {
  static instances: FakeResizeObserver[] = [];
  readonly callback: ResizeObserverCallback;

  constructor(callback: ResizeObserverCallback) {
    this.callback = callback;
    FakeResizeObserver.instances.push(this);
  }

  observe() {}
  unobserve() {}
  disconnect() {}

  trigger() {
    this.callback([], this as unknown as ResizeObserver);
  }
}

const originalResizeObserver = globalThis.ResizeObserver;

afterEach(() => {
  vi.useRealTimers();
  FakeResizeObserver.instances = [];
  if (originalResizeObserver === undefined) {
    delete (globalThis as { ResizeObserver?: typeof ResizeObserver }).ResizeObserver;
  } else {
    globalThis.ResizeObserver = originalResizeObserver;
  }
  forceLocale("it");
});

const code = (container: HTMLElement) => container.querySelector("pre code") as HTMLElement;

describe("CodeBlock", () => {
  it("shows the code plain first and coloured when the grammars arrive, with the same text all along", async () => {
    // First block of the file: the grammars chunk has not been fetched yet.
    const src = "const total = items.length; // quanti\nreturn 'ok';";
    const { container } = render(<CodeBlock code={src} lang="ts" />);
    expect(code(container).textContent).toBe(src);
    expect(container.querySelector("[class^='tok-']")).toBeNull();
    await waitFor(() => expect(container.querySelector(".tok-kw")).not.toBeNull());
    expect(code(container).textContent).toBe(src);
    expect(container.querySelector(".tok-com")?.textContent).toBe("// quanti");
    expect(container.querySelector(".tok-str")?.textContent).toBe("'ok'");
    expect(code(container).className).toBe("language-ts");
  });

  it("copies the raw text, not the coloured markup", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    const user = userEvent.setup({ writeToClipboard: false });
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
    const src = 'echo "ciao" # saluto';
    const { container } = render(<CodeBlock code={src} lang="bash" />);
    await waitFor(() => expect(container.querySelector(".tok-str")).not.toBeNull());
    await user.click(screen.getByRole("button", { name: /Copia/ }));
    expect(writeText).toHaveBeenCalledWith(src);
  });

  it("leaves a language without a grammar (or none) plain", async () => {
    const { container } = render(
      <>
        <CodeBlock code="if x then y" lang="cobol" />
        <CodeBlock code="if x then y" />
      </>,
    );
    await new Promise((r) => setTimeout(r, 50));
    expect(container.querySelector("[class^='tok-']")).toBeNull();
    expect(container.querySelectorAll("pre code")[0].className).toBe("");
    expect(container.querySelectorAll("pre code")[1].textContent).toBe("if x then y");
  });

  it("never turns code into elements: markup in the source stays text", async () => {
    const src = '<img src=x onerror="alert(1)"><script>alert(2)</script>';
    const { container } = render(<CodeBlock code={src} lang="html" />);
    await waitFor(() => expect(container.querySelector(".tok-ty")).not.toBeNull());
    expect(container.querySelector("img")).toBeNull();
    expect(container.querySelector("script")).toBeNull();
    expect(code(container).textContent).toBe(src);
  });

  it("omits tabIndex and region role on short code blocks and exposes a named ScrollRegion only when overflowing", async () => {
    globalThis.ResizeObserver = FakeResizeObserver as unknown as typeof ResizeObserver;
    const { container } = render(<CodeBlock code="x = 1" lang="python" title="python" />);
    await waitFor(() => expect(container.querySelector(".tok-num")).not.toBeNull());

    const pre = container.querySelector("pre") as HTMLElement;
    const scroll = container.querySelector(".codeblock-scroll.scroll-region") as HTMLElement;
    expect(container.querySelector(".codeblock-title")?.textContent).toBe("python");
    expect(pre).not.toHaveAttribute("tabindex");
    expect(scroll).not.toHaveAttribute("tabindex");
    expect(scroll).not.toHaveAttribute("role");
    expect(scroll).not.toHaveAttribute("aria-label");

    // Simulate horizontal overflow -> ScrollRegion becomes keyboard-focusable with named region role.
    Object.defineProperty(scroll, "clientWidth", { value: 300, configurable: true });
    Object.defineProperty(scroll, "scrollWidth", { value: 700, configurable: true });
    act(() => {
      for (const ro of FakeResizeObserver.instances) ro.trigger();
    });

    expect(scroll).toHaveAttribute("tabindex", "0");
    expect(scroll).toHaveAttribute("role", "region");
    expect(scroll).toHaveAttribute("aria-label", "python");

    // Retain focus if overflow disappears while focused, then clear on blur.
    fireEvent.focus(scroll);
    Object.defineProperty(scroll, "scrollWidth", { value: 300, configurable: true });
    act(() => {
      for (const ro of FakeResizeObserver.instances) ro.trigger();
    });
    expect(scroll).toHaveAttribute("tabindex", "0");
    expect(scroll).toHaveAttribute("role", "region");

    fireEvent.blur(scroll);
    expect(scroll).not.toHaveAttribute("tabindex");
    expect(scroll).not.toHaveAttribute("role");
  });

  it("prefers explicit label over title and falls back to localized ui.blocco_di_codice", () => {
    globalThis.ResizeObserver = FakeResizeObserver as unknown as typeof ResizeObserver;

    const triggerOverflow = (el: HTMLElement) => {
      Object.defineProperty(el, "clientWidth", { value: 200, configurable: true });
      Object.defineProperty(el, "scrollWidth", { value: 600, configurable: true });
      act(() => {
        for (const ro of FakeResizeObserver.instances) ro.trigger();
      });
    };

    const { container: labeled, unmount: unmountLabeled } = render(
      <CodeBlock code="echo hi" title="shell" label="Gateway example" />,
    );
    const labeledScroll = labeled.querySelector(".codeblock-scroll") as HTMLElement;
    triggerOverflow(labeledScroll);
    expect(labeledScroll).toHaveAttribute("aria-label", "Gateway example");
    unmountLabeled();

    forceLocale("it");
    const { container: itFallback, unmount: unmountIt } = render(<CodeBlock code="echo hi" />);
    const itScroll = itFallback.querySelector(".codeblock-scroll") as HTMLElement;
    triggerOverflow(itScroll);
    expect(itScroll).toHaveAttribute("aria-label", "Blocco di codice");
    unmountIt();

    forceLocale("en");
    const { container: enFallback } = render(<CodeBlock code="echo hi" />);
    const enScroll = enFallback.querySelector(".codeblock-scroll") as HTMLElement;
    triggerOverflow(enScroll);
    expect(enScroll).toHaveAttribute("aria-label", "Code block");
  });

  it("follows the code while a message streams: the block is re-coloured with each new text", async () => {
    const { container, rerender } = render(<CodeBlock code="const a = 'ab" lang="js" />);
    await waitFor(() => expect(container.querySelector(".tok-str")?.textContent).toBe("'ab"));
    rerender(<CodeBlock code="const a = 'abc'; let b" lang="js" />);
    expect(container.querySelector(".tok-str")?.textContent).toBe("'abc'");
    expect(code(container).textContent).toBe("const a = 'abc'; let b");
  });

  it("defers syntax highlighting while streaming and tokenizes once when streaming ends", async () => {
    const engine = await loadHighlighter();
    const tokenizeSpy = vi.spyOn(engine, "tokenize");
    try {
      const { container, rerender } = render(<CodeBlock code="const a = 1;" lang="ts" streaming />);
      expect(code(container).textContent).toBe("const a = 1;");
      expect(container.querySelector("[class^='tok-']")).toBeNull();
      expect(tokenizeSpy).not.toHaveBeenCalled();

      rerender(<CodeBlock code={"const a = 1;\nconst b = 'hello';"} lang="ts" streaming />);
      expect(code(container).textContent).toBe("const a = 1;\nconst b = 'hello';");
      expect(container.querySelector("[class^='tok-']")).toBeNull();
      expect(tokenizeSpy).not.toHaveBeenCalled();

      const finalCode = "const a = 1;\nconst b = 'hello';\nreturn a;";
      rerender(<CodeBlock code={finalCode} lang="ts" streaming />);
      expect(code(container).textContent).toBe(finalCode);
      expect(container.querySelector("[class^='tok-']")).toBeNull();
      expect(tokenizeSpy).not.toHaveBeenCalled();

      rerender(<CodeBlock code={finalCode} lang="ts" streaming={false} />);
      expect(tokenizeSpy).toHaveBeenCalledTimes(1);
      expect(tokenizeSpy).toHaveBeenCalledWith(finalCode, "ts");
      expect(container.querySelector(".tok-kw")?.textContent).toBe("const");
      expect(container.querySelector(".tok-str")?.textContent).toBe("'hello'");
      expect(code(container).textContent).toBe(finalCode);
    } finally {
      tokenizeSpy.mockRestore();
    }
  });
});

describe("Markdown code fences", () => {
  it("colours a fence by the first word of its info string and still labels it", async () => {
    const { container } = render(
      <Markdown text={'Ecco:\n\n```rust title=main.rs\nfn main() { println!("ciao"); }\n```\n'} />,
    );
    await waitFor(() => expect(container.querySelector(".tok-kw")?.textContent).toBe("fn"));
    expect(container.querySelector(".codeblock-title")?.textContent).toBe("rust");
    expect(container.querySelector("pre code")?.textContent).toBe('fn main() { println!("ciao"); }');
  });

  it("leaves a fence with no language plain", async () => {
    const { container } = render(<Markdown text={"```\nconst a = 1\n```"} />);
    await new Promise((r) => setTimeout(r, 30));
    expect(container.querySelector("[class^='tok-']")).toBeNull();
  });

  it("highlights completed earlier fences while keeping the active streaming fence plain until streaming ends", async () => {
    const first = "```ts\nconst done = 1;\n```\n\n";
    const secondPart1 = "```ts\nconst active = 'a";
    const secondPart2 = "```ts\nconst active = 'abc';\n```";

    const { container, rerender } = render(<Markdown text={first + secondPart1} streaming />);
    await waitFor(() => {
      const blocks = container.querySelectorAll("pre code");
      expect(blocks).toHaveLength(2);
      expect(blocks[0].querySelector(".tok-kw")?.textContent).toBe("const");
    });

    const blocksStreaming = container.querySelectorAll("pre code");
    expect(blocksStreaming[1].textContent).toBe("const active = 'a");
    expect(blocksStreaming[1].querySelector("[class^='tok-']")).toBeNull();

    rerender(<Markdown text={first + secondPart2} streaming={false} />);
    const blocksDone = container.querySelectorAll("pre code");
    expect(blocksDone[1].querySelector(".tok-kw")?.textContent).toBe("const");
    expect(blocksDone[1].querySelector(".tok-str")?.textContent).toBe("'abc'");
  });

  it("renders HTML preview in a sandboxed srcdoc iframe with opt-in scripts and never allow-same-origin", async () => {
    const user = userEvent.setup();
    const { container } = render(
      <Markdown text={"```HTML\n<button>Hi</button><script>console.log(1)</script>\n```"} />,
    );

    // Defaults to code view with Code/Preview toggle and Download button.
    expect(container.querySelector("iframe")).toBeNull();
    expect(screen.getByRole("button", { name: "Codice" })).toHaveAttribute("aria-pressed", "true");
    const previewBtn = screen.getByRole("button", { name: "Anteprima" });
    expect(previewBtn).toHaveAttribute("aria-pressed", "false");

    await user.click(previewBtn);

    const iframe = container.querySelector("iframe") as HTMLIFrameElement;
    expect(iframe).not.toBeNull();
    expect(iframe.getAttribute("sandbox")).toBe("");
    const srcdoc = iframe.getAttribute("srcdoc") ?? "";
    expect(srcdoc).toContain("default-src 'none'");
    expect(srcdoc).not.toContain("script-src");
    expect(srcdoc).toContain("<button>Hi</button>");

    // Opt-in to scripts adds allow-scripts and script-src 'unsafe-inline', never allow-same-origin.
    await user.click(screen.getByRole("button", { name: /Esegui script/ }));
    const scriptIframe = container.querySelector("iframe") as HTMLIFrameElement;
    expect(scriptIframe.getAttribute("sandbox")).toBe("allow-scripts");
    expect(scriptIframe.getAttribute("sandbox")).not.toContain("allow-same-origin");
    expect(scriptIframe.getAttribute("srcdoc")).toContain("script-src 'unsafe-inline'");

    // Switching back to Code restores raw source.
    await user.click(screen.getByRole("button", { name: "Codice" }));
    expect(container.querySelector("iframe")).toBeNull();
    expect(container.querySelector("pre code")?.textContent).toContain("<button>Hi</button>");
  });

  it("supports SVG zoom/fit controls and local download", async () => {
    const user = userEvent.setup();
    const clickSpy = vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(() => {});
    const { container } = render(
      <Markdown text={'```svg\n<svg viewBox="0 0 20 20"><circle cx="10" cy="10" r="8"/></svg>\n```'} />,
    );

    await user.click(screen.getByRole("button", { name: /Scarica/ }));
    expect(clickSpy).toHaveBeenCalledTimes(1);

    await user.click(screen.getByRole("button", { name: "Anteprima" }));
    expect(container.querySelector("iframe")?.getAttribute("sandbox")).toBe("");
    expect(screen.getByRole("button", { name: "Adatta" })).toHaveAttribute("aria-pressed", "true");

    await user.click(screen.getByRole("button", { name: "Ingrandisci" }));
    expect(screen.getByRole("button", { name: "125%" })).toBeInTheDocument();
    expect(container.querySelector("iframe")?.getAttribute("srcdoc")).toContain("transform:scale(1.25)");

    await user.click(screen.getByRole("button", { name: "125%" }));
    expect(screen.getByRole("button", { name: "Adatta" })).toHaveAttribute("aria-pressed", "true");
  });

  it("keeps a mermaid fence as highlighted code while streaming and lazy-loads diagram when streaming ends", async () => {
    const renderMock = vi.fn().mockResolvedValue({ svg: '<svg data-testid="mmd-svg"><g>Diagram</g></svg>' });
    const loadSpy = vi.spyOn(codePreview, "loadMermaid").mockResolvedValue({
      initialize: vi.fn(),
      render: renderMock,
    });

    const md = "```mermaid\nflowchart TD\n  A --> B\n```";
    const { container, rerender } = render(<Markdown text={md} streaming />);

    // While streaming: stays in code mode, preview button disabled, Mermaid not loaded.
    expect(container.querySelector("pre code")?.textContent).toContain("flowchart TD");
    expect(screen.getByRole("button", { name: "Anteprima" })).toBeDisabled();
    expect(loadSpy).not.toHaveBeenCalled();

    // Streaming stops: lazy-loads Mermaid and renders SVG inline with zoom controls and Code toggle.
    rerender(<Markdown text={md} streaming={false} />);
    await waitFor(() =>
      expect(container.querySelector("iframe")?.getAttribute("srcdoc") ?? "").toContain('data-testid="mmd-svg"'),
    );
    // The generated SVG lives in a script-less sandboxed iframe with the strict CSP, never in the app's DOM.
    expect(container.querySelector('[data-testid="mmd-svg"]')).toBeNull();
    expect(container.querySelector("iframe")?.getAttribute("sandbox")).toBe("");
    expect(container.querySelector("iframe")?.getAttribute("srcdoc")).toContain("Content-Security-Policy");
    expect(loadSpy).toHaveBeenCalledTimes(1);
    expect(renderMock).toHaveBeenCalledWith(expect.stringMatching(/^mmd-/), "flowchart TD\n  A --> B");
    expect(screen.getByRole("button", { name: "Ingrandisci" })).toBeInTheDocument();

    // User can toggle back to raw source.
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: "Codice" }));
    expect(container.querySelector("pre code")?.textContent).toContain("flowchart TD");
  });

  it("falls back cleanly to code view with an inline error banner on invalid Mermaid syntax", async () => {
    vi.spyOn(codePreview, "loadMermaid").mockResolvedValue({
      initialize: vi.fn(),
      render: vi.fn().mockRejectedValue(new Error("Parse error on line 1")),
    });

    const md = "```mermaid\nnot valid mermaid %%%\n```";
    const { container } = render(<Markdown text={md} streaming={false} />);

    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("Parse error on line 1");
    expect(container.querySelector("pre code")?.textContent).toBe("not valid mermaid %%%");
    expect(screen.getByRole("button", { name: /Copia/ })).toBeInTheDocument();
  });
});

describe("CopyButton", () => {
  it("does not put aria-live on button, announces via LiveStatus once, supports repeat clicks, and stays silent on 1600ms reset", async () => {
    vi.useFakeTimers();
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });

    render(<CopyButton text="npm test" />);
    const button = screen.getByRole("button", { name: "Copia" });
    const status = screen.getByRole("status");

    expect(button).not.toHaveAttribute("aria-live");
    expect(status).toHaveAttribute("aria-live", "polite");
    expect(status).toHaveAttribute("aria-atomic", "true");
    expect(status).toHaveTextContent("");

    button.focus();
    await act(async () => {
      fireEvent.click(button);
      await Promise.resolve();
    });

    expect(writeText).toHaveBeenCalledWith("npm test");
    expect(document.activeElement).toBe(button);
    expect(button).toHaveTextContent("Copiato");
    expect(status).toHaveTextContent("Copiato");

    // Reset after 1600ms restores the button label without speaking the idle label in LiveStatus.
    act(() => vi.advanceTimersByTime(1600));
    expect(button).toHaveTextContent("Copia");
    expect(status).toHaveTextContent("Copiato");

    // Second consecutive click clears and re-announces "Copiato".
    await act(async () => {
      fireEvent.click(button);
      await Promise.resolve();
    });
    expect(status).toHaveTextContent("");
    act(() => vi.advanceTimersByTime(0));
    expect(status).toHaveTextContent("Copiato");
    expect(document.activeElement).toBe(button);
  });
});

describe("CopyField", () => {
  it("links its hint to the read-only Input via aria-describedby when hint is provided", () => {
    const { unmount } = render(
      <CopyField label="Endpoint URL" value="http://127.0.0.1:4141/v1" hint="Use this URL in compatible clients." />,
    );

    const input = screen.getByLabelText("Endpoint URL");
    const hint = screen.getByText("Use this URL in compatible clients.");
    expect(hint.id).toBeTruthy();
    expect(input).toHaveAttribute("readonly");
    expect(input).toHaveAttribute("aria-describedby", hint.id);
    unmount();

    render(<CopyField label="Token" value="tok_123" />);
    const tokenInput = screen.getByLabelText("Token");
    expect(tokenInput).not.toHaveAttribute("aria-describedby");
  });
});
