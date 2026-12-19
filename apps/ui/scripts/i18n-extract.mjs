// Migration aid: moves the simple hard-coded Italian literals of the given files/folders into the
// Italian catalog (src/shared/i18n/messages/it/<area>.ts) and rewrites the code to `t("key")`.
// The Italian wording is copied verbatim, so the Italian interface does not change.
//
//   node scripts/i18n-extract.mjs src/features/home src/app   (files or folders; .ts and .tsx)
//   node scripts/i18n-extract.mjs --dry ...                   (report only)
//
// Handled: text between tags (also text mixed with `{expressions}` -> `{name}` parameters),
// text-bearing JSX attributes, ternary/`||`/`??` branches and template literals in those
// positions, `toast("...")`, `new Error("...")` and `label:`/`title:`/... properties inside
// function bodies. Not handled (do them by hand): text mixed with JSX elements, plurals,
// module-level constants (they would be frozen in the language active at import time), HTML
// entities, strings containing `{` or `}`.
//
// It prints `n|Italian` lines for the entries it added; the English wording goes into
// messages/en/<area>.ts (see scripts/i18n-apply-en.mjs, which takes `n|English` lines).
import { existsSync, mkdirSync, readdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, relative, resolve, sep } from "node:path";
import {
  forEachChild,
  getJsxExpression,
  getLine,
  getText,
  isArrowOrFunctionExpression,
  isCallExpression,
  isConditionalExpression,
  isElementAccess,
  isEnumMember,
  isEqualityBinaryExpression,
  isFunctionLike,
  isIdentifier,
  isImportOrExportFrom,
  isJsxAttribute,
  isJsxElement,
  isJsxExpression,
  isJsxFragment,
  isJsxSelfClosingElement,
  isJsxText,
  isLogicalExpression,
  isNewExpression,
  isParenthesizedExpression,
  isPropertyAccess,
  isPropertyAssignment,
  isStaticString,
  isStringLiteral,
  isSwitchCaseTest,
  isTaggedTemplateExpression,
  isTemplateExpression,
  isTemplateExpressionChild,
  isTypeNode,
  parseSource,
  staticStringValue,
} from "./lib/ts-ast.mjs";

const SRC = resolve(process.env.I18N_EXTRACT_ROOT ?? new URL("../src", import.meta.url).pathname);
const MSG = join(SRC, "shared/i18n/messages");
const args = process.argv.slice(2);
const dry = args.includes("--dry");
// --sweep: also converts any user-facing string literal (multi-word or capitalised) that the targeted rules above miss.
// In function scope it becomes `t("key")`; as a property of a module-level object it becomes a getter, so it follows the
// language; anything else at module level is only reported. --skip=regex leaves matching texts alone.
const sweep = args.includes("--sweep");
const skipArg = args.find((a) => a.startsWith("--skip="));
const skipText = skipArg ? new RegExp(skipArg.slice(7)) : null;
const targets = args.filter((a) => !a.startsWith("--"));

const SKIP_ATTRS = new Set([
  "className",
  "key",
  "id",
  "htmlFor",
  "to",
  "href",
  "name",
  "type",
  "role",
  "variant",
  "tone",
  "size",
  "icon",
  "value",
  "data-testid",
  "style",
  "target",
  "rel",
  "autoComplete",
  "inputMode",
  "method",
  "kind",
  "mode",
  "align",
  "dir",
  "viewBox",
  "d",
  "fill",
  "stroke",
  "width",
  "height",
  "idPrefix",
  "tag",
  "as",
  "accept",
  "pattern",
  "src",
  "lang",
  "format",
  "layout",
]);
const SKIP_PROPS = new Set([
  "id",
  "key",
  "kind",
  "type",
  "tone",
  "icon",
  "to",
  "href",
  "path",
  "url",
  "value",
  "method",
  "className",
  "class",
  "lang",
  "scope",
  "field",
  "route",
  "selector",
  "event",
  "format",
  "mode",
  "status",
  "state",
  "group",
  "level",
  "source",
  "origin",
  "category",
  "role",
]);
const SKIP_CALLEES =
  /^(t|tr|tNode|trNode|labelMap|tFields|useT|console\.\w+|describe|it|test|expect|require|cx|clsx|classNames|fetch|invoke|open|setItem|getItem|removeItem|querySelector|querySelectorAll|setAttribute|getAttribute|addEventListener|removeEventListener|URL|RegExp|Symbol|isoDate|JSON\.parse|JSON\.stringify|encodeURIComponent|decodeURIComponent|navigate|go|setQuery|splitKeywords)$/;
const SKIP_METHODS = new Set([
  "includes",
  "startsWith",
  "endsWith",
  "indexOf",
  "lastIndexOf",
  "split",
  "join",
  "replace",
  "replaceAll",
  "match",
  "matchAll",
  "test",
  "localeCompare",
  "get",
  "set",
  "has",
  "add",
  "delete",
  "append",
  "padStart",
  "padEnd",
  "repeat",
  "toLowerCase",
  "normalize",
  "concat",
  "getItem",
  "setItem",
  "removeItem",
  "querySelector",
  "closest",
  "contains",
  "setAttribute",
  "getAttribute",
  "addEventListener",
  "removeEventListener",
  "toLocaleString",
  "toLocaleDateString",
  "toLocaleTimeString",
  "DateTimeFormat",
  "NumberFormat",
  "PluralRules",
  "ListFormat",
  "RelativeTimeFormat",
  "invalidateQueries",
  "setQueryData",
  "getQueryData",
  "prefetchQuery",
  "ensureQueryData",
  "open",
  "log",
  "warn",
  "error",
]);
const TEXT_ATTRS = new Set([
  "data-label",
  "aria-label",
  "aria-description",
  "placeholder",
  "title",
  "alt",
  "label",
  "hint",
  "description",
  "subtitle",
  "legend",
  "emptyText",
  "empty",
  "confirmLabel",
  "addLabel",
  "saveLabel",
  "valuePlaceholder",
  "blocker",
  "subject",
  "noun",
]);
const TEXT_PROPS = new Set([
  "label",
  "title",
  "description",
  "hint",
  "placeholder",
  "empty",
  "emptyText",
  "subtitle",
  "caption",
  "heading",
  "header",
  "message",
  "summary",
  "detail",
  "reason",
]);
const SKIP_TAGS = new Set(["code", "kbd", "pre", "samp", "style", "script"]);
const letters = /\p{L}/u;

const files = [];
const walk = (p) => {
  if (statSync(p).isDirectory())
    readdirSync(p).forEach((f) => {
      walk(join(p, f));
    });
  else if (
    /\.tsx?$/.test(p) &&
    !/\.test\.tsx?$/.test(p) &&
    !p.endsWith(".d.ts") &&
    !p.includes(`${sep}i18n${sep}`) &&
    !p.includes(`${sep}mock${sep}`)
  )
    files.push(p);
};
targets.forEach((t) => {
  walk(resolve(t));
});

function areaOf(file) {
  const rel = relative(SRC, file).split(sep);
  if (rel[0] === "features") return rel[1];
  if (rel[0] === "shared") return rel[1] === "ui" ? "ui" : "lib";
  return "shell"; // app/, main.tsx
}

// ---- catalogs -------------------------------------------------------------------------------
const catalogs = new Map(); // area -> { entries: Map(key,text), byText: Map(text,key), added: [] }
function catalog(area) {
  if (catalogs.has(area)) return catalogs.get(area);
  const c = { entries: new Map(), byText: new Map(), added: [] };
  const f = join(MSG, "it", `${area}.ts`);
  if (existsSync(f)) {
    for (const line of readFileSync(f, "utf8").split("\n")) {
      const m = line.match(/^\s*("[^"]+"):\s*(".*"),?\s*$/);
      if (m) {
        const k = JSON.parse(m[1]);
        const v = JSON.parse(m[2]);
        c.entries.set(k, v);
        if (!c.byText.has(v)) c.byText.set(v, k);
      }
    }
  }
  catalogs.set(area, c);
  return c;
}
const slug = (text) => {
  const s = text
    .normalize("NFD")
    .replace(/[̀-ͯ]/g, "")
    .toLowerCase()
    .replace(/\{[^}]*\}/g, " ")
    .replace(/[^a-z0-9]+/g, " ")
    .trim()
    .split(" ")
    .filter(Boolean)
    .slice(0, 5)
    .join("_");
  return s || "text";
};
function keyFor(area, text) {
  const c = catalog(area);
  const found = c.byText.get(text);
  if (found) return found;
  const base = `${area}.${slug(text)}`;
  let key = base;
  for (let i = 2; c.entries.has(key); i++) key = `${base}_${i}`;
  c.entries.set(key, text);
  c.byText.set(text, key);
  c.added.push(key);
  return key;
}

// ---- helpers ----------------------------------------------------------------------------------
const worthy = (text) => {
  if (!letters.test(text)) return false;
  if (/[{}]/.test(text)) return false;
  if (/&[#\w]+;/.test(text)) return false;
  const core = text.trim().replace(/[:.…?!]+$/, "");
  if (!/\s/.test(core) && /[_./\\:@]/.test(core)) return false;
  return true;
};
function jsxText(raw) {
  const lines = raw.split(/\r\n|\n|\r/);
  let out = "";
  lines.forEach((line, i) => {
    let l = line.replace(/\t/g, " ");
    if (i > 0) l = l.replace(/^ +/, "");
    if (i < lines.length - 1) l = l.replace(/ +$/, "");
    if (!l) return;
    out += (out && !out.endsWith(" ") ? " " : "") + l;
  });
  return out;
}
const containsJsx = (n) => {
  let found = false;
  (function v(x) {
    if (found) return;
    if (isJsxElement(x) || isJsxSelfClosingElement(x) || isJsxFragment(x) || isArrowOrFunctionExpression(x))
      found = true;
    else forEachChild(x, v);
  })(n);
  return found;
};
const insideFunction = (n) => {
  for (let p = n.parent; p; p = p.parent) if (isFunctionLike(p)) return true;
  return false;
};

// ---- per file --------------------------------------------------------------------------------
let totalEdits = 0;
const report = [];
for (const file of files) {
  const src = readFileSync(file, "utf8");
  const program = parseSource(src, { tsx: file.endsWith("x") });
  const area = areaOf(file);
  const usesT = (() => {
    let u = false;
    (function v(n) {
      if (isIdentifier(n) && n.name === "t") u = true;
      forEachChild(n, v);
    })(program);
    return u;
  })();
  const fn = usesT && !/import\s*\{[^}]*\bt as tr\b/.test(src) ? "tr" : "t";
  const edits = [];
  let usesNode = false;
  let skippedModule = 0;

  const paramName = (e, used) => {
    let n = typeof e === "string" ? e : isIdentifier(e) ? e.name : isPropertyAccess(e) ? e.property.name : "";
    if (!/^[A-Za-z_]\w*$/.test(n)) n = "p";
    let name = n;
    for (let i = 2; used.has(name); i++) name = `${n}${i}`;
    used.add(name);
    return name;
  };
  const call = (text, params) => {
    const k = keyFor(area, text);
    if (!params.length) return `${fn}("${k}")`;
    return `${fn}("${k}", { ${params.map((p) => (p.name === p.expr ? p.name : `${p.name}: ${p.expr}`)).join(", ")} })`;
  };
  // expression -> replacement text, or null when it is not a convertible string
  function convertExpr(e) {
    if (isParenthesizedExpression(e)) {
      const r = convertExpr(e.expression);
      return r === null ? null : `(${r})`;
    }
    if (isStaticString(e)) {
      const val = staticStringValue(e);
      return worthy(val) ? call(val, []) : null;
    }
    if (isTemplateExpression(e)) {
      let text = e.quasis[0].value.cooked ?? e.quasis[0].value.raw;
      const params = [];
      const used = new Set();
      for (let i = 0; i < e.expressions.length; i++) {
        const ex = e.expressions[i];
        const exText = getText(ex, src);
        if (exText.includes("\n") || containsJsx(ex)) return null;
        const name = paramName(ex, used);
        params.push({ name, expr: exText });
        const quasi = e.quasis[i + 1];
        text += `{${name}}` + (quasi.value.cooked ?? quasi.value.raw);
      }
      return worthy(text.replace(/\{\w+\}/g, "")) && worthy(text.replace(/\{\w+\}/g, "x")) ? call(text, params) : null;
    }
    if (isConditionalExpression(e)) {
      const a = convertExpr(e.consequent);
      const b = convertExpr(e.alternate);
      if (a === null && b === null) return null;
      return `${getText(e.test, src)} ? ${a ?? getText(e.consequent, src)} : ${b ?? getText(e.alternate, src)}`;
    }
    if (isLogicalExpression(e)) {
      const r = convertExpr(e.right);
      return r === null ? null : `${getText(e.left, src)} ${e.operator} ${r}`;
    }
    return null;
  }
  const replace = (node, text) => edits.push({ start: node.start, end: node.end, text });

  // ---- sweep: strings the rules above do not reach --------------------------------------------
  const moduleLeft = [];
  const hasWorthyString = (n) => {
    let found = false;
    (function v(x) {
      if (found) return;
      if (isStaticString(x) && sweepText(staticStringValue(x))) found = true;
      else forEachChild(x, v);
    })(n);
    return found;
  };
  function sweepText(text) {
    if (!worthy(text)) return false;
    const clean = text.trim();
    if (skipText && skipText.test(clean)) return false;
    if (/\s/.test(clean))
      return (
        !/^[\w./:@#~=&?%$<>,|*+-]+(\s[\w./:@#~=&?%$<>,|*+-]+)*$/.test(clean) ||
        /[A-Za-zÀ-ÿ]{4,}\s+[A-Za-zÀ-ÿ]{3,}/.test(clean)
      );
    return /^[A-ZÀ-Ù][a-zà-ù]{3,}$/.test(clean);
  }
  function sweepOk(node, text, force) {
    if (!(force ? worthy(text) && !(skipText && skipText.test(text.trim())) : sweepText(text))) return false;
    for (let p = node.parent; p; p = p.parent) {
      if (isCallExpression(p) || isNewExpression(p)) {
        const callee = getText(p.callee, src);
        if (SKIP_CALLEES.test(callee)) return false;
        if (isPropertyAccess(p.callee) && SKIP_METHODS.has(p.callee.property.name)) return false;
      }
      if (isImportOrExportFrom(p) || isTypeNode(p)) return false;
      if (isJsxAttribute(p) && SKIP_ATTRS.has(getText(p.name, src))) return false;
      if (isTaggedTemplateExpression(p)) return false;
    }
    const par = node.parent;
    if (isEqualityBinaryExpression(par)) return false;
    if (isElementAccess(par) || isSwitchCaseTest(par, node) || isEnumMember(par)) return false;
    if (isPropertyAssignment(par) && (par.key === node || SKIP_PROPS.has(getText(par.key, src)))) return false;
    if (isTemplateExpressionChild(par, node)) return false;
    return true;
  }
  function trySweep(node) {
    let text;
    if (isStaticString(node)) text = staticStringValue(node);
    else if (isTemplateExpression(node)) {
      text =
        (node.quasis[0].value.cooked ?? node.quasis[0].value.raw) +
        node.quasis
          .slice(1)
          .map((q) => "x" + (q.value.cooked ?? q.value.raw))
          .join("");
    } else return false;
    const parProp =
      isPropertyAssignment(node.parent) && node.parent.value === node && TEXT_PROPS.has(getText(node.parent.key, src));
    if (!sweepOk(node, text, parProp)) return false;
    if (isTemplateExpression(node) && node.expressions.some((ex) => hasWorthyString(ex))) {
      moduleLeft.push(`${relative(SRC, file)}:${getLine(node)} template with nested text`);
      return false;
    }
    const r = convertExpr(node);
    if (r === null) return false;
    const mod = !insideFunction(node);
    if (!mod) {
      replace(node, isJsxAttribute(node.parent) ? `{${r}}` : r);
      return true;
    }
    const par = node.parent;
    if (isPropertyAssignment(par) && par.value === node && (isIdentifier(par.key) || isStringLiteral(par.key))) {
      edits.push({ start: par.start, end: par.end, text: `get ${getText(par.key, src)}() { return ${r}; }` });
      return true;
    }
    moduleLeft.push(`${relative(SRC, file)}:${getLine(node)} ${JSON.stringify(text.slice(0, 60))}`);
    return false;
  }

  function visit(node) {
    if (sweep && trySweep(node)) {
      return;
    }
    const fnScope = insideFunction(node);
    if ((isJsxElement(node) || isJsxFragment(node)) && fnScope) {
      const tag = isJsxElement(node) ? getText(node.openingElement.name, src) : "";
      const all = [...node.children];
      const hasLetters = (k) => isJsxText(k) && letters.test(getText(k, src));
      if (!SKIP_TAGS.has(tag) && all.some(hasLetters)) {
        // Elements at the edges (an icon before the label) stay where they are; only the middle is translated.
        const isEdge = (k) => (isJsxText(k) && getText(k, src).trim() === "") || isJsxSelfClosingElement(k);
        let a = 0;
        let b = all.length;
        while (a < b && isEdge(all[a])) a++;
        while (b > a && isEdge(all[b - 1])) b--;
        const mid = all.slice(a, b);
        // A "simple" element inside the text (<b>word</b>, <kbd>Esc</kbd>, <Icon/>) becomes a {slot}.
        const simpleEl = (k) =>
          isJsxSelfClosingElement(k) ||
          (isJsxElement(k) &&
            k.children.length <= 1 &&
            k.children.every((c) => isJsxText(c) && !/[{}]/.test(getText(c, src))) &&
            k.openingElement.attributes.every(
              (pr) =>
                isJsxAttribute(pr) &&
                (!pr.value ||
                  isStringLiteral(pr.value) ||
                  (isJsxExpression(pr.value) &&
                    getJsxExpression(pr.value) &&
                    !containsJsx(getJsxExpression(pr.value)))),
            ));
        const ok =
          mid.length > 0 &&
          mid.some(hasLetters) &&
          mid.every(
            (k) =>
              isJsxText(k) ||
              simpleEl(k) ||
              (isJsxExpression(k) && getJsxExpression(k) && !containsJsx(getJsxExpression(k))),
          );
        if (ok) {
          let text = "";
          const params = [];
          const slots = [];
          const used = new Set();
          for (const k of mid) {
            if (isJsxText(k)) text += jsxText(getText(k, src));
            else if (isJsxExpression(k)) {
              const ex = getJsxExpression(k);
              if (isStaticString(ex)) {
                text += staticStringValue(ex);
                continue;
              }
              if (
                isCallExpression(ex) &&
                ["t", "tr"].includes(getText(ex.callee, src)) &&
                ex.arguments.length === 1 &&
                isStringLiteral(ex.arguments[0]) &&
                catalog(area).entries.has(ex.arguments[0].value)
              ) {
                text += catalog(area).entries.get(ex.arguments[0].value);
                continue;
              }
              const exText = getText(ex, src);
              if (exText.includes("\n")) {
                text = null;
                break;
              }
              const name = paramName(ex, used);
              params.push({ name, expr: exText });
              text += `{${name}}`;
            } else {
              const name = paramName(
                isJsxElement(k)
                  ? getText(k.openingElement.name, src)
                      .toLowerCase()
                      .replace(/[^a-z0-9]/g, "") || "el"
                  : "el",
                used,
              );
              let slotSrc = getText(k, src);
              if (isJsxElement(k) && k.children.length === 1 && isJsxText(k.children[0])) {
                const inner = jsxText(getText(k.children[0], src));
                if (worthy(inner))
                  slotSrc = `${getText(k.openingElement, src)}{${call(inner, [])}}${getText(k.closingElement, src)}`;
              }
              slots.push({ name, src: slotSrc });
              text += `{${name}}`;
            }
          }
          const bare = text === null ? "" : text.replace(/\{\w+\}/g, "");
          if (text !== null && worthy(bare) && !/[{}]/.test(bare)) {
            const lead = /^ /.test(text) ? '{" "}' : "";
            const trail = / $/.test(text) ? '{" "}' : "";
            const core = text.trim();
            const mk = (c) => c;
            let expr = call(core, params);
            if (slots.length)
              expr = `${fn === "tr" ? "trNode" : "tNode"}("${keyFor(area, core)}", { ${slots.map((sl) => `${sl.name}: ${sl.src}`).join(", ")} }${params.length ? `, { ${params.map((p) => (p.name === p.expr ? p.name : `${p.name}: ${p.expr}`)).join(", ")} }` : ""})`;
            edits.push({ start: mid[0].start, end: mid[mid.length - 1].end, text: `${lead}{${mk(expr)}}${trail}` });
            usesNode ||= slots.length > 0;
            return;
          }
        }
      }
    }
    if (
      isJsxExpression(node) &&
      getJsxExpression(node) &&
      fnScope &&
      node.parent &&
      (isJsxElement(node.parent) || isJsxFragment(node.parent))
    ) {
      const ex = getJsxExpression(node);
      const r = convertExpr(ex);
      if (r !== null && !isStringLiteral(ex)) {
        replace(ex, r);
        return;
      }
      if (r !== null) {
        replace(ex, r);
        return;
      }
    }
    if (isJsxAttribute(node) && node.value && fnScope) {
      const name = getText(node.name, src);
      if (TEXT_ATTRS.has(name)) {
        const init = node.value;
        if (isStringLiteral(init)) {
          if (worthy(init.value) && !/&[#\w]+;/.test(getText(init, src))) replace(init, `{${call(init.value, [])}}`);
          return;
        }
        const ex = getJsxExpression(init);
        if (ex) {
          const r = convertExpr(ex);
          if (r !== null) {
            replace(ex, r);
            return;
          }
        }
      }
    }
    if (
      isCallExpression(node) &&
      fnScope &&
      isIdentifier(node.callee) &&
      node.callee.name === "toast" &&
      node.arguments[0]
    ) {
      const r = convertExpr(node.arguments[0]);
      if (r !== null) replace(node.arguments[0], r);
    }
    if (isNewExpression(node) && fnScope && getText(node.callee, src) === "Error" && node.arguments?.[0]) {
      const r = convertExpr(node.arguments[0]);
      if (r !== null) replace(node.arguments[0], r);
    }
    if (isPropertyAssignment(node) && TEXT_PROPS.has(getText(node.key, src))) {
      if (fnScope) {
        const r = convertExpr(node.value);
        if (r !== null) {
          replace(node.value, r);
          return;
        }
      } else if (isStringLiteral(node.value) && worthy(node.value.value)) skippedModule++;
    }
    forEachChild(node, visit);
  }
  visit(program);

  for (const m of moduleLeft) report.push(`MANUAL ${m}`);
  if (skippedModule)
    report.push(
      `${relative(SRC, file)}: ${skippedModule} module-level literal(s) left (convert to a function by hand)`,
    );
  if (!edits.length) continue;
  // drop edits nested in others
  edits.sort((a, b) => a.start - b.start || b.end - a.end);
  const clean = [];
  for (const e of edits) if (!clean.length || e.start >= clean[clean.length - 1].end) clean.push(e);
  let out = src;
  for (const e of [...clean].reverse()) out = out.slice(0, e.start) + e.text + out.slice(e.end);
  // import { t, tNode } from ".../shared/i18n" (merged into an existing import of the module when there is one)
  const importPath = relative(dirname(file), join(SRC, "shared/i18n")).split(sep).join("/");
  const wanted = [fn === "tr" ? "t as tr" : "t", ...(usesNode ? [fn === "tr" ? "tNode as trNode" : "tNode"] : [])];
  const existing = out.match(/import \{([^}]*)\} from "((?:\.\.?\/)+(?:[\w./-]*\/)?(?:shared\/)?i18n)";/);
  if (existing) {
    const have = existing[1]
      .split(",")
      .map((x) => x.trim())
      .filter(Boolean);
    const merged = [...have, ...wanted.filter((w) => !have.includes(w))];
    out = out.replace(existing[0], `import { ${merged.join(", ")} } from "${existing[2]}";`);
  } else {
    const imports = [...out.matchAll(/^import[^;]*;\s*$/gm)];
    const at = imports.length ? imports[imports.length - 1].index + imports[imports.length - 1][0].length : 0;
    const rel = importPath.startsWith(".") ? importPath : `./${importPath}`;
    out =
      out.slice(0, at) +
      `${at ? "\n" : ""}import { ${wanted.join(", ")} } from "${rel}";` +
      (at ? "" : "\n") +
      out.slice(at);
  }
  totalEdits += clean.length;
  if (!dry) writeFileSync(file, out);
}

// ---- write catalogs -------------------------------------------------------------------------------
const lines = [];
let n = 0;
const manifest = [];
for (const [area, c] of catalogs) {
  if (!c.added.length) continue;
  if (!dry) {
    mkdirSync(join(MSG, "it"), { recursive: true });
    const body = [...c.entries].map(([k, v]) => `  ${JSON.stringify(k)}: ${JSON.stringify(v)},`).join("\n");
    writeFileSync(
      join(MSG, "it", `${area}.ts`),
      `// Italian messages of "${area}" (source of truth). One entry per line.\nexport const ${area.replace(/[^A-Za-z0-9]/g, "_")}It = {\n${body}\n} as const;\n`,
    );
  }
  for (const k of c.added) {
    n++;
    manifest.push({ n, area, key: k });
    lines.push(`${n}|${c.entries.get(k)}`);
  }
}
if (!dry) writeFileSync(join(process.env.I18N_SCRATCH ?? tmpdir(), "i18n-manifest.json"), JSON.stringify(manifest));
console.log(lines.join("\n"));
console.error(`\n${totalEdits} edits in ${files.length} files, ${n} new messages${dry ? " (dry run)" : ""}`);
for (const r of report) console.error("  note:", r);
