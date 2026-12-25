#!/usr/bin/env node
// Bundle size budget: fails when a build is bigger than the budget in scripts/bundle-budget.json.
// The budgets are the sizes of a reference build plus about 15 %: they catch a dependency or an
// asset that slips in by accident, not the slow growth of the app. When the app really needs more,
// raise the number in the same commit and say why.
//
//   npm run build && npm run build:mockup && npm run check:bundle
//   node scripts/check-bundle-size.mjs --report     only print the sizes (no budget check)
//
// Sizes are bytes on disk; "gzip" is the gzip (level 9) size of every .js and .css file, summed, which
// is what a browser would download from `aiw serve` (the mockup is one HTML file, measured raw).
import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { gzipSync } from "node:zlib";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const budgets = JSON.parse(readFileSync(path.join(root, "scripts", "bundle-budget.json"), "utf8"));
const reportOnly = process.argv.includes("--report");

const walk = (dir) =>
  readdirSync(dir, { withFileTypes: true }).flatMap((e) =>
    e.isDirectory() ? walk(path.join(dir, e.name)) : [path.join(dir, e.name)],
  );
const kb = (n) => `${(n / 1024).toFixed(1)} KiB`;

/** Measures one build folder; `undefined` when it has not been built. */
function measure(dir) {
  const abs = path.join(root, dir);
  if (!existsSync(abs)) return undefined;
  const files = walk(abs);
  const relFiles = files.map((f) => path.relative(abs, f));
  const total = files.reduce((n, f) => n + statSync(f).size, 0);
  const code = files.filter((f) => /\.(js|css|html)$/.test(f));
  const gzipByRel = new Map(code.map((f) => [path.relative(abs, f), gzipSync(readFileSync(f), { level: 9 }).length]));
  const gzip = [...gzipByRel.values()].reduce((n, size) => n + size, 0);
  const biggest = files
    .map((f) => ({ f: path.relative(abs, f), size: statSync(f).size }))
    .sort((a, b) => b.size - a.size)[0];

  const localeCoreChunks = [...gzipByRel.entries()]
    .filter(([rel]) => /^core-(it|en)-.+\.js$/.test(path.basename(rel)))
    .map(([f, gz]) => ({ f, gzip: gz }))
    .sort((a, b) => b.gzip - a.gzip);
  const entryJsGzip = [...gzipByRel.entries()]
    .filter(([rel]) => /^index-.+\.js$/.test(path.basename(rel)))
    .reduce((n, [, gz]) => n + gz, 0);
  const entryCssGzip = [...gzipByRel.entries()]
    .filter(([rel]) => /^index-.+\.css$/.test(path.basename(rel)))
    .reduce((n, [, gz]) => n + gz, 0);
  const maxLocaleCoreGzip = localeCoreChunks[0]?.gzip ?? 0;
  const bootGzip = entryJsGzip + entryCssGzip + maxLocaleCoreGzip;
  const entryCssContent = relFiles
    .filter((rel) => /^index-.+\.css$/.test(path.basename(rel)))
    .map((rel) => readFileSync(path.join(abs, rel), "utf8"))
    .join("\n");

  return {
    total,
    gzip,
    files: files.length,
    relFiles,
    biggest,
    localeCoreChunks,
    maxLocaleCoreGzip,
    entryJsGzip,
    entryCssGzip,
    bootGzip,
    entryCssContent,
  };
}

const LAZY_OVERLAY_CSS_SELECTORS = [".apv-banner", ".ask-banner", ".view-bar", ".ib-card"];
const hasCssSelectorRule = (css, selector) => {
  const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  return new RegExp(`${escaped}(?=[\\s,{:.\\[#])`).test(css);
};

const problems = [];
let measured = 0;
for (const [dir, budget] of Object.entries(budgets.builds)) {
  const m = measure(dir);
  if (!m) {
    problems.push(`${dir}: not built (run the build first)`);
    continue;
  }
  measured++;
  const bootNote =
    budget.bootGzip !== undefined
      ? `, boot ${kb(m.bootGzip)} gzip (budget ${kb(budget.bootGzip)}; entry JS ${kb(m.entryJsGzip)}, entry CSS ${kb(m.entryCssGzip)}), locale core ${kb(m.maxLocaleCoreGzip)} gzip (budget ${kb(budget.localeCoreGzip)})`
      : "";
  console.log(
    `${dir}: ${m.files} files, ${kb(m.total)} on disk (budget ${kb(budget.total)}), ${kb(m.gzip)} gzip (budget ${kb(budget.gzip)})${bootNote}; biggest ${m.biggest.f} ${kb(m.biggest.size)}`,
  );
  if (reportOnly) continue;
  if (m.total > budget.total)
    problems.push(`${dir}: ${m.total} bytes on disk, over the budget of ${budget.total} (+${m.total - budget.total})`);
  if (m.gzip > budget.gzip)
    problems.push(`${dir}: ${m.gzip} bytes gzip, over the budget of ${budget.gzip} (+${m.gzip - budget.gzip})`);
  if (budget.localeCoreGzip !== undefined) {
    if (m.localeCoreChunks.length < 2) {
      problems.push(`${dir}: expected both core-it and core-en locale chunks, found ${m.localeCoreChunks.length}`);
    }
    for (const chunk of m.localeCoreChunks) {
      if (chunk.gzip > budget.localeCoreGzip) {
        problems.push(
          `${dir}: ${chunk.f} is ${chunk.gzip} bytes gzip, over the localeCoreGzip budget of ${budget.localeCoreGzip} (+${chunk.gzip - budget.localeCoreGzip})`,
        );
      }
    }
  }
  if (budget.entryJsGzip !== undefined && m.entryJsGzip > budget.entryJsGzip) {
    problems.push(
      `${dir}: entry JS gzip is ${m.entryJsGzip} bytes, over the budget of ${budget.entryJsGzip} (+${m.entryJsGzip - budget.entryJsGzip})`,
    );
  }
  if (budget.entryCssGzip !== undefined && m.entryCssGzip > budget.entryCssGzip) {
    problems.push(
      `${dir}: entry CSS gzip is ${m.entryCssGzip} bytes, over the budget of ${budget.entryCssGzip} (+${m.entryCssGzip - budget.entryCssGzip})`,
    );
  }
  if (budget.bootGzip !== undefined && m.bootGzip > budget.bootGzip) {
    problems.push(
      `${dir}: boot-critical gzip is ${m.bootGzip} bytes, over the budget of ${budget.bootGzip} (+${m.bootGzip - budget.bootGzip})`,
    );
  }
  if (dir === "dist") {
    const leaked = m.relFiles.filter((f) => /^(mock|scenario)([-_.].*)?\.js$/i.test(path.basename(f)));
    if (leaked.length > 0) {
      problems.push(`${dir}: unexpected mock/scenario chunk(s) emitted in production build: ${leaked.join(", ")}`);
    }
    const katexChunks = m.relFiles.filter((f) => /^katex-.+\.js$/i.test(path.basename(f)));
    if (katexChunks.length > 1) {
      problems.push(`${dir}: duplicate KaTeX chunks emitted in production build: ${katexChunks.join(", ")}`);
    }
    const leakedSelectors = LAZY_OVERLAY_CSS_SELECTORS.filter((sel) => hasCssSelectorRule(m.entryCssContent, sel));
    if (leakedSelectors.length > 0) {
      problems.push(
        `${dir}: lazy overlay CSS selector(s) leaked into entry index-*.css: ${leakedSelectors.join(", ")}`,
      );
    }
  }
}
if (problems.length > 0) {
  console.error(`\nBundle budget:\n${problems.map((p) => `  - ${p}`).join("\n")}`);
  process.exit(1);
}
console.log(measured > 0 ? "\nBundle within budget." : "\nNothing measured.");
