import { screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { ApiError } from "../../shared/api/http";
import { MockTransport } from "../../shared/api/mock";
import { setLanguageSetting } from "../../shared/i18n";
import * as platform from "../../shared/lib/platform";
import { renderApp } from "../../test-utils/render";

// The Models section in Developer mode (the simple interface has no such page: any address leads to the chat).
const tab = (name: RegExp | string) => screen.getByRole("tab", { name });
const search = () => document.getElementById("inst-q") as HTMLInputElement;

describe("Models view", () => {
  it("opens on the models that can run here, with four peer tabs and one card per model", async () => {
    await renderApp({ route: "/models", mode: "developer" });
    expect(screen.getByRole("heading", { name: "Modelli", level: 1 })).toBeInTheDocument();
    expect(screen.getAllByRole("tab").map((t) => t.textContent?.replace(/\d+$/, ""))).toEqual([
      "Disponibili qui",
      "Esplora",
      "Download",
      "Profili",
    ]);
    expect(tab(/^Disponibili qui/)).toHaveAttribute("aria-selected", "true");
    expect(screen.getByRole("heading", { name: "Modelli installati" })).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "Qwen3.5 35B-A3B Instruct", level: 3 })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Elimina Qwen3 0.6B" })).toBeInTheDocument();
  });

  it("the search narrows the cards as the person types, says when nothing matches, and clearing it brings them back", async () => {
    const { user } = await renderApp({ route: "/models", mode: "developer" });
    const before = screen.getAllByRole("heading", { level: 3 }).length;
    expect(before).toBeGreaterThan(3);
    await user.type(search(), "whisper");
    await waitFor(() => expect(screen.getAllByRole("heading", { level: 3 })).toHaveLength(1));
    expect(screen.getByRole("heading", { name: "Whisper large-v3-turbo", level: 3 })).toBeInTheDocument();
    await user.clear(search());
    await user.type(search(), "zzz-nessuno");
    expect(await screen.findByRole("heading", { name: "Nessun modello corrisponde", level: 3 })).toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "Whisper large-v3-turbo" })).toBeNull();
    await user.clear(search());
    await waitFor(() => expect(screen.getAllByRole("heading", { level: 3 })).toHaveLength(before));
  });

  it("a tab changes the address and the content; the tabs move with the arrow keys", async () => {
    const { user } = await renderApp({ route: "/models", mode: "developer" });
    await user.click(tab("Esplora"));
    await waitFor(() => expect(location.hash).toBe("#/models/explore"));
    expect(await screen.findByRole("heading", { name: "Catalogo consigliato" })).toBeInTheDocument();
    expect(tab("Esplora")).toHaveAttribute("aria-selected", "true");
    expect(tab(/^Disponibili qui/)).toHaveAttribute("aria-selected", "false");
    tab("Esplora").focus();
    await user.keyboard("{ArrowRight}");
    await waitFor(() => expect(location.hash).toBe("#/models/downloads"));
    expect(tab("Download")).toHaveAttribute("aria-selected", "true");
  });

  it("Explore switches between curated picks, device picks, online providers, and direct URL pull", async () => {
    const { user } = await renderApp({ route: "/models/explore", mode: "developer" });
    expect(tab("Esplora")).toHaveAttribute("aria-selected", "true");
    expect(screen.getByRole("heading", { name: "Catalogo consigliato" })).toBeInTheDocument();

    // Switch to device-ready picks inside Curated
    await user.click(screen.getByRole("button", { name: "Per questo dispositivo" }));
    await waitFor(() => expect(location.hash).toBe("#/models/explore?preset=device"));
    expect(screen.getByRole("heading", { name: "Galleria dei modelli" })).toBeInTheDocument();

    // Switch to Online providers
    await user.click(screen.getByRole("button", { name: "Provider online" }));
    await waitFor(() => expect(location.hash).toBe("#/models/explore?source=providers"));
    expect(await screen.findByRole("heading", { name: "Scopri nuovi modelli" })).toBeInTheDocument();
  });

  it("redirects legacy discovery routes to Explore with matching source and preserved query params", async () => {
    const first = await renderApp({
      route: "/models/discover?provider=url&url=https%3A%2F%2Fexample.org%2Fmodel.gguf",
      mode: "developer",
    });
    await waitFor(() =>
      expect(location.hash).toBe(
        "#/models/explore?source=providers&provider=url&url=https%3A%2F%2Fexample.org%2Fmodel.gguf",
      ),
    );
    expect(tab("Esplora")).toHaveAttribute("aria-selected", "true");
    expect(await screen.findByDisplayValue("https://example.org/model.gguf")).toBeInTheDocument();
    first.unmount();

    const second = await renderApp({ route: "/models/gallery", mode: "developer" });
    await waitFor(() => expect(location.hash).toBe("#/models/explore?preset=device"));
    expect(screen.getByRole("heading", { name: "Galleria dei modelli" })).toBeInTheDocument();
    second.unmount();

    const third = await renderApp({ route: "/models/catalog?compat=1", mode: "developer" });
    await waitFor(() => expect(location.hash).toBe("#/models/explore?compat=1"));
    expect(screen.getByRole("heading", { name: "Catalogo consigliato" })).toBeInTheDocument();
    third.unmount();
  });

  it("defaults Apple phones and tablets to Explore with device picks active", async () => {
    const spy = vi.spyOn(platform, "isApplePhoneOrTablet").mockReturnValue(true);
    try {
      await renderApp({ route: "/models", mode: "developer" });
      expect(tab("Esplora")).toHaveAttribute("aria-selected", "true");
      expect(await screen.findByRole("heading", { name: "Galleria dei modelli" })).toBeInTheDocument();
      expect(screen.getByRole("button", { name: "Per questo dispositivo" })).toHaveAttribute("aria-pressed", "true");
    } finally {
      spy.mockRestore();
    }
  });

  it("deleting asks first, spells out what goes, can be cancelled, and then takes the model off the list", async () => {
    const { user } = await renderApp({ route: "/models", mode: "developer" });
    await user.click(screen.getByRole("button", { name: "Elimina Qwen3 0.6B" }));
    const dialog = await screen.findByRole("dialog", { name: "Elimina il modello" });
    expect(within(dialog).getByText("Qwen3 0.6B")).toBeInTheDocument();
    expect(within(dialog).getByText("Spazio liberato")).toBeInTheDocument();
    // The focus starts on the safe choice.
    await waitFor(() => expect(document.activeElement).toBe(within(dialog).getByRole("button", { name: "Annulla" })));
    await user.click(within(dialog).getByRole("button", { name: "Annulla" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(screen.getByRole("heading", { name: "Qwen3 0.6B", level: 3 })).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Elimina Qwen3 0.6B" }));
    await user.click(
      within(await screen.findByRole("dialog", { name: "Elimina il modello" })).getByRole("button", {
        name: "Elimina dal disco",
      }),
    );
    await waitFor(() => expect(screen.queryByRole("heading", { name: "Qwen3 0.6B", level: 3 })).toBeNull());
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("a download from Explore shows up as a meter in the Download tab", async () => {
    const { user } = await renderApp({ route: "/models/explore", mode: "developer" });
    await user.click(screen.getByRole("button", { name: "Scarica 256 MB" }));
    await user.click(tab(/^Download/));
    const meter = await screen.findByRole("meter", { name: /^Avanzamento di / }, { timeout: 10_000 });
    expect(meter).toHaveAttribute("aria-valuemin", "0");
    expect(meter).toHaveAttribute("aria-valuemax");
  });

  it("clicking Set token on a failed GalleryCard opens ProviderAuthDialog for hf and saves credentials", async () => {
    const api = new MockTransport();
    api.pullModel = async () => {
      throw new ApiError(403, "Repository gated: serve un token Hugging Face");
    };
    const authSpy = vi.spyOn(api, "setProviderAuth");

    const { user } = await renderApp({ route: "/models/gallery", mode: "developer", api });
    const downloadBtns = await screen.findAllByRole("button", { name: /^Scarica/ });
    await user.click(downloadBtns[0]);

    const setTokenBtn = await screen.findByRole("button", { name: "Imposta token" });
    await user.click(setTokenBtn);

    const dialog = await screen.findByRole("dialog", { name: "Accesso a Hugging Face" });
    const tokenInput = within(dialog).getByLabelText("Token di accesso");
    await user.type(tokenInput, "hf_test_gallery_token");
    await user.click(within(dialog).getByRole("button", { name: "Salva" }));

    await waitFor(() => expect(authSpy).toHaveBeenCalledWith("hf", "hf_test_gallery_token", undefined));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("opens UseInProfileDialog directly from an installed CatalogCard in desktop Curated Explore", async () => {
    const { user } = await renderApp({ route: "/models/explore", mode: "developer" });
    const card = await screen.findByRole("article", { name: "Qwen3.5 35B-A3B" });
    expect(within(card).getByText("Installato")).toBeInTheDocument();
    await user.click(within(card).getByRole("button", { name: "Usa nel profilo" }));

    const dialog = await screen.findByRole("dialog", { name: "Usa nel profilo" });
    expect(within(dialog).getByText("Qwen3.5 35B-A3B Instruct")).toBeInTheDocument();
    await user.click(within(dialog).getByRole("button", { name: "Annulla" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("renders Use in a profile for an installed variant inside VariantsDrawer and opens UseInProfileDialog", async () => {
    const api = new MockTransport();
    const baseDetail = api.remoteModel.bind(api);
    api.remoteModel = async (provider, model, revision) => {
      const detail = await baseDetail(provider, model, revision);
      const localList = await api.models();
      const target = localList[0];
      return {
        ...detail,
        variants: detail.variants.map((v, idx) =>
          idx === 0
            ? {
                ...v,
                installed: true,
                quant: target.quant,
                files: [
                  {
                    path: target.path ?? "qwen3.5-35b-a3b-q4_k_m.gguf",
                    size_bytes: target.size_bytes,
                    role: "weights",
                  },
                ],
              }
            : v,
        ),
      };
    };

    const { user } = await renderApp({ route: "/models/explore?source=providers", mode: "developer", api });
    const variantBtns = await screen.findAllByRole("button", { name: /^Varianti/ });
    const openBtn = variantBtns.find((b) => !/Llama-3\.2/i.test(b.getAttribute("aria-label") ?? "")) ?? variantBtns[1];
    await user.click(openBtn);

    const drawer = await screen.findByRole("dialog");
    expect(await within(drawer).findByText("Installata")).toBeInTheDocument();
    await user.click(within(drawer).getByRole("button", { name: "Usa nel profilo" }));

    const useDialog = await screen.findByRole("dialog", { name: "Usa nel profilo" });
    expect(useDialog).toBeInTheDocument();
  });

  it("navigates to /models/installed from DownloadCard even on iPhone/iPad while bare /models stays on Explore", async () => {
    const spy = vi.spyOn(platform, "isApplePhoneOrTablet").mockReturnValue(true);
    const api = new MockTransport();
    api.downloads = async () => [
      {
        id: "dl-done",
        model_id: "qwen3.5-35b-a3b",
        file: "Qwen3.5-35B-A3B-Q4_K_M.gguf",
        received: 1024,
        total: 1024,
        status: "done",
        provider: "catalog",
        model_ref: "Qwen/Qwen3.5-35B-A3B-GGUF",
        variant: "Q4_K_M",
        files_total: 1,
        files_done: 1,
        speed_bps: 0,
        dest: "~/.aiw/models/hf/Qwen/Qwen3.5-35B-A3B-GGUF",
      },
    ];

    try {
      const { user } = await renderApp({ route: "/models/downloads", mode: "developer", api });
      await user.click(await screen.findByRole("button", { name: "Vedi tra gli installati" }));
      await waitFor(() => expect(location.hash).toBe("#/models/installed"));
      expect(tab(/^Disponibili qui/)).toHaveAttribute("aria-selected", "true");
      expect(await screen.findByRole("heading", { name: "Modelli installati" })).toBeInTheDocument();
    } finally {
      spy.mockRestore();
    }
  });

  it("renders fully localized English model count text in InstalledTab without Italian words", async () => {
    const api = new MockTransport();
    await api.setConfig("global", "ui.language", "en");
    await setLanguageSetting("en");
    try {
      const { user } = await renderApp({ route: "/models/installed", mode: "developer", api });
      const countEl = await screen.findByText(/models · .* in the AIW folder/);
      expect(countEl.textContent).not.toMatch(/modelli/i);

      await user.type(search(), "whisper");
      await waitFor(() => {
        const filteredEl = screen.getByText(/1 of \d+ models · .* in the AIW folder/);
        expect(filteredEl.textContent).not.toMatch(/modelli/i);
      });
    } finally {
      await api.setConfig("global", "ui.language", "it");
      await setLanguageSetting("it");
    }
  });
});
