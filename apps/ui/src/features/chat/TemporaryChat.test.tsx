import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { buildCommands, type CommandDeps } from "../../app/palette/useCommands";
import { MockTransport } from "../../shared/api/mock";
import type { AgentProfile } from "../../shared/api/types";
import { renderApp } from "../../test-utils/render";
import { hasTemporaryChatParam } from "./openTemporaryChat";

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
});
