import { screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { parseHash, RouteProvider, useHash } from "../../app/router";
import { MoreSheet } from "../../app/shell/MoreSheet";
import { StreamStatusBanner } from "../../features/chat/components/StreamStatusBanner";
import { AutomationSafetyBar } from "../../features/inbox/components/AutomationSafetyBar";
import { ModelSearch } from "../../features/models/components/ModelSearch";
import { ProviderAuthDialog } from "../../features/models/components/ProviderAuthDialog";
import { HarnessControls } from "../../features/settings/components/HarnessControls";
import { HarnessVersions } from "../../features/settings/components/HarnessVersions";
import { renderApp, renderIn } from "../../test-utils/render";
import { ApiError } from "../api/http";
import { MockTransport } from "../api/mock";
import type { ConfigView, HarnessSummary, ModelProviderInfo, RemoteModel } from "../api/types";
import { setLanguageSetting, t } from "../i18n";

afterEach(() => {
  setLanguageSetting("it");
  location.hash = "";
});

const INTERACTIVE_SELECTOR = "button, a[href], input, select, textarea, [tabindex]:not([tabindex='-1'])";

function expectNoInteractiveInLiveRegions(root: HTMLElement) {
  const regions = root.querySelectorAll<HTMLElement>('[role="status"], [role="alert"]');
  for (const region of regions) {
    expect(region.querySelector(INTERACTIVE_SELECTOR)).toBeNull();
  }
}

function ModelSearchWithRoute({ info }: { info: ModelProviderInfo }) {
  const hash = useHash();
  const { query } = parseHash(hash);
  return (
    <RouteProvider value={{ params: {}, query }}>
      <ModelSearch provider="hf" info={info} onSetToken={vi.fn()} />
    </RouteProvider>
  );
}

describe("Persistent LiveStatus and LiveAlert regions outside controls", () => {
  it("StreamStatusBanner keeps separate polite and assertive nodes mounted across status transitions without wrapping buttons", () => {
    const onRetry = vi.fn();
    const onReload = vi.fn();
    const { container, rerender } = renderIn(
      <StreamStatusBanner status="connected" onRetry={onRetry} onReload={onReload} />,
    );

    const status = screen.getByRole("status");
    const alert = screen.getByRole("alert");
    expect(status).toHaveAttribute("aria-live", "polite");
    expect(alert).toHaveAttribute("aria-live", "assertive");
    expect(status).toHaveTextContent("");
    expect(alert).toHaveTextContent("");
    expect(container.querySelector(".ws-stream-bar")).toBeNull();

    rerender(<StreamStatusBanner status="reconnecting" onRetry={onRetry} onReload={onReload} />);
    expect(screen.getByRole("status")).toBe(status);
    expect(screen.getByRole("alert")).toBe(alert);
    expect(status).toHaveTextContent("Connessione interrotta. Riconnessione in corso…");
    expect(alert).toHaveTextContent("");
    expectNoInteractiveInLiveRegions(container);

    rerender(<StreamStatusBanner status="disconnected" onRetry={onRetry} onReload={onReload} />);
    expect(screen.getByRole("status")).toBe(status);
    expect(screen.getByRole("alert")).toBe(alert);
    expect(status).toHaveTextContent("");
    expect(alert).toHaveTextContent("Connessione persa. Impossibile ricevere aggiornamenti.");
    expect(screen.getByRole("button", { name: "Riprova" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Ricarica conversazione" })).toBeInTheDocument();
    expectNoInteractiveInLiveRegions(container);

    rerender(<StreamStatusBanner status="connected" onRetry={onRetry} onReload={onReload} />);
    expect(screen.getByRole("status")).toBe(status);
    expect(screen.getByRole("alert")).toBe(alert);
    expect(status).toHaveTextContent("");
    expect(alert).toHaveTextContent("");
  });

  it("ModelSearch announces loading, positive result counts, and zero-result searches through one persistent LiveStatus", async () => {
    const api = new MockTransport();
    const model: RemoteModel = {
      provider: "hf",
      id: "Qwen/Qwen3-8B-GGUF",
      name: "Qwen3-8B-GGUF",
      publisher: "Qwen",
      description: "Compact model",
      downloads: 1200,
      likes: 42,
      formats: ["gguf"],
      tags: [],
      capabilities: ["chat"],
      gated: false,
      url: "https://huggingface.co/Qwen/Qwen3-8B-GGUF",
    };
    let resolveEmpty!: (page: { items: RemoteModel[]; next_cursor?: string }) => void;
    const searchSpy = vi
      .spyOn(api, "searchModels")
      .mockResolvedValueOnce({ items: [model], next_cursor: undefined })
      .mockImplementationOnce(
        () =>
          new Promise((resolve) => {
            resolveEmpty = resolve;
          }),
      );

    const info: ModelProviderInfo = {
      id: "hf",
      name: "Hugging Face",
      description: "Hub",
      homepage: "https://huggingface.co",
      auth: "optional",
      auth_configured: false,
      endpoint: "https://huggingface.co",
      formats: ["gguf"],
      capabilities: ["search", "files", "auth"],
    };

    location.hash = "#/models/explore";
    const { container, user } = renderIn(<ModelSearchWithRoute info={info} />, api);
    const status = screen.getByRole("status");
    expect(status).toHaveAttribute("aria-live", "polite");
    expect(status).toHaveAttribute("aria-atomic", "true");

    await waitFor(() => expect(status).toHaveTextContent("1 risultato"));
    expect(screen.getByRole("status")).toBe(status);
    expectNoInteractiveInLiveRegions(container);

    const input = screen.getByRole("searchbox", { name: "Cerca modelli" });
    await user.type(input, "zzzz-missing-model");

    await waitFor(() => expect(searchSpy).toHaveBeenCalledTimes(2), { timeout: 3000 });
    await waitFor(() => expect(status).toHaveTextContent(t("models.caricamento_dei_risultati")));
    expect(screen.getByRole("status")).toBe(status);

    resolveEmpty({ items: [], next_cursor: undefined });
    await waitFor(() => expect(status).toHaveTextContent("Nessun risultato per «zzzz-missing-model»"));
    expect(screen.getByRole("status")).toBe(status);
    expectNoInteractiveInLiveRegions(container);
  });

  it("HarnessVersions shows a failed load once, in its own alert, and keeps the live region silent", async () => {
    const api = new MockTransport();
    vi.spyOn(api, "harnesses").mockRejectedValueOnce(new ApiError(500, "Archive unavailable"));

    renderIn(<HarnessVersions />, api);
    expect(await screen.findByRole("alert")).toHaveTextContent("Archive unavailable");
    expect(document.querySelector('.sr-only[role="status"]')).toHaveTextContent("");
  });

  it("HarnessVersions announces the new active version via a persistent LiveStatus region", async () => {
    const api = new MockTransport();
    const summary = (active: number): HarnessSummary[] => [
      { id: "h1", scope: "agent", agent_id: "operator", domain: "ops", versions: [1, 2], active },
    ];
    let active = 1;
    vi.spyOn(api, "harnesses").mockImplementation(async () => summary(active));
    vi.spyOn(api, "activateHarness").mockImplementation(async () => {
      active = 2;
      return summary(active)[0];
    });

    const { user } = renderIn(<HarnessVersions />, api);
    const live = document.querySelector<HTMLElement>('.sr-only[role="status"]');
    expect(live).toHaveTextContent("");

    await user.click(await screen.findByRole("button", { name: t("settings.h_activate_short") }));
    const dialog = await screen.findByRole("dialog");
    await user.click(within(dialog).getByRole("button", { name: t("settings.h_activate", { version: 2 }) }));

    await waitFor(() => expect(live).toHaveTextContent(t("settings.h_active", { version: 2 })));
    expect(document.querySelector('.sr-only[role="status"]')).toBe(live);
  });

  it("HarnessControls announces proactive tick results via a persistent LiveStatus region", async () => {
    const api = new MockTransport();
    vi.spyOn(api, "proactiveTick").mockResolvedValueOnce({
      wake: "manual",
      outcome: "nothing",
      proposals: [],
      model_called: false,
      reason: "Nessuna novità rilevata",
      at: "2026-12-21T10:00:00Z",
    });
    const baseCfg = await api.config();
    const view: ConfigView = {
      ...baseCfg,
      effective: {
        ...baseCfg.effective,
        "routing.mode": "local_only",
        "proactive.level": "propose",
        "proactive.agent": "operator",
        "proactive.interval_minutes": 30,
        "proactive.daily_budget_minutes": 15,
      },
    };

    const { container, user } = renderIn(
      <HarnessControls view={view} layer="global" pending={false} commit={vi.fn()} />,
      api,
    );
    const status = screen.getByRole("status");
    expect(status).toHaveTextContent("");

    await user.click(screen.getByRole("button", { name: t("settings.h_check") }));
    await waitFor(() => expect(status).toHaveTextContent("Nessuna novità rilevata"));
    expect(screen.getByRole("status")).toBe(status);
    expectNoInteractiveInLiveRegions(container);
  });

  it("ProviderAuthDialog announces verification status and save errors through persistent LiveStatus and LiveAlert nodes", async () => {
    const api = new MockTransport();
    let rejectSave!: (err: Error) => void;
    vi.spyOn(api, "setProviderAuth").mockImplementation(
      () =>
        new Promise((_, reject) => {
          rejectSave = reject;
        }),
    );

    const { user } = renderIn(<ProviderAuthDialog providerId="hf" onClose={vi.fn()} />, api);
    const dialog = await screen.findByRole("dialog", { name: "Accesso a Hugging Face" });

    const alert = within(dialog).getByRole("alert");
    const status = within(dialog).getByRole("status");
    expect(alert).toHaveTextContent("");
    expect(status).toHaveTextContent("");

    await user.type(within(dialog).getByLabelText("Token di accesso"), "hf_invalid_token");
    await user.click(within(dialog).getByRole("button", { name: "Salva" }));

    await waitFor(() => expect(status).toHaveTextContent("Verifico il token con il provider…"));
    expect(within(dialog).getByRole("status")).toBe(status);

    rejectSave(new ApiError(401, "Token non valido"));
    await waitFor(() => expect(alert).toHaveTextContent("Token non valido"));
    expect(within(dialog).getByRole("alert")).toBe(alert);
    expectNoInteractiveInLiveRegions(dialog);
  });

  it("AutomationSafetyBar keeps its persistent LiveStatus separate from Resume and caller action controls", async () => {
    const api = new MockTransport();
    await api.kill();

    const { container } = renderIn(<AutomationSafetyBar action={<button type="button">Azione</button>} />, api);
    const status = screen.getByRole("status");
    expect(status).toHaveClass("sr-only");

    const region = await screen.findByRole("region", { name: "Sicurezza in background" });
    expect(within(region).getByRole("button", { name: "Riprendi" })).toBeInTheDocument();
    expect(within(region).getByRole("button", { name: "Azione" })).toBeInTheDocument();
    await waitFor(() => expect(status).toHaveTextContent("Fermata dal pulsante di emergenza"));
    expect(screen.getByRole("status")).toBe(status);
    expectNoInteractiveInLiveRegions(container);
  });

  it("MoreSheet announces routing notices via persistent LiveStatus without wrapping privacy links or buttons", async () => {
    const api = new MockTransport();
    await api.setConfig("global", "routing.mode", "hybrid_auto");
    await api.setConfig("global", "privacy.allow_cloud_models", true);

    const { user } = renderIn(<MoreSheet onClose={vi.fn()} onOpenPalette={vi.fn()} onKill={vi.fn()} />, api);
    const dialog = await screen.findByRole("dialog");
    const routingSection = within(dialog).getByTestId("more-routing-section");
    const status = within(routingSection).getByRole("status");
    expect(status).toHaveClass("sr-only");

    // Turning on Strict offline mode displays the privacy notice with its interactive link outside the live region.
    const offlineSwitch = within(dialog).getByRole("switch", { name: "Modalità offline rigorosa" });
    await waitFor(() => expect(offlineSwitch).toBeEnabled());
    await user.click(offlineSwitch);
    await waitFor(() => expect(within(routingSection).getByTestId("more-routing-privacy-notice")).toBeInTheDocument());
    await waitFor(() => expect(status.textContent).toMatch(/solo locale/i));
    expect(status.textContent).not.toContain("Privacy e controllo");
    expect(within(routingSection).getByRole("status")).toBe(status);
    expectNoInteractiveInLiveRegions(dialog);
  });

  it("ChatView keeps temporary-chat announcements in a persistent LiveStatus node outside controls", async () => {
    const { user } = await renderApp({ route: "/chat/ses_pdf", mode: "simple" });
    await screen.findByText(/Quanti PDF ci sono in Downloads/);

    expectNoInteractiveInLiveRegions(document.body);

    await user.click(screen.getByRole("button", { name: "Temporanea" }));
    await screen.findByRole("heading", { name: "Chat temporanea", level: 2 });

    const statuses = screen.getAllByRole("status");
    expect(statuses.some((el) => el.textContent?.includes("Questa chat temporanea non viene salvata"))).toBe(true);
    expect(document.querySelector(".ws-temp-banner")).not.toHaveAttribute("role");
    expectNoInteractiveInLiveRegions(document.body);
  });
});
