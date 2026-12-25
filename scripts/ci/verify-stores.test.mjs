import assert from 'node:assert/strict';
import test from 'node:test';

import { resolveStoreBuilds } from './verify-stores.mjs';

const distinctConf = {
  bundle: {
    android: { versionCode: 5017 },
    iOS: { bundleVersion: '5018' },
    macOS: { bundleVersion: '5019' },
  },
};

test('resolveStoreBuilds defaults google to bundle.android.versionCode', () => {
  assert.deepEqual(resolveStoreBuilds('google', undefined, distinctConf), { ANDROID: '5017' });
  assert.deepEqual(resolveStoreBuilds('google', '', distinctConf), { ANDROID: '5017' });
});

test('resolveStoreBuilds defaults apple to platform-specific iOS and macOS bundleVersion', () => {
  assert.deepEqual(resolveStoreBuilds('apple', undefined, distinctConf), {
    IOS: '5018',
    MAC_OS: '5019',
  });
  assert.deepEqual(resolveStoreBuilds('apple', '', distinctConf), {
    IOS: '5018',
    MAC_OS: '5019',
  });
});

test('resolveStoreBuilds applies explicit requestedBuild override for both providers', () => {
  assert.deepEqual(resolveStoreBuilds('google', '6001', distinctConf), { ANDROID: '6001' });
  assert.deepEqual(resolveStoreBuilds('apple', '6002', distinctConf), {
    IOS: '6002',
    MAC_OS: '6002',
  });
});

test('resolveStoreBuilds rejects missing, non-numeric, leading-zero, whitespace, or invalid provider inputs', () => {
  assert.throws(() => resolveStoreBuilds('windows', undefined, distinctConf), /Provider must be apple or google/);

  assert.throws(
    () => resolveStoreBuilds('google', undefined, { bundle: { android: {} } }),
    /bundle\.android\.versionCode/,
  );
  assert.throws(
    () => resolveStoreBuilds('google', undefined, { bundle: { android: { versionCode: '5017' } } }),
    /bundle\.android\.versionCode/,
  );
  assert.throws(
    () => resolveStoreBuilds('google', undefined, { bundle: { android: { versionCode: 0 } } }),
    /bundle\.android\.versionCode/,
  );

  assert.throws(
    () => resolveStoreBuilds('apple', undefined, { bundle: { android: { versionCode: 5019 }, iOS: { bundleVersion: '5019' }, macOS: {} } }),
    /bundle\.macOS\.bundleVersion/,
  );
  assert.throws(
    () => resolveStoreBuilds('apple', undefined, { bundle: { android: { versionCode: 5019 }, iOS: {}, macOS: { bundleVersion: '5019' } } }),
    /bundle\.iOS\.bundleVersion/,
  );

  for (const invalid of ['abc', '0', '05019', ' 5019', '5019 ']) {
    assert.throws(() => resolveStoreBuilds('apple', invalid, distinctConf), /positive numeric string/);
    assert.throws(() => resolveStoreBuilds('google', invalid, distinctConf), /positive numeric string/);
  }
});
