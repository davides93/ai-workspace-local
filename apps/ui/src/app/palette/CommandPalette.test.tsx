import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { ApiProvider } from "../../shared/api/context";
import type { Transport } from "../../shared/api/transport";
import { SNIPPET_MARK_END, SNIPPET_MARK_START } from "../../shared/lib/snippet";
import { CommandPalette } from "./CommandPalette";
import type { Command } from "./commands";

const sampleCommands: Command[] = [
  { id: "go-chat", label: "Chat", group: "go", icon: "chat", keywords: ["chat"], run: vi.fn() },
  { id: "act-new", label: "Nuova sessione", group: "actions", icon: "plus", keywords: ["nuova"], run: vi.fn() },
];

describe("CommandPalette empty-results live region", () => {
  it("keeps a polite status region mounted outside the listbox and announces empty searches without stealing focus", async () => {
    const user = userEvent.setup();
    render(<CommandPalette commands={sampleCommands} onClose={vi.fn()} />);

    const input = screen.getByRole("combobox");
    const listbox = screen.getByRole("listbox");
    const status = screen.getByRole("status");

    // Status region is mounted outside the listbox and initially empty.
    expect(listbox.contains(status)).toBe(false);
    expect(status).toHaveAttribute("aria-live", "polite");
    expect(status).toBeEmptyDOMElement();

    await user.click(input);
    await user.type(input, "zzzz-non-esiste");

    expect(within(status).getByText(/Nessun risultato per/)).toBeInTheDocument();
    expect(listbox.querySelector(".palette-empty")).toBeNull();
    expect(input).toHaveFocus();
  });
});

describe("CommandPalette live chat message search", () => {
  it("renders highlighted chat hits and navigates to #/chat/:sessionId?message=<messageId> on Enter", async () => {
    const user = userEvent.setup();
    const onClose = vi.fn();
    const searchSessions = vi.fn().mockResolvedValue([
      {
        session_id: "ses_pdf",
        session_title: "Riordino PDF in Downloads",
        agent_id: "operator",
        message_id: "msg_42",
        snippet: `...Il più pesante è ${SNIPPET_MARK_START}progetto-casa${SNIPPET_MARK_END}-2026.pdf...`,
        updated_at: new Date().toISOString(),
        match_count: 2,
      },
    ]);
    const api = { searchSessions } as unknown as Transport;
    location.hash = "#/";

    render(
      <ApiProvider api={api}>
        <CommandPalette commands={sampleCommands} onClose={onClose} />
      </ApiProvider>,
    );

    const input = screen.getByRole("combobox");
    await user.type(input, "progetto-casa");

    await waitFor(() => expect(searchSessions).toHaveBeenCalledTimes(1));
    expect(searchSessions).toHaveBeenCalledWith(
      { q: "progetto-casa", limit: 8 },
      expect.objectContaining({ signal: expect.any(AbortSignal) }),
    );

    const hitTitle = await screen.findByText("Riordino PDF in Downloads");
    const option = hitTitle.closest('[role="option"]') as HTMLElement;
    expect(option).toBeTruthy();
    expect(option.querySelector("mark.search-mark")?.textContent).toBe("progetto-casa");
    expect(option.textContent).toContain("2");

    await user.keyboard("{Enter}");
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(location.hash).toBe("#/chat/ses_pdf?message=msg_42");
  });

  it("ranks a label-matching action ahead of a keyword-only section match on Enter", async () => {
    const user = userEvent.setup();
    const runModels = vi.fn();
    const runDownload = vi.fn();
    const onClose = vi.fn();
    const commands: Command[] = [
      { id: "go-models", label: "Modelli", group: "go", icon: "cube", keywords: ["scarica", "gguf"], run: runModels },
      {
        id: "act-download",
        label: "Scarica un modello",
        group: "actions",
        icon: "download",
        keywords: ["modello"],
        run: runDownload,
      },
    ];

    render(<CommandPalette commands={commands} onClose={onClose} />);
    const input = screen.getByRole("combobox");
    await user.type(input, "scarica");
    await user.keyboard("{Enter}");

    expect(onClose).toHaveBeenCalledTimes(1);
    expect(runDownload).toHaveBeenCalledTimes(1);
    expect(runModels).not.toHaveBeenCalled();
  });
});
