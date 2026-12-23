import { screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { MockTransport } from "../../shared/api/mock";
import { renderApp, renderIn } from "../../test-utils/render";
import { PromptLibraryDrawer } from "./components/PromptLibraryDrawer";

const composer = () => screen.getByRole("textbox", { name: "Messaggio" }) as HTMLTextAreaElement;

describe("Prompt library, slash commands, variable modal, and pinned starters", () => {
  it("opens the Prompt Library in Simple mode, creates a prompt with {{topic}}, and invokes it via / with variable validation", async () => {
    const api = new MockTransport();
    const startRun = vi.spyOn(api, "startRun");
    const { user } = await renderApp({ route: "/chat/ses_pdf", mode: "simple", api });

    const box = composer();
    await waitFor(() => expect(box).toBeEnabled());

    // Open Prompt Library drawer from composer toolbar.
    await user.click(screen.getByRole("button", { name: "Prompt" }));
    const drawer = await screen.findByLabelText("Libreria prompt");
    expect(within(drawer).getByText("/summarize")).toBeInTheDocument();

    // Create a new prompt with {{topic}}.
    await user.click(within(drawer).getByRole("button", { name: "Nuovo prompt" }));
    const dialog = await screen.findByRole("dialog", { name: "Nuovo prompt" });
    await user.type(within(dialog).getByLabelText(/Titolo/), "Brief di ricerca");
    await user.clear(within(dialog).getByLabelText(/Comando slash/));
    await user.type(within(dialog).getByLabelText(/Comando slash/), "research-brief");
    await user.type(within(dialog).getByLabelText(/Testo del prompt/), "Prepara un brief completo su {{{{topic}}.");
    await user.click(within(dialog).getByRole("button", { name: "Salva prompt" }));

    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Nuovo prompt" })).toBeNull());
    expect(await within(drawer).findByText("/research-brief")).toBeInTheDocument();

    // Type /research in the composer to open slash popover and select with Enter.
    await user.click(box);
    await user.type(box, "/research");
    const listbox = await screen.findByRole("listbox", { name: "Suggerimenti comandi slash" });
    expect(within(listbox).getByRole("option", { name: /\/research-brief/ })).toBeInTheDocument();

    await user.keyboard("{Enter}");
    const varDialog = await screen.findByRole("dialog", { name: /\/research-brief/ });

    // Submit empty -> validation error.
    await user.click(within(varDialog).getByRole("button", { name: "Inserisci" }));
    expect(await within(varDialog).findByRole("alert")).toHaveTextContent("topic");

    // Fill {{topic}} and insert -> rendered text goes into composer without auto-sending.
    await user.type(within(varDialog).getByLabelText(/topic/), "energia solare");
    await user.click(within(varDialog).getByRole("button", { name: "Inserisci" }));

    await waitFor(() => expect(screen.queryByRole("dialog", { name: /\/research-brief/ })).toBeNull());
    expect(box.value).toBe("Prepara un brief completo su energia solare.");
    expect(startRun).not.toHaveBeenCalled();
  });

  it("replaces /query with a variable-free prompt, dismisses on Escape, and ignores file paths", async () => {
    const api = new MockTransport();
    const startRun = vi.spyOn(api, "startRun");
    const { user } = await renderApp({ route: "/chat/ses_pdf", mode: "simple", api });

    const box = composer();
    await waitFor(() => expect(box).toBeEnabled());

    // Typing a file path must not open slash popover.
    await user.type(box, "/Users/name");
    expect(screen.queryByRole("listbox", { name: "Suggerimenti comandi slash" })).toBeNull();

    // Typing /sum opens popover and Escape closes it cleanly.
    await user.clear(box);
    await user.type(box, "/sum");
    const listbox = await screen.findByRole("listbox", { name: "Suggerimenti comandi slash" });
    expect(within(listbox).getByRole("option", { name: /\/summarize/ })).toBeInTheDocument();
    expect(within(listbox).getByRole("option", { name: /\/sum-totals/ })).toBeInTheDocument();

    await user.keyboard("{Escape}");
    expect(screen.queryByRole("listbox", { name: "Suggerimenti comandi slash" })).toBeNull();

    // Selecting variable-free /sum-totals replaces token directly and keeps focus in composer.
    await user.clear(box);
    await user.type(box, "/sum-totals");
    await screen.findByRole("listbox", { name: "Suggerimenti comandi slash" });
    await user.keyboard("{Enter}");

    await waitFor(() => expect(box.value).toContain("List every invoice"));
    expect(startRun).not.toHaveBeenCalled();
    expect(document.activeElement).toBe(box);
  });

  it("combines personal prompts with MCP prompts in Developer mode only", async () => {
    const devApi = new MockTransport();
    const { user, unmount } = await renderApp({ route: "/chat/ses_pdf", mode: "developer", api: devApi });
    const box = composer();
    await waitFor(() => expect(box).toBeEnabled());
    await user.clear(box);
    await screen.findByRole("button", { name: "Prompt MCP" });

    await user.type(box, "/rivedi");
    const listbox = await screen.findByRole("listbox", { name: "Suggerimenti comandi slash" });
    expect(within(listbox).getByRole("option", { name: /\/rivedi_pr/ })).toBeInTheDocument();
    unmount();

    const simpleApi = new MockTransport();
    const simpleRender = await renderApp({ route: "/chat/ses_pdf", mode: "simple", api: simpleApi });
    const simpleBox = composer();
    await waitFor(() => expect(simpleBox).toBeEnabled());
    await simpleRender.user.clear(simpleBox);

    await simpleRender.user.type(simpleBox, "/rivedi");
    expect(screen.queryByRole("listbox", { name: "Suggerimenti comandi slash" })).toBeNull();
  });

  it("surfaces pinned prompts alongside static starter suggestions on an empty chat session", async () => {
    const api = new MockTransport();
    const emptySession = await api.createSession({ agent_id: "operator", title: "Nuova chat" });
    await renderApp({ route: `/chat/${emptySession.id}`, mode: "developer", api });

    const pinnedList = await screen.findByRole("list", { name: "Prompt fissati" });
    expect(within(pinnedList).getByRole("button", { name: /\/summarize/ })).toBeInTheDocument();
    const starterList = await screen.findByRole("list", { name: "Idee per iniziare" });
    expect(within(starterList).getByRole("button", { name: /Riordina i PDF in Downloads/ })).toBeInTheDocument();
  });

  it("shows a loading state while saved prompts are pending and never flashes the empty state", async () => {
    const api = new MockTransport();
    let resolvePrompts!: (value: Awaited<ReturnType<MockTransport["prompts"]>>) => void;
    const pending = new Promise<Awaited<ReturnType<MockTransport["prompts"]>>>((resolve) => {
      resolvePrompts = resolve;
    });
    vi.spyOn(api, "prompts").mockReturnValue(pending);

    const { user } = await renderApp({ route: "/chat/ses_pdf", mode: "simple", api });
    const box = composer();
    await waitFor(() => expect(box).toBeEnabled());

    await user.click(screen.getByRole("button", { name: "Prompt" }));
    const drawer = await screen.findByLabelText("Libreria prompt");
    expect(within(drawer).getByRole("status", { name: "Caricamento" })).toBeInTheDocument();
    expect(within(drawer).queryByText("Nessun prompt salvato.")).toBeNull();

    resolvePrompts([]);
    expect(await within(drawer).findByText("Nessun prompt salvato.")).toBeInTheDocument();
  });

  it("shows a localized error alert with a Retry action when saved prompts fail to load", async () => {
    const api = new MockTransport();
    const realPrompts = await api.prompts();
    const promptsSpy = vi.spyOn(api, "prompts").mockRejectedValue(new TypeError("Failed to fetch"));

    const { user } = await renderApp({ route: "/chat/ses_pdf", mode: "simple", api });
    const box = composer();
    await waitFor(() => expect(box).toBeEnabled());

    await user.click(screen.getByRole("button", { name: "Prompt" }));
    const drawer = await screen.findByLabelText("Libreria prompt");
    const alert = await within(drawer).findByRole("alert", {}, { timeout: 5000 });
    expect(alert).toHaveTextContent("Impossibile caricare i prompt salvati");
    expect(alert).not.toHaveTextContent("Failed to fetch");
    expect(within(drawer).queryByText("Nessun prompt salvato.")).toBeNull();

    const callsBeforeRetry = promptsSpy.mock.calls.length;
    promptsSpy.mockResolvedValueOnce(realPrompts);
    await user.click(within(alert).getByRole("button", { name: "Riprova" }));
    await waitFor(() => expect(promptsSpy.mock.calls.length).toBeGreaterThan(callsBeforeRetry));
    expect(await within(drawer).findByText("/summarize")).toBeInTheDocument();
  });

  it("closes the overlay drawer on narrow viewports when inserting a prompt, while keeping the inline panel open on wide viewports", async () => {
    const narrowApi = new MockTransport();
    const { user, unmount } = await renderApp({ route: "/chat/ses_pdf", mode: "simple", api: narrowApi });
    const box = composer();
    await waitFor(() => expect(box).toBeEnabled());

    await user.click(screen.getByRole("button", { name: "Prompt" }));
    const drawer = await screen.findByRole("dialog", { name: "Libreria prompt" });
    await user.click(within(drawer).getByRole("button", { name: /\/sum-totals/ }));

    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Libreria prompt" })).toBeNull());
    expect(box.value).toContain("List every invoice");
    await waitFor(() => expect(document.activeElement).toBe(box));

    // Selecting a prompt with variables also dismisses the overlay drawer and opens the variable modal.
    await user.click(screen.getByRole("button", { name: "Prompt" }));
    const drawer2 = await screen.findByRole("dialog", { name: "Libreria prompt" });
    await user.click(within(drawer2).getByRole("button", { name: /\/summarize/ }));
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Libreria prompt" })).toBeNull());
    expect(await screen.findByRole("dialog", { name: /\/summarize/ })).toBeInTheDocument();
    unmount();

    // Wide desktop viewport (>= 1320px): inline panel remains open after inserting.
    const origMatchMedia = window.matchMedia;
    window.matchMedia = (query: string) =>
      ({
        matches: query === "(min-width: 1320px)",
        media: query,
        onchange: null,
        addEventListener: () => {},
        removeEventListener: () => {},
        addListener: () => {},
        removeListener: () => {},
        dispatchEvent: () => false,
      }) as MediaQueryList;
    try {
      const wideApi = new MockTransport();
      const wideRender = await renderApp({ route: "/chat/ses_pdf", mode: "simple", api: wideApi });
      const wideBox = composer();
      await waitFor(() => expect(wideBox).toBeEnabled());

      await wideRender.user.click(screen.getByRole("button", { name: "Prompt" }));
      const panel = await screen.findByRole("complementary", { name: "Libreria prompt" });
      await wideRender.user.click(within(panel).getByRole("button", { name: /\/sum-totals/ }));
      expect(screen.getByRole("complementary", { name: "Libreria prompt" })).toBeInTheDocument();
      expect(wideBox.value).toContain("List every invoice");
    } finally {
      window.matchMedia = origMatchMedia;
    }
  });

  it("validates required fields client-side in PromptEditorDialog and formats server errors via errorMessage", async () => {
    const api = new MockTransport();
    const createSpy = vi.spyOn(api, "createPrompt").mockRejectedValueOnce(new TypeError("Failed to fetch"));
    const { user } = await renderApp({ route: "/chat/ses_pdf", mode: "simple", api });
    const box = composer();
    await waitFor(() => expect(box).toBeEnabled());

    await user.click(screen.getByRole("button", { name: "Prompt" }));
    const drawer = await screen.findByLabelText("Libreria prompt");
    await user.click(within(drawer).getByRole("button", { name: "Nuovo prompt" }));
    const dialog = await screen.findByRole("dialog", { name: "Nuovo prompt" });

    // Submit with all required fields blank -> blocks API call, shows field errors, focuses title.
    await user.click(within(dialog).getByRole("button", { name: "Salva prompt" }));
    expect(createSpy).not.toHaveBeenCalled();
    expect(within(dialog).getByText("Inserisci un titolo per questo prompt.")).toBeInTheDocument();
    expect(within(dialog).getByText("Inserisci un comando slash per questo prompt.")).toBeInTheDocument();
    expect(within(dialog).getByText("Inserisci il testo del prompt.")).toBeInTheDocument();
    const titleInput = within(dialog).getByLabelText(/Titolo/);
    expect(titleInput).toHaveAttribute("aria-invalid", "true");
    expect(document.activeElement).toBe(titleInput);

    // Fill title (which auto-fills slug), leave body blank -> focuses body and still blocks API call.
    await user.type(titleInput, "Nota veloce");
    await user.click(within(dialog).getByRole("button", { name: "Salva prompt" }));
    expect(createSpy).not.toHaveBeenCalled();
    const bodyInput = within(dialog).getByLabelText(/Testo del prompt/);
    expect(document.activeElement).toBe(bodyInput);

    // Fill body -> submits, server fails with TypeError -> displays localized network message.
    await user.type(bodyInput, "Riassumi questo testo.");
    await user.click(within(dialog).getByRole("button", { name: "Salva prompt" }));
    expect(createSpy).toHaveBeenCalledTimes(1);
    const alert = await within(dialog).findByRole("alert");
    expect(alert).not.toHaveTextContent("Failed to fetch");
  });

  it("wires combobox ARIA attributes, scrolls active slash options into view, and selects with Tab", async () => {
    const api = new MockTransport();
    const scrollSpy = vi.spyOn(Element.prototype, "scrollIntoView");
    const { user } = await renderApp({ route: "/chat/ses_pdf", mode: "simple", api });
    const box = composer();
    await waitFor(() => expect(box).toBeEnabled());
    await user.clear(box);

    await user.type(box, "/");
    const listbox = await screen.findByRole("listbox", { name: "Suggerimenti comandi slash" });
    expect(listbox.id).toBeTruthy();
    expect(within(listbox).getByText("Tab o Invio per inserire · Esc per chiudere")).toBeInTheDocument();

    const options = within(listbox).getAllByRole("option");
    expect(options.length).toBeGreaterThanOrEqual(2);
    expect(options[0].id).toBeTruthy();
    expect(options[1].id).toBeTruthy();

    // Composer textarea exposes full combobox semantics pointing to listbox and active option.
    expect(box).toHaveAttribute("role", "combobox");
    expect(box).toHaveAttribute("aria-autocomplete", "list");
    expect(box).toHaveAttribute("aria-expanded", "true");
    expect(box).toHaveAttribute("aria-controls", listbox.id);
    expect(box).toHaveAttribute("aria-activedescendant", options[0].id);

    scrollSpy.mockClear();
    await user.keyboard("{ArrowDown}");
    expect(box).toHaveAttribute("aria-activedescendant", options[1].id);
    expect(scrollSpy).toHaveBeenCalledWith({ block: "nearest" });

    // Filter to /sum-totals and select with Tab.
    await user.clear(box);
    await user.type(box, "/sum-totals");
    await screen.findByRole("listbox", { name: "Suggerimenti comandi slash" });
    await user.keyboard("{Tab}");

    await waitFor(() => expect(box.value).toContain("List every invoice"));
    expect(box).not.toHaveAttribute("role", "combobox");
  });

  it("surfaces /temporary in the slash popover and opens a temporary chat draft when selected", async () => {
    const api = new MockTransport();
    const { user } = await renderApp({ route: "/chat/ses_pdf", mode: "simple", api });
    const box = composer();
    await waitFor(() => expect(box).toBeEnabled());
    await user.clear(box);

    await user.type(box, "/temp");
    const listbox = await screen.findByRole("listbox", { name: "Suggerimenti comandi slash" });
    const tempOption = within(listbox).getByRole("option", { name: /\/temporary/ });
    expect(tempOption).toHaveTextContent("Avvia chat temporanea");
    expect(tempOption).toHaveTextContent("Integrato");

    await user.keyboard("{Tab}");
    await waitFor(() => expect(screen.queryByRole("listbox", { name: "Suggerimenti comandi slash" })).toBeNull());
    await waitFor(() => expect(composer()).toHaveAttribute("placeholder", "Scrivi un messaggio temporaneo…"));
    expect(composer().value).toBe("");
  });

  it.each(["cosa fa l'endpoint /chat", "guarda in /cronologia", "scrivi il simbolo /"])(
    "sends «%s» with Enter: the built-in command does not take over an ordinary message",
    async (text) => {
      localStorage.clear(); // no draft left by the previous case
      sessionStorage.clear();
      const api = new MockTransport();
      vi.spyOn(api, "prompts").mockResolvedValue([]);
      const startRun = vi.spyOn(api, "startRun");
      const { user } = await renderApp({ route: "/chat/ses_pdf", mode: "simple", api });
      const box = composer();
      await waitFor(() => expect(box).toBeEnabled());

      await user.type(box, text);
      expect(screen.queryByRole("option", { name: /\/temporary/ })).toBeNull();
      await user.keyboard("{Enter}");

      await waitFor(() => expect(startRun).toHaveBeenCalled());
      expect(startRun.mock.calls[0][1]).toBe(text);
    },
  );

  it("keeps the cached prompts on screen when only a background refresh fails", async () => {
    const api = new MockTransport();
    const prompts = await api.prompts();
    renderIn(
      <PromptLibraryDrawer
        mode="drawer"
        prompts={prompts}
        isError
        error={new TypeError("Failed to fetch")}
        draftText=""
        onInsert={() => {}}
        onClose={() => {}}
      />,
      api,
    );
    expect(screen.getByText("/summarize")).toBeInTheDocument();
    expect(screen.queryByRole("alert")).toBeNull();
  });
});
