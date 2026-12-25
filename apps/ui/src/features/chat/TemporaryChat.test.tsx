import { QueryClientProvider } from "@tanstack/react-query";
import { act, fireEvent, renderHook, screen, waitFor, within } from "@testing-library/react";
import type { ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";
import { buildCommands, type CommandDeps } from "../../app/palette/useCommands";
import { ApiProvider } from "../../shared/api/context";
import { MockTransport } from "../../shared/api/mock";
import type { AgentProfile, Session } from "../../shared/api/types";
import { createQueryClient } from "../../shared/query/client";
import { qk } from "../../shared/query/keys";
import { renderApp } from "../../test-utils/render";
import { useBranchSession, usePatchSession } from "./api";
import { getThinkingChoice, setThinkingChoice } from "./model/thinkingChoice";
import { getWebSearchChoice, setWebSearchChoice } from "./model/webSearchChoice";
import { hasTemporaryChatParam, isMarkedEphemeral } from "./openTemporaryChat";

describe("Temporary Chat transport & helpers", () => {
  it("keeps temporary sessions out of sessions(), blocks worktree and reflection, and promotes via saveSession", async () => {
    const api = new MockTransport();
    await expect(api.createSession({ agent_id: "operator", isolation: "worktree", temporary: true })).rejects.toThrow(
      /worktree/i,
    );

    const temp = await api.createSession({ agent_id: "operator", title: "Temp scratch", temporary: true });
    expect(temp.ephemeral).toBe(true);
    expect((await api.sessions()).some((s) => s.id === temp.id)).toBe(false);
    expect((await api.getSession(temp.id)).ephemeral).toBe(true);

    // Negative feedback does not create a pending lesson; manual reflect is rejected.
    const lessonsBefore = (await api.lessons("pending")).length;
    await api.setFeedback(temp.id, "msg_1", -1, "no");
    expect((await api.lessons("pending")).length).toBe(lessonsBefore);
    await expect(api.reflectSession(temp.id)).rejects.toThrow(/temporane/i);

    // Promote to persistent history.
    const saved = await api.saveSession(temp.id);
    expect(saved.ephemeral).toBeFalsy();
    expect((await api.sessions()).some((s) => s.id === temp.id)).toBe(true);
  });

  it("parses ?temporary-chat=true from both search and hash query", () => {
    expect(hasTemporaryChatParam("?temporary-chat=true", "#/chat")).toBe(true);
    expect(hasTemporaryChatParam("", "#/chat?temporary-chat=true")).toBe(true);
    expect(hasTemporaryChatParam("", "#/chat?temporary-chat=1")).toBe(true);
    expect(hasTemporaryChatParam("", "#/chat")).toBe(false);
    expect(hasTemporaryChatParam("?temporary-chat=false", "#/chat")).toBe(false);
  });

  it("exposes new-temporary-session in command palette in both Simple and Developer modes", () => {
    const agent = (id: string): AgentProfile => ({
      id,
      name: id,
      description: "",
      inference_profile: "auto:agent",
      system_prompt: "",
      tools: [],
      mode: "ask",
      sandbox: "workspace-write",
      max_turns: 10,
    });
    const onTemp = vi.fn();
    const base: CommandDeps = {
      mode: "simple",
      agents: [agent("operator"), agent("assistant")],
      configuredAgent: "assistant",
      newSession: vi.fn(),
      newTemporarySession: onTemp,
      refreshRuntimes: vi.fn(),
      kill: vi.fn(),
      setMode: vi.fn(),
      go: vi.fn(),
      askInChat: vi.fn(),
    };
    for (const mode of ["simple", "developer"] as const) {
      const cmds = buildCommands({ ...base, mode });
      const cmd = cmds.find((c) => c.id === "new-temporary-session");
      expect(cmd).toBeDefined();
      cmd!.run();
    }
    expect(onTemp).toHaveBeenCalledTimes(2);
  });
});

describe("Temporary Chat UI flows", () => {
  it("enters temporary mode via sidebar button, lazily creates ephemeral session on first message, and promotes via Save to history", async () => {
    const api = new MockTransport();
    const createSpy = vi.spyOn(api, "createSession");
    const saveSpy = vi.spyOn(api, "saveSession");
    const { user } = await renderApp({ api, route: "/chat/ses_pdf", mode: "simple" });

    // Wait for initial chat to settle.
    await screen.findByText(/Quanti PDF ci sono in Downloads/);

    // Click the Temporary button in the sidebar.
    await user.click(screen.getByRole("button", { name: "Temporanea" }));
    expect(await screen.findByRole("heading", { name: "Chat temporanea", level: 2 })).toBeInTheDocument();
    expect(
      screen.getByText(/Questa chat temporanea non viene salvata nella cronologia/, {
        selector: ".ws-temp-banner span",
      }),
    ).toBeInTheDocument();
    // Lazy creation: no backend session created yet.
    expect(createSpy).not.toHaveBeenCalled();

    // Send first message -> lazily creates a temporary session.
    const box = screen.getByRole("textbox", { name: "Messaggio" });
    await user.type(box, "Domanda riservata in memoria");
    await user.click(screen.getByRole("button", { name: "Invia" }));

    await waitFor(() =>
      expect(createSpy).toHaveBeenCalledWith(expect.objectContaining({ temporary: true, isolation: "none" })),
    );
    const saveBtn = await screen.findByRole("button", { name: "Salva nella cronologia" });
    expect(saveBtn).toBeInTheDocument();

    // Ephemeral session is NOT listed in the sidebar yet.
    const nav = screen.getByRole("navigation", { name: "Elenco delle sessioni" });
    expect(within(nav).queryByText(/Domanda riservata in memoria/)).toBeNull();

    // Wait for the demo run to finish so Save to history is enabled, then promote.
    await waitFor(() => expect(saveBtn).toBeEnabled(), { timeout: 10_000 });
    await user.click(saveBtn);

    await waitFor(() => expect(saveSpy).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(screen.queryByRole("button", { name: "Salva nella cronologia" })).toBeNull());
    // Now listed in the sidebar!
    expect(await within(nav).findByText(/Domanda riservata in memoria/)).toBeInTheDocument();
  }, 20_000);

  it("supports /temporary slash command, Ctrl+Shift+' shortcut, and ?temporary-chat=true URL parameter", async () => {
    const { user, unmount } = await renderApp({ route: "/chat/ses_pdf", mode: "developer" });
    await screen.findByText(/Quanti PDF ci sono in Downloads/);

    // Enter temporary mode via /temporary slash command.
    const box = screen.getByRole("textbox", { name: "Messaggio" });
    await user.type(box, "/temporary");
    await user.click(screen.getByRole("button", { name: "Invia" }));
    expect(
      await screen.findByText(/Questa chat temporanea non viene salvata nella cronologia/, {
        selector: ".ws-temp-banner span",
      }),
    ).toBeInTheDocument();

    // Close temporary mode.
    await user.click(screen.getByRole("button", { name: "Chiudi chat temporanea" }));
    await waitFor(() =>
      expect(
        screen.queryByText(/Questa chat temporanea non viene salvata nella cronologia/, {
          selector: ".ws-temp-banner span",
        }),
      ).toBeNull(),
    );

    // Re-enter via Ctrl+Shift+' keyboard shortcut.
    fireEvent.keyDown(window, { key: "'", code: "Quote", ctrlKey: true, shiftKey: true });
    expect(
      await screen.findByText(/Questa chat temporanea non viene salvata nella cronologia/, {
        selector: ".ws-temp-banner span",
      }),
    ).toBeInTheDocument();
    unmount();

    // Deep-link via ?temporary-chat=true.
    await renderApp({ route: "/chat?temporary-chat=true", mode: "simple" });
    expect(
      await screen.findByText(/Questa chat temporanea non viene salvata nella cronologia/, {
        selector: ".ws-temp-banner span",
      }),
    ).toBeInTheDocument();
  }, 15_000);

  it("asks confirmation before navigating away from an active temporary chat and evicts on discard", async () => {
    const api = new MockTransport();
    const deleteSpy = vi.spyOn(api, "deleteSession");
    const { user } = await renderApp({ api, route: "/chat?temporary-chat=true", mode: "simple" });

    expect(
      await screen.findByText(/Questa chat temporanea non viene salvata nella cronologia/, {
        selector: ".ws-temp-banner span",
      }),
    ).toBeInTheDocument();
    const box = screen.getByRole("textbox", { name: "Messaggio" });
    await user.type(box, "Messaggio effimero da scartare");
    await user.click(screen.getByRole("button", { name: "Invia" }));

    const saveBtn = await screen.findByRole("button", { name: "Salva nella cronologia" });
    await waitFor(() => expect(saveBtn).toBeEnabled(), { timeout: 10_000 });

    // Try navigating to an existing session in the sidebar -> confirmation dialog appears.
    const existing = (await api.sessions())[0];
    const nav = screen.getByRole("navigation", { name: "Elenco delle sessioni" });
    await user.click(within(nav).getByText(existing.title));
    const dialog = await screen.findByRole("dialog", { name: "Uscire dalla chat temporanea?" });
    expect(dialog).toBeInTheDocument();

    // Discard & leave -> evicts temporary session via deleteSession and navigates.
    await user.click(within(dialog).getByRole("button", { name: "Scarta ed esci" }));
    await waitFor(() => expect(deleteSpy).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(location.hash).toBe(`#/chat/${existing.id}`));
  }, 20_000);

  it("gates header Close on active temporary chat with Stay, Save & leave, and Discard & leave with cache cleanup", async () => {
    const api = new MockTransport();
    const deleteSpy = vi.spyOn(api, "deleteSession");
    const saveSpy = vi.spyOn(api, "saveSession");
    const { user, unmount } = await renderApp({ api, route: "/chat?temporary-chat=true", mode: "simple" });

    expect(
      await screen.findByText(/Questa chat temporanea non viene salvata nella cronologia/, {
        selector: ".ws-temp-banner span",
      }),
    ).toBeInTheDocument();
    const box = screen.getByRole("textbox", { name: "Messaggio" });
    await user.type(box, "Conversazione temporanea da chiudere");
    await user.click(screen.getByRole("button", { name: "Invia" }));

    const saveBtn = await screen.findByRole("button", { name: "Salva nella cronologia" });
    await waitFor(() => expect(saveBtn).toBeEnabled(), { timeout: 10_000 });

    // Click Close in header -> opens confirmation dialog instead of discarding immediately.
    await user.click(screen.getByRole("button", { name: "Chiudi chat temporanea" }));
    let dialog = await screen.findByRole("dialog", { name: "Uscire dalla chat temporanea?" });
    expect(deleteSpy).not.toHaveBeenCalled();

    // Stay in chat -> closes dialog and keeps the active temporary session intact.
    await user.click(within(dialog).getByRole("button", { name: "Resta nella chat" }));
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Uscire dalla chat temporanea?" })).toBeNull());
    expect(screen.getByRole("button", { name: "Salva nella cronologia" })).toBeInTheDocument();

    // Click Close again -> Save & leave promotes the session and leaves temporary mode.
    await user.click(screen.getByRole("button", { name: "Chiudi chat temporanea" }));
    dialog = await screen.findByRole("dialog", { name: "Uscire dalla chat temporanea?" });
    await user.click(within(dialog).getByRole("button", { name: "Salva ed esci" }));
    await waitFor(() => expect(saveSpy).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(screen.queryByRole("button", { name: "Salva nella cronologia" })).toBeNull());
    const nav = screen.getByRole("navigation", { name: "Elenco delle sessioni" });
    expect(await within(nav).findByText(/Conversazione temporanea da chiudere/)).toBeInTheDocument();
    unmount();

    // Second flow: Discard & leave from header Close cleans up web search, thinking choice, and ephemeral mark.
    const api2 = new MockTransport();
    const deleteSpy2 = vi.spyOn(api2, "deleteSession");
    const createSpy2 = vi.spyOn(api2, "createSession");
    const { user: user2 } = await renderApp({ api: api2, route: "/chat?temporary-chat=true", mode: "simple" });
    expect(
      await screen.findByText(/Questa chat temporanea non viene salvata nella cronologia/, {
        selector: ".ws-temp-banner span",
      }),
    ).toBeInTheDocument();
    await user2.type(screen.getByRole("textbox", { name: "Messaggio" }), "Messaggio da scartare con chiusura");
    await user2.click(screen.getByRole("button", { name: "Invia" }));

    const saveBtn2 = await screen.findByRole("button", { name: "Salva nella cronologia" });
    await waitFor(() => expect(saveBtn2).toBeEnabled(), { timeout: 10_000 });
    const createdTemp = await createSpy2.mock.results[0].value;
    setWebSearchChoice(createdTemp.id, "on");
    setThinkingChoice(createdTemp.id, "deep");
    expect(isMarkedEphemeral(createdTemp.id)).toBe(true);

    await user2.click(screen.getByRole("button", { name: "Chiudi chat temporanea" }));
    const dialog2 = await screen.findByRole("dialog", { name: "Uscire dalla chat temporanea?" });
    await user2.click(within(dialog2).getByRole("button", { name: "Scarta ed esci" }));

    await waitFor(() => expect(deleteSpy2).toHaveBeenCalledWith(createdTemp.id));
    expect(getWebSearchChoice(createdTemp.id)).toBeUndefined();
    expect(getThinkingChoice(createdTemp.id)).toBeUndefined();
    expect(isMarkedEphemeral(createdTemp.id)).toBe(false);
  }, 25_000);

  it("clears temporary state cleanly when choosing Stay after clicking Temporary again and then Save to history", async () => {
    const api = new MockTransport();
    const saveSpy = vi.spyOn(api, "saveSession");
    const { user } = await renderApp({ api, route: "/chat?temporary-chat=true", mode: "simple" });

    expect(
      await screen.findByText(/Questa chat temporanea non viene salvata nella cronologia/, {
        selector: ".ws-temp-banner span",
      }),
    ).toBeInTheDocument();
    await user.type(screen.getByRole("textbox", { name: "Messaggio" }), "Resta e poi salva");
    await user.click(screen.getByRole("button", { name: "Invia" }));

    const saveBtn = await screen.findByRole("button", { name: "Salva nella cronologia" });
    await waitFor(() => expect(saveBtn).toBeEnabled(), { timeout: 10_000 });

    // Click Temporary again -> confirmation dialog appears; choose Stay.
    await user.click(screen.getByRole("button", { name: "Temporanea" }));
    const dialog = await screen.findByRole("dialog", { name: "Uscire dalla chat temporanea?" });
    await user.click(within(dialog).getByRole("button", { name: "Resta nella chat" }));
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Uscire dalla chat temporanea?" })).toBeNull());

    // Now click Save to history -> promotes cleanly and removes all temporary indicators.
    await user.click(screen.getByRole("button", { name: "Salva nella cronologia" }));
    await waitFor(() => expect(saveSpy).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(screen.queryByRole("button", { name: "Salva nella cronologia" })).toBeNull());
    expect(
      screen.queryByText(/Questa chat temporanea non viene salvata nella cronologia/, {
        selector: ".ws-temp-banner span",
      }),
    ).toBeNull();
    const nav = screen.getByRole("navigation", { name: "Elenco delle sessioni" });
    expect(await within(nav).findByText(/Resta e poi salva/)).toBeInTheDocument();
  }, 20_000);

  it("blocks Cmd+R regenerate, hides topic suggestion bar, and hides Rename/Delete in ConversationOptions on ephemeral sessions", async () => {
    const api = new MockTransport();
    const regenSpy = vi.spyOn(api, "regenerateMessage");
    const origGetSession = api.getSession.bind(api);
    vi.spyOn(api, "getSession").mockImplementation(async (id) => {
      const s = await origGetSession(id);
      if (s.ephemeral) {
        return { ...s, topic_suggestion: { message_id: "m1", topic: "Nuovo argomento" } };
      }
      return s;
    });
    const { user } = await renderApp({ api, route: "/chat?temporary-chat=true", mode: "simple" });
    expect(
      await screen.findByText(/Questa chat temporanea non viene salvata nella cronologia/, {
        selector: ".ws-temp-banner span",
      }),
    ).toBeInTheDocument();

    // Send a message so there is an active ephemeral session with an assistant reply.
    const box = screen.getByRole("textbox", { name: "Messaggio" });
    await user.type(box, "Domanda temporanea per verificare opzioni");
    await user.click(screen.getByRole("button", { name: "Invia" }));

    const saveBtn = await screen.findByRole("button", { name: "Salva nella cronologia" });
    await waitFor(() => expect(saveBtn).toBeEnabled(), { timeout: 10_000 });

    // Topic suggestion bar must not render on temporary sessions.
    expect(screen.queryByText(/Cambio argomento rilevato/)).toBeNull();
    expect(screen.queryByRole("button", { name: "Separa thread" })).toBeNull();

    // Cmd+R outside inputs must NOT trigger regenerateMessage on ephemeral sessions.
    (document.activeElement as HTMLElement | null)?.blur();
    fireEvent.keyDown(window, { key: "r", metaKey: true });
    expect(regenSpy).not.toHaveBeenCalled();

    // Open ConversationOptions in Simple mode: Export stays available, Rename and Delete are hidden.
    const optionsBtn = screen.getByRole("button", { name: /Opzioni della conversazione/ });
    await user.click(optionsBtn);
    const sheet = await screen.findByRole("dialog", { name: "Opzioni della conversazione" });
    expect(within(sheet).queryByRole("button", { name: "Rinomina" })).toBeNull();
    expect(within(sheet).queryByRole("button", { name: "Elimina chat" })).toBeNull();
    expect(within(sheet).getByRole("button", { name: /Esporta/ })).toBeInTheDocument();
  }, 20_000);

  it("forwards selected agent ID and draft thinking mode during lazy temporary creation", async () => {
    const api = new MockTransport();
    const createSpy = vi.spyOn(api, "createSession");
    const startRunSpy = vi.spyOn(api, "startRun");
    const { user } = await renderApp({ api, route: "/chat/ses_pdf", mode: "developer" });
    await screen.findByText(/Quanti PDF ci sono in Downloads/);

    // Select a non-default agent in the Developer sidebar selector.
    const agentSelect = screen.getByRole("combobox", { name: "Agente della nuova sessione" });
    await user.selectOptions(agentSelect, "coder");

    // Enter temporary draft and send first message.
    await user.click(screen.getByRole("button", { name: "Temporanea" }));
    expect(
      await screen.findByText(/Questa chat temporanea non viene salvata nella cronologia/, {
        selector: ".ws-temp-banner span",
      }),
    ).toBeInTheDocument();

    const box = screen.getByRole("textbox", { name: "Messaggio" });
    await user.type(box, "Domanda per coder temporaneo");
    await user.click(screen.getByRole("button", { name: "Invia" }));

    await waitFor(() =>
      expect(createSpy).toHaveBeenCalledWith(
        expect.objectContaining({ agent_id: "coder", temporary: true, isolation: "none" }),
      ),
    );
    await waitFor(() => expect(startRunSpy).toHaveBeenCalledTimes(1));
  }, 20_000);

  it("keeps ephemeral branches out of sessions list cache and updates detail cache synchronously in usePatchSession", async () => {
    const api = new MockTransport();
    const client = createQueryClient();
    const wrapper = ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={client}>
        <ApiProvider api={api}>{children}</ApiProvider>
      </QueryClientProvider>
    );

    const existing = await api.sessions();
    client.setQueryData<Session[]>(qk.sessions.list(), existing);
    const temp = await api.createSession({ agent_id: "operator", title: "Temp patch", temporary: true });
    client.setQueryData<Session>(qk.sessions.detail(temp.id), temp);

    // useBranchSession returning an ephemeral child must NOT insert it into qk.sessions.list().
    const ephemeralChild: Session = { ...temp, id: "ses_ephemeral_branch", title: "Branch effimero", ephemeral: true };
    vi.spyOn(api, "branchSession").mockResolvedValueOnce(ephemeralChild);
    const { result: branchHook } = renderHook(() => useBranchSession(), { wrapper });
    await act(async () => {
      await branchHook.current.mutateAsync({ id: temp.id, title: "Branch effimero" });
    });
    expect(client.getQueryData<Session>(qk.sessions.detail(ephemeralChild.id))).toEqual(ephemeralChild);
    expect(client.getQueryData<Session[]>(qk.sessions.list())?.some((s) => s.id === ephemeralChild.id)).toBe(false);

    // usePatchSession must synchronously update qk.sessions.detail(s.id).
    const { result: patchHook } = renderHook(() => usePatchSession(), { wrapper });
    await act(async () => {
      await patchHook.current.mutateAsync({ id: temp.id, patch: { system_prompt: "Custom ephemeral prompt" } });
    });
    expect(client.getQueryData<Session>(qk.sessions.detail(temp.id))?.system_prompt).toBe("Custom ephemeral prompt");
  });
});
