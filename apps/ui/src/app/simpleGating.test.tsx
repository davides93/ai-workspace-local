import { afterEach, describe, expect, it, vi } from "vitest";
import { AgentsView } from "../features/agents/AgentsView";
import { BriefingPanel } from "../features/inbox/components/BriefingPanel";
import { CatalogCard } from "../features/models/components/CatalogCard";
import { RuntimeChips } from "../features/models/components/common";
import { UseInProfileDialog } from "../features/models/components/UseInProfileDialog";
import { ModelsView } from "../features/models/ModelsView";
import { SettingsView } from "../features/settings/SettingsView";
import { MockTransport } from "../shared/api/mock";
import { setLanguageSetting } from "../shared/i18n";
import { setStoredUiMode } from "../shared/lib/uiMode";
import { renderApp, renderIn, screen, waitFor } from "../test-utils/render";
import { RouteProvider } from "./router";

function makeApi(mode: "simple" | "developer") {
  const api = new MockTransport();
  const baseConfig = api.config.bind(api);
  api.config = async () => {
    const view = await baseConfig();
    return { ...view, effective: { ...view.effective, "ui.mode": mode } };
  };
  setStoredUiMode(mode);
  return api;
}

afterEach(() => {
  setLanguageSetting("it");
  setStoredUiMode("simple");
  location.hash = "";
});

describe("Simple mode route interstitials", () => {
  it("shows Developer-view interstitial on /inbox in Simple mode and allows switching to Developer view or returning to Home", async () => {
    const api = makeApi("simple");
    const { user } = await renderApp({ route: "/inbox", mode: "simple", api });

    await expect(
      screen.findByRole("heading", { name: "«Proposte» è nella vista Sviluppatore", level: 1 }),
    ).resolves.toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Torna alla Panoramica" })).toHaveAttribute("href", "#/");
    const switchBtn = screen.getByRole("button", { name: "Passa alla vista Sviluppatore" });

    // Switching to Developer view stays on /inbox and updates ui.mode.
    const setConfigSpy = vi.spyOn(api, "setConfig");
    await user.click(switchBtn);
    await waitFor(() => expect(setConfigSpy).toHaveBeenCalledWith("global", "ui.mode", "developer"));
    expect(location.hash).toBe("#/inbox");
  });
});

describe("BriefingPanel Simple vs Developer mode", () => {
  it("replaces the /inbox link with Simple-safe chat action and explicit Developer switch in Simple mode", async () => {
    const api = makeApi("simple");
    renderIn(<BriefingPanel />, api);

    await expect(screen.findByRole("link", { name: "Rivedi nella chat" })).resolves.toHaveAttribute("href", "#/chat");
    expect(screen.getByRole("button", { name: "Passa alla vista Sviluppatore" })).toBeInTheDocument();
    expect(screen.queryByRole("link", { name: "Guarda le proposte" })).not.toBeInTheDocument();
  });

  it("keeps the /inbox link in Developer mode", async () => {
    const api = makeApi("developer");
    renderIn(<BriefingPanel />, api);

    await expect(screen.findByRole("link", { name: "Guarda le proposte" })).resolves.toHaveAttribute("href", "#/inbox");
  });
});

describe("Models controls never link to blocked /runtimes in Simple mode", () => {
  it("CatalogCard uses an explicit Developer-switch button instead of a /runtimes link in Simple mode", async () => {
    const api = makeApi("simple");
    const catalog = await api.catalog();
    const systemModel = catalog.find((c) => !c.downloadable && c.source.kind === "system") ?? {
      ...catalog[0],
      downloadable: false,
      installed: false,
      source: { kind: "system" as const, runtime: "apple-fm" },
    };
    renderIn(<CatalogCard model={systemModel} onSetToken={() => undefined} />, api);

    expect(screen.getByRole("button", { name: "Gestisci nella vista Sviluppatore" })).toBeInTheDocument();
    expect(screen.queryByRole("link", { name: /Vedi il runtime/ })).not.toBeInTheDocument();
  });

  it("UseInProfileDialog uses an explicit Developer-switch button instead of a /runtimes link in Simple mode", async () => {
    const api = makeApi("simple");
    const models = await api.models();
    const noRuntimeModel = {
      ...models[0],
      runtime_compat: [{ id: "llama-server", name: "llama.cpp", available: false, reason: "non installato" }],
    };
    renderIn(<UseInProfileDialog model={noRuntimeModel} onClose={() => undefined} />, api);

    await expect(
      screen.findByRole("button", { name: "Apri i runtime nella vista Sviluppatore" }),
    ).resolves.toBeInTheDocument();
    expect(screen.queryByRole("link", { name: "Apri i runtime" })).not.toBeInTheDocument();
  });

  it("InstallRuntimeAction stays in Simple mode with inline status instead of navigating to /runtimes", async () => {
    location.hash = "#/models/explore";
    const api = makeApi("simple");
    const runtimes = await api.runtimes();
    const target = {
      ...runtimes[0],
      id: "llama-server",
      name: "llama.cpp",
      install_auto: true,
      status: "installable" as const,
    };
    api.runtimes = async () => [target];
    api.installRuntime = async () => ({
      id: "inst_1",
      runtime_id: target.id,
      state: "running",
      step: 0,
      steps: 3,
      log: [],
    });

    const { user } = renderIn(
      <RuntimeChips
        runtimes={[{ id: "llama-server", name: "llama.cpp", available: false, reason: "non installato" }]}
        explain
      />,
      api,
    );

    const btn = await screen.findByRole("button", { name: "Installa llama.cpp" });
    await user.click(btn);
    await expect(screen.findByText("Installazione di llama.cpp avviata in background.")).resolves.toBeInTheDocument();
    expect(location.hash).toBe("#/models/explore");
  });
});

describe("SettingsView Simple vs Developer gating", () => {
  it("hides LayerBar, raw keys, winning-layer chips, CLI restore text, and Server/Telemetry sections in Simple mode", async () => {
    const api = makeApi("simple");
    const { container } = renderIn(<SettingsView />, api);

    await expect(screen.findByRole("heading", { name: "Impostazioni", level: 1 })).resolves.toBeInTheDocument();
    await expect(screen.findByRole("heading", { name: "Assistente proattivo" })).resolves.toBeInTheDocument();

    expect(container.querySelector(".set-layerbar")).toBeNull();
    expect(container.querySelector(".set-key")).toBeNull();
    expect(container.querySelector(".set-layers")).toBeNull();
    expect(screen.queryByText("Server e accesso")).not.toBeInTheDocument();
    expect(screen.queryByText("Telemetria")).not.toBeInTheDocument();
    expect(screen.queryByText("Cartelle")).not.toBeInTheDocument();
    expect(screen.queryByText(/aiw backup restore/)).not.toBeInTheDocument();
  });

  it("restores LayerBar, raw keys, Server/Telemetry sections, and CLI restore text in Developer mode", async () => {
    const api = makeApi("developer");
    const { container } = renderIn(<SettingsView />, api);

    await expect(screen.findByText("Server e accesso")).resolves.toBeInTheDocument();
    expect(screen.getByText("Telemetria")).toBeInTheDocument();
    expect(container.querySelector(".set-key")).not.toBeNull();
    expect(container.querySelector(".set-layers")).not.toBeNull();
    expect(screen.getByText(/aiw backup restore/)).toBeInTheDocument();
  });
});

describe("AgentsView and ModelsView Simple vs Developer gating", () => {
  it("AgentsView uses Assistants heading, hides Inference profiles link, hides Routing/Output/Budget, and hides raw policy IDs in Simple mode", async () => {
    const api = makeApi("simple");
    const { container } = renderIn(
      <RouteProvider value={{ params: { agentId: "operator" }, query: {} }}>
        <AgentsView />
      </RouteProvider>,
      api,
    );

    await expect(screen.findByRole("heading", { name: "Assistenti", level: 1 })).resolves.toBeInTheDocument();
    await expect(screen.findByRole("heading", { name: "Identità" })).resolves.toBeInTheDocument();
    expect(screen.queryByRole("link", { name: /Profili di inferenza/ })).not.toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "Router" })).not.toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "Risposta" })).not.toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "Budget" })).not.toBeInTheDocument();
    expect(container.querySelector(".choice-card code")).toBeNull();
  });

  it("AgentsView restores Inference profiles link, Routing/Output/Budget, and raw policy IDs in Developer mode", async () => {
    const api = makeApi("developer");
    const { container } = renderIn(
      <RouteProvider value={{ params: { agentId: "operator" }, query: {} }}>
        <AgentsView />
      </RouteProvider>,
      api,
    );

    await expect(screen.findByRole("heading", { name: "Agenti", level: 1 })).resolves.toBeInTheDocument();
    await expect(screen.findByRole("heading", { name: "Router" })).resolves.toBeInTheDocument();
    const profileLinks = screen.getAllByRole("link", { name: /Profili di inferenza/ });
    expect(profileLinks.length).toBeGreaterThanOrEqual(1);
    for (const link of profileLinks) expect(link).toHaveAttribute("href", "#/models/profiles");
    expect(screen.getByRole("heading", { name: "Risposta" })).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "Budget" })).toBeInTheDocument();
    expect(container.querySelector(".choice-card code")).not.toBeNull();
  });

  it("ModelsView hides the Profiles tab in Simple mode and shows it in Developer mode", async () => {
    const apiSimple = makeApi("simple");
    const first = renderIn(
      <RouteProvider value={{ params: { tab: "profiles" }, query: {} }}>
        <ModelsView />
      </RouteProvider>,
      apiSimple,
    );
    await expect(screen.findByRole("heading", { name: "Modelli", level: 1 })).resolves.toBeInTheDocument();
    expect(screen.queryByRole("tab", { name: "Profili" })).not.toBeInTheDocument();
    first.unmount();

    const apiDev = makeApi("developer");
    renderIn(
      <RouteProvider value={{ params: { tab: "profiles" }, query: {} }}>
        <ModelsView />
      </RouteProvider>,
      apiDev,
    );
    await expect(screen.findByRole("tab", { name: "Profili" })).resolves.toBeInTheDocument();
  });
});
