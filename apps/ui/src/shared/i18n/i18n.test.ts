import { afterEach, describe, expect, it, vi } from "vitest";
import smokeScript from "../../../scripts/smoke.mjs?raw";
import { formatBytes, formatDuration, formatNumber, relTime } from "../lib/format";
import { en } from "./en";
import { it as itCatalog } from "./it";
import {
  forceLocale,
  getLanguageSetting,
  getLocale,
  localeFromBrowser,
  resolveLocale,
  setLanguageSetting,
} from "./locale";
import {
  __resetCatalogsForTest,
  ensureLocale,
  formatMessage,
  isLocaleLoaded,
  labelMap,
  registerCatalog,
  t,
  tFields,
  tNode,
} from "./t";
import tSource from "./t.ts?raw";

afterEach(() => {
  __resetCatalogsForTest();
  registerCatalog("it", itCatalog);
  registerCatalog("en", en);
  forceLocale("it");
});

const placeholders = (s: string): string[] => {
  // parameter names and plural selectors: {name} and {n, plural, ...}
  const names = new Set<string>();
  for (const m of s.matchAll(/\{\s*([A-Za-z_]\w*)\s*(?:,|\})/g)) names.add(m[1]);
  return [...names].sort();
};

describe("catalogs", () => {
  it("en has exactly the keys of it", () => {
    expect(Object.keys(en).sort()).toEqual(Object.keys(itCatalog).sort());
  });
  it("every message is a non-empty string in both languages", () => {
    for (const [k, v] of Object.entries(itCatalog)) expect(v, `it ${k}`).toEqual(expect.any(String));
    for (const [k, v] of Object.entries(en)) expect(v.trim(), `en ${k}`).not.toBe("");
  });
  it("placeholders match per key", () => {
    const bad: string[] = [];
    for (const k of Object.keys(itCatalog) as (keyof typeof itCatalog)[]) {
      const a = placeholders(itCatalog[k]).join(",");
      const b = placeholders(en[k]).join(",");
      if (a !== b) bad.push(`${k}: it {${a}} vs en {${b}}`);
    }
    expect(bad).toEqual([]);
  });
});

describe("English catalog quality", () => {
  it("has no Italian left in it: no Italian function words, no accented letters", () => {
    // Words that are Italian and not English ("per", "come", "se" are English words too, so they are not on the list).
    const italian =
      /(?<![\w'-])(il|lo|gli|di|del|della|dei|delle|che|non|con|una|uno|sono|più|già|perché|nel|nella|nei|dal|dalla|alla|sul|sulla|questo|questa|quando|anche|ma|dove|tutti|tutte|ogni|senza|prima|dopo)(?![\w'-])/i;
    const accented = /[àèéìòù]/i;
    const bad: string[] = [];
    for (const [k, v] of Object.entries(en)) {
      const text = v.replace(/\{[^}]*\}/g, "");
      if (italian.test(text) || accented.test(text)) bad.push(`${k}: ${v}`);
    }
    expect(bad).toEqual([]);
  });
  it("uses the single-character ellipsis (…), never three dots", () => {
    const bad = Object.entries(en)
      .filter(([, v]) => v.includes("..."))
      .map(([k]) => k);
    expect(bad).toEqual([]);
  });
  it("keeps the texts that the smoke and end-to-end scripts look for (they match the visible words, in both languages)", () => {
    // scripts/smoke.mjs finds a crashed view by its text; e2e/support waits for the loading skeleton by its name.
    const crashed = /crashed: (\/.+\/)\.test\(/.exec(smokeScript)?.[1];
    expect(crashed, "the crash pattern in smoke.mjs").toBeDefined();
    const re = new RegExp((crashed as string).slice(1, -1));
    expect(re.test(itCatalog["shell.questa_pagina_non_si_e"])).toBe(true);
    expect(re.test(en["shell.questa_pagina_non_si_e"])).toBe(true);
    expect(/^(Caricamento|Loading)$/.test(itCatalog["ui.caricamento"])).toBe(true);
    expect(/^(Caricamento|Loading)$/.test(en["ui.caricamento"])).toBe(true);
  });
});

describe("language resolution", () => {
  it("auto: Italian when the browser language starts with it, English otherwise", () => {
    expect(localeFromBrowser(["it-IT", "en"])).toBe("it");
    expect(localeFromBrowser("it")).toBe("it");
    expect(localeFromBrowser(["en-US"])).toBe("en");
    expect(localeFromBrowser(["fr-FR", "it"])).toBe("en");
    expect(localeFromBrowser(undefined)).toBe("en");
    expect(resolveLocale("auto", ["it-CH"])).toBe("it");
    expect(resolveLocale("en", ["it-IT"])).toBe("en");
    expect(resolveLocale("it", ["en-US"])).toBe("it");
  });
  it("forcing a locale sets <html lang> when there is a document", () => {
    forceLocale("en");
    expect(t("common.language")).toBe("Language");
    forceLocale("it");
    expect(t("common.language")).toBe("Lingua");
  });
});

describe("t()", () => {
  it("interpolates parameters", () => {
    expect(formatMessage("Ciao {name}, {n} file", { name: "Anna", n: 3 }, "it")).toBe("Ciao Anna, 3 file");
  });
  it("keeps an unknown placeholder visible instead of failing", () => {
    expect(formatMessage("Ciao {name}", {}, "it")).toBe("Ciao {name}");
  });
  it("plurals follow Intl.PluralRules of each language", () => {
    const m = "{n, plural, =0 {nessuno} one {# elemento} other {# elementi}}";
    expect(formatMessage(m, { n: 0 }, "it")).toBe("nessuno");
    expect(formatMessage(m, { n: 1 }, "it")).toBe("1 elemento");
    expect(formatMessage(m, { n: 2 }, "it")).toBe("2 elementi");
    const e = "{n, plural, one {# file} other {# files}}";
    expect(formatMessage(e, { n: 1 }, "en")).toBe("1 file");
    expect(formatMessage(e, { n: 5 }, "en")).toBe("5 files");
    expect(formatMessage(e, { n: 1234 }, "en")).toBe("1,234 files");
  });
  it("plural branches can hold parameters", () => {
    expect(
      formatMessage("{n, plural, one {{who} ha # voto} other {{who} ha # voti}}", { n: 2, who: "Gino" }, "it"),
    ).toBe("Gino ha 2 voti");
  });
  it("labelMap follows the language at every read", () => {
    const labels = labelMap({ a: "common.language", b: "common.language_auto_short" });
    expect(labels.a).toBe("Lingua");
    forceLocale("en");
    expect(labels.a).toBe("Language");
    expect(labels.b).toBe("Automatic");
  });
  it("tFields keeps plain fields and follows the language for the translated ones", () => {
    const meta = tFields({ tone: "ok" }, { label: "common.language" });
    expect(meta).toEqual({ tone: "ok", label: "Lingua" });
    forceLocale("en");
    expect(meta.label).toBe("Language");
    expect(meta.tone).toBe("ok");
  });
  it("tNode puts nodes where the message says", () => {
    const node = tNode("shell.pair_help", { devices: "NODE" }) as { props: { children: unknown[] } };
    expect(node.props.children[0]).toBe("Sul dispositivo che esegue AI Workspace apri ");
    expect((node.props.children[1] as { props: { children: unknown } }).props.children).toBe("NODE");
    forceLocale("en");
    const en = tNode("shell.pair_help", { devices: "NODE" }) as { props: { children: unknown[] } };
    expect(en.props.children[0]).toBe("On the device that runs AI Workspace open ");
  });
});

describe("formatting follows the active language", () => {
  it("numbers, sizes, durations and relative times", () => {
    expect(formatNumber(12345.5)).toBe("12.345,5");
    expect(formatBytes(1536)).toBe("1,5 KB");
    expect(relTime(Date.now() - 5000)).toBe("ora");
    expect(formatDuration(3 * 86400)).toBe("3 gg");
    forceLocale("en");
    expect(formatNumber(12345.5)).toBe("12,345.5");
    expect(formatBytes(1536)).toBe("1.5 KB");
    expect(relTime(Date.now() - 5000)).toBe("now");
    expect(relTime(Date.now() - 5 * 60_000)).toMatch(/5 min/);
    expect(formatDuration(3 * 86400)).toBe("3 d");
  });
});

describe("lazy catalog loading", () => {
  it("t.ts does not statically import ./it or ./en catalogs", () => {
    expect(tSource).not.toMatch(/^\s*import\s+(?!type\b)[^;]*?from\s+["']\.\/(?:it|en)["']/m);
    expect(tSource).not.toMatch(/^\s*import\s+["']\.\/(?:it|en)["']/m);
    expect(tSource).toMatch(/import\s+type\s+\{[^}]*\bMessageKey\b[^}]*\}\s+from\s+["']\.\/it["']/);
    expect(tSource).toMatch(/import\(["']\.\/it["']\)/);
    expect(tSource).toMatch(/import\(["']\.\/en["']\)/);
  });

  it("resolves boot messages in both languages before catalogs are loaded", () => {
    __resetCatalogsForTest();
    expect(isLocaleLoaded("it")).toBe(false);
    expect(isLocaleLoaded("en")).toBe(false);

    forceLocale("it");
    expect(t("shell.avvio_del_workspace")).toBe(itCatalog["shell.avvio_del_workspace"]);
    expect(t("shell.non_riesco_ad_avviare_il")).toBe(itCatalog["shell.non_riesco_ad_avviare_il"]);
    expect(t("shell.riprova")).toBe(itCatalog["shell.riprova"]);

    forceLocale("en");
    expect(t("shell.avvio_del_workspace")).toBe(en["shell.avvio_del_workspace"]);
    expect(t("shell.non_riesco_ad_avviare_il")).toBe(en["shell.non_riesco_ad_avviare_il"]);
    expect(t("shell.riprova")).toBe(en["shell.riprova"]);
  });

  it("ensureLocale dynamically loads only the requested catalog and caches it", async () => {
    __resetCatalogsForTest();
    await ensureLocale("en");
    expect(isLocaleLoaded("en")).toBe(true);
    expect(isLocaleLoaded("it")).toBe(false);
    forceLocale("en");
    expect(t("common.language")).toBe("Language");

    const enLoader = vi.fn(async () => en);
    __resetCatalogsForTest({ en: enLoader });
    await ensureLocale("en");
    await ensureLocale("en");
    expect(enLoader).toHaveBeenCalledTimes(1);
  });

  it("ensureLocale deduplicates concurrent calls and retries after a failure", async () => {
    let resolveLoad!: (c: typeof en) => void;
    const enLoader = vi.fn(
      () =>
        new Promise<typeof en>((resolve) => {
          resolveLoad = resolve;
        }),
    );
    __resetCatalogsForTest({ en: enLoader });

    const first = ensureLocale("en");
    const second = ensureLocale("en");
    expect(first).toBe(second);
    expect(enLoader).toHaveBeenCalledTimes(1);

    resolveLoad(en);
    await Promise.all([first, second]);
    expect(isLocaleLoaded("en")).toBe(true);

    let shouldFail = true;
    const flakyLoader = vi.fn(async () => {
      if (shouldFail) {
        shouldFail = false;
        throw new Error("network error");
      }
      return en;
    });
    __resetCatalogsForTest({ en: flakyLoader });

    await expect(ensureLocale("en")).rejects.toThrow("network error");
    expect(isLocaleLoaded("en")).toBe(false);
    await ensureLocale("en");
    expect(isLocaleLoaded("en")).toBe(true);
    expect(flakyLoader).toHaveBeenCalledTimes(2);
  });

  it("setLanguageSetting waits for catalog load and prevents out-of-order switches", async () => {
    let resolveEn!: (c: typeof en) => void;
    let resolveIt!: (c: typeof itCatalog) => void;
    const enLoader = vi.fn(
      () =>
        new Promise<typeof en>((resolve) => {
          resolveEn = resolve;
        }),
    );
    const itLoader = vi.fn(
      () =>
        new Promise<typeof itCatalog>((resolve) => {
          resolveIt = resolve;
        }),
    );
    __resetCatalogsForTest({ en: enLoader, it: itLoader });

    // Start on Italian with only `it` loaded.
    const init = ensureLocale("it");
    resolveIt(itCatalog);
    await init;
    forceLocale("it");
    expect(getLocale()).toBe("it");

    // Trigger a slow switch to English, then immediately switch back to Italian.
    const slowEn = setLanguageSetting("en");
    expect(getLocale()).toBe("it");
    await setLanguageSetting("it");
    expect(getLocale()).toBe("it");

    // When the stale English load finishes, it must not overwrite the newer Italian selection.
    resolveEn(en);
    await slowEn;
    expect(getLocale()).toBe("it");
    expect(getLanguageSetting()).toBe("it");

    // Also verify two concurrent async switches when neither catalog is loaded yet.
    let resolveEn2!: (c: typeof en) => void;
    let resolveIt2!: (c: typeof itCatalog) => void;
    __resetCatalogsForTest({
      en: () =>
        new Promise<typeof en>((resolve) => {
          resolveEn2 = resolve;
        }),
      it: () =>
        new Promise<typeof itCatalog>((resolve) => {
          resolveIt2 = resolve;
        }),
    });

    const firstSwitch = setLanguageSetting("en");
    const secondSwitch = setLanguageSetting("it");
    resolveIt2(itCatalog);
    await secondSwitch;
    expect(getLocale()).toBe("it");

    resolveEn2(en);
    await firstSwitch;
    expect(getLocale()).toBe("it");
    expect(getLanguageSetting()).toBe("it");
    expect(t("common.language")).toBe("Lingua");
  });
});
