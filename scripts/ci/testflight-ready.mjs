// Dopo il caricamento su TestFlight: aspetta l'elaborazione della build, risponde alla conformità
// all'esportazione (nessuna crittografia fuori esenzione) e la assegna ai gruppi di tester, così diventa
// «pronta per il test» senza passare da App Store Connect. Usa solo la chiave API dello store.
// Uso: node scripts/ci/testflight-ready.mjs <IOS|MAC_OS> [numero di build]
// Variabili: APPSTORE_API_KEY_ID, APPSTORE_API_ISSUER_ID, APPSTORE_API_KEY_P8; facoltative TF_GROUPS
// (nomi separati da virgola; vuoto = tutti i gruppi dell'app), TF_WAIT_MINUTES (default 40).
import { sign } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const bundle = 'dev.aiworkspace.local';
const base = 'https://api.appstoreconnect.apple.com/v1';
export const JWT_TTL_SECONDS = 1200;
export const JWT_REFRESH_MARGIN_SECONDS = 120;
const enc = v => Buffer.from(JSON.stringify(v)).toString('base64url');

function readCredentials(env = process.env) {
  const missing = ['APPSTORE_API_KEY_ID', 'APPSTORE_API_ISSUER_ID', 'APPSTORE_API_KEY_P8']
    .filter(name => !env[name]?.trim());
  if (missing.length) {
    throw new Error(`Credenziali App Store Connect mancanti: ${missing.join(', ')}`);
  }
  return {
    keyId: env.APPSTORE_API_KEY_ID,
    issuerId: env.APPSTORE_API_ISSUER_ID,
    privateKey: env.APPSTORE_API_KEY_P8,
  };
}

export function createTokenProvider({ env = process.env, nowMs = () => Date.now() } = {}) {
  let cachedToken = null;
  let cachedExp = 0;

  return function getToken(forceRefresh = false) {
    const now = Math.floor(nowMs() / 1000);
    if (!cachedToken || forceRefresh || cachedExp - now < JWT_REFRESH_MARGIN_SECONDS) {
      const { keyId, issuerId, privateKey } = readCredentials(env);
      const exp = now + JWT_TTL_SECONDS;
      const msg = `${enc({ alg: 'ES256', kid: keyId, typ: 'JWT' })}.${enc({ iss: issuerId, iat: now, exp, aud: 'appstoreconnect-v1' })}`;
      cachedToken = `${msg}.${sign('sha256', Buffer.from(msg), { key: privateKey, dsaEncoding: 'ieee-p1363' }).toString('base64url')}`;
      cachedExp = exp;
    }
    return cachedToken;
  };
}

const defaultGetToken = createTokenProvider();
export const getToken = (forceRefresh = false) => defaultGetToken(forceRefresh);

export function createApiClient({ getToken: resolveToken = getToken, fetchImpl = fetch, baseUrl = base } = {}) {
  return async function api(path, method = 'GET', body) {
    const url = path.startsWith('http') ? path : baseUrl + path;
    const payload = body === undefined ? undefined : JSON.stringify(body);
    for (let attempt = 0; attempt < 2; attempt += 1) {
      const token = resolveToken(attempt > 0);
      const r = await fetchImpl(url, {
        method,
        headers: { Authorization: `Bearer ${token}`, 'Content-Type': 'application/json' },
        ...(payload === undefined ? {} : { body: payload }),
        signal: AbortSignal.timeout(30_000),
      });
      if (r.status === 401 && attempt === 0) {
        await r.body?.cancel?.().catch(() => {});
        continue;
      }
      const text = await r.text();
      // Niente credenziali né risposte intere nei log: solo metodo, percorso e stato.
      if (!r.ok) {
        const e = new Error(`${method} ${new URL(r.url || url).pathname}: HTTP ${r.status}`);
        e.status = r.status;
        throw e;
      }
      return text ? JSON.parse(text) : {};
    }
  };
}

export const api = createApiClient();
const sleep = ms => new Promise(res => setTimeout(res, ms));

const PLATFORM_CONFIG_KEY = {
  IOS: 'iOS',
  MAC_OS: 'macOS',
};
const POSITIVE_INT_STR_RE = /^[1-9]\d*$/;

export function resolveBuildNumber(platform, requested, conf) {
  const platformKey = PLATFORM_CONFIG_KEY[platform];
  if (!platformKey) {
    throw new Error('Uso: testflight-ready.mjs <IOS|MAC_OS> [build]');
  }
  const hasOverride = requested !== undefined && requested !== '';
  let build;
  if (hasOverride) {
    if (typeof requested !== 'string') {
      throw new Error('La build deve essere numerica');
    }
    build = requested;
  } else {
    const raw = conf?.bundle?.[platformKey]?.bundleVersion;
    if (typeof raw !== 'string') {
      throw new Error(`Valore bundle.${platformKey}.bundleVersion mancante o non valido in tauri.conf.json`);
    }
    build = raw;
  }
  if (!POSITIVE_INT_STR_RE.test(build)) {
    throw new Error('La build deve essere numerica');
  }
  return build;
}

export async function main(argv = process.argv.slice(2)) {
  const [platform, requested] = argv;
  if (!['IOS', 'MAC_OS'].includes(platform)) throw new Error('Uso: testflight-ready.mjs <IOS|MAC_OS> [build]');
  const conf = JSON.parse(readFileSync(new URL('../../apps/desktop/src-tauri/tauri.conf.json', import.meta.url), 'utf8'));
  const build = resolveBuildNumber(platform, requested, conf);

  const apps = await api(`/apps?${new URLSearchParams({ 'filter[bundleId]': bundle })}`);
  const app = apps.data[0];
  if (!app) throw new Error(`App ${bundle} non trovata in App Store Connect`);

  // 1. Aspetta che la build sia elaborata (VALID).
  const deadline = Date.now() + Number(process.env.TF_WAIT_MINUTES || 40) * 60_000;
  let item;
  for (;;) {
    const q = new URLSearchParams({ 'filter[app]': app.id, 'filter[version]': build, 'filter[preReleaseVersion.platform]': platform, include: 'preReleaseVersion', sort: '-uploadedDate', limit: '5' });
    const builds = await api(`/builds?${q}`);
    item = builds.data.find(b => !b.attributes.expired);
    const state = item?.attributes.processingState ?? 'non ancora visibile';
    console.log(`${platform} build ${build}: ${state}`);
    if (state === 'VALID') break;
    if (state === 'FAILED' || state === 'INVALID') throw new Error(`Elaborazione ${state}`);
    if (Date.now() > deadline) throw new Error('La build non è stata elaborata in tempo');
    await sleep(60_000);
  }

  // 2. Conformità all'esportazione: l'Info.plist dichiara già ITSAppUsesNonExemptEncryption = false, ma se la
  //    build risulta ancora senza risposta la imposta qui (altrimenti resta «Informazioni mancanti»).
  if (item.attributes.usesNonExemptEncryption == null) {
    await api(`/builds/${item.id}`, 'PATCH', { data: { type: 'builds', id: item.id, attributes: { usesNonExemptEncryption: false } } });
    console.log('Conformità all\'esportazione: nessuna crittografia fuori esenzione');
  }

  // 3. Assegna la build ai gruppi di tester (tutti, o quelli indicati da TF_GROUPS).
  const wanted = (process.env.TF_GROUPS || '').split(',').map(s => s.trim()).filter(Boolean);
  const groups = (await api(`/apps/${app.id}/betaGroups?limit=200`)).data.filter(g => !wanted.length || wanted.includes(g.attributes.name));
  if (!groups.length) console.log('::warning::nessun gruppo di tester: la build resta solo per i tester interni con accesso a tutte le build');
  let external = false;
  for (const g of groups) {
    try {
      await api(`/betaGroups/${g.id}/relationships/builds`, 'POST', { data: [{ type: 'builds', id: item.id }] });
      console.log(`Assegnata al gruppo «${g.attributes.name}» (${g.attributes.isInternalGroup ? 'interno' : 'esterno'})`);
      if (!g.attributes.isInternalGroup) external = true;
    } catch (e) {
      console.log(`::warning::gruppo «${g.attributes.name}»: ${e.message}`);
    }
  }

  // 4. Gruppi esterni: invia la build alla revisione beta di Apple (serve una volta sola per versione; se
  //    mancano le informazioni di revisione beta in App Store Connect, l'avviso lo dice e la build resta assegnata).
  if (external) {
    try {
      await api('/betaAppReviewSubmissions', 'POST', { data: { type: 'betaAppReviewSubmissions', relationships: { build: { data: { type: 'builds', id: item.id } } } } });
      console.log('Inviata alla revisione beta di Apple');
    } catch (e) {
      console.log(`::warning::revisione beta non inviata (${e.message}): controlla le informazioni di revisione beta in TestFlight`);
    }
  }
  console.log(`Fatto: ${platform} build ${build} pronta per il test.`);
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  await main();
}
