import { QueryClientProvider } from "@tanstack/react-query";
import { act, renderHook } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiProvider } from "../../shared/api/context";
import { MockTransport } from "../../shared/api/mock";
import {
  agents as baseAgents,
  catalog as baseCatalog,
  models as baseModels,
  profiles as baseProfiles,
  runtimes as baseRuntimes,
} from "../../shared/api/mock/fixtures";
import { applyMockUiMode } from "../../shared/api/mock/scenario";
import type { AgentProfile, ConfigView, InferenceProfile, LocalModel, Recommendations } from "../../shared/api/types";
import { setStoredUiMode } from "../../shared/lib/uiMode";
import { createQueryClient } from "../../shared/query/client";
import { renderIn, screen, waitFor } from "../../test-utils/render";
import { HomeView } from "./HomeView";
import { useSimpleFirstRun } from "./useSimpleFirstRun";

const DISMISSED_KEY = "aiw.home.firstrun";

function makeConfig(overrides: Record<string, unknown> = {}): ConfigView {
  return {
    layers: [],
    effective: {
      "ui.mode": "simple",
      "agent.default": "operator",
      ...overrides,
    },
    schema: { type: "object", properties: {} },
  };
}

describe("HomeView", () => {
  beforeEach(() => {
    localStorage.removeItem(DISMISSED_KEY);
    localStorage.removeItem("aiw.ui.mode");
    setStoredUiMode("simple");
  });

  afterEach(() => {
    vi.restoreAllMocks();
    localStorage.removeItem(DISMISSED_KEY);
    localStorage.removeItem("aiw.ui.mode");
    setStoredUiMode("simple");
  });

  it("simple mode resolves the assistant via simpleAgentId rather than raw agent.default", async () => {
    const assistantModel: LocalModel = { ...baseModels[0], id: "m-assistant", name: "Modello Assistente" };
    const operatorModel: LocalModel = { ...baseModels[0], id: "m-operator", name: "Modello Operatore" };
    const assistantProfile: InferenceProfile = {
      ...baseProfiles[0],
      id: "prof-assistant",
      name: "Profilo Assistente",
      runtime_id: baseRuntimes[0].id,
      model: assistantModel.id,
    };
    const operatorProfile: InferenceProfile = {
      ...baseProfiles[0],
      id: "prof-operator",
      name: "Profilo Operatore",
      runtime_id: baseRuntimes[0].id,
      model: operatorModel.id,
    };
    const customAgents: AgentProfile[] = [
      { ...baseAgents[0], id: "operator", name: "Operatore", inference_profile: operatorProfile.id },
      { ...baseAgents[0], id: "assistant", name: "Assistente", inference_profile: assistantProfile.id },
    ];

    const api = new MockTransport();
    api.config = async () => makeConfig({ "ui.mode": "simple", "agent.default": "operator" });
    api.agents = async () => structuredClone(customAgents);
    api.profiles = async () => structuredClone([operatorProfile, assistantProfile]);
    api.models = async () => structuredClone([operatorModel, assistantModel]);
    api.runtimes = async () => structuredClone([{ ...baseRuntimes[0], status: "running" }]);
    api.sessions = async () => [];

    renderIn(<HomeView />, api);

    // AssistantCard displays the model of `assistant` (via simpleAgentId), not `operator` (agent.default).
    expect(await screen.findByText("Modello Assistente")).toBeInTheDocument();
    expect(screen.queryByText("Modello Operatore")).toBeNull();
    // SimpleFirstRunPanel is ready for chat because assistant's profile is usable.
    expect(await screen.findByRole("button", { name: "Inizia una chat" })).toBeInTheDocument();
  });

  it("simple mode uses recommend.isPending so background recommendation refreshes do not flash loading", async () => {
    const api = new MockTransport();
    const candidate = { ...baseCatalog.find((c) => c.downloadable !== false && c.fit === "great")!, installed: false };
    const initialRec = await api.recommend();
    const recWithDownload: Recommendations = {
      ...initialRec,
      agent: {
        ...initialRec.agent,
        installed: null,
        download: {
          model: candidate.id,
          name: candidate.name,
          runtime_id: baseRuntimes[0].id,
          context: 32768,
          fit: "great",
          reason: "Consigliato per questo dispositivo",
          size_bytes: candidate.size_bytes,
          catalog_id: candidate.id,
        },
      },
    };
    let resolveRefetch: ((v: Recommendations) => void) | undefined;
    let calls = 0;

    api.config = async () => makeConfig({ "ui.mode": "simple" });
    api.models = async () => [];
    api.catalog = async () => [structuredClone(candidate)];
    api.sessions = async () => [];
    api.runtimes = async () => structuredClone([{ ...baseRuntimes[0], status: "running" }]);
    api.recommend = () => {
      calls += 1;
      if (calls === 1) return Promise.resolve(structuredClone(recWithDownload));
      return new Promise<Recommendations>((resolve) => {
        resolveRefetch = resolve;
      });
    };

    const { client } = renderIn(<HomeView />, api);

    expect(await screen.findByRole("button", { name: "Prepara tutto" })).toBeInTheDocument();

    // Trigger a background refetch of ["models", "recommend"]: isFetching becomes true while isPending stays false.
    act(() => {
      void client.invalidateQueries({ queryKey: ["models", "recommend"] });
    });

    await waitFor(() => expect(calls).toBe(2));
    expect(screen.getByRole("button", { name: "Prepara tutto" })).toBeInTheDocument();
    expect(screen.queryByText(/Cerco il modello più adatto/)).toBeNull();

    resolveRefetch?.(structuredClone(recWithDownload));
  });

  it("developer mode resolves defaultProfile from agent.default and avoids simple-mode queries when checklist is complete", async () => {
    const assistantModel: LocalModel = { ...baseModels[0], id: "m-assistant", name: "Modello Assistente" };
    const operatorModel: LocalModel = { ...baseModels[0], id: "m-operator", name: "Modello Operatore" };
    const assistantProfile: InferenceProfile = {
      ...baseProfiles[0],
      id: "prof-assistant",
      name: "Profilo Assistente",
      runtime_id: baseRuntimes[0].id,
      model: assistantModel.id,
    };
    const operatorProfile: InferenceProfile = {
      ...baseProfiles[0],
      id: "prof-operator",
      name: "Profilo Operatore",
      runtime_id: baseRuntimes[0].id,
      model: operatorModel.id,
    };
    const customAgents: AgentProfile[] = [
      { ...baseAgents[0], id: "operator", name: "Operatore", inference_profile: operatorProfile.id },
      { ...baseAgents[0], id: "assistant", name: "Assistente", inference_profile: assistantProfile.id },
    ];

    setStoredUiMode("developer");
    const api = new MockTransport();
    api.config = async () => makeConfig({ "ui.mode": "developer", "agent.default": "operator" });
    api.agents = async () => structuredClone(customAgents);
    api.profiles = async () => structuredClone([operatorProfile, assistantProfile]);
    api.models = async () => structuredClone([operatorModel, assistantModel]);
    api.runtimes = async () => structuredClone([{ ...baseRuntimes[0], status: "running" }]);
    api.sessions = async () => [];

    renderIn(<HomeView />, api);

    // Developer FirstRun checklist shows operator's profile (from agent.default), not assistant's.
    expect(await screen.findByText("Profilo Operatore · m-operator")).toBeInTheDocument();
    expect(screen.queryByText(/Profilo Assistente/)).toBeNull();
  });

  it("developer mode does not call catalog or recommend when FirstRun is not pending", async () => {
    setStoredUiMode("developer");
    const api = new MockTransport();
    api.config = async () => makeConfig({ "ui.mode": "developer" });
    const catalogSpy = vi.spyOn(api, "catalog");
    const recommendSpy = vi.spyOn(api, "recommend");

    renderIn(<HomeView />, api);

    await screen.findByRole("heading", { name: "Il tuo workspace", level: 1 });
    await waitFor(() => expect(screen.getByText("Questo dispositivo")).toBeInTheDocument());
    expect(catalogSpy).not.toHaveBeenCalled();
    expect(recommendSpy).not.toHaveBeenCalled();
  });

  it("keeps first-run dismissal state across mode switches even when localStorage throws", async () => {
    vi.spyOn(Storage.prototype, "getItem").mockImplementation(() => {
      throw new Error("storage disabled");
    });
    vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
      throw new Error("storage disabled");
    });

    const api = new MockTransport();
    api.config = async () => makeConfig({ "ui.mode": "simple" });
    api.sessions = async () => [];

    const { user } = renderIn(<HomeView />, api);

    const dismissButton = await screen.findByRole("button", { name: "Nascondi" });
    await user.click(dismissButton);
    await waitFor(() => expect(screen.queryByRole("button", { name: "Nascondi" })).toBeNull());

    // Switch to developer mode and back: in-memory dismissed state in HomeView stays true.
    act(() => setStoredUiMode("developer"));
    await screen.findByText("Questo dispositivo");
    expect(screen.queryByRole("button", { name: "Nascondi" })).toBeNull();

    act(() => setStoredUiMode("simple"));
    await waitFor(() => expect(screen.queryByText("Questo dispositivo")).toBeNull());
    expect(screen.queryByRole("button", { name: "Nascondi" })).toBeNull();
  });
});

describe("HomeView catalog and recommend gating", () => {
  afterEach(() => {
    vi.restoreAllMocks();
    localStorage.removeItem(DISMISSED_KEY);
    localStorage.removeItem("aiw.ui.mode");
    setStoredUiMode("simple");
  });

  it("skips catalog and recommend in developer mode", async () => {
    applyMockUiMode("developer");
    setStoredUiMode("developer");
    const api = new MockTransport();
    const catalogSpy = vi.spyOn(api, "catalog");
    const recommendSpy = vi.spyOn(api, "recommend");

    renderIn(<HomeView />, api);
    await screen.findByRole("heading", { name: "Il tuo workspace" });
    await waitFor(() => expect(screen.getByText("Runtime in esecuzione")).toBeInTheDocument());

    expect(catalogSpy).not.toHaveBeenCalled();
    expect(recommendSpy).not.toHaveBeenCalled();
  });

  it("skips catalog and recommend in simple mode when first-run is dismissed", async () => {
    applyMockUiMode("simple");
    setStoredUiMode("simple");
    localStorage.setItem(DISMISSED_KEY, "dismissed");
    const api = new MockTransport();
    const origModels = api.models.bind(api);
    api.models = async () => {
      await origModels();
      return [];
    };
    const catalogSpy = vi.spyOn(api, "catalog");
    const recommendSpy = vi.spyOn(api, "recommend");

    renderIn(<HomeView />, api);
    await screen.findByRole("heading", { name: "Il tuo workspace" });
    await waitFor(() => expect(screen.getByRole("heading", { name: "Il tuo workspace" })).toBeInTheDocument());
    // Let all initial queries settle.
    await new Promise((r) => setTimeout(r, 50));

    expect(catalogSpy).not.toHaveBeenCalled();
    expect(recommendSpy).not.toHaveBeenCalled();
  });

  it("skips catalog and recommend in simple mode when models are installed and simple agent uses a concrete profile", async () => {
    applyMockUiMode("simple");
    setStoredUiMode("simple");
    const api = new MockTransport();
    const origAgents = api.agents.bind(api);
    api.agents = async () => {
      const list = await origAgents();
      return list.map((a) => (a.id === "assistant" ? { ...a, inference_profile: "balanced" } : a));
    };
    const catalogSpy = vi.spyOn(api, "catalog");
    const recommendSpy = vi.spyOn(api, "recommend");

    renderIn(<HomeView />, api);
    await screen.findByRole("heading", { name: "Il tuo workspace" });
    await waitFor(() => expect(screen.getByText(/Qwen3\.5 35B/i)).toBeInTheDocument());

    expect(catalogSpy).not.toHaveBeenCalled();
    expect(recommendSpy).not.toHaveBeenCalled();
  });

  it("fetches recommend but skips catalog in simple mode when models are installed and simple agent follows adviser", async () => {
    applyMockUiMode("simple");
    setStoredUiMode("simple");
    const api = new MockTransport();
    const origAgents = api.agents.bind(api);
    api.agents = async () => {
      const list = await origAgents();
      return list.map((a) => (a.id === "assistant" ? { ...a, inference_profile: "auto:agent" } : a));
    };
    const catalogSpy = vi.spyOn(api, "catalog");
    const recommendSpy = vi.spyOn(api, "recommend");

    renderIn(<HomeView />, api);
    await screen.findByRole("heading", { name: "Il tuo workspace" });
    await waitFor(() => expect(recommendSpy).toHaveBeenCalledTimes(1));

    expect(catalogSpy).not.toHaveBeenCalled();
  });

  it("fetches both catalog and recommend in simple mode when no models are installed", async () => {
    applyMockUiMode("simple");
    setStoredUiMode("simple");
    const api = new MockTransport();
    api.models = async () => [];
    const catalogSpy = vi.spyOn(api, "catalog");
    const recommendSpy = vi.spyOn(api, "recommend");

    renderIn(<HomeView />, api);
    await screen.findByRole("heading", { name: "Il tuo workspace" });
    await waitFor(() => {
      expect(catalogSpy).toHaveBeenCalledTimes(1);
      expect(recommendSpy).toHaveBeenCalledTimes(1);
    });
  });
});

describe("useSimpleFirstRun", () => {
  it("exposes sessionCount alongside the existing return fields", async () => {
    const api = new MockTransport();
    const expectedSessions = await api.sessions();
    const client = createQueryClient();
    const wrapper = ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={client}>
        <ApiProvider api={api}>{children}</ApiProvider>
      </QueryClientProvider>
    );

    const { result } = renderHook(() => useSimpleFirstRun(), { wrapper });

    await waitFor(() => expect(result.current.state).toBeDefined());
    expect(result.current.sessionCount).toBe(expectedSessions.length);
    expect(result.current.failed).toBe(false);
    expect(Array.isArray(result.current.models)).toBe(true);
    expect(Array.isArray(result.current.runtimes)).toBe(true);
    expect(typeof result.current.followsAdviser).toBe("boolean");
  });
});
