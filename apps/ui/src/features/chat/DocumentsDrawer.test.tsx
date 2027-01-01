import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { MockTransport } from "../../shared/api/mock";
import { renderApp } from "../../test-utils/render";

const box = () => screen.getByRole("textbox", { name: "Messaggio" });

describe("Simple-mode DocumentsDrawer, composer knowledge picker, and MoreSheet PrivacyPanel", () => {
  it("opens DocumentsDrawer from composer button, MoreSheet, and # popover; supports collection creation, upload, search, and embedding CTA without /models link", async () => {
    const api = new MockTransport();
    const { user } = await renderApp({ route: "/chat/ses_pdf", mode: "simple", api });

    // 1. Open from composer knowledge button -> Manage documents -> DocumentsDrawer
    const kbBtn = screen.getByRole("button", { name: "Allega documenti" });
    await user.click(kbBtn);
    const popover = await screen.findByRole("dialog", { name: "Scegli una raccolta" });
    expect(within(popover).getByRole("option", { name: /# Casa/ })).toBeInTheDocument();
    await user.click(within(popover).getByRole("button", { name: "Gestisci documenti" }));

    const drawer = await screen.findByRole("dialog", { name: "Documenti" });
    expect(await within(drawer).findByText("contratto-affitto.txt")).toBeInTheDocument();
    // Developer folder-path input must stay hidden in Simple mode.
    expect(within(drawer).queryByLabelText("Aggiungi una cartella o un file dal computer")).toBeNull();
    // No broken /models link in Simple mode.
    expect(within(drawer).queryByRole("link", { name: "Vai a Modelli" })).toBeNull();

    // 2. Create a new collection inside the drawer
    const newColInput = within(drawer).getByLabelText("Nuova raccolta");
    await user.type(newColInput, "Contratti");
    await user.click(within(drawer).getByRole("button", { name: "Crea" }));
    const colList = within(drawer).getByRole("list", { name: "Raccolte" });
    await waitFor(() => expect(within(colList).getByRole("button", { name: /Contratti/ })).toBeInTheDocument());

    // 3. Upload a file into the new collection
    const file = new File(["La caldaia ha una garanzia di cinque anni."], "garanzia.txt", { type: "text/plain" });
    const picker = within(drawer).getByTestId("kb-picker") as HTMLInputElement;
    fireEvent.change(picker, { target: { files: [file] } });
    expect(await within(drawer).findByText("garanzia.txt", {}, { timeout: 5000 })).toBeInTheDocument();

    // 4. Run a test search inside the drawer
    const searchInput = within(drawer).getByRole("searchbox", { name: "Cosa cerchi?" });
    await user.type(searchInput, "garanzia");
    await user.click(within(drawer).getByRole("button", { name: "Cerca" }));
    await waitFor(() => expect(within(drawer).getByText(/garanzia di cinque anni/)).toBeInTheDocument());

    // 5. Keyword-only banner button closes the drawer and seeds the composer
    await user.click(within(drawer).getByRole("button", { name: "Scarica modello" }));
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Documenti" })).toBeNull());
    expect(box()).toHaveValue("Scarica un modello di embedding per cercare nei miei documenti per significato");

    // 6. Open DocumentsDrawer from MoreSheet
    const sidebar = screen.getByRole("navigation", { name: "Elenco delle sessioni" }).closest("aside")!;
    await user.click(within(sidebar).getByRole("button", { name: /^Altro\b/ }));
    const more = await screen.findByRole("dialog", { name: "Strumenti rapidi" });
    await user.click(within(more).getByRole("button", { name: "Documenti" }));
    expect(await screen.findByRole("dialog", { name: "Documenti" })).toBeInTheDocument();
  }, 30_000);

  it("supports typing # to attach a collection chip, removing chips, and sending collection context in startRun", async () => {
    const api = new MockTransport();
    const startRun = vi.spyOn(api, "startRun").mockResolvedValue({ run_id: "run_kb_1" });
    vi.spyOn(api, "subscribeRun").mockImplementation((_id, onEvent) => {
      setTimeout(() => {
        onEvent({ type: "RUN_STARTED", threadId: "ses_pdf", runId: "run_kb_1" });
        onEvent({ type: "RUN_FINISHED", threadId: "ses_pdf", runId: "run_kb_1" });
      }, 0);
      return () => true;
    });

    const { user } = await renderApp({ route: "/chat/ses_pdf", mode: "simple", api });
    await user.clear(box());
    await user.type(box(), "#Ca");
    const popover = await screen.findByRole("dialog", { name: "Scegli una raccolta" });
    await user.click(within(popover).getByRole("option", { name: /# Casa/ }));

    // `#Ca` token is stripped and chip appears above the composer
    expect(box()).toHaveValue("");
    const chips = screen.getByRole("list", { name: "Raccolte selezionate" });
    expect(within(chips).getByText("# Casa")).toBeInTheDocument();

    // Remove and re-add via knowledge button
    await user.click(within(chips).getByRole("button", { name: "Rimuovi la raccolta Casa" }));
    expect(screen.queryByRole("list", { name: "Raccolte selezionate" })).toBeNull();

    await user.click(screen.getByRole("button", { name: "Allega documenti" }));
    const popover2 = await screen.findByRole("dialog", { name: "Scegli una raccolta" });
    await user.click(within(popover2).getByRole("option", { name: /# Casa/ }));
    expect(screen.getByRole("list", { name: "Raccolte selezionate" })).toBeInTheDocument();

    await user.type(box(), "Quanto costa l'affitto?{Enter}");
    await waitFor(() => expect(startRun).toHaveBeenCalledTimes(1));
    expect(startRun).toHaveBeenCalledWith("ses_pdf", "Quanto costa l'affitto?", undefined, "auto", undefined, [
      "kbk_demo_casa",
    ]);
  });

  it("enables the # popover, folder picker, multi-collection structured send, and /documents navigation in Developer mode", async () => {
    const api = new MockTransport();
    const second = await api.createKbCollection({ name: "Lavoro", description: "Documenti di lavoro" });
    const startRun = vi.spyOn(api, "startRun").mockResolvedValue({ run_id: "run_kb_dev" });
    vi.spyOn(api, "subscribeRun").mockImplementation((_id, onEvent) => {
      setTimeout(() => {
        onEvent({ type: "RUN_STARTED", threadId: "ses_pdf", runId: "run_kb_dev" });
        onEvent({ type: "RUN_FINISHED", threadId: "ses_pdf", runId: "run_kb_dev" });
      }, 0);
      return () => true;
    });

    const { user } = await renderApp({ route: "/chat/ses_pdf", mode: "developer", api });
    await user.clear(box());

    // Select first collection via `#` popover
    await user.type(box(), "#Ca");
    const popover = await screen.findByRole("dialog", { name: "Scegli una raccolta" });
    await user.click(within(popover).getByRole("option", { name: /# Casa/ }));

    // Select second collection via folder picker button
    await user.click(screen.getByRole("button", { name: "Allega documenti" }));
    const popover2 = await screen.findByRole("dialog", { name: "Scegli una raccolta" });
    await user.click(within(popover2).getByRole("option", { name: /# Lavoro/ }));

    const chips = screen.getByRole("list", { name: "Raccolte selezionate" });
    expect(within(chips).getByText("# Casa")).toBeInTheDocument();
    expect(within(chips).getByText("# Lavoro")).toBeInTheDocument();

    // Send prompt: input stays clean and both collection IDs are sent structurally
    await user.type(box(), "Confronta i due documenti{Enter}");
    await waitFor(() => expect(startRun).toHaveBeenCalledTimes(1));
    expect(startRun).toHaveBeenCalledWith("ses_pdf", "Confronta i due documenti", undefined, "auto", undefined, [
      "kbk_demo_casa",
      second.id,
    ]);

    // Manage documents navigates to /documents in Developer mode
    await user.click(screen.getByRole("button", { name: "Allega documenti" }));
    const popover3 = await screen.findByRole("dialog", { name: "Scegli una raccolta" });
    await user.click(within(popover3).getByRole("button", { name: "Gestisci documenti" }));
    expect(await screen.findByRole("heading", { level: 1, name: "Documenti" }, { timeout: 5000 })).toBeInTheDocument();
  });

  it("ChatEmpty 'Search my documents' opens DocumentsDrawer when archive is empty, and seeds composer + picker when documents exist", async () => {
    // Case A: documents exist (default demo has Casa with 3 docs)
    const apiWithDocs = new MockTransport();
    const { user, unmount } = await renderApp({ route: "/chat/ses_pdf", mode: "simple", api: apiWithDocs });
    await user.click(screen.getByRole("button", { name: "Nuova" }));
    await screen.findByRole("heading", { name: "Cosa vuoi fare?" });
    await user.click(screen.getByRole("button", { name: /Cerca nei miei documenti/ }));
    expect(box()).toHaveValue("Cerca nei miei documenti: ");
    expect(await screen.findByRole("dialog", { name: "Scegli una raccolta" })).toBeInTheDocument();
    unmount();

    // Case B: no saved documents exist
    const apiEmpty = new MockTransport();
    vi.spyOn(apiEmpty, "kbCollections").mockResolvedValue([]);
    const { user: user2 } = await renderApp({ route: "/chat/ses_pdf", mode: "simple", api: apiEmpty });
    await user2.click(screen.getByRole("button", { name: "Nuova" }));
    await screen.findByRole("heading", { name: "Cosa vuoi fare?" });
    await user2.click(screen.getByRole("button", { name: /Cerca nei miei documenti/ }));
    expect(await screen.findByRole("dialog", { name: "Documenti" })).toBeInTheDocument();
  });

  it("clicking the privacy indicator in the Simple composer footer opens MoreSheet with visible, interactive PrivacyPanel", async () => {
    const api = new MockTransport();
    const { user } = await renderApp({ route: "/chat/ses_pdf", mode: "simple", api });
    const footerPrivacy = await screen.findByRole("button", { name: "Privacy: Maschera · Immagini: Chiedi" });
    await user.click(footerPrivacy);

    const more = await screen.findByRole("dialog", { name: "Strumenti rapidi" });
    const privacy = within(more).getByTestId("privacy-panel");
    expect(privacy).toBeVisible();
    const toggle = within(privacy).getByRole("switch", { name: "Modalità offline rigorosa" });
    expect(toggle).toHaveAttribute("aria-checked", "false");
    await user.click(toggle);
    await waitFor(() => expect(toggle).toHaveAttribute("aria-checked", "true"));
  });

  it("ingests a web page URL inside Simple-mode DocumentsDrawer and attaches a webpage via #url in chat", async () => {
    const api = new MockTransport();
    const { user } = await renderApp({ route: "/chat/ses_pdf", mode: "simple", api });

    // 1. Open DocumentsDrawer and add a URL via the inline form
    await user.click(screen.getByRole("button", { name: "Allega documenti" }));
    const popover = await screen.findByRole("dialog", { name: "Scegli una raccolta" });
    await user.click(within(popover).getByRole("button", { name: "Gestisci documenti" }));

    const drawer = await screen.findByRole("dialog", { name: "Documenti" });
    const urlInput = await within(drawer).findByLabelText("Aggiungi pagina web");
    await user.type(urlInput, "https://docs.example.com/guide");
    await user.click(within(drawer).getByRole("button", { name: "Aggiungi URL" }));
    expect(
      await within(drawer).findByText(/https:\/\/docs\.example\.com\/guide/, {}, { timeout: 5000 }),
    ).toBeInTheDocument();

    // Close drawer
    await user.click(within(drawer).getByRole("button", { name: "Chiudi" }));
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Documenti" })).toBeNull());

    // 2. Attach a webpage inline via `#https://...` in the chat composer
    await user.clear(box());
    await user.type(box(), "Riassumi #https://docs.example.com/guide");
    const hashPopover = await screen.findByRole("dialog", { name: "Scegli una raccolta" });
    await user.click(within(hashPopover).getByRole("option", { name: /Allega pagina web/ }));

    expect(box()).toHaveValue("Riassumi ");
    const attList = await screen.findByRole("list", { name: "Allegati del messaggio" });
    const chipLabel = within(attList).getByText("Guide.txt");
    expect(chipLabel).toHaveAttribute("title", "Guide.txt — https://docs.example.com/guide");
    await user.click(within(attList).getByRole("button", { name: "Rimuovi l'allegato Guide.txt" }));
    expect(screen.queryByRole("list", { name: "Allegati del messaggio" })).toBeNull();
  }, 30_000);
});
