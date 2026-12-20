// Lists the user-visible literals still hard-coded in JSX (outside src/shared/i18n): text between tags,
// string expressions `{"..."}` and the string value of text-bearing attributes. It measures
// how much of the interface still has to move into the message catalogs.
//
//   npm run i18n:scan              summary per feature folder
//   npm run i18n:scan -- --list    every literal with file:line
//   npm run i18n:scan -- --json    machine readable summary
//
// Limits: only JSX is scanned. Strings in plain .ts modules (label maps, validators, toasts
// built outside components) are not counted; tests and mock fixtures are skipped.
import { readdirSync, readFileSync, statSync } from "node:fs";
import { join, relative, sep } from "node:path";
import {
  forEachChild,
  getJsxExpression,
  getLine,
  getText,
  isJsxAttribute,
  isJsxElement,
  isJsxExpression,
  isJsxFragment,
  isJsxText,
  isStaticString,
  isStringLiteral,
  parseSource,
  staticStringValue,
} from "./lib/ts-ast.mjs";

const ROOT = process.env.I18N_SCAN_ROOT ?? new URL("../src", import.meta.url).pathname;
const TEXT_ATTRS = new Set([
  "aria-label",
  "aria-description",
  "aria-placeholder",
  "placeholder",
  "title",
  "alt",
  "label",
  "description",
  "hint",
  "helper",
  "empty",
  "emptyText",
  "tooltip",
  "caption",
  "heading",
  "subtitle",
  "eyebrow",
  "text",
  "message",
  "confirmLabel",
  "cancelLabel",
  "submitLabel",
  "legend",
  "summary",
  "error",
  "note",
  "sub",
  "badge",
  "actionLabel",
  "okLabel",
  "addLabel",
  "saveLabel",
  "valuePlaceholder",
  "blocker",
  "subject",
  "noun",
]);

const letters = /\p{L}/u;

const files = [];
(function walk(dir) {
  for (const f of readdirSync(dir)) {
    const p = join(dir, f);
    if (statSync(p).isDirectory()) {
      if (f === "i18n" || f === "mock") continue;
      walk(p);
    } else if (p.endsWith(".tsx") && !p.endsWith(".test.tsx")) files.push(p);
  }
})(ROOT);

const hits = [];
for (const file of files) {
  const src = readFileSync(file, "utf8");
  const program = parseSource(src, { tsx: true });
  const rel = relative(ROOT, file).split(sep).join("/");
  const add = (node, text, kind) => {
    hits.push({ file: rel, line: getLine(node), kind, text: text.replace(/\s+/g, " ").trim() });
  };
  const visit = (node) => {
    if (isJsxText(node)) {
      const text = getText(node, src);
      if (letters.test(text) && !/^[\s]*[{}]/.test(text)) add(node, text, "text");
    } else if (isJsxExpression(node) && node.parent && (isJsxElement(node.parent) || isJsxFragment(node.parent))) {
      const e = getJsxExpression(node);
      if (e && isStaticString(e)) {
        const value = staticStringValue(e);
        if (letters.test(value)) add(node, value, "expr");
      }
    } else if (isJsxAttribute(node) && node.value) {
      const name = getText(node.name, src);
      const init = node.value;
      const expr = getJsxExpression(init);
      const lit = isStringLiteral(init) ? init : expr && isStaticString(expr) ? expr : null;
      if (lit && TEXT_ATTRS.has(name)) {
        const value = staticStringValue(lit);
        if (letters.test(value)) add(node, `${name}="${value}"`, "attr");
      }
    }
    forEachChild(node, visit);
  };
  visit(program);
}

const area = (f) => {
  const [a, b] = f.split("/");
  return a === "features" ? `features/${b}` : a === "shared" ? `shared/${f.split("/")[1]}` : a;
};
const byArea = new Map();
for (const h of hits) byArea.set(area(h.file), (byArea.get(area(h.file)) ?? 0) + 1);
const rows = [...byArea.entries()].sort((a, b) => b[1] - a[1]);

if (process.argv.includes("--json")) {
  console.log(JSON.stringify({ total: hits.length, byArea: Object.fromEntries(rows) }, null, 2));
} else {
  if (process.argv.includes("--list"))
    for (const h of hits) console.log(`${h.file}:${h.line}  [${h.kind}] ${h.text.slice(0, 90)}`);
  console.log("\nJSX literals still outside the catalogs:");
  for (const [a, n] of rows) console.log(`  ${String(n).padStart(5)}  ${a}`);
  console.log(`  ${String(hits.length).padStart(5)}  TOTAL (${files.length} .tsx files scanned)`);
}
