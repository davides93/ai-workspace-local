import { describe, expect, it } from "vitest";
import { buildPreviewCsp, buildPreviewSandbox, buildSrcdoc, previewKindFor } from "./codePreview";

describe("codePreview helpers", () => {
  it("classifies html, htm, svg, and mermaid fences case-insensitively", () => {
    expect(previewKindFor("html")).toBe("html");
    expect(previewKindFor("HTML")).toBe("html");
    expect(previewKindFor(" htm ")).toBe("html");
    expect(previewKindFor("svg")).toBe("svg");
    expect(previewKindFor("SVG")).toBe("svg");
    expect(previewKindFor("mermaid")).toBe("mermaid");
    expect(previewKindFor("Mermaid")).toBe("mermaid");
    expect(previewKindFor("mmd")).toBe("mermaid");
    expect(previewKindFor("ts")).toBeUndefined();
    expect(previewKindFor("")).toBeUndefined();
    expect(previewKindFor(undefined)).toBeUndefined();
    expect(previewKindFor("constructor")).toBeUndefined();
  });

  it("builds strict CSP without script-src by default and adds script-src only when opted in", () => {
    const strict = buildPreviewCsp(false);
    expect(strict).toBe("default-src 'none'; style-src 'unsafe-inline'; img-src data: blob:; font-src data:");
    expect(strict).not.toContain("script-src");

    const withScripts = buildPreviewCsp(true);
    expect(withScripts).toBe(
      "default-src 'none'; style-src 'unsafe-inline'; img-src data: blob:; font-src data:; script-src 'unsafe-inline'",
    );
  });

  it("sets sandbox empty by default and allow-scripts without allow-same-origin when enabled", () => {
    expect(buildPreviewSandbox(false)).toBe("");
    expect(buildPreviewSandbox(true)).toBe("allow-scripts");
    expect(buildPreviewSandbox(true)).not.toContain("allow-same-origin");
  });

  it("wraps HTML fragments with CSP meta tag and injects CSP into full HTML documents", () => {
    const frag = buildSrcdoc("<h1>Hello</h1>", "html", false);
    expect(frag).toContain(
      "<meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'; img-src data: blob:; font-src data:\">",
    );
    expect(frag).toContain("<h1>Hello</h1>");

    const fullDoc = buildSrcdoc(
      "<!doctype html><html><head><title>T</title></head><body>Hi</body></html>",
      "html",
      true,
    );
    expect(
      fullDoc.startsWith(
        "<!doctype html><meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'; img-src data: blob:; font-src data:; script-src 'unsafe-inline'\">",
      ),
    ).toBe(true);
    expect(fullDoc.match(/<!doctype/gi)).toHaveLength(1);
    expect(fullDoc).toContain("<title>T</title>");

    const htmlNoHead = buildSrcdoc("<html><body>Hi</body></html>", "html", false);
    expect(htmlNoHead.startsWith('<!doctype html><meta http-equiv="Content-Security-Policy"')).toBe(true);
  });

  it("puts the CSP before any element of the snippet, so nothing placed before <head> can load first", () => {
    for (const snippet of [
      '<img src="https://evil.example/x.png"><head><title>T</title></head><body>x</body>',
      '<link rel="stylesheet" href="https://evil.example/a.css"><html><body>x</body></html>',
      '  <!DOCTYPE html>\n<img src="https://evil.example/x.png"><head></head>',
      '<img src="https://evil.example/x.png">',
    ]) {
      const doc = buildSrcdoc(snippet, "html", false);
      expect(doc.indexOf("Content-Security-Policy")).toBeGreaterThan(-1);
      expect(doc.indexOf("Content-Security-Policy")).toBeLessThan(doc.indexOf("evil.example"));
    }
  });

  it("wraps SVG snippets with fit-to-width or numeric zoom scale inside srcdoc", () => {
    const svg = '<svg viewBox="0 0 10 10"><circle cx="5" cy="5" r="4"/></svg>';
    const fitDoc = buildSrcdoc(svg, "svg", false, "fit");
    expect(fitDoc).toContain("max-width:100%");
    expect(fitDoc).toContain(svg);

    const zoomedDoc = buildSrcdoc(svg, "svg", false, 1.5);
    expect(zoomedDoc).toContain("transform:scale(1.5)");
  });
});
