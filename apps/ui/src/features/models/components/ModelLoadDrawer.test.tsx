import { screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import type { LocalModel } from "../../../shared/api/types";
import { renderApp, renderIn } from "../../../test-utils/render";
import { InstalledCard } from "./InstalledCard";

/** The named fieldset of «Flash Attention»: the segmented control inside it has the same name. */
const flashFieldset = (drawer: HTMLElement) =>
  within(drawer)
    .getAllByRole("group", { name: "Flash Attention" })
    .find((el) => el.tagName === "FIELDSET") as HTMLElement;

describe("Per-model load settings", () => {
  it("opens the Load settings drawer, saves custom defaults, displays the badge, and resets to defaults", async () => {
    const { user } = await renderApp({ route: "/models", mode: "developer" });
    const card = screen.getByRole("article", { name: "Qwen3.5 35B-A3B Instruct" });

    // Initially no custom load badge
    expect(within(card).queryByText("Caricamento personalizzato")).toBeNull();

    // Open the Load settings drawer
    await user.click(within(card).getByRole("button", { name: "Impostazioni di caricamento" }));
    const drawer = await screen.findByRole("dialog", { name: "Impostazioni di caricamento" });

    // Pick 16K context preset, set GPU layers = 24, enable Flash Attention, choose q8_0, threads = 8
    await user.click(within(drawer).getByRole("button", { name: "16K" }));
    expect(within(drawer).getByLabelText("Lunghezza contesto")).toHaveValue(16384);

    const gpuInput = document.getElementById("ml-gpu") as HTMLInputElement;
    await user.clear(gpuInput);
    await user.type(gpuInput, "24");

    const flashGroup = flashFieldset(drawer);
    await user.click(within(flashGroup).getByRole("button", { name: "Attivo" }));
    await user.selectOptions(document.getElementById("ml-cache-type") as HTMLSelectElement, "q8_0");

    const threadsInput = document.getElementById("ml-threads") as HTMLInputElement;
    await user.clear(threadsInput);
    await user.type(threadsInput, "8");

    await user.click(within(drawer).getByRole("button", { name: "Salva predefiniti" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());

    // Badge now appears on the card
    await waitFor(() => expect(within(card).getByText("Caricamento personalizzato")).toBeInTheDocument());

    // Reopen drawer and verify values persisted, then reset to defaults
    await user.click(within(card).getByRole("button", { name: "Impostazioni di caricamento" }));
    const reopened = await screen.findByRole("dialog", { name: "Impostazioni di caricamento" });
    expect(within(reopened).getByLabelText("Lunghezza contesto")).toHaveValue(16384);
    expect(document.getElementById("ml-gpu")).toHaveValue(24);
    const reopenedFlash = flashFieldset(reopened);
    expect(within(reopenedFlash).getByRole("button", { name: "Attivo" })).toHaveAttribute("aria-pressed", "true");
    expect(document.getElementById("ml-cache-type")).toHaveValue("q8_0");
    expect(document.getElementById("ml-threads")).toHaveValue(8);

    await user.click(within(reopened).getByRole("button", { name: "Ripristina predefiniti" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    await waitFor(() => expect(within(card).queryByText("Caricamento personalizzato")).toBeNull());
  });

  it("accepts context lengths up to the server's limit of 1,048,576", async () => {
    const { user } = await renderApp({ route: "/models", mode: "developer" });
    const card = screen.getByRole("article", { name: "Qwen3.5 35B-A3B Instruct" });
    const open = async () => {
      await user.click(within(card).getByRole("button", { name: "Impostazioni di caricamento" }));
      return screen.findByRole("dialog", { name: "Impostazioni di caricamento" });
    };
    const drawer = await open();
    const ctx = within(drawer).getByLabelText("Lunghezza contesto");
    const save = within(drawer).getByRole("button", { name: "Salva predefiniti" });

    await user.type(ctx, "1048577");
    expect(save).toBeDisabled();
    expect(within(drawer).getByText("La lunghezza del contesto deve essere tra 512 e 1.048.576.")).toBeInTheDocument();

    await user.clear(ctx);
    await user.type(ctx, "1048576");
    expect(save).toBeEnabled();
    await user.click(save);
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());

    // The stored value is the one typed, not a smaller one.
    await waitFor(() => expect(within(card).getByText("Caricamento personalizzato")).toBeInTheDocument());
    const reopened = await open();
    expect(within(reopened).getByLabelText("Lunghezza contesto")).toHaveValue(1048576);
    await user.click(within(reopened).getByRole("button", { name: "Ripristina predefiniti" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("hides Load settings button and Custom load badge for system models", () => {
    const systemModel: LocalModel = {
      id: "apple-fm",
      name: "Apple Foundation",
      format: "system",
      size_bytes: 0,
      capabilities: ["chat"],
      runtimes: ["apple-foundation"],
      runtime_compat: [{ id: "apple-foundation", name: "Apple Foundation", available: true, reason: "" }],
      origin: "system",
      removable: false,
      fit: "great",
      fit_detail: "OK",
      load_config: { ctx_size: 4096 },
    };
    renderIn(<InstalledCard model={systemModel} onUse={() => {}} onLoadSettings={() => {}} onDelete={() => {}} />);
    expect(screen.queryByRole("button", { name: "Impostazioni di caricamento" })).toBeNull();
    expect(screen.queryByText("Caricamento personalizzato")).toBeNull();
  });

  it("exposes localized GPU slider aria-valuetext, error linkage, and tri-state Flash Attention Segmented options", async () => {
    const { user } = await renderApp({ route: "/models", mode: "developer" });
    const card = screen.getByRole("article", { name: "Qwen3.5 35B-A3B Instruct" });
    await user.click(within(card).getByRole("button", { name: "Impostazioni di caricamento" }));
    const drawer = await screen.findByRole("dialog", { name: "Impostazioni di caricamento" });

    // With no value the slider rests on -1 but announces the runtime default, and links its hint
    const gpuSlider = within(drawer).getByRole("slider", { name: "Layer su GPU" });
    const gpuHint = within(drawer).getByText(
      "0 = solo CPU, -1 = tutti i layer su GPU, oppure un numero specifico di layer.",
    );
    expect(gpuSlider).toHaveAttribute("aria-valuetext", "Predefinito del runtime");
    expect(gpuSlider).toHaveAttribute("aria-describedby", gpuHint.id);
    expect(gpuSlider).not.toHaveAttribute("aria-invalid");

    // Setting an out-of-range GPU value links the error alert and marks slider invalid
    const gpuInput = document.getElementById("ml-gpu") as HTMLInputElement;
    await user.type(gpuInput, "-1");
    expect(gpuSlider).toHaveAttribute("aria-valuetext", "Automatico (tutti i layer su GPU)");
    await user.clear(gpuInput);
    await user.type(gpuInput, "1500");
    const gpuError = within(drawer).getByRole("alert");
    expect(gpuSlider).toHaveAttribute("aria-invalid", "true");
    expect(gpuSlider).toHaveAttribute("aria-describedby", `${gpuError.id} ${gpuHint.id}`);

    // Setting a valid numeric layer count updates aria-valuetext to the number
    await user.clear(gpuInput);
    await user.type(gpuInput, "32");
    expect(gpuSlider).toHaveAttribute("aria-valuetext", "32");
    expect(gpuSlider).not.toHaveAttribute("aria-invalid");

    // Flash Attention exposes all three states (default, on, off) and links its hint
    const flashGroup = flashFieldset(drawer);
    const flashHint = within(drawer).getByText(
      "Riduce l'uso di VRAM e velocizza i prompt lunghi sulle GPU supportate.",
    );
    expect(flashGroup.querySelector("legend")).toHaveTextContent("Flash Attention");
    expect(flashGroup).toHaveAttribute("aria-describedby", flashHint.id);
    // No label that points at nothing: the only named control is the group.
    expect(drawer.querySelectorAll("label:not([for])")).toHaveLength(0);

    const defaultBtn = within(flashGroup).getByRole("button", { name: "Predefinito (runtime)" });
    const onBtn = within(flashGroup).getByRole("button", { name: "Attivo" });
    const offBtn = within(flashGroup).getByRole("button", { name: "Disattivo" });
    expect(defaultBtn).toHaveAttribute("aria-pressed", "true");
    expect(onBtn).toHaveAttribute("aria-pressed", "false");
    expect(offBtn).toHaveAttribute("aria-pressed", "false");

    await user.click(offBtn);
    expect(offBtn).toHaveAttribute("aria-pressed", "true");
    expect(defaultBtn).toHaveAttribute("aria-pressed", "false");

    await user.click(defaultBtn);
    expect(defaultBtn).toHaveAttribute("aria-pressed", "true");
    expect(offBtn).toHaveAttribute("aria-pressed", "false");
  });
});
