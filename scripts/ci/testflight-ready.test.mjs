import assert from 'node:assert/strict';
import { generateKeyPairSync, verify } from 'node:crypto';
import test from 'node:test';

import {
  JWT_REFRESH_MARGIN_SECONDS,
  JWT_TTL_SECONDS,
  createApiClient,
  createTokenProvider,
  resolveBuildNumber,
} from './testflight-ready.mjs';

const { privateKey, publicKey } = generateKeyPairSync('ec', { namedCurve: 'P-256' });
const testKeyPem = privateKey.export({ type: 'pkcs8', format: 'pem' }).toString();
const testEnv = {
  APPSTORE_API_KEY_ID: 'KEY1234567',
  APPSTORE_API_ISSUER_ID: '11111111-2222-3333-4444-555555555555',
  APPSTORE_API_KEY_P8: testKeyPem,
};

function decodeJwt(token) {
  const parts = token.split('.');
  assert.equal(parts.length, 3);
  const [headerB64, payloadB64, sigB64] = parts;
  const valid = verify(
    'sha256',
    Buffer.from(`${headerB64}.${payloadB64}`),
    { key: publicKey, dsaEncoding: 'ieee-p1363' },
    Buffer.from(sigB64, 'base64url'),
  );
  assert.equal(valid, true, 'JWT ES256 signature must verify');
  return {
    header: JSON.parse(Buffer.from(headerB64, 'base64url').toString('utf8')),
    payload: JSON.parse(Buffer.from(payloadB64, 'base64url').toString('utf8')),
  };
}

test('caches signed ES256 JWT while outside the refresh window', () => {
  let nowSec = 1_700_000_000;
  const getToken = createTokenProvider({ env: testEnv, nowMs: () => nowSec * 1000 });

  const first = getToken();
  const { header, payload } = decodeJwt(first);
  assert.deepEqual(header, { alg: 'ES256', kid: testEnv.APPSTORE_API_KEY_ID, typ: 'JWT' });
  assert.deepEqual(payload, {
    iss: testEnv.APPSTORE_API_ISSUER_ID,
    iat: 1_700_000_000,
    exp: 1_700_000_000 + JWT_TTL_SECONDS,
    aud: 'appstoreconnect-v1',
  });

  // Advance to the exact boundary: 120 seconds remaining -> still cached.
  nowSec += JWT_TTL_SECONDS - JWT_REFRESH_MARGIN_SECONDS;
  assert.equal(getToken(), first);
});

test('proactively re-signs JWT when fewer than 120 seconds remain before exp', () => {
  let nowSec = 1_700_000_000;
  const getToken = createTokenProvider({ env: testEnv, nowMs: () => nowSec * 1000 });

  const first = getToken();
  nowSec += JWT_TTL_SECONDS - JWT_REFRESH_MARGIN_SECONDS + 1;
  const refreshed = getToken();

  assert.notEqual(refreshed, first);
  const { payload } = decodeJwt(refreshed);
  assert.equal(payload.iat, nowSec);
  assert.equal(payload.exp, nowSec + JWT_TTL_SECONDS);

  // Subsequent call within the new window reuses the refreshed token.
  nowSec += 60;
  assert.equal(getToken(), refreshed);
});

test('forceRefresh mints a new JWT immediately', () => {
  let nowSec = 1_700_000_000;
  const getToken = createTokenProvider({ env: testEnv, nowMs: () => nowSec * 1000 });

  const first = getToken();
  nowSec += 10;
  const forced = getToken(true);

  assert.notEqual(forced, first);
  const { payload } = decodeJwt(forced);
  assert.equal(payload.iat, nowSec);
  assert.equal(payload.exp, nowSec + JWT_TTL_SECONDS);
});

test('validates credentials at signing time without leaking secret values', () => {
  const getToken = createTokenProvider({
    env: {
      APPSTORE_API_KEY_ID: 'SECRET_KEY_ID_VALUE',
      APPSTORE_API_ISSUER_ID: '',
      APPSTORE_API_KEY_P8: '',
    },
    nowMs: () => 1_700_000_000_000,
  });

  assert.throws(
    () => getToken(),
    err => {
      assert.match(err.message, /APPSTORE_API_ISSUER_ID/);
      assert.match(err.message, /APPSTORE_API_KEY_P8/);
      assert.doesNotMatch(err.message, /SECRET_KEY_ID_VALUE/);
      return true;
    },
  );
});

test('api() retries once with a force-refreshed token on HTTP 401', async () => {
  let nowSec = 1_700_000_000;
  const getToken = createTokenProvider({ env: testEnv, nowMs: () => nowSec * 1000 });
  const authHeaders = [];
  const bodies = [];

  const fetchImpl = async (url, init) => {
    authHeaders.push(init.headers.Authorization);
    bodies.push(init.body);
    if (authHeaders.length === 1) {
      nowSec += 5;
      return new Response('{"errors":[{"title":"NOT_AUTHORIZED"}]}', { status: 401 });
    }
    return new Response(JSON.stringify({ data: [{ id: 'app-1' }] }), {
      status: 200,
      headers: { 'Content-Type': 'application/json' },
    });
  };

  const api = createApiClient({ getToken, fetchImpl });
  const res = await api('/apps?filter[bundleId]=dev.aiworkspace.local', 'POST', { hello: 'world' });

  assert.deepEqual(res, { data: [{ id: 'app-1' }] });
  assert.equal(authHeaders.length, 2);
  assert.notEqual(authHeaders[0], authHeaders[1]);
  assert.deepEqual(bodies, ['{"hello":"world"}', '{"hello":"world"}']);
});

test('api() stops after a single 401 retry and throws a redacted error', async () => {
  let nowSec = 1_700_000_000;
  const getToken = createTokenProvider({ env: testEnv, nowMs: () => nowSec * 1000 });
  let calls = 0;

  const fetchImpl = async () => {
    calls += 1;
    nowSec += 1;
    return new Response('sensitive-apple-response-body', { status: 401 });
  };

  const api = createApiClient({ getToken, fetchImpl });
  await assert.rejects(
    () => api('/builds?filter[app]=123'),
    err => {
      assert.equal(err.status, 401);
      assert.equal(err.message, 'GET /v1/builds: HTTP 401');
      assert.doesNotMatch(err.message, /sensitive-apple-response-body/);
      return true;
    },
  );
  assert.equal(calls, 2);
});

test('api() does not retry on non-401 errors and propagates redacted error', async () => {
  const getToken = createTokenProvider({ env: testEnv, nowMs: () => 1_700_000_000_000 });
  let calls = 0;

  const fetchImpl = async () => {
    calls += 1;
    return new Response('internal-secret-error-detail', { status: 500 });
  };

  const api = createApiClient({ getToken, fetchImpl });
  await assert.rejects(
    () => api('/builds/42', 'PATCH', { data: { id: '42' } }),
    err => {
      assert.equal(err.status, 500);
      assert.equal(err.message, 'PATCH /v1/builds/42: HTTP 500');
      assert.doesNotMatch(err.message, /internal-secret-error-detail/);
      return true;
    },
  );
  assert.equal(calls, 1);
});

test('api() returns empty object on empty 204 response', async () => {
  const getToken = createTokenProvider({ env: testEnv, nowMs: () => 1_700_000_000_000 });
  const api = createApiClient({
    getToken,
    fetchImpl: async () => new Response(null, { status: 204 }),
  });

  const res = await api('/betaGroups/g1/relationships/builds', 'POST', { data: [] });
  assert.deepEqual(res, {});
});

test('resolveBuildNumber reads bundle.iOS.bundleVersion for IOS', () => {
  const conf = {
    bundle: {
      android: { versionCode: 5017 },
      iOS: { bundleVersion: '5018' },
      macOS: { bundleVersion: '5019' },
    },
  };
  assert.equal(resolveBuildNumber('IOS', undefined, conf), '5018');
  assert.equal(resolveBuildNumber('IOS', '', conf), '5018');
});

test('resolveBuildNumber reads bundle.macOS.bundleVersion for MAC_OS with distinct config values', () => {
  const conf = {
    bundle: {
      android: { versionCode: 5017 },
      iOS: { bundleVersion: '5018' },
      macOS: { bundleVersion: '5019' },
    },
  };
  assert.equal(resolveBuildNumber('MAC_OS', undefined, conf), '5019');
  assert.equal(resolveBuildNumber('MAC_OS', '', conf), '5019');
});

test('resolveBuildNumber respects explicit CLI build override', () => {
  const conf = {
    bundle: {
      android: { versionCode: 5017 },
      iOS: { bundleVersion: '5018' },
      macOS: { bundleVersion: '5019' },
    },
  };
  assert.equal(resolveBuildNumber('IOS', '6001', conf), '6001');
  assert.equal(resolveBuildNumber('MAC_OS', '6002', conf), '6002');
});

test('resolveBuildNumber does not fall back to bundle.android.versionCode when Apple field is missing', () => {
  const conf = {
    bundle: {
      android: { versionCode: 5019 },
      iOS: {},
      macOS: {},
    },
  };
  assert.throws(() => resolveBuildNumber('IOS', undefined, conf), /bundle\.iOS\.bundleVersion/);
  assert.throws(() => resolveBuildNumber('MAC_OS', undefined, conf), /bundle\.macOS\.bundleVersion/);
});

test('resolveBuildNumber rejects invalid platforms, non-string config values, and invalid build strings', () => {
  const validConf = {
    bundle: {
      iOS: { bundleVersion: '5019' },
      macOS: { bundleVersion: '5019' },
    },
  };
  assert.throws(() => resolveBuildNumber('ANDROID', undefined, validConf), /Uso: testflight-ready\.mjs/);
  assert.throws(() => resolveBuildNumber(undefined, undefined, validConf), /Uso: testflight-ready\.mjs/);

  // Non-string config value (e.g., number instead of string)
  assert.throws(
    () => resolveBuildNumber('MAC_OS', undefined, { bundle: { macOS: { bundleVersion: 5019 } } }),
    /bundle\.macOS\.bundleVersion/,
  );

  // Invalid strings in config or CLI override (non-numeric, zero, leading zero, whitespace)
  for (const invalid of ['abc', '0', '-5', '05019', ' 5019', '5019 ']) {
    assert.throws(
      () => resolveBuildNumber('IOS', undefined, { bundle: { iOS: { bundleVersion: invalid } } }),
      /numerica/,
    );
    assert.throws(
      () => resolveBuildNumber('MAC_OS', invalid, validConf),
      /numerica/,
    );
  }
});
