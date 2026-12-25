import { screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { MockTransport } from "../../shared/api/mock";
import { applyMockUiMode } from "../../shared/api/mock/scenario";
import { setStoredUiMode } from "../../shared/lib/uiMode";
import { renderIn } from "../../test-utils/render";
import { HomeView } from "./HomeView";

const DISMISSED_KEY = "aiw.home.firstrun";

describe("HomeView catalog and recommend gating", () => {
  afterEach(() => {
    localStorage.removeItem(DISMISSED_KEY);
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

  it("skips catalog and recommend in simple mode when models are installed and default agent uses a concrete profile", async () => {
    applyMockUiMode("simple");
    setStoredUiMode("simple");
    const api = new MockTransport();
    const catalogSpy = vi.spyOn(api, "catalog");
    const recommendSpy = vi.spyOn(api, "recommend");

    renderIn(<HomeView />, api);
    await screen.findByRole("heading", { name: "Il tuo workspace" });
    // Default mock agent ("operator") has concrete profile "balanced" and installed models exist.
    await waitFor(() => expect(screen.getByText(/Qwen3\.5 35B/i)).toBeInTheDocument());

    expect(catalogSpy).not.toHaveBeenCalled();
    expect(recommendSpy).not.toHaveBeenCalled();
  });

  it("fetches recommend but skips catalog in simple mode when models are installed and default agent follows adviser", async () => {
    applyMockUiMode("simple");
    setStoredUiMode("simple");
    const api = new MockTransport();
    const origAgents = api.agents.bind(api);
    api.agents = async () => {
      const list = await origAgents();
      return list.map((a) => (a.id === "operator" ? { ...a, inference_profile: "auto:agent" } : a));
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
