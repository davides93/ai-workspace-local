import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { type ReactNode, useState } from "react";
import { describe, expect, it, vi } from "vitest";
import { ApiProvider } from "../../../shared/api/context";
import type { Transport } from "../../../shared/api/transport";
import type { McpPromptInfo, SavedPrompt } from "../../../shared/api/types";
import { PROMPTS_BUTTON_ID } from "./Composer";
import { PROMPTS_PANEL_ID, PromptLibraryDrawer } from "./PromptLibraryDrawer";
import { PromptVariablesDialog } from "./PromptVariablesDialog";

function makeApi(overrides: Partial<Transport> = {}): Transport {
  return {
    createPrompt: vi.fn(),
    updatePrompt: vi.fn(),
    deletePrompt: vi.fn(),
    mcpPromptGet: vi.fn(),
    ...overrides,
  } as unknown as Transport;
}

function renderWithProviders(ui: ReactNode, api: Transport = makeApi()) {
  const qc = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  });
  return render(
    <QueryClientProvider client={qc}>
      <ApiProvider api={api}>{ui}</ApiProvider>
    </QueryClientProvider>,
  );
}

const samplePrompts: SavedPrompt[] = [
  {
    id: "prm_1",
    slug: "riassumi",
    title: "Riassunto esecutivo",
    description: "Sintetizza in punti chiave",
    body: "Riassumi {{documento}} per {{pubblico}}",
    tags: ["pdf"],
    pinned: true,
    updated_at: "2026-01-01T00:00:00Z",
  },
  {
    id: "prm_2",
    slug: "traduci",
    title: "Traduci in inglese",
    description: "",
    body: "Traduci il testo seguente",
    tags: [],
    pinned: false,
    updated_at: "2026-01-02T00:00:00Z",
  },
];

describe("PromptVariablesDialog accessibility", () => {
  it("propagates required/aria-required, wires aria-invalid and aria-describedby on empty submit, and focuses the first invalid input", async () => {
    const user = userEvent.setup();
    const onInsert = vi.fn();
    renderWithProviders(
      <PromptVariablesDialog
        target={{ kind: "saved", prompt: samplePrompts[0], variables: ["documento", "pubblico"] }}
        onInsert={onInsert}
        onClose={() => {}}
      />,
    );

    const docInput = screen.getByRole("textbox", { name: "documento" });
    const pubInput = screen.getByRole("textbox", { name: "pubblico" });
    expect(docInput).toBeRequired();
    expect(docInput).toHaveAttribute("aria-required", "true");
    expect(docInput).not.toHaveAttribute("aria-invalid");

    // Move focus away from the first input before submitting.
    pubInput.focus();
    await user.click(screen.getByRole("button", { name: "Inserisci" }));

    expect(onInsert).not.toHaveBeenCalled();
    expect(docInput).toHaveAttribute("aria-invalid", "true");
    expect(pubInput).toHaveAttribute("aria-invalid", "true");
    expect(docInput).toHaveFocus();

    const describedBy = docInput.getAttribute("aria-describedby");
    expect(describedBy).toBeTruthy();
    const errorEl = document.getElementById(describedBy!.split(/\s+/)[0]);
    expect(errorEl).toHaveAttribute("role", "alert");
    expect(errorEl).toHaveTextContent("Compila «documento» prima di inserire.");

    // Typing clears that field's error.
    await user.type(docInput, "contratto.pdf");
    expect(docInput).not.toHaveAttribute("aria-invalid");
    expect(pubInput).toHaveAttribute("aria-invalid", "true");
  });

  it("renders MCP request failures using FieldError alert", async () => {
    const user = userEvent.setup();
    const api = makeApi({
      mcpPromptGet: vi.fn().mockRejectedValue(new Error("Server MCP non raggiungibile")),
    });
    const mcp: McpPromptInfo = {
      server_id: "srv_1",
      server: "docs",
      name: "search",
      description: "Search docs",
      arguments: [{ name: "query", description: "Query text", required: true }],
    };

    renderWithProviders(
      <PromptVariablesDialog target={{ kind: "mcp", mcp }} onInsert={() => {}} onClose={() => {}} />,
      api,
    );

    await user.type(screen.getByRole("textbox", { name: "query" }), "invoice");
    await user.click(screen.getByRole("button", { name: "Inserisci" }));

    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Server MCP non raggiungibile");
  });
});

function InlineFocusHarness() {
  const [open, setOpen] = useState(true);
  const closePrompts = () => {
    setOpen(false);
    requestAnimationFrame(() => {
      const active = document.activeElement;
      if (!active || active === document.body) {
        (document.getElementById(PROMPTS_BUTTON_ID) ?? document.getElementById("composer"))?.focus({
          preventScroll: true,
        });
      }
    });
  };
  return (
    <div>
      <button
        id={PROMPTS_BUTTON_ID}
        type="button"
        aria-expanded={open}
        aria-controls={open ? PROMPTS_PANEL_ID : undefined}
        onClick={() => setOpen((v) => !v)}
      >
        Prompt
      </button>
      {open && (
        <PromptLibraryDrawer
          mode="inline"
          prompts={samplePrompts}
          draftText=""
          onInsert={() => {}}
          onClose={closePrompts}
        />
      )}
    </div>
  );
}

describe("PromptLibraryDrawer accessibility", () => {
  it("links card action buttons to the prompt title via aria-describedby and exposes aria-pressed on Pin", () => {
    renderWithProviders(
      <PromptLibraryDrawer mode="inline" prompts={samplePrompts} draftText="" onInsert={() => {}} onClose={() => {}} />,
    );

    const panel = document.getElementById(PROMPTS_PANEL_ID);
    expect(panel).not.toBeNull();
    expect(panel?.tagName).toBe("ASIDE");

    const cards = screen.getAllByRole("article");
    expect(cards).toHaveLength(2);

    const firstTitleId = `prompt-title-${samplePrompts[0].id}`;
    expect(document.getElementById(firstTitleId)).toHaveTextContent("Riassunto esecutivo");

    const firstPin = within(cards[0]).getByRole("button", { name: "Rimuovi fissaggio" });
    expect(firstPin).toHaveAttribute("aria-describedby", firstTitleId);
    expect(firstPin).toHaveAttribute("aria-pressed", "true");

    for (const name of ["Modifica prompt", "Duplica prompt", "Elimina prompt"]) {
      expect(within(cards[0]).getByRole("button", { name })).toHaveAttribute("aria-describedby", firstTitleId);
    }

    const secondTitleId = `prompt-title-${samplePrompts[1].id}`;
    const secondPin = within(cards[1]).getByRole("button", { name: "Fissa in alto" });
    expect(secondPin).toHaveAttribute("aria-describedby", secondTitleId);
    expect(secondPin).toHaveAttribute("aria-pressed", "false");
  });

  it("forwards PROMPTS_PANEL_ID to the dialog surface in drawer mode", () => {
    renderWithProviders(
      <PromptLibraryDrawer mode="drawer" prompts={samplePrompts} draftText="" onInsert={() => {}} onClose={() => {}} />,
    );

    const dialog = screen.getByRole("dialog", { name: "Libreria prompt" });
    expect(dialog).toHaveAttribute("id", PROMPTS_PANEL_ID);
  });

  it("wires required and per-field error ARIA in PromptEditorDialog and focuses the first invalid field", async () => {
    const user = userEvent.setup();
    const createPrompt = vi.fn();
    renderWithProviders(
      <PromptLibraryDrawer mode="inline" prompts={[]} draftText="" onInsert={() => {}} onClose={() => {}} />,
      makeApi({ createPrompt }),
    );

    await user.click(screen.getByRole("button", { name: "Nuovo prompt" }));

    const dialog = screen.getByRole("dialog", { name: "Nuovo prompt" });
    const titleInput = within(dialog).getByRole("textbox", { name: "Titolo" });
    const slugInput = within(dialog).getByRole("textbox", { name: "Comando slash" });
    const bodyInput = within(dialog).getByRole("textbox", { name: "Testo del prompt" });

    expect(titleInput).toBeRequired();
    expect(titleInput).toHaveAttribute("aria-required", "true");
    expect(slugInput).toBeRequired();
    expect(slugInput).toHaveAttribute("aria-required", "true");
    expect(bodyInput).toBeRequired();
    expect(bodyInput).toHaveAttribute("aria-required", "true");

    // Focus body, then submit empty form -> should focus title (first invalid) and mark all three invalid.
    bodyInput.focus();
    await user.click(within(dialog).getByRole("button", { name: "Salva prompt" }));

    expect(createPrompt).not.toHaveBeenCalled();
    expect(titleInput).toHaveFocus();
    expect(titleInput).toHaveAttribute("aria-invalid", "true");
    expect(slugInput).toHaveAttribute("aria-invalid", "true");
    expect(bodyInput).toHaveAttribute("aria-invalid", "true");

    const titleErrId = titleInput.getAttribute("aria-describedby")?.split(/\s+/)[0];
    expect(titleErrId).toBeTruthy();
    expect(document.getElementById(titleErrId!)).toHaveAttribute("role", "alert");

    // Filling Title auto-populates Slug and clears both title and slug errors; body remains invalid.
    await user.type(titleInput, "Analisi contratti");
    expect(titleInput).not.toHaveAttribute("aria-invalid");
    expect(slugInput).not.toHaveAttribute("aria-invalid");
    expect(bodyInput).toHaveAttribute("aria-invalid", "true");

    // Submitting again focuses body (first remaining invalid field).
    await user.click(within(dialog).getByRole("button", { name: "Salva prompt" }));
    expect(bodyInput).toHaveFocus();
  });

  it("restores focus to the Prompts button when the inline panel closes", async () => {
    const user = userEvent.setup();

    renderWithProviders(<InlineFocusHarness />);
    const closeBtn = screen.getByRole("button", { name: "Chiudi" });
    closeBtn.focus();
    await user.click(closeBtn);

    await waitFor(() => {
      expect(document.getElementById(PROMPTS_BUTTON_ID)).toHaveFocus();
    });
  });
});
