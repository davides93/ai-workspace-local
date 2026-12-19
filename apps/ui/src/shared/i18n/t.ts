import { createElement, Fragment, type ReactNode, useCallback } from "react";
import type { MessageKey } from "./it";
import { getLocale, intlTag, type Locale, useLocale } from "./locale";

export type { MessageKey } from "./it";
export type Params = Record<string, string | number>;
export type Catalog = Record<MessageKey, string>;
export type PartialCatalog = Partial<Catalog>;

/** Lazy-loaded feature i18n namespaces (excluded from the boot-critical core chunk). */
export type I18nNamespace =
  | "activity"
  | "agents"
  | "browser"
  | "capabilities"
  | "channels"
  | "chat"
  | "collab"
  | "containers"
  | "devices"
  | "documents"
  | "evals"
  | "home"
  | "inbox"
  | "integrations"
  | "learning"
  | "models"
  | "runtimes"
  | "security"
  | "settings"
  | "teach"
  | "teams"
  | "training"
  | "workflows";

type CatalogLoader = () => Promise<PartialCatalog>;
type NamespaceLoaderMap = Record<I18nNamespace, CatalogLoader>;

/** Inline translations for the three keys rendered by Boot/BootError before the locale catalog finishes loading. */
const BOOT_MESSAGES: Record<Locale, PartialCatalog> = {
  it: {
    "shell.avvio_del_workspace": "Avvio del workspace…",
    "shell.non_riesco_ad_avviare_il": "Non riesco ad avviare il workspace",
    "shell.riprova": "Riprova",
  },
  en: {
    "shell.avvio_del_workspace": "Starting the workspace…",
    "shell.non_riesco_ad_avviare_il": "I couldn't start the workspace",
    "shell.riprova": "Try again",
  },
};

const defaultCoreLoaders: Record<Locale, CatalogLoader> = {
  it: () => import("./core-it").then((m) => m.coreIt),
  en: () => import("./core-en").then((m) => m.coreEn),
};

const defaultNamespaceLoaders: Record<Locale, NamespaceLoaderMap> = {
  it: {
    activity: () => import("./messages/it/activity").then((m) => m.activityIt),
    agents: () => import("./messages/it/agents").then((m) => m.agentsIt),
    browser: () => import("./messages/it/browser").then((m) => m.browserIt),
    capabilities: () => import("./messages/it/capabilities").then((m) => m.capabilitiesIt),
    channels: () => import("./messages/it/channels").then((m) => m.channelsIt),
    chat: () => import("./messages/it/chat").then((m) => m.chatIt),
    collab: () => import("./messages/it/collab").then((m) => m.collabIt),
    containers: () => import("./messages/it/containers").then((m) => m.containersIt),
    devices: () => import("./messages/it/devices").then((m) => m.devicesIt),
    documents: () => import("./messages/it/documents").then((m) => m.documentsIt),
    evals: () => import("./messages/it/evals").then((m) => m.evalsIt),
    home: () => import("./messages/it/home").then((m) => m.homeIt),
    inbox: () => import("./messages/it/inbox").then((m) => m.inboxIt),
    integrations: () => import("./messages/it/integrations").then((m) => m.integrationsIt),
    learning: () => import("./messages/it/learning").then((m) => m.learningIt),
    models: () => import("./messages/it/models").then((m) => m.modelsIt),
    runtimes: () => import("./messages/it/runtimes").then((m) => m.runtimesIt),
    security: () => import("./messages/it/security").then((m) => m.securityIt),
    settings: () => import("./messages/it/settings").then((m) => m.settingsIt),
    teach: () => import("./messages/it/teach").then((m) => m.teachIt),
    teams: () => import("./messages/it/teams").then((m) => m.teamsIt),
    training: () => import("./messages/it/training").then((m) => m.trainingIt),
    workflows: () => import("./messages/it/workflows").then((m) => m.workflowsIt),
  },
  en: {
    activity: () => import("./messages/en/activity").then((m) => m.activityEn),
    agents: () => import("./messages/en/agents").then((m) => m.agentsEn),
    browser: () => import("./messages/en/browser").then((m) => m.browserEn),
    capabilities: () => import("./messages/en/capabilities").then((m) => m.capabilitiesEn),
    channels: () => import("./messages/en/channels").then((m) => m.channelsEn),
    chat: () => import("./messages/en/chat").then((m) => m.chatEn),
    collab: () => import("./messages/en/collab").then((m) => m.collabEn),
    containers: () => import("./messages/en/containers").then((m) => m.containersEn),
    devices: () => import("./messages/en/devices").then((m) => m.devicesEn),
    documents: () => import("./messages/en/documents").then((m) => m.documentsEn),
    evals: () => import("./messages/en/evals").then((m) => m.evalsEn),
    home: () => import("./messages/en/home").then((m) => m.homeEn),
    inbox: () => import("./messages/en/inbox").then((m) => m.inboxEn),
    integrations: () => import("./messages/en/integrations").then((m) => m.integrationsEn),
    learning: () => import("./messages/en/learning").then((m) => m.learningEn),
    models: () => import("./messages/en/models").then((m) => m.modelsEn),
    runtimes: () => import("./messages/en/runtimes").then((m) => m.runtimesEn),
    security: () => import("./messages/en/security").then((m) => m.securityEn),
    settings: () => import("./messages/en/settings").then((m) => m.settingsEn),
    teach: () => import("./messages/en/teach").then((m) => m.teachEn),
    teams: () => import("./messages/en/teams").then((m) => m.teamsEn),
    training: () => import("./messages/en/training").then((m) => m.trainingEn),
    workflows: () => import("./messages/en/workflows").then((m) => m.workflowsEn),
  },
};

let coreLoaders: Record<Locale, CatalogLoader> = defaultCoreLoaders;
let namespaceLoaders: Record<Locale, NamespaceLoaderMap> = defaultNamespaceLoaders;
const catalogs: Partial<Record<Locale, PartialCatalog>> = {};
const coreLoaded = new Set<Locale>();
const fullCatalogRegistered = new Set<Locale>();
const loadedNamespaces: Record<Locale, Set<I18nNamespace>> = { it: new Set(), en: new Set() };
const activeNamespaces = new Set<I18nNamespace>();
const pendingCore = new Map<Locale, Promise<void>>();
const pendingNamespaces = new Map<string, Promise<void>>();

/** Whether the core catalog for `locale` is already loaded in memory. */
export function isLocaleLoaded(locale: Locale): boolean {
  return coreLoaded.has(locale);
}

/** Whether every requested namespace is already loaded in memory for `locale`. */
export function areNamespacesLoaded(locale: Locale, namespaces: readonly I18nNamespace[]): boolean {
  if (fullCatalogRegistered.has(locale)) return true;
  const loaded = loadedNamespaces[locale];
  for (const ns of namespaces) {
    if (!loaded.has(ns)) return false;
  }
  return true;
}

/** Returns all non-core namespaces requested in the current session. */
export function getActiveNamespaces(): I18nNamespace[] {
  return [...activeNamespaces];
}

/** Registers a preloaded full catalog in memory (used by synchronous test setups). */
export function registerCatalog(locale: Locale, catalog: Catalog): void {
  catalogs[locale] = { ...catalog };
  coreLoaded.add(locale);
  fullCatalogRegistered.add(locale);
}

/** Dynamically imports and caches the boot core catalog for `locale`, deduplicating concurrent loads. */
export function ensureLocale(locale: Locale): Promise<void> {
  if (coreLoaded.has(locale)) return Promise.resolve();
  const existing = pendingCore.get(locale);
  if (existing) return existing;
  const promise = coreLoaders[locale]()
    .then((messages) => {
      if (!catalogs[locale]) catalogs[locale] = {};
      Object.assign(catalogs[locale], messages);
      coreLoaded.add(locale);
    })
    .finally(() => {
      pendingCore.delete(locale);
    });
  pendingCore.set(locale, promise);
  return promise;
}

/** Dynamically imports and merges one or more feature namespaces for `locale`, deduplicating concurrent loads. */
export function ensureNamespaces(locale: Locale, namespaces: readonly I18nNamespace[]): Promise<void> {
  for (const ns of namespaces) activeNamespaces.add(ns);
  if (namespaces.length === 0 || fullCatalogRegistered.has(locale)) return Promise.resolve();

  const promises: Promise<void>[] = [];
  const loaded = loadedNamespaces[locale];
  for (const ns of namespaces) {
    if (loaded.has(ns)) continue;
    const key = `${locale}:${ns}`;
    let p = pendingNamespaces.get(key);
    if (!p) {
      p = namespaceLoaders[locale]
        [ns]()
        .then((messages) => {
          if (!catalogs[locale]) catalogs[locale] = {};
          Object.assign(catalogs[locale], messages);
          loaded.add(ns);
        })
        .finally(() => {
          pendingNamespaces.delete(key);
        });
      pendingNamespaces.set(key, p);
    }
    promises.push(p);
  }
  return promises.length === 0 ? Promise.resolve() : Promise.all(promises).then(() => undefined);
}

/** Test-only helper to clear cached catalogs and optionally override dynamic core or namespace loaders. */
export function __resetCatalogsForTest(
  loaders?: Partial<Record<Locale, CatalogLoader>>,
  nsLoaders?: Partial<Record<Locale, Partial<NamespaceLoaderMap>>>,
): void {
  delete catalogs.it;
  delete catalogs.en;
  coreLoaded.clear();
  fullCatalogRegistered.clear();
  loadedNamespaces.it.clear();
  loadedNamespaces.en.clear();
  activeNamespaces.clear();
  pendingCore.clear();
  pendingNamespaces.clear();
  coreLoaders = loaders ? { ...defaultCoreLoaders, ...loaders } : defaultCoreLoaders;
  namespaceLoaders = nsLoaders
    ? {
        it: { ...defaultNamespaceLoaders.it, ...nsLoaders.it },
        en: { ...defaultNamespaceLoaders.en, ...nsLoaders.en },
      }
    : defaultNamespaceLoaders;
}

function resolveRawMessage(key: MessageKey, locale: Locale): string {
  return catalogs[locale]?.[key] ?? BOOT_MESSAGES[locale][key] ?? catalogs.it?.[key] ?? key;
}

/**
 * Message syntax (a small subset of ICU MessageFormat):
 *  - `{name}`: a parameter;
 *  - `{n, plural, one {# file} other {# file}}`: plural by `Intl.PluralRules` of the active
 *    language (`zero`, `one`, `two`, `few`, `many`, `other` and exact `=0` / `=1` branches);
 *    `#` is the number, formatted for the locale.
 */
function skipGroup(s: string, open: number): number {
  let depth = 0;
  for (let i = open; i < s.length; i++) {
    if (s[i] === "{") depth++;
    else if (s[i] === "}" && --depth === 0) return i;
  }
  return s.length - 1;
}

function parsePlural(body: string): Map<string, string> {
  const branches = new Map<string, string>();
  let i = 0;
  while (i < body.length) {
    while (i < body.length && /\s/.test(body[i])) i++;
    const start = i;
    while (i < body.length && !/[\s{]/.test(body[i])) i++;
    const name = body.slice(start, i);
    while (i < body.length && /\s/.test(body[i])) i++;
    if (body[i] !== "{" || !name) break;
    const end = skipGroup(body, i);
    branches.set(name, body.slice(i + 1, end));
    i = end + 1;
  }
  return branches;
}

export function formatMessage(message: string, params: Params | undefined, locale: Locale): string {
  let out = "";
  let i = 0;
  while (i < message.length) {
    const ch = message[i];
    if (ch !== "{") {
      out += ch;
      i++;
      continue;
    }
    const end = skipGroup(message, i);
    const inner = message.slice(i + 1, end);
    i = end + 1;
    const comma = inner.indexOf(",");
    if (comma < 0) {
      const v = params?.[inner.trim()];
      out += v === undefined ? `{${inner}}` : String(v);
      continue;
    }
    const name = inner.slice(0, comma).trim();
    const rest = inner.slice(comma + 1).trim();
    if (!rest.startsWith("plural")) {
      out += `{${inner}}`;
      continue;
    }
    const raw = params?.[name];
    const n = typeof raw === "number" ? raw : Number(raw);
    const branches = parsePlural(rest.slice("plural".length).replace(/^\s*,/, ""));
    const category = new Intl.PluralRules(intlTag(locale)).select(n);
    const branch = branches.get(`=${n}`) ?? branches.get(category) ?? branches.get("other") ?? "";
    const shown = new Intl.NumberFormat(intlTag(locale)).format(n);
    out += formatMessage(branch.replace(/#/g, shown), params, locale);
  }
  return out;
}

/** Translates `key` into the active language. Usable anywhere; React components should prefer `useT()` so they re-render on a language change. */
export function t(key: MessageKey, params?: Params): string {
  const locale = getLocale();
  return formatMessage(resolveRawMessage(key, locale), params, locale);
}

export type TFunction = typeof t;

/** `t` bound to the active language; the component re-renders when the language changes. */
export function useT(): TFunction {
  const locale = useLocale();
  return useCallback<TFunction>(
    (key, params) => formatMessage(resolveRawMessage(key, locale), params, locale),
    [locale],
  );
}

/**
 * A record of translated strings that is safe to declare at module level: every read goes through
 * `t()`, so it follows the active language (a plain object of `t()` results would be frozen in the
 * language active when the module was imported).
 */
export function labelMap<K extends string>(keys: Record<K, MessageKey>): Record<K, string> {
  const out = {} as Record<K, string>;
  for (const k of Object.keys(keys) as K[]) Object.defineProperty(out, k, { enumerable: true, get: () => t(keys[k]) });
  return out;
}

/**
 * An object that mixes plain fields and translated ones, safe at module level: `tFields({ tone: "ok" }, { label: "x.key" })`
 * has `tone` as given and a `label` that is read through `t()` every time, so it follows the active language.
 */
export function tFields<B extends object, K extends string>(
  base: B,
  keys: Record<K, MessageKey>,
): B & Record<K, string> {
  const out = { ...base } as B & Record<K, string>;
  for (const k of Object.keys(keys) as K[]) Object.defineProperty(out, k, { enumerable: true, get: () => t(keys[k]) });
  return out;
}

/**
 * Translates a message that contains inline elements (a bold word, a link, `<code>`): each
 * `{slot}` of the message is replaced by the matching node of `slots`, so the translator can move
 * it to wherever the other language needs it.
 */
export function tNode(key: MessageKey, slots: Record<string, ReactNode>, params?: Params): ReactNode {
  // A private-use character, not NUL: the mockup is one HTML file with the script inline, and the HTML parser turns every NUL of a
  // script into U+FFFD (the slots then showed as «�cmd�» in the demo).
  const mark = "\uE000";
  const slotParams: Params = {};
  for (const name of Object.keys(slots)) slotParams[name] = `${mark}${name}${mark}`;
  const text = t(key, { ...params, ...slotParams });
  const parts = text.split(mark);
  return createElement(
    Fragment,
    null,
    ...parts.map((part, i) => (i % 2 === 0 ? part : createElement(Fragment, { key: i }, slots[part]))),
  );
}

/**
 * A fixed list of messages (the steps of a guide): every element is read through `t` when it is
 * accessed, so a module-level list follows the language like `labelMap` does for objects.
 */
export function tList(keys: readonly MessageKey[]): readonly string[] {
  const list: string[] = [];
  keys.forEach((key, i) => {
    Object.defineProperty(list, i, { get: () => t(key), enumerable: true });
  });
  return list;
}
