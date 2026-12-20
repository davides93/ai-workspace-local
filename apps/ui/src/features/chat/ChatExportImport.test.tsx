import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { RUN_ERROR_MESSAGE } from "../../shared/api/types";
import { renderApp } from "../../test-utils/render";
import { buildPrintableChatHtml } from "./model/exportChat";

describe("portable chat export and JSON import", () => {
  beforeEach(() => {
    if (!URL.createObjectURL) {
      Object.defineProperty(URL, "createObjectURL", { value: vi.fn(() => "blob:mock"), writable: true });
    }
    if (!URL.revokeObjectURL) {
      Object.defineProperty(URL, "revokeObjectURL", { value: vi.fn(), writable: true });
    }
  });

  it("buildPrintableChatHtml escapes HTML and omits aiw.run_error system messages", () => {
    const html = buildPrintableChatHtml(
      {
        id: "ses_1",
        title: "Test <script>alert(1)</script>",
        agent_id: "operator",
        created_at: "2026-06-01T10:00:00Z",
        updated_at: "2026-06-01T10:05:00Z",
      },
      [
        { id: "m1", role: "user", content: "Hello <b>world</b>", created_at: "2026-06-01T10:00:00Z" },
        {
          id: "m2",
          role: "system",
          name: RUN_ERROR_MESSAGE,
          content: "hidden run error",
          created_at: "2026-06-01T10:01:00Z",
        },
      ],
    );
    expect(html).not.toContain("<script>");
    expect(html).toContain("&lt;script&gt;alert(1)&lt;/script&gt;");
    expect(html).toContain("Hello &lt;b&gt;world&lt;/b&gt;");
    expect(html).not.toContain("hidden run error");
  });

  it("exports a single chat from SessionItem and ConversationOptions", async () => {
    const { user, api } = await renderApp({ route: "/chat/ses_pdf", mode: "simple" });
    const exportSpy = vi.spyOn(api, "exportSession");

    // 1. Export from sidebar SessionItem action menu.
    const exportBtn = screen.getAllByRole("button", { name: "Esporta la conversazione" })[0];
    await user.click(exportBtn);
    const menu = await screen.findByRole("menu", { name: "Esporta la conversazione" });
    await user.click(within(menu).getByRole("menuitem", { name: "Markdown (.md)" }));
    await waitFor(() => expect(exportSpy).toHaveBeenCalledWith(expect.any(String), "md"));

    // 2. Export from ConversationOptions footer.
    const meta = screen.getByRole("list", { name: "Come lavora questa sessione" });
    await user.click(within(meta).getByRole("button", { name: /^Opzioni della conversazione/ }));
    const dialog = await screen.findByRole("dialog", { name: "Opzioni della conversazione" });
    await user.click(within(dialog).getByRole("button", { name: "Esporta chat" }));
    const optMenu = await screen.findByRole("menu", { name: "Esporta la conversazione" });
    await user.click(within(optMenu).getByRole("menuitem", { name: "JSON portabile (.json)" }));
    await waitFor(() => expect(exportSpy).toHaveBeenCalledWith("ses_pdf", "json"));
  });

  it("exports all chats and imports ChatGPT JSON in Settings BackupPanel, showing errors on malformed JSON", async () => {
    const { user, api } = await renderApp({ route: "/settings", mode: "developer" });
    const exportAllSpy = vi.spyOn(api, "exportAllSessions");

    const panel = await screen.findByTestId("portable-chats-panel");
    await user.click(within(panel).getByRole("button", { name: "Esporta tutte le chat" }));
    await waitFor(() => expect(exportAllSpy).toHaveBeenCalledWith({ include_archived: false }));

    const fileInput = panel.querySelector('input[type="file"]') as HTMLInputElement;
    expect(fileInput).toBeTruthy();

    // Import valid ChatGPT JSON.
    const chatGptPayload = JSON.stringify([
      {
        id: "gpt-ui-1",
        title: "Imported From ChatGPT",
        create_time: 1710000000,
        update_time: 1710000100,
        current_node: "n2",
        mapping: {
          n1: {
            id: "n1",
            parent: null,
            children: ["n2"],
            message: {
              id: "m1",
              author: { role: "user" },
              create_time: 1710000001,
              content: { parts: ["Hello from ChatGPT"] },
            },
          },
          n2: {
            id: "n2",
            parent: "n1",
            children: [],
            message: {
              id: "m2",
              author: { role: "assistant" },
              create_time: 1710000002,
              content: { parts: ["Hi there!"] },
            },
          },
        },
      },
    ]);
    const validFile = new File([chatGptPayload], "conversations.json", { type: "application/json" });
    Object.defineProperty(validFile, "text", { value: async () => chatGptPayload });
    fireEvent.change(fileInput, { target: { files: [validFile] } });

    const report = await screen.findByTestId("chat-import-report");
    expect(report).toHaveTextContent(/chatgpt/i);
    expect(report).toHaveTextContent(/Importate: 1/);

    // Malformed JSON shows an error alert.
    const badFile = new File(["{broken"], "broken.json", { type: "application/json" });
    Object.defineProperty(badFile, "text", { value: async () => "{broken" });
    fireEvent.change(fileInput, { target: { files: [badFile] } });
    const bkp = panel.closest(".bkp") as HTMLElement;
    expect(await within(bkp).findByRole("alert")).toHaveTextContent(/JSON non valido/i);
  });

  it("imports Open WebUI JSON dropped onto the sidebar SessionList", async () => {
    const { api } = await renderApp({ route: "/chat/ses_pdf", mode: "simple" });
    const importSpy = vi.spyOn(api, "importSessions");

    const openWebUiPayload = JSON.stringify([
      {
        id: "ow-drop-1",
        title: "Dropped OpenWebUI Thread",
        created_at: 1710000000,
        updated_at: 1710000200,
        chat: {
          messages: [
            { role: "user", content: "UniqueDropSearchToken" },
            { role: "assistant", content: "Welcome!" },
          ],
        },
      },
    ]);
    const dropFile = new File([openWebUiPayload], "openwebui.json", { type: "application/json" });
    Object.defineProperty(dropFile, "text", { value: async () => openWebUiPayload });

    const nav = screen.getByRole("navigation", { name: "Elenco delle sessioni" });
    const sidebar = nav.closest(".ws-sessions-in") as HTMLElement;
    expect(sidebar).toBeTruthy();

    fireEvent.drop(sidebar, {
      dataTransfer: {
        types: ["Files"],
        files: [dropFile],
      },
    });

    await waitFor(() => expect(importSpy).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(screen.getByText("Dropped OpenWebUI Thread")).toBeInTheDocument());
  });
});
