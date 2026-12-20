// Helpers for inline sandboxed HTML/SVG previews and lazy-loaded Mermaid diagrams.

export type PreviewKind = "html" | "svg" | "mermaid";

export type ZoomLevel = "fit" | number;

const PREVIEW_KINDS: Record<string, PreviewKind> = {
  html: "html",
  htm: "html",
  svg: "svg",
  mermaid: "mermaid",
  mmd: "mermaid",
};

/** Returns the preview renderer kind for a Markdown fence language, or `undefined` if not previewable. */
export function previewKindFor(lang: string | undefined): PreviewKind | undefined {
  if (!lang) return undefined;
  const key = lang.trim().toLowerCase();
  return Object.hasOwn(PREVIEW_KINDS, key) ? PREVIEW_KINDS[key] : undefined;
}

/**
 * Builds a strict Content Security Policy for sandboxed `srcdoc` previews.
 * Blocks all network/external origins (`default-src 'none'`), permits inline styles,
 * data/blob images, and data fonts, and adds `script-src 'unsafe-inline'` only when
 * the user explicitly opts in to running scripts.
 */
export function buildPreviewCsp(allowScripts: boolean): string {
  const directives = [
    "default-src 'none'",
    "style-src 'unsafe-inline'",
    "img-src data: blob:",
    "font-src data:",
  ];
  if (allowScripts) {
    directives.push("script-src 'unsafe-inline'");
  }
  return directives.join("; ");
}

/** Builds the `iframe` sandbox attribute value; never grants `allow-same-origin`. */
export function buildPreviewSandbox(allowScripts: boolean): string {
  return allowScripts ? "allow-scripts" : "";
}

/**
 * Wraps or augments an HTML or SVG snippet into a complete `srcdoc` document
 * with the strict CSP meta tag placed at the very start of the document.
 */
export function buildSrcdoc(
  code: string,
  kind: "html" | "svg",
  allowScripts: boolean,
  zoom: ZoomLevel = "fit",
): string {
  const cspMeta = `<meta http-equiv="Content-Security-Policy" content="${buildPreviewCsp(allowScripts)}">`;

  if (kind === "svg") {
    const scaleRule =
      zoom === "fit"
        ? "svg{max-width:100%;height:auto;display:block;}"
        : `.svg-stage{transform:scale(${zoom});transform-origin:top center;}svg{display:block;}`;
    return [
      "<!doctype html>",
      "<html><head>",
      '<meta charset="utf-8">',
      cspMeta,
      `<style>html,body{margin:0;padding:12px;min-height:100%;box-sizing:border-box;background:transparent;}body{display:flex;justify-content:center;align-items:flex-start;overflow:auto;}.svg-stage{display:inline-flex;justify-content:center;align-items:center;}${scaleRule}</style>`,
      "</head><body>",
      `<div class="svg-stage">${code}</div>`,
      "</body></html>",
    ].join("");
  }

  // HTML / HTM: the CSP meta is always the very first thing in the document, before any element of the snippet.
  // A `<head>`-relative injection would let an `<img src=https://...>` placed before `<head>` load before the policy
  // applies (and the later meta would then be ignored). The parser hoists the meta into the implicit `<head>`, and the
  // snippet's own doctype is dropped so that the document keeps standards mode.
  const rest = code.replace(/^\s*(?:<!doctype[^>]*>\s*)?/i, "");
  if (/<(?:html|head|body)(?:\s[^>]*)?>/i.test(rest)) {
    return `<!doctype html>${cspMeta}<meta charset="utf-8">${rest}`;
  }
  // A bare fragment: wrapped in a minimal document, the CSP is again the first element.
  return [
    "<!doctype html>",
    cspMeta,
    '<meta charset="utf-8">',
    "<style>body{margin:12px;font-family:system-ui,-apple-system,sans-serif;}</style>",
    `<body>${rest}</body>`,
  ].join("");
}

export interface MermaidApi {
  initialize: (config: Record<string, unknown>) => void;
  render: (id: string, text: string) => Promise<{ svg: string }>;
}

let mermaidMod: MermaidApi | undefined;
let mermaidLoading: Promise<MermaidApi> | undefined;

/** Loads Mermaid on demand (separate lazy chunk); a failed fetch is retried on the next diagram. */
export function loadMermaid(): Promise<MermaidApi> {
  if (mermaidMod) return Promise.resolve(mermaidMod);
  mermaidLoading ??= import("mermaid").then(
    (m) => {
      const resolved = ("default" in m && m.default ? m.default : m) as MermaidApi;
      resolved.initialize({
        startOnLoad: false,
        securityLevel: "strict",
        theme: "neutral",
      });
      mermaidMod = resolved;
      return resolved;
    },
    (e: unknown) => {
      mermaidLoading = undefined;
      throw e;
    },
  );
  return mermaidLoading;
}

/** Returns the already-loaded Mermaid instance if cached, without triggering a load. */
export function getLoadedMermaid(): MermaidApi | undefined {
  return mermaidMod;
}

/** Triggers a local file download for an HTML or SVG snippet. */
export function downloadPreviewFile(code: string, kind: "html" | "svg"): void {
  const mime = kind === "svg" ? "image/svg+xml;charset=utf-8" : "text/html;charset=utf-8";
  const filename = kind === "svg" ? "preview.svg" : "preview.html";
  const blob = new Blob([code], { type: mime });
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = filename;
  a.style.display = "none";
  document.body.appendChild(a);
  a.click();
  document.body.removeChild(a);
  URL.revokeObjectURL(url);
}
