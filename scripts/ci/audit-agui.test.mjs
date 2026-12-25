import assert from 'node:assert/strict';
import test from 'node:test';

import { evaluateAuditReport } from './audit-agui.mjs';

const VALID_DATE = new Date('2026-12-21T12:00:00Z');
const EXPIRED_DATE = new Date('2027-07-01T00:00:00Z');

function makeZodReport(nodes) {
  return {
    auditReportVersion: 2,
    vulnerabilities: {
      '@ag-ui/client': {
        name: '@ag-ui/client',
        severity: 'high',
        isDirect: true,
        via: ['zod'],
        effects: [],
        range: '<=1.0.4',
        nodes: ['node_modules/@ag-ui/client'],
        fixAvailable: false,
      },
      zod: {
        name: 'zod',
        severity: 'high',
        isDirect: false,
        via: [
          {
            source: 1243066,
            name: 'zod',
            dependency: 'zod',
            title: 'Zod can exhaust memory while validating oversized constrained collections',
            url: 'https://github.com/advisories/GHSA-mrhx-c7xc-m3w5',
            severity: 'high',
            range: '<4.6.6',
          },
        ],
        effects: ['@ag-ui/client'],
        range: '<4.6.6',
        nodes,
        fixAvailable: false,
      },
    },
    metadata: {
      vulnerabilities: { info: 0, low: 0, moderate: 0, high: 2, critical: 0, total: 2 },
    },
  };
}

test('passes when audit report has zero vulnerabilities', () => {
  const res = evaluateAuditReport({
    auditReport: {
      auditReportVersion: 2,
      vulnerabilities: {},
      metadata: { vulnerabilities: { info: 0, low: 0, moderate: 0, high: 0, critical: 0, total: 0 } },
    },
    packageJson: { dependencies: {} },
    packageLock: { packages: {} },
    now: VALID_DATE,
  });

  assert.equal(res.ok, true);
  assert.deepEqual(res.violations, []);
  assert.deepEqual(res.allowlisted, []);
});

test('allows GHSA-mrhx-c7xc-m3w5 for agui-client pinned @ag-ui/client-1.0.2', () => {
  const nodePath = 'node_modules/@ag-ui/client-1.0.2/node_modules/zod';
  const res = evaluateAuditReport({
    auditReport: makeZodReport([nodePath]),
    packageJson: {
      dependencies: {
        '@ag-ui/client': '1.0.4',
        '@ag-ui/client-1.0.2': 'npm:@ag-ui/client@1.0.2',
        '@ag-ui/core': '1.0.4',
      },
    },
    packageLock: {
      packages: {
        [nodePath]: { version: '3.25.76' },
      },
    },
    now: VALID_DATE,
  });

  assert.equal(res.ok, true);
  assert.equal(res.allowlisted.length, 1);
  assert.equal(res.allowlisted[0].ghsa, 'GHSA-mrhx-c7xc-m3w5');
  assert.equal(res.allowlisted[0].profile, 'agui-client-1.0.2');
});

test('allows GHSA-mrhx-c7xc-m3w5 for agui-copilotkit pinned 1.0.2 and 1.88.0', () => {
  const nodePath = 'node_modules/zod';
  const res = evaluateAuditReport({
    auditReport: makeZodReport([nodePath]),
    packageJson: {
      dependencies: {
        '@ag-ui/client': '1.0.2',
        '@copilotkit/runtime': '1.88.0',
      },
    },
    packageLock: {
      packages: {
        [nodePath]: { version: '3.25.76' },
      },
    },
    now: VALID_DATE,
  });

  assert.equal(res.ok, true);
  assert.equal(res.allowlisted.length, 1);
  assert.equal(res.allowlisted[0].profile, 'agui-copilotkit-1.88.0');
});

test('fails on any unallowlisted high or critical advisory alongside GHSA-mrhx-c7xc-m3w5', () => {
  const nodePath = 'node_modules/zod';
  const report = makeZodReport([nodePath]);
  report.vulnerabilities['cross-spawn'] = {
    name: 'cross-spawn',
    severity: 'critical',
    isDirect: false,
    via: [
      {
        source: 1250823,
        name: 'cross-spawn',
        dependency: 'cross-spawn',
        title: 'cross-spawn command injection',
        url: 'https://github.com/advisories/GHSA-ghv9-86vm-4v8m',
        severity: 'critical',
        range: '<7.1.0',
      },
    ],
    effects: [],
    range: '<7.1.0',
    nodes: ['node_modules/cross-spawn'],
    fixAvailable: true,
  };

  const res = evaluateAuditReport({
    auditReport: report,
    packageJson: {
      dependencies: {
        '@ag-ui/client': '1.0.2',
        '@copilotkit/runtime': '1.88.0',
      },
    },
    packageLock: {
      packages: {
        [nodePath]: { version: '3.25.76' },
      },
    },
    now: VALID_DATE,
  });

  assert.equal(res.ok, false);
  assert.equal(res.violations.length, 1);
  assert.match(res.violations[0], /GHSA-ghv9-86vm-4v8m/);
});

test('fails closed when compatibility pin is removed or upgraded', () => {
  const nodePath = 'node_modules/zod';
  const res = evaluateAuditReport({
    auditReport: makeZodReport([nodePath]),
    packageJson: {
      dependencies: {
        '@ag-ui/client': '1.0.6',
        '@copilotkit/runtime': '2.0.0',
      },
    },
    packageLock: {
      packages: {
        [nodePath]: { version: '3.25.76' },
      },
    },
    now: VALID_DATE,
  });

  assert.equal(res.ok, false);
  assert.match(res.violations[0], /not tied to an expected compatibility pin/);
});

test('fails closed when zod version does not match 3.25.76', () => {
  const nodePath = 'node_modules/zod';
  const res = evaluateAuditReport({
    auditReport: makeZodReport([nodePath]),
    packageJson: {
      dependencies: {
        '@ag-ui/client': '1.0.2',
        '@copilotkit/runtime': '1.88.0',
      },
    },
    packageLock: {
      packages: {
        [nodePath]: { version: '3.24.0' },
      },
    },
    now: VALID_DATE,
  });

  assert.equal(res.ok, false);
  assert.match(res.violations[0], /3\.24\.0/);
});

test('fails closed when allowlist review date has expired', () => {
  const nodePath = 'node_modules/zod';
  const res = evaluateAuditReport({
    auditReport: makeZodReport([nodePath]),
    packageJson: {
      dependencies: {
        '@ag-ui/client': '1.0.2',
        '@copilotkit/runtime': '1.88.0',
      },
    },
    packageLock: {
      packages: {
        [nodePath]: { version: '3.25.76' },
      },
    },
    now: EXPIRED_DATE,
  });

  assert.equal(res.ok, false);
  assert.match(res.violations[0], /expired/);
});

test('fails closed on malformed audit report or npm audit error payload', () => {
  const errRes = evaluateAuditReport({
    auditReport: { error: { code: 'ENOAUDIT', summary: 'registry unavailable' } },
    packageJson: { dependencies: {} },
    packageLock: { packages: {} },
    now: VALID_DATE,
  });
  assert.equal(errRes.ok, false);
  assert.match(errRes.violations[0], /ENOAUDIT/);

  const badVerRes = evaluateAuditReport({
    auditReport: { auditReportVersion: 3, vulnerabilities: {}, metadata: { vulnerabilities: {} } },
    packageJson: { dependencies: {} },
    packageLock: { packages: {} },
    now: VALID_DATE,
  });
  assert.equal(badVerRes.ok, false);
  assert.match(badVerRes.violations[0], /auditReportVersion/);

  const emptyViaRes = evaluateAuditReport({
    auditReport: {
      auditReportVersion: 2,
      vulnerabilities: {
        mystery: { name: 'mystery', severity: 'high', via: [], nodes: ['node_modules/mystery'] },
      },
      metadata: { vulnerabilities: { high: 1 } },
    },
    packageJson: { dependencies: {} },
    packageLock: { packages: {} },
    now: VALID_DATE,
  });
  assert.equal(emptyViaRes.ok, false);
  assert.match(emptyViaRes.violations[0], /missing or empty "via"/);
});
