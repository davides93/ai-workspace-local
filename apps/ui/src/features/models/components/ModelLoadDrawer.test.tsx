import { screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import type { LocalModel } from "../../../shared/api/types";
import { renderApp, renderIn } from "../../../test-utils/render";
import { InstalledCard } from "./InstalledCard";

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

    await user.click(within(drawer).getByRole("switch", { name: "Flash Attention" }));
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
    expect(within(reopened).getByRole("switch", { name: "Flash Attention" })).toHaveAttribute("aria-checked", "true");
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
});
