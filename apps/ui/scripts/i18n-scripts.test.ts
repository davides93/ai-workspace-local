import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { afterEach, describe, expect, it } from "vitest";

const UI_ROOT = resolve(import.meta.dirname, "..");
const SCAN_SCRIPT = join(UI_ROOT, "scripts/i18n-scan.mjs");
const EXTRACT_SCRIPT = join(UI_ROOT, "scripts/i18n-extract.mjs");

const tempDirs: string[] = [];

function makeTempDir(prefix: string): string {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  tempDirs.push(dir);
  return dir;
}

function writeFixture(root: string, relPath: string, content: string): string {
  const full = join(root, relPath);
  mkdirSync(resolve(full, ".."), { recursive: true });
  writeFileSync(full, content, "utf8");
  return full;
}

function runNode(script: string, args: string[], env: Record<string, string | undefined> = {}) {
  const res = execFileSync(process.execPath, [script, ...args], {
    cwd: UI_ROOT,
    env: { ...process.env, ...env },
    encoding: "utf8",
    stdio: ["ignore", "pipe", "pipe"],
  });
  return res;
}

afterEach(() => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop()!;
    rmSync(dir, { recursive: true, force: true });
  }
});

describe("i18n-scan.mjs", () => {
  it("scans JSX text, expressions, and text attributes while skipping excluded paths and non-text attrs", () => {
    const root = makeTempDir("aiw-i18n-scan-");
    writeFixture(
      root,
      "features/demo/DemoView.tsx",
      [
        "export function DemoView() {",
        "  return (",
        '    <section className="panel" aria-label="Sezione demo">',
        "      {/* commento ignorato */}",
        "      <h1>Titolo principale</h1>",
        '      <p>{"Testo espressione"}</p>',
        "      <p>{`Template statico`}</p>",
        '      <input placeholder="Cerca elementi" data-testid="search" />',
        '      <span title={`Suggerimento rapido`}>12345</span>',
        "    </section>",
        "  );",
        "}",
        "",
      ].join("\n"),
    );
    // Excluded directories and test files must be ignored.
    writeFixture(root, "features/demo/DemoView.test.tsx", "export const T = () => <div>Test ignorato</div>;\n");
    writeFixture(root, "shared/i18n/Ignored.tsx", "export const I = () => <div>Catalogo ignorato</div>;\n");
    writeFixture(root, "shared/mock/MockView.tsx", "export const M = () => <div>Mock ignorato</div>;\n");

    const jsonOut = JSON.parse(runNode(SCAN_SCRIPT, ["--json"], { I18N_SCAN_ROOT: root }));
    expect(jsonOut).toEqual({
      total: 6,
      byArea: { "features/demo": 6 },
    });

    const listOut = runNode(SCAN_SCRIPT, ["--list"], { I18N_SCAN_ROOT: root });
    expect(listOut).toContain('features/demo/DemoView.tsx:3  [attr] aria-label="Sezione demo"');
    expect(listOut).toContain("features/demo/DemoView.tsx:5  [text] Titolo principale");
    expect(listOut).toContain("features/demo/DemoView.tsx:6  [expr] Testo espressione");
    expect(listOut).toContain("features/demo/DemoView.tsx:7  [expr] Template statico");
    expect(listOut).toContain('features/demo/DemoView.tsx:8  [attr] placeholder="Cerca elementi"');
    expect(listOut).toContain('features/demo/DemoView.tsx:9  [attr] title="Suggerimento rapido"');
    expect(listOut).toContain("6  TOTAL (1 .tsx files scanned)");
  });
});

describe("i18n-extract.mjs", () => {
  it("supports --dry without mutating source files, catalogs, or manifest", () => {
    const srcRoot = makeTempDir("aiw-i18n-dry-src-");
    const scratch = makeTempDir("aiw-i18n-dry-scratch-");
    const original = [
      "export function Panel() {",
      "  return <button>Salva adesso</button>;",
      "}",
      "",
    ].join("\n");
    const target = writeFixture(srcRoot, "features/demo/Panel.tsx", original);

    const stdout = runNode(EXTRACT_SCRIPT, ["--dry", target], {
      I18N_EXTRACT_ROOT: srcRoot,
      I18N_SCRATCH: scratch,
    });

    expect(stdout).toContain("1|Salva adesso");
    expect(readFileSync(target, "utf8")).toBe(original);
    expect(existsSync(join(srcRoot, "shared/i18n/messages/it/demo.ts"))).toBe(false);
    expect(existsSync(join(scratch, "i18n-manifest.json"))).toBe(false);
  });

  it("extracts JSX text, mixed slots, attributes, templates, ternaries, logical ops, toast, and Error", () => {
    const srcRoot = makeTempDir("aiw-i18n-extract-src-");
    const scratch = makeTempDir("aiw-i18n-extract-scratch-");
    const target = writeFixture(
      srcRoot,
      "features/demo/Editor.tsx",
      [
        'import { getLocale } from "../../shared/i18n";',
        "",
        "declare function toast(msg: string): void;",
        "",
        "const MODULE_ITEM = { label: \"Etichetta modulo\" };",
        "",
        "export function Editor({ ok, items, fallback, action }: { ok: boolean; items: { count: number }; fallback?: string; action: string }) {",
        "  const notify = () => {",
        '    toast("Operazione completata");',
        '    if (!ok) throw new Error(`Errore su ${items.count} elementi`);',
        "  };",
        '  const cfg = { label: ok ? "Attivo" : "Spento", hint: fallback ?? "Valore predefinito" };',
        "  return (",
        '    <section title={("Titolo pannello")}>',
        "      <p>Premi <kbd>Esc</kbd> per {action}</p>",
        '      <input placeholder="Cerca elementi" aria-label={ok ? "Apri menu" : "Chiudi menu"} />',
        '      <span>{ok && "Stato confermato"}</span>',
        '      <button onClick={notify}>{cfg.label}</button>',
        "    </section>",
        "  );",
        "}",
        "export { MODULE_ITEM };",
        "",
      ].join("\n"),
    );

    const stdout = runNode(EXTRACT_SCRIPT, [target], {
      I18N_EXTRACT_ROOT: srcRoot,
      I18N_SCRATCH: scratch,
    });

    const rewritten = readFileSync(target, "utf8");
    // Merged into the existing i18n import with both t and tNode.
    expect(rewritten).toContain('import { getLocale, t, tNode } from "../../shared/i18n";');
    // toast() and template literal inside new Error().
    expect(rewritten).toContain('toast(t("demo.operazione_completata"))');
    expect(rewritten).toContain('throw new Error(t("demo.errore_su_elementi", { count: items.count }))');
    // Ternary and nullish coalescing in TEXT_PROPS inside function scope.
    expect(rewritten).toContain('label: ok ? t("demo.attivo") : t("demo.spento")');
    expect(rewritten).toContain('hint: fallback ?? t("demo.valore_predefinito")');
    // Parenthesized attribute expression, plain string attribute, and ternary attribute.
    expect(rewritten).toContain('title={(t("demo.titolo_pannello"))}');
    expect(rewritten).toContain('placeholder={t("demo.cerca_elementi")}');
    expect(rewritten).toContain('aria-label={ok ? t("demo.apri_menu") : t("demo.chiudi_menu")}');
    // Mixed JSX text + inline element + expression -> tNode with slot and param.
    expect(rewritten).toContain('tNode("demo.premi_per", { kbd: <kbd>{t("demo.esc")}</kbd> }, { action })');
    // Logical && branch inside JSX expression.
    expect(rewritten).toContain('{ok && t("demo.stato_confermato")}');
    // Module-level property untouched without --sweep.
    expect(rewritten).toContain('const MODULE_ITEM = { label: "Etichetta modulo" };');

    // Catalog and manifest written cleanly.
    const catalog = readFileSync(join(srcRoot, "shared/i18n/messages/it/demo.ts"), "utf8");
    expect(catalog).toContain('"demo.premi_per": "Premi {kbd} per {action}"');
    expect(catalog).toContain('"demo.errore_su_elementi": "Errore su {count} elementi"');

    const manifest = JSON.parse(readFileSync(join(scratch, "i18n-manifest.json"), "utf8"));
    expect(manifest.length).toBeGreaterThanOrEqual(10);
    expect(stdout.trim().split("\n").length).toBe(manifest.length);
  });

  it("handles --sweep and --skip on .ts files, including getters for exported objects and TS type exclusions", () => {
    const srcRoot = makeTempDir("aiw-i18n-sweep-src-");
    const scratch = makeTempDir("aiw-i18n-sweep-scratch-");
    const target = writeFixture(
      srcRoot,
      "features/demo/logic.ts",
      [
        'export type Mode = "Modalita avanzata" | "Modalita base";',
        "",
        "export const LABELS = {",
        '  title: "Configurazione iniziale",',
        '  skipMe: "Ignora questo testo",',
        "};",
        "",
        "export function describeMode(mode: Mode) {",
        '  if (mode === "Modalita avanzata") return "Modalita esperto attiva";',
        '  console.log("Messaggio di debug");',
        '  return "Modalita standard attiva";',
        "}",
        "",
      ].join("\n"),
    );

    runNode(EXTRACT_SCRIPT, ["--sweep", "--skip=Ignora questo", target], {
      I18N_EXTRACT_ROOT: srcRoot,
      I18N_SCRATCH: scratch,
    });

    const rewritten = readFileSync(target, "utf8");
    // Type alias literals and equality comparisons remain untouched.
    expect(rewritten).toContain('export type Mode = "Modalita avanzata" | "Modalita base";');
    expect(rewritten).toContain('if (mode === "Modalita avanzata")');
    // console.log and --skip pattern remain untouched.
    expect(rewritten).toContain('console.log("Messaggio di debug");');
    expect(rewritten).toContain('skipMe: "Ignora questo testo",');
    // Exported module-level object property is rewritten to a getter.
    expect(rewritten).toContain('get title() { return t("demo.configurazione_iniziale"); },');
    // Function-scoped return strings are rewritten to t().
    expect(rewritten).toContain('return t("demo.modalita_esperto_attiva");');
    expect(rewritten).toContain('return t("demo.modalita_standard_attiva");');
    // Import inserted automatically.
    expect(rewritten).toContain('import { t } from "../../shared/i18n";');
  });
});
