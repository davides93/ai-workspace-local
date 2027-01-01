import { screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { MockTransport } from "../../shared/api/mock";
import { renderApp } from "../../test-utils/render";

// The Settings page (Developer mode: the simple interface has the chat only). Its end-to-end flows are in e2e/flows/settings.spec.ts;
// here the controls one by one, against the demo configuration.
const group = (name: string) => screen.getByRole("group", { name });

describe("Settings view", () => {
  it("is the page of the configuration, in sections, with the layer to write in", async () => {
    await renderApp({ route: "/settings", mode: "developer" });
    expect(screen.getByRole("heading", { name: "Impostazioni", level: 1 })).toBeInTheDocument();
    for (const name of ["Agenti", "Sicurezza e rete", "Voce", "Backup e diagnostica"])
      expect(screen.getByRole("heading", { name, level: 2 })).toBeInTheDocument();
    // Panel-owned ui.* and privacy.* keys are not duplicated in lower schema sections.
    expect(screen.queryByRole("heading", { name: "Interfaccia", level: 2 })).toBeNull();
    expect(screen.getAllByRole("group", { name: "Tema" })).toHaveLength(1);
    expect(screen.getAllByRole("group", { name: "Modalità dell'interfaccia" })).toHaveLength(1);
    expect(screen.getAllByRole("group", { name: "Lingua" })).toHaveLength(1);
    expect(screen.queryByText("Consenti modelli remoti o cloud")).toBeNull();
    expect(screen.queryByText("Mascheramento privacy per il cloud")).toBeNull();
    expect(screen.queryByText("Immagini verso modelli cloud")).toBeNull();
    const layers = group("Strato in cui scrivere");
    expect(
      within(layers)
        .getAllByRole("button")
        .map((b) => b.textContent),
    ).toEqual(["globale", "device", "workspace"]);
  });

  it("renders Theme, Interface mode, Language, and Privacy once in Simple mode and hides developer-only controls", async () => {
    await renderApp({ route: "/settings", mode: "simple" });
    expect(screen.getByRole("heading", { name: "Impostazioni", level: 1 })).toBeInTheDocument();
    expect(screen.getAllByRole("group", { name: "Tema" })).toHaveLength(1);
    expect(screen.getAllByRole("group", { name: "Modalità dell'interfaccia" })).toHaveLength(1);
    expect(screen.getAllByRole("group", { name: "Lingua" })).toHaveLength(1);
    expect(await screen.findByTestId("privacy-panel")).toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "Interfaccia", level: 2 })).toBeNull();
    // Developer-only controls are hidden in Simple mode.
    expect(screen.queryByRole("region", { name: "Account di posta (IMAP)" })).toBeNull();
    expect(screen.queryByText("Scarica automaticamente i modelli locali dopo (minuti)")).toBeNull();
    // Everyday Simple-mode settings remain visible, with what the chosen search engine needs to work.
    expect(screen.getByText("Motore della ricerca web")).toBeInTheDocument();
    expect(screen.getByText("Indirizzo di SearXNG")).toBeInTheDocument();
    expect(screen.getByText("Chiave di Brave Search")).toBeInTheDocument();
  });

  it("keeps the IMAP accounts in Simple mode when there are some", async () => {
    const api = new MockTransport();
    vi.spyOn(api, "mailAccounts").mockResolvedValue([
      { id: "a1", host: "imap.example.org", port: 993, username: "me", password: "", folders: ["INBOX"] },
    ]);
    const { user } = await renderApp({ route: "/settings", mode: "simple", api });
    expect(await screen.findByRole("region", { name: "Account di posta (IMAP)" })).toBeVisible();
    await user.type(screen.getByRole("searchbox"), "imap");
    expect(screen.getByRole("region", { name: "Account di posta (IMAP)" })).toBeVisible();
  });

  it("does not lose an unsaved IMAP account when the interface becomes Simple", async () => {
    const { user } = await renderApp({ route: "/settings", mode: "developer" });
    await user.click(await screen.findByRole("button", { name: "Aggiungi un account" }));
    await user.type(screen.getByLabelText("Server IMAP"), "imap.example.org");
    await user.click(within(group("Modalità dell'interfaccia")).getByRole("button", { name: "Semplice" }));
    await waitFor(() =>
      expect(within(screen.getByRole("navigation", { name: "Sezioni" })).getAllByRole("link")).toHaveLength(5),
    );
    expect(screen.getByLabelText("Server IMAP")).toHaveValue("imap.example.org");
  });

  it("the interface mode is a choice that saves at once; «Semplice» stays on Settings and reduces the rail to five sections", async () => {
    const { user, api } = await renderApp({ route: "/settings", mode: "developer" });
    const save = vi.spyOn(api, "setConfig");
    const mode = group("Modalità dell'interfaccia");
    expect(within(mode).getByRole("button", { name: "Sviluppatore" })).toHaveAttribute("aria-pressed", "true");
    await user.click(within(mode).getByRole("button", { name: "Semplice" }));
    await waitFor(() => expect(save).toHaveBeenCalledWith("global", "ui.mode", "simple"));
    expect(location.hash).toBe("#/settings");
    // Settings stays open and the rail shows the 5 simple sections.
    await waitFor(() =>
      expect(within(screen.getByRole("navigation", { name: "Sezioni" })).getAllByRole("link")).toHaveLength(5),
    );
    expect(screen.getByRole("heading", { name: "Impostazioni", level: 1 })).toBeInTheDocument();
  });

  it("«Strict offline mode» turns off cloud routing, web search and update checks together, and says what it does not stop", async () => {
    const { user, api } = await renderApp({ route: "/settings", mode: "developer" });
    const save = vi.spyOn(api, "setConfig");
    const panel = await screen.findByTestId("privacy-panel");
    expect(within(panel).getByText("Offline rigorosa: spenta")).toBeInTheDocument();
    expect(within(panel).getByText(/Non blocca: il download dei modelli/)).toBeInTheDocument();
    await user.click(within(panel).getByRole("switch", { name: "Modalità offline rigorosa" }));
    await waitFor(() => expect(save).toHaveBeenCalledWith("global", "routing.mode", "local_only"));
    expect(save).toHaveBeenCalledWith("global", "privacy.allow_cloud_models", false);
    expect(save).toHaveBeenCalledWith("global", "search.provider", "off");
    expect(save).toHaveBeenCalledWith("global", "update.auto_check", false);
    expect(save).toHaveBeenCalledWith("global", "update.auto_download", false);
    await waitFor(() =>
      expect(within(screen.getByTestId("privacy-panel")).getByText("Offline rigorosa: attiva")).toBeInTheDocument(),
    );
  });

  it("cloud masking and cloud image policy segmented controls persist workspace defaults", async () => {
    const { user, api } = await renderApp({ route: "/settings", mode: "developer" });
    const save = vi.spyOn(api, "setConfig");
    const panel = await screen.findByTestId("privacy-panel");
    const maskingGroup = within(panel).getByRole("group", { name: "Mascheramento cloud" });
    const imagesGroup = within(panel).getByRole("group", { name: "Immagini verso il cloud" });
    expect(within(maskingGroup).getByRole("button", { name: "Maschera" })).toHaveAttribute("aria-pressed", "true");
    expect(within(imagesGroup).getByRole("button", { name: "Chiedi" })).toHaveAttribute("aria-pressed", "true");

    await user.click(within(maskingGroup).getByRole("button", { name: "Rigoroso" }));
    await waitFor(() => expect(save).toHaveBeenCalledWith("global", "privacy.cloud_masking_mode", "strict"));

    await user.click(within(imagesGroup).getByRole("button", { name: "Rimuovi" }));
    await waitFor(() => expect(save).toHaveBeenCalledWith("global", "privacy.cloud_image_policy", "strip"));

    // Turning text masking off keeps image policy independent and selectable.
    await user.click(within(maskingGroup).getByRole("button", { name: "Spento" }));
    await waitFor(() => expect(save).toHaveBeenCalledWith("global", "privacy.cloud_masking_mode", "off"));
    await user.click(within(imagesGroup).getByRole("button", { name: "Blocca" }));
    await waitFor(() => expect(save).toHaveBeenCalledWith("global", "privacy.cloud_image_policy", "block"));
  });

  it("the theme is a choice that applies at once and is kept on the device", async () => {
    const { user } = await renderApp({ route: "/settings", mode: "developer" });
    const theme = group("Tema");
    await user.click(within(theme).getByRole("button", { name: "Scuro" }));
    await waitFor(() => expect(document.documentElement.getAttribute("data-theme")).toBe("dark"));
    expect(within(theme).getByRole("button", { name: "Scuro" })).toHaveAttribute("aria-pressed", "true");
    expect(within(theme).getByRole("button", { name: "Chiaro" })).toHaveAttribute("aria-pressed", "false");
    await user.click(within(theme).getByRole("button", { name: "Chiaro" }));
    await waitFor(() => expect(document.documentElement.getAttribute("data-theme")).toBe("light"));
  });

  it("the language changes the words and <html lang> of the page, nothing else", async () => {
    const { user } = await renderApp({ route: "/settings", mode: "developer" });
    expect(document.documentElement.lang).toBe("it");
    await user.click(within(group("Lingua")).getByRole("button", { name: "English" }));
    expect(await screen.findByRole("heading", { name: "Settings", level: 1 })).toBeInTheDocument();
    expect(document.documentElement.lang).toBe("en");
    expect(within(group("Language")).getByRole("button", { name: "English" })).toHaveAttribute("aria-pressed", "true");
    expect(
      within(screen.getByRole("navigation", { name: "Sections" })).getByRole("link", { name: "Home" }),
    ).toBeInTheDocument();
    // Layer selector and server-provided schema titles/descriptions switch to English.
    expect(
      within(group("Layer to write to"))
        .getAllByRole("button")
        .map((b) => b.textContent),
    ).toEqual(["global", "device", "workspace"]);
    expect(await screen.findByText("Default agent")).toBeInTheDocument();
    // Searching by English words matches the localized schema.
    const search = screen.getByRole("searchbox");
    await user.type(search, "default agent");
    expect(await screen.findByText("Default agent")).toBeInTheDocument();
    await user.clear(search);
    // And back.
    await user.click(within(group("Language")).getByRole("button", { name: "Italiano" }));
    expect(await screen.findByRole("heading", { name: "Impostazioni", level: 1 })).toBeInTheDocument();
    expect(await screen.findByText("Agente predefinito")).toBeInTheDocument();
  });

  it("a number is saved with Enter, in the layer that is selected, and can be put back to the default", async () => {
    const { user, api } = await renderApp({ route: "/settings", mode: "developer" });
    const save = vi.spyOn(api, "setConfig");
    const field = screen.getByLabelText(/^Budget di turni per run/);
    await user.clear(field);
    await user.type(field, "12{Enter}");
    await waitFor(() => expect(save).toHaveBeenCalledTimes(1));
    expect(save).toHaveBeenCalledWith("global", "agents.budget.max_turns", 12);
    const reset = await screen.findByRole("button", {
      name: /^Ripristina Budget di turni per run.* nello strato globale$/,
    });
    expect(field).toHaveValue("12");
    await user.click(reset);
    // The button stays, off, when the layer no longer has its own value.
    await waitFor(() =>
      expect(screen.getByRole("button", { name: /^Ripristina Budget di turni per run/ })).toBeDisabled(),
    );
    expect(save).toHaveBeenLastCalledWith("global", "agents.budget.max_turns", null);
  });

  it("a value that is not a number is not sent", async () => {
    const { user, api } = await renderApp({ route: "/settings", mode: "developer" });
    const save = vi.spyOn(api, "setConfig");
    const field = screen.getByLabelText(/^Budget di turni per run/);
    await user.clear(field);
    await user.type(field, "molti{Enter}");
    await new Promise((r) => setTimeout(r, 50));
    expect(save).not.toHaveBeenCalled();
  });

  it("a refused save says why, stores nothing and keeps what was typed so it can be corrected", async () => {
    const api = new MockTransport();
    const { user } = await renderApp({ route: "/settings", mode: "developer", api });
    vi.spyOn(api, "setConfig").mockRejectedValue(new Error("configurazione bloccata"));
    const field = screen.getByLabelText(/^Tempo massimo per run/);
    const stored = (await api.config()).effective["agents.budget.max_seconds"];
    await user.clear(field);
    await user.type(field, "99{Enter}");
    expect(await screen.findByText(/configurazione bloccata/, { selector: ".toast-text" })).toBeInTheDocument();
    expect((await api.config()).effective["agents.budget.max_seconds"]).toBe(stored);
    expect(screen.getByLabelText(/^Tempo massimo per run/)).toHaveValue("99");
  });

  it("the backup is made on request and the page says so", async () => {
    const { user } = await renderApp({ route: "/settings", mode: "developer" });
    // The download itself is the browser's: an anchor with a `download` name is clicked.
    const click = vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(() => {});
    await user.click(screen.getByRole("button", { name: "Crea e scarica il backup" }));
    expect(await screen.findByText(/Backup creato/, undefined, { timeout: 5000 })).toBeInTheDocument();
    expect(click).toHaveBeenCalled();
  });

  it("places #set-search above top-level panels and filters top-level panels with live counts", async () => {
    const { user } = await renderApp({ route: "/settings", mode: "developer" });
    const search = screen.getByRole("searchbox");
    expect(search).toHaveAttribute("id", "set-search");

    const modeGroup = group("Modalità dell'interfaccia");
    const langGroup = group("Lingua");
    const privacyPanel = await screen.findByTestId("privacy-panel");
    const updatesHeading = screen.getByRole("heading", { name: "Aggiornamenti", level: 2 });
    const backupHeading = screen.getByRole("heading", { name: "Backup e diagnostica", level: 2 });

    for (const target of [modeGroup, langGroup, privacyPanel, updatesHeading, backupHeading]) {
      expect(search.compareDocumentPosition(target) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    }

    // Fixed-scope badges on Updates and Backup panels.
    expect(screen.getByText("Solo dispositivo")).toBeInTheDocument();
    expect(screen.getByText("Dati locali")).toBeInTheDocument();

    // Filtering by top-level panel terms shows the matching panel and hides unrelated ones.
    await user.type(search, "backup");
    expect(screen.getByRole("heading", { name: "Backup e diagnostica", level: 2 })).toBeInTheDocument();
    expect(screen.queryByTestId("privacy-panel")).not.toBeInTheDocument();
    expect(screen.getByTestId("settings-search-count")).toHaveTextContent(/1 risultat/);

    await user.clear(search);
    await user.type(search, "privacy");
    expect(screen.getByTestId("privacy-panel")).toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "Backup e diagnostica", level: 2 })).not.toBeInTheDocument();

    await user.clear(search);
    await user.type(search, "update");
    expect(screen.getByRole("heading", { name: "Aggiornamenti", level: 2 })).toBeInTheDocument();

    await user.clear(search);
    await user.type(search, "language");
    expect(group("Lingua")).toBeInTheDocument();

    // Unmatched query shows empty state.
    await user.clear(search);
    await user.type(search, "zzzz-nonexistent-setting");
    expect(screen.getByTestId("settings-search-count")).toHaveTextContent("Nessuna impostazione corrisponde");
    expect(screen.getByRole("button", { name: "Cancella la ricerca" })).toBeInTheDocument();
  });

  it("keeps MailAccountsEditor and VoiceBlock visible during search and preserves dirty mail edits when hidden", async () => {
    const { user } = await renderApp({ route: "/settings", mode: "developer" });
    const search = screen.getByRole("searchbox");

    // Searching "imap" or "mail" keeps MailAccountsEditor visible.
    await user.type(search, "imap");
    const mailSection = screen.getByRole("region", { name: "Account di posta (IMAP)" });
    expect(mailSection).toBeVisible();

    // Searching "voice" keeps VoiceBlock visible.
    await user.clear(search);
    await user.type(search, "voice");
    expect(await screen.findByTestId("voice-block")).toBeVisible();

    // Make MailAccountsEditor dirty, then filter it out with an unrelated search query.
    await user.clear(search);
    await user.click(screen.getByRole("button", { name: "Aggiungi un account" }));
    const hostInput = screen.getByLabelText("Server IMAP");
    await user.type(hostInput, "imap.example.org");

    await user.type(search, "backup");
    expect(screen.getByText(/modifiche non salvate negli account di posta/i)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Mostra sezione" }));
    expect(screen.getByLabelText("Server IMAP")).toHaveValue("imap.example.org");
  });

  it("writes PrivacyPanel, CloudPrivacyControls, Interface mode, and Language to the active LayerBar layer and shows override hints", async () => {
    const api = new MockTransport();
    const { user } = await renderApp({ route: "/settings", mode: "developer", api });
    const save = vi.spyOn(api, "setConfig");

    // Switch LayerBar target to "device".
    await user.click(within(group("Strato in cui scrivere")).getByRole("button", { name: "device" }));

    // Strict offline mode writes to "device".
    const panel = await screen.findByTestId("privacy-panel");
    expect(within(panel).getByText("Scrive in device")).toBeInTheDocument();
    const offlineSwitch = within(panel).getByRole("switch", { name: "Modalità offline rigorosa" });
    const wasOn = offlineSwitch.getAttribute("aria-checked") === "true";
    await user.click(offlineSwitch);
    await waitFor(() => expect(save).toHaveBeenCalledWith("device", "privacy.allow_cloud_models", wasOn));
    if (!wasOn) {
      expect(save).toHaveBeenCalledWith("device", "routing.mode", "local_only");
    }

    // Cloud masking and Cloud images write to "device".
    const maskingGroup = within(panel).getByRole("group", { name: "Mascheramento cloud" });
    const strictBtn = within(maskingGroup).getByRole("button", { name: "Rigoroso" });
    const nextMasking = strictBtn.getAttribute("aria-pressed") === "true" ? "Maschera" : "Rigoroso";
    const nextMaskingVal = nextMasking === "Rigoroso" ? "strict" : "mask";
    await user.click(within(maskingGroup).getByRole("button", { name: nextMasking }));
    await waitFor(() => expect(save).toHaveBeenCalledWith("device", "privacy.cloud_masking_mode", nextMaskingVal));

    const imagesGroup = within(panel).getByRole("group", { name: "Immagini verso il cloud" });
    const stripBtn = within(imagesGroup).getByRole("button", { name: "Rimuovi" });
    const nextImages = stripBtn.getAttribute("aria-pressed") === "true" ? "Chiedi" : "Rimuovi";
    const nextImagesVal = nextImages === "Rimuovi" ? "strip" : "ask";
    await user.click(within(imagesGroup).getByRole("button", { name: nextImages }));
    await waitFor(() => expect(save).toHaveBeenCalledWith("device", "privacy.cloud_image_policy", nextImagesVal));

    // Language writes to "device".
    await user.click(within(group("Lingua")).getByRole("button", { name: "English" }));
    await waitFor(() => expect(save).toHaveBeenCalledWith("device", "ui.language", "en"));

    // Switch back to "global": device now overrides those keys, so override hints appear.
    await user.click(within(group("Layer to write to")).getByRole("button", { name: "global" }));
    const updatedPanel = screen.getByTestId("privacy-panel");
    expect(within(updatedPanel).getByText(/overrides one or more settings/i)).toBeInTheDocument();

    // Restore Italian in "device" (winning layer) so subsequent tests start cleanly.
    await user.click(within(group("Layer to write to")).getByRole("button", { name: "device" }));
    await user.click(within(group("Language")).getByRole("button", { name: "Italiano" }));
    await screen.findByRole("heading", { name: "Impostazioni", level: 1 });
  });
});
