import { screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { MockTransport } from "../../shared/api/mock";
import { renderApp } from "../../test-utils/render";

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
});
