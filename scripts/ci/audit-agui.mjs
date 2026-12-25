// Strict, fail-closed npm audit wrapper for AG-UI interoperability test packages.
// Parses `npm audit --json --audit-level=high` and fails on any unallowlisted high or critical
// advisory, malformed output, or unexpected audit error.
//
// Usage:
//   node scripts/ci/audit-agui.mjs [target-dir]
//   (defaults to process.cwd() when target-dir is omitted)

import { spawnSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const GHSA_URL_RE = /^https:\/\/github\.com\/advisories\/(GHSA-[a-z0-9-]+)$/i;
const GATED_SEVERITIES = new Set(['high', 'critical']);

export const ALLOWED_ADVISORIES = Object.freeze([
  Object.freeze({
    ghsa: 'GHSA-mrhx-c7xc-m3w5',
    packageName: 'zod',
    allowedVersion: '3.25.76',
    severity: 'high',
    reviewBy: '2027-06-30',
    reason:
      'Transitive zod@3.25.76 required by intentional protocol compatibility pins (@ag-ui/client@1.0.2 and @copilotkit/runtime@1.88.0).',
    pinProfiles: Object.freeze([
      Object.freeze({
        name: 'agui-client-1.0.2',
        requiredDependencies: Object.freeze({
          '@ag-ui/client-1.0.2': 'npm:@ag-ui/client@1.0.2',
        }),
        allowedNodes: Object.freeze(['node_modules/@ag-ui/client-1.0.2/node_modules/zod']),
      }),
      Object.freeze({
        name: 'agui-copilotkit-1.88.0',
        requiredDependencies: Object.freeze({
          '@ag-ui/client': '1.0.2',
          '@copilotkit/runtime': '1.88.0',
        }),
        allowedNodes: Object.freeze(['node_modules/zod']),
      }),
    ]),
  }),
]);

function isPlainObject(value) {
  return value !== null && typeof value === 'object' && !Array.isArray(value);
}

export function extractGhsaId(url) {
  if (typeof url !== 'string') return null;
  const match = GHSA_URL_RE.exec(url.trim());
  return match ? match[1] : null;
}

function collectRootGatedAdvisories(vulnerabilities, startName) {
  const visited = new Set();
  const rootAdvisories = [];
  const unresolved = [];

  function visit(pkgName) {
    if (visited.has(pkgName)) return;
    visited.add(pkgName);

    const entry = vulnerabilities[pkgName];
    if (!isPlainObject(entry)) {
      unresolved.push(`Missing vulnerability entry for referenced package "${pkgName}"`);
      return;
    }

    if (!Array.isArray(entry.via) || entry.via.length === 0) {
      if (GATED_SEVERITIES.has(entry.severity)) {
        unresolved.push(`Vulnerability "${pkgName}" (${entry.severity}) has missing or empty "via" details`);
      }
      return;
    }

    for (const viaItem of entry.via) {
      if (typeof viaItem === 'string') {
        visit(viaItem);
      } else if (isPlainObject(viaItem)) {
        if (GATED_SEVERITIES.has(viaItem.severity)) {
          rootAdvisories.push({
            packageName: pkgName,
            entry,
            advisory: viaItem,
          });
        }
      } else {
        unresolved.push(`Vulnerability "${pkgName}" has malformed "via" item`);
      }
    }
  }

  visit(startName);
  return { rootAdvisories, unresolved };
}

function matchesAllowlistRule({ rule, packageName, entry, advisory, packageJson, packageLock, now }) {
  const ghsa = extractGhsaId(advisory.url);
  if (!ghsa || ghsa.toLowerCase() !== rule.ghsa.toLowerCase()) {
    return { matched: false };
  }
  if (packageName !== rule.packageName || advisory.name !== rule.packageName) {
    return {
      matched: false,
      detail: `${ghsa} matched unexpected package "${packageName}" (expected "${rule.packageName}")`,
    };
  }
  if (advisory.severity !== rule.severity) {
    return {
      matched: false,
      detail: `${ghsa} has severity "${advisory.severity}" (allowlist permits only "${rule.severity}")`,
    };
  }

  const reviewDeadline = new Date(`${rule.reviewBy}T23:59:59.999Z`);
  if (Number.isNaN(reviewDeadline.getTime()) || now.getTime() > reviewDeadline.getTime()) {
    return {
      matched: false,
      detail: `Allowlist entry for ${ghsa} expired on ${rule.reviewBy}; re-evaluate compatibility pins`,
    };
  }

  const nodes = entry.nodes;
  if (!Array.isArray(nodes) || nodes.length === 0 || nodes.some((n) => typeof n !== 'string')) {
    return {
      matched: false,
      detail: `${ghsa} (${packageName}) has missing or malformed "nodes" in audit report`,
    };
  }

  const lockPackages = packageLock.packages;
  for (const nodePath of nodes) {
    const locked = lockPackages[nodePath];
    if (!isPlainObject(locked) || locked.version !== rule.allowedVersion) {
      return {
        matched: false,
        detail: `${ghsa} affects ${nodePath}@${locked?.version ?? 'unknown'} (allowlist permits only ${rule.allowedVersion})`,
      };
    }
  }

  const deps = isPlainObject(packageJson.dependencies) ? packageJson.dependencies : {};
  const matchedProfile = rule.pinProfiles.find((profile) => {
    const pinsMatch = Object.entries(profile.requiredDependencies).every(([depName, expectedSpec]) => deps[depName] === expectedSpec);
    if (!pinsMatch) return false;
    return nodes.every((nodePath) => profile.allowedNodes.includes(nodePath));
  });

  if (!matchedProfile) {
    return {
      matched: false,
      detail: `${ghsa} (${packageName}@${rule.allowedVersion}) is not tied to an expected compatibility pin in package.json`,
    };
  }

  return { matched: true, profile: matchedProfile.name };
}

export function evaluateAuditReport({ auditReport, packageJson, packageLock, now = new Date(), allowlist = ALLOWED_ADVISORIES }) {
  if (!isPlainObject(auditReport)) {
    return { ok: false, violations: ['npm audit returned a non-object JSON payload'], allowlisted: [], summary: null };
  }
  if (auditReport.error) {
    const errMsg = isPlainObject(auditReport.error)
      ? `${auditReport.error.code ?? 'AUDIT_ERROR'}: ${auditReport.error.summary ?? JSON.stringify(auditReport.error)}`
      : String(auditReport.error);
    return { ok: false, violations: [`npm audit failed: ${errMsg}`], allowlisted: [], summary: null };
  }
  if (auditReport.auditReportVersion !== 2) {
    return {
      ok: false,
      violations: [`Unsupported npm auditReportVersion: ${String(auditReport.auditReportVersion)} (expected 2)`],
      allowlisted: [],
      summary: null,
    };
  }
  if (!isPlainObject(auditReport.vulnerabilities)) {
    return { ok: false, violations: ['Malformed npm audit report: missing "vulnerabilities" object'], allowlisted: [], summary: null };
  }
  if (!isPlainObject(auditReport.metadata) || !isPlainObject(auditReport.metadata.vulnerabilities)) {
    return {
      ok: false,
      violations: ['Malformed npm audit report: missing "metadata.vulnerabilities" object'],
      allowlisted: [],
      summary: null,
    };
  }
  if (!isPlainObject(packageJson)) {
    return { ok: false, violations: ['Malformed package.json'], allowlisted: [], summary: null };
  }
  if (!isPlainObject(packageLock) || !isPlainObject(packageLock.packages)) {
    return { ok: false, violations: ['Malformed package-lock.json: missing "packages" map'], allowlisted: [], summary: null };
  }

  const vulnerabilities = auditReport.vulnerabilities;
  const violations = [];
  const allowlistedMap = new Map();
  const seenRoots = new Map();

  for (const [pkgName, entry] of Object.entries(vulnerabilities)) {
    if (!isPlainObject(entry)) {
      violations.push(`Malformed vulnerability entry for "${pkgName}"`);
      continue;
    }
    if (!GATED_SEVERITIES.has(entry.severity)) {
      continue;
    }

    const { rootAdvisories, unresolved } = collectRootGatedAdvisories(vulnerabilities, pkgName);
    for (const msg of unresolved) {
      violations.push(msg);
    }
    if (rootAdvisories.length === 0 && unresolved.length === 0) {
      violations.push(`Gated vulnerability "${pkgName}" (${entry.severity}) did not resolve to any high/critical advisory`);
      continue;
    }

    for (const root of rootAdvisories) {
      const key = `${root.packageName}::${root.advisory.source ?? root.advisory.url ?? root.advisory.title}::${root.advisory.severity}`;
      if (!seenRoots.has(key)) {
        seenRoots.set(key, root);
      }
    }
  }

  for (const root of seenRoots.values()) {
    let matchedRule = null;
    let rejectionDetail = null;

    for (const rule of allowlist) {
      const check = matchesAllowlistRule({
        rule,
        packageName: root.packageName,
        entry: root.entry,
        advisory: root.advisory,
        packageJson,
        packageLock,
        now,
      });
      if (check.matched) {
        matchedRule = { rule, profile: check.profile };
        break;
      }
      if (check.detail) {
        rejectionDetail = check.detail;
      }
    }

    if (matchedRule) {
      const { rule, profile } = matchedRule;
      allowlistedMap.set(`${rule.ghsa}::${rule.packageName}`, {
        ghsa: rule.ghsa,
        packageName: rule.packageName,
        version: rule.allowedVersion,
        severity: rule.severity,
        reviewBy: rule.reviewBy,
        profile,
        reason: rule.reason,
      });
    } else {
      const ghsa = extractGhsaId(root.advisory.url) ?? root.advisory.url ?? `source:${root.advisory.source ?? 'unknown'}`;
      const title = root.advisory.title ?? 'Untitled advisory';
      const detail = rejectionDetail ? ` (${rejectionDetail})` : '';
      violations.push(`[${root.advisory.severity}] ${root.packageName} — ${ghsa}: ${title}${detail}`);
    }
  }

  return {
    ok: violations.length === 0,
    violations,
    allowlisted: [...allowlistedMap.values()],
    summary: auditReport.metadata.vulnerabilities,
  };
}

export function runAudit(targetDir = process.cwd(), { now = new Date() } = {}) {
  const absDir = resolve(targetDir);
  const npmCmd = process.platform === 'win32' ? 'npm.cmd' : 'npm';

  let packageJson;
  let packageLock;
  try {
    packageJson = JSON.parse(readFileSync(join(absDir, 'package.json'), 'utf8'));
    packageLock = JSON.parse(readFileSync(join(absDir, 'package-lock.json'), 'utf8'));
  } catch (err) {
    console.error(`audit-agui: failed to read package.json/package-lock.json in ${absDir}: ${err.message}`);
    return 1;
  }

  const proc = spawnSync(npmCmd, ['audit', '--json', '--audit-level=high'], {
    cwd: absDir,
    encoding: 'utf8',
    maxBuffer: 50 * 1024 * 1024,
  });

  if (proc.error) {
    console.error(`audit-agui: failed to execute npm audit in ${absDir}: ${proc.error.message}`);
    return 1;
  }
  if (proc.signal) {
    console.error(`audit-agui: npm audit terminated by signal ${proc.signal}`);
    return 1;
  }

  const rawOutput = (proc.stdout || '').trim();
  if (!rawOutput) {
    console.error(`audit-agui: npm audit produced empty output (exit status ${proc.status})`);
    if (proc.stderr?.trim()) console.error(proc.stderr.trim());
    return 1;
  }

  let auditReport;
  try {
    auditReport = JSON.parse(rawOutput);
  } catch (err) {
    console.error(`audit-agui: failed to parse npm audit JSON output: ${err.message}`);
    return 1;
  }

  const result = evaluateAuditReport({ auditReport, packageJson, packageLock, now });
  if (!result.ok) {
    console.error(`audit-agui: FAIL (${absDir})`);
    for (const violation of result.violations) {
      console.error(`  - ${violation}`);
    }
    return 1;
  }

  if (proc.status !== 0 && result.allowlisted.length === 0) {
    console.error(`audit-agui: FAIL (${absDir}) — npm audit exited with status ${proc.status} without any allowlisted high/critical advisory`);
    return 1;
  }

  const counts = result.summary;
  console.log(
    `audit-agui: OK (${absDir}) — critical=${counts.critical ?? 0}, high=${counts.high ?? 0} (allowlisted=${result.allowlisted.length}), moderate=${counts.moderate ?? 0}, low=${counts.low ?? 0}`,
  );
  for (const item of result.allowlisted) {
    console.log(
      `  allowlisted: ${item.ghsa} (${item.packageName}@${item.version}, ${item.severity}, pin=${item.profile}, review-by=${item.reviewBy})`,
    );
  }
  return 0;
}

const isMain = process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url);
if (isMain) {
  const targetDir = process.argv[2] ?? process.cwd();
  process.exit(runAudit(targetDir));
}
