import { describe, expect, it } from "vitest";
import type { ConfigView, SettingsSchema } from "../../../shared/api/types";
import {
  activeUserLayer,
  configTheme,
  configUiMode,
  definingLayers,
  formatValue,
  groupSettings,
  hasOwn,
  hintOf,
  isSimpleSetting,
  isWorkspaceKeyIgnored,
  matchInlineEditors,
  matchTopLevelPanels,
  optionLabel,
  overriddenBy,
  panelOwnedKeys,
  parseNumber,
  SIMPLE_SETTINGS_ALLOWLIST,
  SIMPLE_SETTINGS_SECTIONS,
  sectionOf,
  shortTitle,
  shownValue,
  uiModeLayer,
  winningLayer,
  writeLayerFor,
} from "./config";

const schema: SettingsSchema = {
  type: "object",
  properties: {
    "ui.theme": { type: "string", title: "Tema", enum: ["system", "light", "dark"], default: "system" },
    "policy.mode": { type: "string", title: "Modalità di approvazione", default: "ask" },
    "network.allow_domains": { type: "array", title: "Domini consentiti", default: [] },
    "server.port": { type: "integer", title: "Porta API", default: 7777, minimum: 1024, maximum: 65535 },
    "models.dir": { type: "string", title: "Cartella modelli", default: "" },
    "x.unknown": { type: "string", title: "Sconosciuta" },
  },
};

const view: ConfigView = {
  schema,
  layers: [
    {
      name: "defaults",
      values: { "ui.theme": "system", "policy.mode": "ask", "network.allow_domains": [], "server.port": 7777 },
    },
    {
      name: "global",
      path: "~/.aiw/config.json",
      values: { "ui.theme": "dark", "policy.mode": "ask", "network.allow_domains": ["docs.rs"] },
    },
    { name: "device", path: "~/.aiw/devices/pc.json", values: { "policy.mode": "plan" } },
    { name: "workspace", values: { "policy.mode": "auto-edit" } },
  ],
  effective: {
    "ui.theme": "dark",
    "policy.mode": "auto-edit",
    "network.allow_domains": ["docs.rs"],
    "server.port": 7777,
  },
};

describe("layers", () => {
  it("finds the layer that wins: the highest one that defines the key", () => {
    expect(winningLayer(view, "policy.mode")).toBe("workspace");
    expect(winningLayer(view, "ui.theme")).toBe("global");
    expect(winningLayer(view, "server.port")).toBe("defaults");
    expect(winningLayer(view, "never.set")).toBe("defaults");
  });
  it("lists the layers that define a key, lowest first, ignoring the defaults layer", () => {
    expect(definingLayers(view, "policy.mode")).toEqual(["global", "device", "workspace"]);
    expect(definingLayers(view, "server.port")).toEqual([]);
    expect(hasOwn(view, "device", "ui.theme")).toBe(false);
  });
  it("tells when a value written in a layer would be hidden by a higher one", () => {
    expect(overriddenBy(view, "global", "policy.mode")).toBe("workspace");
    expect(overriddenBy(view, "workspace", "policy.mode")).toBeNull();
    expect(overriddenBy(view, "global", "ui.theme")).toBeNull();
    expect(overriddenBy(view, "device", "ui.theme")).toBeNull();
  });
  it("shows the layer's own value, else what it inherits", () => {
    const f = (k: string) => schema.properties[k];
    expect(shownValue(view, "device", "policy.mode", f("policy.mode"))).toBe("plan");
    expect(shownValue(view, "device", "ui.theme", f("ui.theme"))).toBe("dark");
    expect(shownValue(view, "workspace", "server.port", f("server.port"))).toBe(7777);
    expect(shownValue(view, "global", "models.dir", f("models.dir"))).toBe("");
  });
  it("treats an own empty list as a value (it overrides)", () => {
    const v: ConfigView = {
      ...view,
      layers: view.layers.map((l) => (l.name === "device" ? { ...l, values: { "network.allow_domains": [] } } : l)),
    };
    expect(winningLayer(v, "network.allow_domains")).toBe("device");
  });
  it("ignores workspace keys listed in ignored_workspace_keys for winningLayer and overriddenBy", () => {
    const v: ConfigView = {
      ...view,
      ignored_workspace_keys: ["policy.mode"],
    };
    expect(isWorkspaceKeyIgnored(v, "policy.mode")).toBe(true);
    expect(isWorkspaceKeyIgnored(v, "ui.theme")).toBe(false);
    expect(definingLayers(v, "policy.mode")).toEqual(["global", "device"]);
    expect(winningLayer(v, "policy.mode")).toBe("device");
    expect(overriddenBy(v, "device", "policy.mode")).toBeNull();
    expect(overriddenBy(v, "global", "policy.mode")).toBe("device");
  });
  it("activeUserLayer resolves device when device defines the key, otherwise global, and never targets workspace", () => {
    expect(activeUserLayer(undefined, "routing.mode")).toBe("global");
    expect(activeUserLayer(view, "ui.theme")).toBe("global");
    expect(activeUserLayer(view, "server.port")).toBe("global");
    // Even when workspace defines policy.mode, device defines it so activeUserLayer targets device.
    expect(activeUserLayer(view, "policy.mode")).toBe("device");
    // When only workspace defines a key, activeUserLayer still targets global (never workspace).
    const workspaceOnly: ConfigView = {
      ...view,
      layers: view.layers.map((l) => (l.name === "workspace" ? { ...l, values: { "routing.mode": "local_only" } } : l)),
    };
    expect(activeUserLayer(workspaceOnly, "routing.mode")).toBe("global");
  });
});

describe("sections", () => {
  it("files a key under the section of its prefix", () => {
    expect(sectionOf("ui.theme").id).toBe("ui");
    expect(sectionOf("network.allow_domains").id).toBe("security");
    expect(sectionOf("workspace.root").id).toBe("folders");
    expect(sectionOf("x.unknown").id).toBe("other");
    expect(sectionOf("proactive.level").title).toBe("Assistente proattivo");
    expect(isSimpleSetting("proactive.watch_folders")).toBe(false);
    expect(isSimpleSetting("proactive.agent")).toBe(false);
    expect(isSimpleSetting("server.port")).toBe(false);
    expect(isSimpleSetting("telemetry.otlp")).toBe(false);
    expect(isSimpleSetting("models.dir")).toBe(false);
    expect(isSimpleSetting("workspace.root")).toBe(false);
    expect(isSimpleSetting("policy.mode")).toBe(false);
    expect(SIMPLE_SETTINGS_ALLOWLIST.has("memory.enabled")).toBe(true);
    expect(SIMPLE_SETTINGS_ALLOWLIST.has("ui.mode")).toBe(false);
    expect(SIMPLE_SETTINGS_ALLOWLIST.has("ui.theme")).toBe(false);
    expect(SIMPLE_SETTINGS_ALLOWLIST.has("ui.language")).toBe(false);
    expect(SIMPLE_SETTINGS_ALLOWLIST.has("runtimes.idle_ttl_minutes")).toBe(false);
    expect(SIMPLE_SETTINGS_SECTIONS.has("ui")).toBe(false);
    expect(sectionOf("runtimes.idle_ttl_minutes").id).toBe("app");
    expect(isSimpleSetting("runtimes.idle_ttl_minutes")).toBe(false);
  });
  it("puts the calendar and mail switches in their own section, visible in the simple view too", () => {
    expect(sectionOf("connectors.mail.enabled").title).toBe("Calendario e posta");
    expect(sectionOf("connectors.calendar.sources").id).toBe("connectors");
    expect(sectionOf("connectors.mail.sources").description).toMatch(/Sola lettura.*restano su questo dispositivo/);
    for (const k of [
      "connectors.calendar.enabled",
      "connectors.calendar.sources",
      "connectors.mail.enabled",
      "connectors.mail.sources",
    ])
      expect(isSimpleSetting(k)).toBe(true);
  });
  it("puts the web search settings in their own section and keeps developer search keys out of simple mode", () => {
    const keys = ["search.provider", "search.searxng_url", "search.brave_api_key"];
    for (const k of keys) {
      expect(sectionOf(k)).toMatchObject({ id: "search", title: "Ricerca web" });
    }
    expect(isSimpleSetting("search.provider")).toBe(true);
    expect(isSimpleSetting("search.searxng_url")).toBe(false);
    expect(isSimpleSetting("search.brave_api_key")).toBe(false);
    expect(sectionOf("search.provider").description).toMatch(
      /inviato al motore scelto.*SearXNG può girare su questo computer/,
    );
    const search = {
      type: "object",
      properties: Object.fromEntries(["connectors.mail.enabled", ...keys].map((k) => [k, { type: "string" }])),
    } as unknown as SettingsSchema;
    expect(groupSettings(search).map((g) => g.section.id)).toEqual(["connectors", "search"]);
    expect(groupSettings(search, "ricerca")).toEqual([]);
  });
  it("names the choices of the search engine", () => {
    expect(["auto", "duckduckgo", "searxng", "brave", "off"].map((v) => optionLabel("search.provider", v))).toEqual([
      "Automatico",
      "DuckDuckGo",
      "SearXNG",
      "Brave Search",
      "Spenta",
    ]);
  });
  it("puts the voice settings in their own section", () => {
    const voice = {
      type: "object",
      properties: {
        "voice.language": { type: "string" },
        "voice.stt_runtime": { type: "string" },
        "server.port": { type: "integer" },
      },
    } as unknown as SettingsSchema;
    const groups = groupSettings(voice);
    expect(groups.map((g) => g.section.id)).toEqual(["server", "voice"]);
    expect(groups[1].entries.map((e) => e.key)).toEqual(["voice.language", "voice.stt_runtime"]);
    expect(sectionOf("voice.tts_voice").title).toBe("Voce");
  });

  it("groups the schema in the fixed order and drops empty sections", () => {
    expect(groupSettings(schema).map((g) => g.section.id)).toEqual(["ui", "security", "server", "folders", "other"]);
    expect(
      groupSettings(schema)
        .find((g) => g.section.id === "security")!
        .entries.map((e) => e.key),
    ).toEqual(["policy.mode", "network.allow_domains"]);
  });
  it("filters by key, title and hint", () => {
    expect(groupSettings(schema, "porta").flatMap((g) => g.entries.map((e) => e.key))).toEqual(["server.port"]);
    expect(groupSettings(schema, "NETWORK").flatMap((g) => g.entries.map((e) => e.key))).toEqual([
      "network.allow_domains",
    ]);
    expect(groupSettings(schema, "web_fetch").flatMap((g) => g.entries.map((e) => e.key))).toEqual([
      "network.allow_domains",
    ]);
    expect(groupSettings(schema, "zzz")).toEqual([]);
  });
  it("prefers the description of the schema to the written hint", () => {
    expect(hintOf("ui.theme", { type: "string", description: "Mia" })).toBe("Mia");
    expect(hintOf("ui.theme", { type: "string" })).toMatch(/selettore/);
    expect(hintOf("x.unknown", { type: "string" })).toBeUndefined();
  });
});

describe("parseNumber", () => {
  const port = { type: "integer" as const, minimum: 1024, maximum: 65535 };
  it("reads a number inside its bounds", () => {
    expect(parseNumber("7777", port)).toEqual({ ok: true, value: 7777 });
    expect(parseNumber(" 0,85 ", { type: "number", minimum: 0.3, maximum: 0.95 })).toEqual({ ok: true, value: 0.85 });
  });
  it("explains what is wrong", () => {
    expect(parseNumber("", port)).toMatchObject({ ok: false });
    expect(parseNumber("abc", port)).toMatchObject({ ok: false, error: "Non è un numero" });
    expect(parseNumber("1.5", port)).toMatchObject({ ok: false, error: "Serve un numero intero" });
    expect(parseNumber("80", port)).toMatchObject({ ok: false, error: "Il minimo è 1024" });
    expect(parseNumber("70000", port)).toMatchObject({ ok: false, error: "Il massimo è 65535" });
  });
});

describe("values", () => {
  it("drops the remark in brackets from a title", () => {
    expect(shortTitle("Domini consentiti a web/browser (vuoto = tutti i pubblici)")).toBe(
      "Domini consentiti a web/browser",
    );
    expect(shortTitle("Sandbox")).toBe("Sandbox");
    expect(shortTitle("(solo note)")).toBe("(solo note)");
  });
  it("formats values for the summary", () => {
    expect(formatValue(["a", "b"])).toBe("a, b");
    expect(formatValue([])).toBe("vuoto");
    expect(formatValue("")).toBe("vuoto");
    expect(formatValue(true)).toBe("sì");
    expect(formatValue(7777)).toBe("7777");
  });
  it("reads the theme the configuration asks for, only when valid", () => {
    expect(configTheme(view)).toBe("dark");
    expect(configTheme({ ...view, effective: { "ui.theme": "pink" } })).toBeUndefined();
    expect(configTheme(undefined)).toBeUndefined();
  });
  it("reads the interface mode the configuration asks for, only when valid", () => {
    expect(configUiMode({ ...view, effective: { "ui.mode": "developer" } })).toBe("developer");
    expect(configUiMode({ ...view, effective: { "ui.mode": "simple" } })).toBe("simple");
    expect(configUiMode({ ...view, effective: { "ui.mode": "expert" } })).toBeUndefined();
    expect(configUiMode(view)).toBeUndefined();
    expect(configUiMode(undefined)).toBeUndefined();
  });
  it("writes the interface mode and Simple-mode edits to the layer that wins today, else to the global one", () => {
    expect(uiModeLayer(undefined)).toBe("global");
    expect(uiModeLayer(view)).toBe("global");
    const inDevice = {
      ...view,
      layers: view.layers.map((l) => (l.name === "device" ? { ...l, values: { "ui.mode": "developer" } } : l)),
    };
    expect(uiModeLayer(inDevice)).toBe("device");
    expect(writeLayerFor(view, "policy.mode")).toBe("workspace");
    expect(writeLayerFor(view, "server.port")).toBe("global");
  });
});

describe("searchable descriptors", () => {
  it("matches top-level panels by title, aliases, and stripped schema keys", () => {
    const all = { simple: false, hasFolders: true };
    expect(matchTopLevelPanels("", all)).toEqual([
      "theme",
      "uiMode",
      "language",
      "privacy",
      "updates",
      "folders",
      "backup",
    ]);
    expect(matchTopLevelPanels("", { simple: false, hasFolders: false })).not.toContain("folders");
    expect(matchTopLevelPanels("theme", all)).toContain("theme");
    expect(matchTopLevelPanels("mode", all)).toContain("uiMode");
    expect(matchTopLevelPanels("language", all)).toContain("language");
    expect(matchTopLevelPanels("privacy", all)).toContain("privacy");
    expect(matchTopLevelPanels("offline", all)).toContain("privacy");
    expect(matchTopLevelPanels("update.channel", all)).toContain("updates");
    expect(matchTopLevelPanels("folders", all)).toContain("folders");
    expect(matchTopLevelPanels("backup", all)).toContain("backup");
    expect(matchTopLevelPanels("zzzz-no-match", all)).toEqual([]);
  });

  it("derives panel-owned schema keys from TOP_LEVEL_PANELS", () => {
    const unsandboxed = panelOwnedKeys({ sandboxed: false });
    for (const k of [
      "ui.theme",
      "ui.mode",
      "ui.language",
      "privacy.allow_cloud_models",
      "privacy.cloud_masking_mode",
      "privacy.cloud_image_policy",
      "update.channel",
    ]) {
      expect(unsandboxed.has(k)).toBe(true);
    }
    expect(unsandboxed.has("workspace.root")).toBe(false);
    expect(unsandboxed.has("update.auto_check")).toBe(false);
    expect(unsandboxed.has("update.auto_download")).toBe(false);
    expect(unsandboxed.has("routing.mode")).toBe(false);
    expect(panelOwnedKeys({ sandboxed: true }).has("workspace.root")).toBe(true);
  });

  it("matches inline bespoke editors by aliases and stripped schema keys", () => {
    const devDesktop = { simple: false, isPhone: false };
    expect(matchInlineEditors("imap", devDesktop).map((e) => e.id)).toEqual(["mail"]);
    expect(matchInlineEditors("connectors.mail.imap", devDesktop).map((e) => e.id)).toEqual(["mail"]);
    expect(matchInlineEditors("imap", { simple: true, isPhone: false })).toEqual([]);
    expect(matchInlineEditors("voice.tts.voice", devDesktop).map((e) => e.id)).toEqual(["voice"]);
    expect(matchInlineEditors("tts", devDesktop).map((e) => e.id)).toEqual(["voice"]);
    expect(matchInlineEditors("harness", devDesktop).map((e) => e.id)).toEqual(["harness"]);
    expect(matchInlineEditors("harness", { simple: true, isPhone: false })).toEqual([]);
    expect(matchInlineEditors("background", devDesktop)).toEqual([]);
    expect(matchInlineEditors("background", { simple: false, isPhone: true }).map((e) => e.id)).toEqual(["background"]);
  });
});
