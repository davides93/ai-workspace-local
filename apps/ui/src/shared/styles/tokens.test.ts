import { describe, expect, it } from "vitest";
import oled from "./oled.css?raw";
import css from "./tokens.css?raw";

// WCAG 2.2 contrast of the design tokens, computed from tokens.css and oled.css.

function block(source: string, selector: string): Record<string, string> {
  const start = source.indexOf(`${selector} {`);
  if (start < 0) throw new Error(`blocco ${selector} non trovato`);
  const body = source.slice(source.indexOf("{", start) + 1, source.indexOf("\n}", start));
  const vars: Record<string, string> = {};
  for (const m of body.matchAll(/--([\w-]+):\s*(#[0-9a-fA-F]{6})\s*;/g)) vars[m[1]] = m[2];
  return vars;
}

function oledBlock(source: string): Record<string, string> {
  const start = source.indexOf(':root[data-theme="dark"] {');
  if (start < 0) throw new Error('blocco OLED :root[data-theme="dark"] non trovato');
  const open = source.indexOf("{", start);
  const close = source.indexOf("}", open);
  const body = source.slice(open + 1, close);
  const vars: Record<string, string> = {};
  for (const m of body.matchAll(/--([\w-]+):\s*(#[0-9a-fA-F]{6})\s*;/g)) vars[m[1]] = m[2];
  return vars;
}

const luminance = (hex: string) => {
  const n = parseInt(hex.slice(1), 16);
  const [r, g, b] = [n >> 16, (n >> 8) & 255, n & 255].map((v) => {
    const c = v / 255;
    return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
};
const contrast = (a: string, b: string) => {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
};

const light = block(css, ":root");
const dark = block(css, ':root[data-theme="dark"]');
const oledOverrides = oledBlock(oled);
const oledTheme = { ...dark, ...oledOverrides };
const themes = { chiaro: light, scuro: dark, oled: oledTheme };

describe("tokens.css", () => {
  it("has a single dark block keyed on data-theme", () => {
    expect(css.match(/data-theme="dark"\]\s*\{/g)?.length).toBe(1);
    expect(css).not.toMatch(/prefers-color-scheme:\s*dark\)\s*\{\s*:root:not/);
  });
  it("defines the spacing, z-index, duration, target-size, and focus scales", () => {
    for (const v of [
      "--space-1",
      "--space-8",
      "--z-overlay",
      "--z-toast",
      "--dur-fast",
      "--dur-slow",
      "--target-min",
      "--target-coarse",
      "--focus-width",
      "--focus-offset",
      "--focus-offset-inset",
      "--focus-outline",
      "--focus-outline-offset",
      "--focus-ring",
      "--focus-ring-inset",
    ])
      expect(css).toContain(v);
  });
  it("defines scroll-padding clearance tokens in rem units", () => {
    for (const v of [
      "--scroll-pad-top",
      "--scroll-pad-bottom",
      "--sticky-savebar-clear",
      "--sticky-setbar-clear",
      "--sticky-undo-clear",
      "--fixed-viewbar-clear",
    ]) {
      expect(css).toMatch(new RegExp(`${v}:\\s*[0-9.]+rem\\s*;`));
    }
  });
  it("parses all OLED override variables from oled.css", () => {
    for (const k of ["bg", "surface", "surface-2", "surface-3", "line", "code-bg"]) {
      expect(oledOverrides[k], `oled --${k}`).toMatch(/^#[0-9a-f]{6}$/i);
    }
  });
  for (const [name, t] of Object.entries(themes)) {
    describe(`tema ${name}`, () => {
      it("defines every color token used for text and surfaces", () => {
        for (const k of [
          "bg",
          "surface",
          "surface-2",
          "surface-3",
          "line",
          "line-strong",
          "accent",
          "fg",
          "fg-muted",
          "fg-faint",
          "ok",
          "warn",
          "crit",
          "info",
        ])
          expect(t[k], k).toBeDefined();
      });
      it("keeps muted and faint text at >= 4.5:1 on every surface", () => {
        const surfaces =
          name === "oled"
            ? ["bg", "surface", "surface-2", "surface-3", "accent-soft"]
            : ["bg", "surface", "surface-2", "accent-soft"];
        for (const fg of ["fg", "fg-muted", "fg-faint"]) {
          for (const bg of surfaces) {
            expect(contrast(t[fg], t[bg]), `${fg} su ${bg}`).toBeGreaterThanOrEqual(4.5);
          }
        }
      });
      it("keeps status colors at >= 4.5:1 on their soft background", () => {
        for (const s of ["ok", "warn", "crit", "info"])
          expect(contrast(t[s], t[`${s}-soft`]), `${s} su ${s}-soft`).toBeGreaterThanOrEqual(4.5);
        expect(contrast(t["accent-ink"], t["accent-soft"])).toBeGreaterThanOrEqual(4.5);
      });
      it("keeps status colors readable on the surface", () => {
        const surfaces = name === "oled" ? ["bg", "surface", "surface-2", "surface-3"] : ["surface"];
        for (const s of ["ok", "warn", "crit", "info", "accent-ink"]) {
          for (const bg of surfaces) {
            expect(contrast(t[s], t[bg]), `${s} su ${bg}`).toBeGreaterThanOrEqual(4.5);
          }
        }
      });
      it("keeps UI component borders and focus accents at >= 3:1 against adjacent surfaces (WCAG 1.4.11)", () => {
        const surfaces = name === "oled" ? ["bg", "surface", "surface-2", "surface-3"] : ["bg", "surface", "surface-2"];
        for (const ui of ["line", "line-strong", "accent"]) {
          for (const bg of surfaces) {
            expect(contrast(t[ui], t[bg]), `${ui} su ${bg}`).toBeGreaterThanOrEqual(3);
          }
        }
      });
      it("keeps the syntax colors of the code blocks at >= 4.5:1 on the code background and its header", () => {
        const kinds = ["com", "str", "num", "kw", "lit", "fn", "ty", "attr", "ins", "del"];
        const backgrounds = [t["code-bg"], t["surface-2"]];
        expect(backgrounds.every((b) => /^#[0-9a-f]{6}$/i.test(b))).toBe(true);
        for (const k of kinds) {
          expect(t[`tok-${k}`], `tok-${k}`).toBeDefined();
          for (const bg of backgrounds)
            expect(contrast(t[`tok-${k}`], bg), `tok-${k} su ${bg}`).toBeGreaterThanOrEqual(4.5);
        }
      });
      it("keeps button text readable", () => {
        expect(contrast(t["on-accent"], t.accent)).toBeGreaterThanOrEqual(4.5);
        expect(contrast(t["on-crit"], t.crit)).toBeGreaterThanOrEqual(4.5);
      });
      it("keeps focus indicators at >= 3:1 contrast across surfaces and two-color inset rings (WCAG 2.2 SC 1.4.11)", () => {
        const surfaces = [t.bg, t.surface, t["surface-2"], t["surface-3"], t["code-bg"]];
        expect(surfaces.every((b) => /^#[0-9a-f]{6}$/i.test(b))).toBe(true);
        for (const bg of surfaces) {
          expect(contrast(t.accent, bg), `accent su ${bg}`).toBeGreaterThanOrEqual(3);
        }
        // Two-color inset ring (Technique C40): outer --accent outline + inner --surface halo on pressed --fg controls.
        expect(contrast(t.accent, t.surface), `accent vs inset halo ${t.surface}`).toBeGreaterThanOrEqual(3);
        expect(contrast(t.surface, t.fg), `inset halo ${t.surface} vs pressed fg`).toBeGreaterThanOrEqual(3);
      });
    });
  }
  for (const [name, t] of Object.entries(themes)) {
    describe(`non-text contrast (${name})`, () => {
      it("defines semantic interactive control tokens", () => {
        for (const k of ["control-border", "track-bg", "surface-3"]) expect(t[k], k).toBeDefined();
      });
      it("keeps --control-border at >= 3.0:1 against surface, bg, and surface-2", () => {
        for (const bg of ["surface", "bg", "surface-2"]) {
          expect(contrast(t["control-border"], t[bg]), `control-border on ${bg}`).toBeGreaterThanOrEqual(3.0);
        }
      });
      it("keeps --track-bg at >= 3.0:1 against surface and bg", () => {
        for (const bg of ["surface", "bg"]) {
          expect(contrast(t["track-bg"], t[bg]), `track-bg on ${bg}`).toBeGreaterThanOrEqual(3.0);
        }
      });
      it("keeps --accent focus outline at >= 3.0:1 against surface, bg, and surface-2", () => {
        for (const bg of ["surface", "bg", "surface-2"]) {
          expect(contrast(t.accent, t[bg]), `accent on ${bg}`).toBeGreaterThanOrEqual(3.0);
        }
      });
      it("keeps .meter status fills at >= 3.0:1 against --surface-3", () => {
        for (const fill of ["accent", "ok", "warn", "crit"]) {
          expect(contrast(t[fill], t["surface-3"]), `${fill} on surface-3`).toBeGreaterThanOrEqual(3.0);
        }
      });
      it("preserves >= 4.5:1 badge text contrast (--fg-muted on --surface-3)", () => {
        expect(contrast(t["fg-muted"], t["surface-3"]), "fg-muted on surface-3").toBeGreaterThanOrEqual(4.5);
      });
    });
  }
});
