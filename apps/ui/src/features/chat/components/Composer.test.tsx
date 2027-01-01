import { fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { describe, expect, it, vi } from "vitest";
import type { KbCollection, SavedPrompt } from "../../../shared/api/types";
import type { VoiceController } from "../useVoice";
import { Composer, PROMPTS_BUTTON_ID } from "./Composer";
import { PROMPTS_PANEL_ID } from "./PromptLibraryDrawer";
import type { SlashPromptItem } from "./SlashCommandPopover";

// Dictation in the simple interface is a labelled button; in the developer interface it stays the bare microphone icon.
const voice = {
  supported: true,
  available: true,
  hasSession: true,
  canConvo: true,
  dictation: "off",
  level: 0,
  status: undefined,
  toggleDictation: vi.fn(),
  toggleConvo: vi.fn(),
  convo: "off",
} as unknown as VoiceController;
const mount = (simple: boolean) =>
  render(
    <Composer
      value=""
      onChange={() => {}}
      onSend={() => {}}
      onStop={() => {}}
      running={false}
      disabled={false}
      placeholder=""
      focusKey={null}
      voice={voice}
      simple={simple}
    />,
  );

describe("Composer dictation", () => {
  it("shows a «Detta» button in the simple interface", () => {
    mount(true);
    expect(screen.getByRole("button", { name: "Detta" })).toBeInTheDocument();
  });
  it("keeps the microphone icon in the developer interface", () => {
    mount(false);
    expect(screen.queryByRole("button", { name: "Detta" })).toBeNull();
    expect(screen.getByRole("button", { name: "Detta il messaggio" })).toBeInTheDocument();
  });

  it("renders «Trascrivo…» while dictation is busy in simple and developer modes", () => {
    const busyVoice = { ...voice, dictation: "busy" } as unknown as VoiceController;
    const { rerender } = render(
      <Composer
        value=""
        onChange={() => {}}
        onSend={() => {}}
        onStop={() => {}}
        running={false}
        disabled={false}
        placeholder=""
        focusKey={null}
        voice={busyVoice}
        simple
      />,
    );
    const simpleBtn = screen.getByRole("button", { name: "Trascrivo…" });
    expect(simpleBtn).toBeDisabled();

    rerender(
      <Composer
        value=""
        onChange={() => {}}
        onSend={() => {}}
        onStop={() => {}}
        running={false}
        disabled={false}
        placeholder=""
        focusKey={null}
        voice={busyVoice}
        simple={false}
      />,
    );
    const devBtn = screen.getByRole("button", { name: "Trascrivo…" });
    expect(devBtn).toBeDisabled();
    expect(devBtn).toHaveAttribute("title", "Trascrivo…");
  });

  it("disables hands-free voice with a localized tooltip when no session is open", () => {
    const noSessionVoice = {
      ...voice,
      hasSession: false,
      canConvo: false,
    } as unknown as VoiceController;
    render(
      <Composer
        value=""
        onChange={() => {}}
        onSend={() => {}}
        onStop={() => {}}
        running={false}
        disabled={false}
        placeholder=""
        focusKey={null}
        voice={noSessionVoice}
        simple={false}
      />,
    );
    const talkBtn = screen.getByRole("button", { name: "Conversazione a voce" });
    expect(talkBtn).toBeDisabled();
    expect(talkBtn).toHaveAttribute("title", "Apri o crea una sessione per parlare con l'agente");
  });

  it("suppresses routing and model metadata in simple mode while keeping the clickable privacy summary", () => {
    const onOpenPrivacy = vi.fn();
    render(
      <Composer
        value=""
        onChange={() => {}}
        onSend={() => {}}
        onStop={() => {}}
        running={false}
        disabled={false}
        placeholder=""
        focusKey={null}
        voice={voice}
        simple
        routing="cloud"
        cloudMasked
        localOnly={false}
        modelLabel="llama-server · qwen3.5-35b-a3b-q4_k_m"
        privacySummary="Privacy: Maschera · Immagini: Chiedi"
        onOpenPrivacy={onOpenPrivacy}
      />,
    );
    expect(screen.queryByText("Cloud · Mascherato")).toBeNull();
    expect(screen.queryByText("llama-server · qwen3.5-35b-a3b-q4_k_m")).toBeNull();
    const btn = screen.getByRole("button", { name: "Privacy: Maschera · Immagini: Chiedi" });
    expect(btn).toHaveAttribute("aria-haspopup", "dialog");
    btn.click();
    expect(onOpenPrivacy).toHaveBeenCalledTimes(1);
  });

  it("keeps routing badge and modelLabel in developer mode", () => {
    render(
      <Composer
        value=""
        onChange={() => {}}
        onSend={() => {}}
        onStop={() => {}}
        running={false}
        disabled={false}
        placeholder=""
        focusKey={null}
        voice={voice}
        simple={false}
        routing="cloud"
        cloudMasked
        modelLabel="llama-server · qwen3.5-35b-a3b-q4_k_m"
      />,
    );
    expect(screen.getByText("Cloud · Mascherato")).toBeInTheDocument();
    expect(screen.getByText("llama-server · qwen3.5-35b-a3b-q4_k_m")).toBeInTheDocument();
  });
});

describe("Composer active run parallel action", () => {
  it("hides «Chiedi in un nuovo branch» when idle or paused on an interactive prompt", () => {
    const onBranchSend = vi.fn();
    const { rerender } = render(
      <Composer
        value="Testo"
        onChange={() => {}}
        onSend={() => {}}
        onBranchSend={onBranchSend}
        onStop={() => {}}
        running={false}
        disabled={false}
        placeholder="Scrivi…"
        focusKey={null}
        simple
      />,
    );
    expect(screen.queryByRole("button", { name: "Chiedi in un nuovo branch" })).toBeNull();

    rerender(
      <Composer
        value="Testo"
        onChange={() => {}}
        onSend={() => {}}
        onBranchSend={onBranchSend}
        onStop={() => {}}
        running={true}
        waitingPrompt={true}
        disabled={false}
        placeholder="Scrivi…"
        focusKey={null}
        simple
      />,
    );
    expect(screen.queryByRole("button", { name: "Chiedi in un nuovo branch" })).toBeNull();
  });

  it("keeps the textarea editable while running, guards plain Enter, requires Ctrl+Enter or Meta+Enter to branch, and updates the streaming hint", () => {
    const onBranchSend = vi.fn();
    const { rerender } = render(
      <Composer
        value=""
        onChange={() => {}}
        onSend={() => {}}
        onBranchSend={onBranchSend}
        onStop={() => {}}
        running={true}
        disabled={false}
        placeholder="Scrivi…"
        focusKey={null}
      />,
    );
    const textbox = screen.getByRole("textbox", { name: "Messaggio" });
    expect(textbox).toBeEnabled();
    expect(screen.getByRole("button", { name: "Ferma" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Chiedi in un nuovo branch" })).toBeDisabled();
    const hintId = textbox.getAttribute("aria-describedby")!;
    const hint = document.getElementById(hintId)!;
    expect(hint).toHaveTextContent(/Esc/);
    expect(hint).toHaveTextContent(/Ctrl\+Invio/);

    rerender(
      <Composer
        value="Quante fatture ci sono?"
        onChange={() => {}}
        onSend={() => {}}
        onBranchSend={onBranchSend}
        onStop={() => {}}
        running={true}
        disabled={false}
        placeholder="Scrivi…"
        focusKey={null}
      />,
    );
    const btn = screen.getByRole("button", { name: "Chiedi in un nuovo branch" });
    expect(btn).toBeEnabled();
    fireEvent.click(btn);
    expect(onBranchSend).toHaveBeenCalledTimes(1);

    // Plain Enter during streaming must NOT fork a branch.
    fireEvent.keyDown(textbox, { key: "Enter" });
    expect(onBranchSend).toHaveBeenCalledTimes(1);

    // Explicit Ctrl+Enter and Meta+Enter trigger branching.
    fireEvent.keyDown(textbox, { key: "Enter", ctrlKey: true });
    expect(onBranchSend).toHaveBeenCalledTimes(2);
    fireEvent.keyDown(textbox, { key: "Enter", metaKey: true });
    expect(onBranchSend).toHaveBeenCalledTimes(3);
  });
});

const sampleCollections: KbCollection[] = [
  {
    id: "col_1",
    name: "Casa",
    description: "",
    created_at: "2026-01-01T00:00:00Z",
    documents: 3,
    chunks: 12,
    embedded_chunks: 12,
    chunk_size: 1200,
    chunk_overlap: 150,
    top_k: 5,
    min_similarity: 0.25,
  },
  {
    id: "col_2",
    name: "Lavoro",
    description: "",
    created_at: "2026-01-02T00:00:00Z",
    documents: 5,
    chunks: 20,
    embedded_chunks: 20,
    chunk_size: 1200,
    chunk_overlap: 150,
    top_k: 5,
    min_similarity: 0.25,
  },
  {
    id: "col_3",
    name: "Viaggi",
    description: "",
    created_at: "2026-01-03T00:00:00Z",
    documents: 1,
    chunks: 4,
    embedded_chunks: 4,
    chunk_size: 1200,
    chunk_overlap: 150,
    top_k: 5,
    min_similarity: 0.25,
  },
];

function KnowledgeHarness({
  collections = sampleCollections,
  initialPickerOpen,
  onToggle = vi.fn(),
  onManage = vi.fn(),
}: {
  collections?: KbCollection[];
  initialPickerOpen?: boolean;
  onToggle?: (c: KbCollection) => void;
  onManage?: () => void;
}) {
  const [value, setValue] = useState("");
  const [selected, setSelected] = useState<KbCollection[]>([]);
  const [pickerOpen, setPickerOpen] = useState<boolean | undefined>(initialPickerOpen);

  return (
    <div>
      <Composer
        value={value}
        onChange={setValue}
        onSend={() => {}}
        onStop={() => {}}
        running={false}
        disabled={false}
        placeholder="Scrivi…"
        focusKey={null}
        simple
        knowledge={{
          collections,
          selected,
          onToggle: (col) => {
            onToggle(col);
            setSelected((prev) =>
              prev.some((s) => s.id === col.id) ? prev.filter((s) => s.id !== col.id) : [...prev, col],
            );
          },
          onRemove: (id) => setSelected((prev) => prev.filter((s) => s.id !== id)),
          onManage,
          ...(initialPickerOpen !== undefined ? { pickerOpen, onPickerOpenChange: setPickerOpen } : {}),
        }}
      />
      <button type="button">Fuori</button>
    </div>
  );
}

function ExternalOpenHarness({ collections = sampleCollections }: { collections?: KbCollection[] }) {
  const [pickerOpen, setPickerOpen] = useState(false);
  const [focusTick, setFocusTick] = useState(0);
  return (
    <div>
      <button
        type="button"
        onClick={() => {
          setFocusTick((n) => n + 1);
          setPickerOpen(true);
        }}
      >
        Apri esterno
      </button>
      <Composer
        value=""
        onChange={() => {}}
        onSend={() => {}}
        onStop={() => {}}
        running={false}
        disabled={false}
        placeholder="Scrivi…"
        focusKey={`session:${focusTick}`}
        simple
        knowledge={{
          collections,
          selected: [],
          onToggle: () => {},
          onRemove: () => {},
          onManage: () => {},
          pickerOpen,
          onPickerOpenChange: setPickerOpen,
        }}
      />
    </div>
  );
}

describe("Composer knowledge picker accessibility", () => {
  it("moves focus to listbox when opened via folder button, places popover after composer box, and avoids nested buttons in options", async () => {
    const user = userEvent.setup();
    const { container } = render(<KnowledgeHarness />);

    const folderBtn = screen.getByRole("button", { name: "Allega documenti" });
    await user.click(folderBtn);

    const popover = screen.getByRole("dialog", { name: "Scegli una raccolta" });
    const composerBox = container.querySelector(".ws-composer-box")!;
    // Popover must follow composer box in DOM order (WCAG 2.4.3 / G59).
    expect(composerBox.compareDocumentPosition(popover) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();

    const listbox = within(popover).getByRole("listbox", { name: "Scegli una raccolta" });
    expect(listbox).toHaveFocus();
    expect(listbox).toHaveAttribute("aria-multiselectable", "true");

    const options = within(listbox).getAllByRole("option");
    expect(options).toHaveLength(3);
    for (const opt of options) {
      expect(opt.id).toBeTruthy();
      expect(within(opt).queryByRole("button")).toBeNull();
    }
    expect(listbox).toHaveAttribute("aria-activedescendant", options[0].id);

    // Escape returns focus to the folder button.
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("dialog", { name: "Scegli una raccolta" })).toBeNull();
    expect(folderBtn).toHaveFocus();
  });

  it("supports ArrowDown, ArrowUp, Home, End, Enter, and Space in listbox while keeping the popover open until Done or Escape closes it", async () => {
    const user = userEvent.setup();
    const onToggle = vi.fn();
    render(<KnowledgeHarness onToggle={onToggle} />);

    const folderBtn = screen.getByRole("button", { name: "Allega documenti" });
    await user.click(folderBtn);
    const popover = screen.getByRole("dialog", { name: "Scegli una raccolta" });
    const listbox = within(popover).getByRole("listbox", { name: "Scegli una raccolta" });
    const options = within(listbox).getAllByRole("option");

    expect(listbox).toHaveAttribute("aria-activedescendant", options[0].id);
    await user.keyboard("{ArrowDown}");
    expect(listbox).toHaveAttribute("aria-activedescendant", options[1].id);
    await user.keyboard("{End}");
    expect(listbox).toHaveAttribute("aria-activedescendant", options[2].id);
    await user.keyboard("{ArrowUp}");
    expect(listbox).toHaveAttribute("aria-activedescendant", options[1].id);
    await user.keyboard("{Home}");
    expect(listbox).toHaveAttribute("aria-activedescendant", options[0].id);

    // Toggling via Enter and Space keeps the multi-select popover open.
    await user.keyboard("{ArrowDown}{Enter}");
    expect(onToggle).toHaveBeenCalledWith(sampleCollections[1]);
    expect(screen.getByRole("dialog", { name: "Scegli una raccolta" })).toBeInTheDocument();
    expect(listbox).toHaveFocus();

    await user.keyboard("{End} ");
    expect(onToggle).toHaveBeenCalledWith(sampleCollections[2]);
    expect(screen.getByRole("dialog", { name: "Scegli una raccolta" })).toBeInTheDocument();

    // Clicking a third option also keeps the popover open.
    await user.click(options[0]);
    expect(onToggle).toHaveBeenCalledWith(sampleCollections[0]);
    expect(screen.getByRole("dialog", { name: "Scegli una raccolta" })).toBeInTheDocument();

    // Clicking Done closes the popover and returns focus to the folder button.
    await user.click(within(popover).getByRole("button", { name: "Fatto" }));
    expect(screen.queryByRole("dialog", { name: "Scegli una raccolta" })).toBeNull();
    expect(folderBtn).toHaveFocus();
  });

  it("closes the picker and strips the # token after selecting a collection inline", async () => {
    const user = userEvent.setup();
    const onToggle = vi.fn();
    render(<KnowledgeHarness onToggle={onToggle} />);

    const textarea = screen.getByRole("textbox", { name: "Messaggio" });
    await user.type(textarea, "Controlla #Ca");
    const popover = screen.getByRole("dialog", { name: "Scegli una raccolta" });
    expect(within(popover).queryByRole("button", { name: "Fatto" })).toBeNull();

    await user.keyboard("{Enter}");
    expect(onToggle).toHaveBeenCalledWith(sampleCollections[0]);
    expect(screen.queryByRole("dialog", { name: "Scegli una raccolta" })).toBeNull();
    expect(textarea).toHaveValue("Controlla ");
    expect(textarea).toHaveFocus();
  });

  it("focuses the manage button when folder button opens an empty picker", async () => {
    const user = userEvent.setup();
    render(<KnowledgeHarness collections={[]} />);

    await user.click(screen.getByRole("button", { name: "Allega documenti" }));
    const popover = screen.getByRole("dialog", { name: "Scegli una raccolta" });
    expect(within(popover).getByRole("button", { name: "Gestisci documenti" })).toHaveFocus();
    const status = within(popover).getByRole("status");
    expect(status).toHaveAttribute("aria-live", "polite");
    expect(status).toHaveTextContent("Nessuna raccolta salvata.");
  });

  it("applies combobox ARIA attributes during # filtering, updates aria-activedescendant, and announces empty state via mounted status region", async () => {
    const user = userEvent.setup();
    render(<KnowledgeHarness />);

    const textarea = screen.getByRole("textbox", { name: "Messaggio" });
    expect(textarea).not.toHaveAttribute("role", "combobox");
    expect(textarea).not.toHaveAttribute("aria-expanded");
    expect(textarea).not.toHaveAttribute("aria-controls");

    await user.type(textarea, "#");
    const popover = screen.getByRole("dialog", { name: "Scegli una raccolta" });
    const listbox = within(popover).getByRole("listbox", { name: "Scegli una raccolta" });
    const options = within(listbox).getAllByRole("option");

    expect(textarea).toHaveAttribute("role", "combobox");
    expect(textarea).toHaveAttribute("aria-autocomplete", "list");
    expect(textarea).toHaveAttribute("aria-expanded", "true");
    expect(textarea).toHaveAttribute("aria-controls", listbox.id);
    expect(textarea).toHaveAttribute("aria-activedescendant", options[0].id);

    // Live region is already mounted before filter empties.
    const status = within(popover).getByRole("status");
    expect(status).toHaveAttribute("aria-live", "polite");
    expect(status).toHaveTextContent("");

    await user.keyboard("{ArrowDown}");
    expect(textarea).toHaveAttribute("aria-activedescendant", options[1].id);
    await user.keyboard("{ArrowUp}");
    expect(textarea).toHaveAttribute("aria-activedescendant", options[0].id);

    // Filter to zero results: same mounted live region announces empty message.
    await user.type(textarea, "zzz");
    expect(within(popover).getByRole("status")).toBe(status);
    expect(status).toHaveTextContent("Nessuna raccolta salvata.");
    expect(textarea).not.toHaveAttribute("aria-activedescendant");

    // Escape closes picker, restores plain textbox role, and keeps focus on textarea.
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("dialog", { name: "Scegli una raccolta" })).toBeNull();
    expect(textarea).toHaveFocus();
    expect(textarea).not.toHaveAttribute("role", "combobox");
    expect(textarea).not.toHaveAttribute("aria-expanded");
  });

  it("returns focus to textarea on Escape when opened externally via controlled pickerOpen", async () => {
    const user = userEvent.setup();
    render(<KnowledgeHarness initialPickerOpen={true} />);

    const popover = screen.getByRole("dialog", { name: "Scegli una raccolta" });
    const listbox = within(popover).getByRole("listbox", { name: "Scegli una raccolta" });
    listbox.focus();
    await user.keyboard("{Escape}");

    expect(screen.queryByRole("dialog", { name: "Scegli una raccolta" })).toBeNull();
    expect(screen.getByRole("textbox", { name: "Messaggio" })).toHaveFocus();
  });

  it("closes the popover when focus leaves the composer anchor", async () => {
    const user = userEvent.setup();
    render(<KnowledgeHarness />);

    await user.click(screen.getByRole("button", { name: "Allega documenti" }));
    expect(screen.getByRole("dialog", { name: "Scegli una raccolta" })).toBeInTheDocument();

    // Tab moves from listbox -> Gestisci documenti -> Fatto -> Fuori (outside composer anchor).
    await user.tab();
    expect(screen.getByRole("button", { name: "Gestisci documenti" })).toHaveFocus();
    expect(screen.getByRole("dialog", { name: "Scegli una raccolta" })).toBeInTheDocument();

    await user.tab();
    expect(screen.getByRole("button", { name: "Fatto" })).toHaveFocus();
    expect(screen.getByRole("dialog", { name: "Scegli una raccolta" })).toBeInTheDocument();

    await user.tab();
    expect(screen.getByRole("button", { name: "Fuori" })).toHaveFocus();
    expect(screen.queryByRole("dialog", { name: "Scegli una raccolta" })).toBeNull();
  });

  it("moves focus into the listbox when pickerOpen turns true externally and ignores focusKey changes while open", async () => {
    const user = userEvent.setup();
    const originalMatchMedia = window.matchMedia;
    window.matchMedia = vi.fn().mockImplementation((query: string) => ({
      matches: query === "(pointer: fine)",
      media: query,
      onchange: null,
      addListener: vi.fn(),
      removeListener: vi.fn(),
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
      dispatchEvent: vi.fn(),
    }));

    try {
      const { unmount } = render(<ExternalOpenHarness />);
      await user.click(screen.getByRole("button", { name: "Apri esterno" }));
      const popover = screen.getByRole("dialog", { name: "Scegli una raccolta" });
      expect(within(popover).getByRole("listbox", { name: "Scegli una raccolta" })).toHaveFocus();
      unmount();

      render(<ExternalOpenHarness collections={[]} />);
      await user.click(screen.getByRole("button", { name: "Apri esterno" }));
      const emptyPopover = screen.getByRole("dialog", { name: "Scegli una raccolta" });
      expect(within(emptyPopover).getByRole("button", { name: "Gestisci documenti" })).toHaveFocus();
    } finally {
      window.matchMedia = originalMatchMedia;
    }
  });

  it("closes the popover on Shift+Tab from the listbox into the composer box", async () => {
    const user = userEvent.setup();
    render(<KnowledgeHarness />);

    await user.click(screen.getByRole("button", { name: "Allega documenti" }));
    const popover = screen.getByRole("dialog", { name: "Scegli una raccolta" });
    const listbox = within(popover).getByRole("listbox", { name: "Scegli una raccolta" });
    expect(listbox).toHaveFocus();

    await user.tab({ shift: true });
    expect(screen.queryByRole("dialog", { name: "Scegli una raccolta" })).toBeNull();
    expect(screen.getByRole("textbox", { name: "Messaggio" })).toHaveFocus();
  });

  it("closes the popover when clicking the folder button while already open", async () => {
    const user = userEvent.setup();
    render(<KnowledgeHarness />);

    const folderBtn = screen.getByRole("button", { name: "Allega documenti" });
    await user.click(folderBtn);
    expect(screen.getByRole("dialog", { name: "Scegli una raccolta" })).toBeInTheDocument();

    await user.click(folderBtn);
    expect(screen.queryByRole("dialog", { name: "Scegli una raccolta" })).toBeNull();
  });

  it("closes the # combobox popover when focus leaves textarea to another composer control", async () => {
    const user = userEvent.setup();
    render(<KnowledgeHarness />);

    const textarea = screen.getByRole("textbox", { name: "Messaggio" });
    await user.type(textarea, "#");
    expect(screen.getByRole("dialog", { name: "Scegli una raccolta" })).toBeInTheDocument();

    await user.tab({ shift: true });
    expect(screen.getByRole("button", { name: "Allega documenti" })).toHaveFocus();
    expect(screen.queryByRole("dialog", { name: "Scegli una raccolta" })).toBeNull();
  });
});

describe("Composer web search toggle", () => {
  it("renders the globe toggle in Simple mode with mode-specific accessible names and toggles between auto, on, and off", () => {
    const onChange = vi.fn();
    const { rerender } = render(
      <Composer
        value=""
        onChange={() => {}}
        onSend={() => {}}
        onStop={() => {}}
        running={false}
        disabled={false}
        placeholder=""
        focusKey={null}
        simple
        webSearch={{ value: "auto", onChange }}
      />,
    );
    const autoBtn = screen.getByRole("button", { name: "Ricerca web: Auto" });
    expect(autoBtn).toBeEnabled();
    expect(autoBtn).not.toHaveAttribute("aria-pressed");
    fireEvent.click(autoBtn);
    expect(onChange).toHaveBeenCalledWith("on");

    rerender(
      <Composer
        value=""
        onChange={() => {}}
        onSend={() => {}}
        onStop={() => {}}
        running={false}
        disabled={false}
        placeholder=""
        focusKey={null}
        simple
        webSearch={{ value: "on", onChange }}
      />,
    );
    const onBtn = screen.getByRole("button", { name: "Ricerca web: Attiva" });
    expect(onBtn).not.toHaveAttribute("aria-pressed");
    fireEvent.click(onBtn);
    expect(onChange).toHaveBeenLastCalledWith("auto");

    rerender(
      <Composer
        value=""
        onChange={() => {}}
        onSend={() => {}}
        onStop={() => {}}
        running={false}
        disabled={false}
        placeholder=""
        focusKey={null}
        simple
        webSearch={{ value: "off", onChange }}
      />,
    );
    const offBtn = screen.getByRole("button", { name: "Ricerca web: Spenta" });
    expect(offBtn).toBeEnabled();
    expect(offBtn).not.toHaveAttribute("aria-pressed");
    fireEvent.click(offBtn);
    expect(onChange).toHaveBeenLastCalledWith("on");
  });

  it("renders both the globe toggle and the Auto/On/Off selector in Developer mode", () => {
    const onChange = vi.fn();
    render(
      <Composer
        value=""
        onChange={() => {}}
        onSend={() => {}}
        onStop={() => {}}
        running={false}
        disabled={false}
        placeholder=""
        focusKey={null}
        simple={false}
        webSearch={{ value: "auto", onChange }}
      />,
    );
    const btn = screen.getByRole("button", { name: "Ricerca web: Auto" });
    expect(btn).toBeEnabled();
    expect(btn).not.toHaveAttribute("aria-pressed");
    const select = screen.getByRole("combobox", { name: "Ricerca web" });
    expect(select).toHaveValue("auto");
    fireEvent.change(select, { target: { value: "off" } });
    expect(onChange).toHaveBeenCalledWith("off");
  });

  it("disables the toggle with an off accessible name and tooltip when global search.provider is off (Local only)", () => {
    const onChange = vi.fn();
    render(
      <Composer
        value=""
        onChange={() => {}}
        onSend={() => {}}
        onStop={() => {}}
        running={false}
        disabled={false}
        placeholder=""
        focusKey={null}
        simple
        webSearch={{ value: "on", onChange, disabled: true, disabledReason: "Ricerca web disattivata in Solo locale" }}
      />,
    );
    const btn = screen.getByRole("button", { name: "Ricerca web: Spenta" });
    expect(btn).toBeDisabled();
    expect(btn).not.toHaveAttribute("aria-pressed");
    expect(btn).toHaveAttribute("title", "Ricerca web disattivata in Solo locale");
  });

  it("keeps the active web search mode in aria-label when only the composer is disabled", () => {
    render(
      <Composer
        value=""
        onChange={() => {}}
        onSend={() => {}}
        onStop={() => {}}
        running={false}
        disabled
        placeholder=""
        focusKey={null}
        simple
        webSearch={{ value: "on", onChange: vi.fn() }}
      />,
    );
    const btn = screen.getByRole("button", { name: "Ricerca web: Attiva" });
    expect(btn).toBeDisabled();
    expect(btn).not.toHaveAttribute("aria-pressed");
  });

  it("locks the developer mode web search selector to off with the privacy reason tooltip", () => {
    render(
      <Composer
        value=""
        onChange={() => {}}
        onSend={() => {}}
        onStop={() => {}}
        running={false}
        disabled={false}
        placeholder=""
        focusKey={null}
        simple={false}
        webSearch={{
          value: "auto",
          onChange: vi.fn(),
          disabled: true,
          disabledReason: "Ricerca web disattivata in modalità privacy «Rigorosa».",
        }}
      />,
    );
    const select = screen.getByRole("combobox", { name: "Ricerca web" });
    expect(select).toBeDisabled();
    expect(select).toHaveValue("off");
    expect(select.closest("label")).toHaveAttribute("title", "Ricerca web disattivata in modalità privacy «Rigorosa».");
  });
});

const sampleSavedPrompts: SavedPrompt[] = [
  {
    id: "prm_1",
    slug: "riassumi",
    title: "Riassunto esecutivo",
    description: "Sintetizza in punti chiave",
    body: "Riassumi {{documento}}",
    tags: ["pdf"],
    pinned: true,
    updated_at: "2026-01-01T00:00:00Z",
  },
  {
    id: "prm_2",
    slug: "traduci",
    title: "Traduci in inglese",
    description: "",
    body: "Traduci in inglese il testo seguente",
    tags: [],
    pinned: false,
    updated_at: "2026-01-02T00:00:00Z",
  },
];

const sampleSlashPrompts: SlashPromptItem[] = sampleSavedPrompts.map((prompt) => ({
  kind: "saved",
  key: `saved:${prompt.id}`,
  slug: prompt.slug,
  title: prompt.title,
  description: prompt.description,
  varCount: prompt.body.includes("{{") ? 1 : 0,
  prompt,
}));

function SlashHarness({
  onSelectSlashPrompt = vi.fn(),
  promptsOpen = false,
  onOpenPrompts = vi.fn(),
}: {
  onSelectSlashPrompt?: (item: SlashPromptItem) => void;
  promptsOpen?: boolean;
  onOpenPrompts?: () => void;
}) {
  const [value, setValue] = useState("");
  return (
    <div>
      <Composer
        value={value}
        onChange={setValue}
        onSend={() => {}}
        onStop={() => {}}
        running={false}
        disabled={false}
        placeholder="Scrivi…"
        focusKey={null}
        onOpenPrompts={onOpenPrompts}
        promptsOpen={promptsOpen}
        slashPrompts={sampleSlashPrompts}
        onSelectSlashPrompt={(item) => onSelectSlashPrompt(item)}
      />
      <button type="button">Fuori</button>
    </div>
  );
}

describe("Composer slash command combobox and Prompts button accessibility", () => {
  it("applies combobox ARIA on / trigger, keeps footer outside listbox, sets option ids and tabIndex=-1, and clears on Escape", async () => {
    const user = userEvent.setup();
    const { container } = render(<SlashHarness />);

    const textarea = screen.getByRole("textbox", { name: "Messaggio" });
    expect(textarea).not.toHaveAttribute("role", "combobox");
    expect(textarea).not.toHaveAttribute("aria-expanded");
    expect(textarea).not.toHaveAttribute("aria-controls");
    expect(textarea).not.toHaveAttribute("aria-activedescendant");

    await user.type(textarea, "/");

    const listbox = screen.getByRole("listbox", { name: "Suggerimenti comandi slash" });
    expect(listbox).toHaveClass("ws-slash-list");
    expect(listbox.id).toBeTruthy();

    // Footer must live outside the listbox so listbox only contains option elements.
    const footer = container.querySelector(".ws-slash-footer");
    expect(footer).not.toBeNull();
    expect(listbox.contains(footer)).toBe(false);

    const options = within(listbox).getAllByRole("option");
    expect(options).toHaveLength(2);
    for (const opt of options) {
      expect(opt.id).toBeTruthy();
      expect(opt).toHaveAttribute("tabindex", "-1");
    }

    expect(textarea).toHaveAttribute("role", "combobox");
    expect(textarea).toHaveAttribute("aria-autocomplete", "list");
    expect(textarea).toHaveAttribute("aria-expanded", "true");
    expect(textarea).toHaveAttribute("aria-controls", listbox.id);
    expect(textarea).toHaveAttribute("aria-activedescendant", options[0].id);

    await user.keyboard("{ArrowDown}");
    expect(textarea).toHaveAttribute("aria-activedescendant", options[1].id);
    expect(options[1]).toHaveAttribute("aria-selected", "true");

    await user.keyboard("{ArrowUp}");
    expect(textarea).toHaveAttribute("aria-activedescendant", options[0].id);
    expect(options[0]).toHaveAttribute("aria-selected", "true");

    await user.keyboard("{Escape}");
    expect(screen.queryByRole("listbox", { name: "Suggerimenti comandi slash" })).toBeNull();
    expect(textarea).not.toHaveAttribute("role", "combobox");
    expect(textarea).not.toHaveAttribute("aria-expanded");
    expect(textarea).not.toHaveAttribute("aria-controls");
    expect(textarea).not.toHaveAttribute("aria-activedescendant");
  });

  it("dismisses slash popover on outside mousedown and on blur outside the composer anchor", async () => {
    const user = userEvent.setup();
    render(<SlashHarness />);

    const textarea = screen.getByRole("textbox", { name: "Messaggio" });
    await user.type(textarea, "/");
    expect(screen.getByRole("listbox", { name: "Suggerimenti comandi slash" })).toBeInTheDocument();

    // Outside mousedown dismisses the popover.
    fireEvent.mouseDown(screen.getByRole("button", { name: "Fuori" }));
    expect(screen.queryByRole("listbox", { name: "Suggerimenti comandi slash" })).toBeNull();
    expect(textarea).not.toHaveAttribute("role", "combobox");

    // Typing again reopens, then blurring out of composer anchor dismisses it.
    await user.type(textarea, "r");
    expect(screen.getByRole("listbox", { name: "Suggerimenti comandi slash" })).toBeInTheDocument();

    const outsideBtn = screen.getByRole("button", { name: "Fuori" });
    fireEvent.blur(textarea, { relatedTarget: outsideBtn });
    expect(screen.queryByRole("listbox", { name: "Suggerimenti comandi slash" })).toBeNull();
  });

  it("sets id and conditional aria-controls on the Prompts toggle button", () => {
    const { rerender } = render(<SlashHarness promptsOpen={false} />);
    const btn = screen.getByRole("button", { name: "Prompt" });
    expect(btn).toHaveAttribute("id", PROMPTS_BUTTON_ID);
    expect(btn).toHaveAttribute("aria-expanded", "false");
    expect(btn).not.toHaveAttribute("aria-controls");

    rerender(<SlashHarness promptsOpen={true} />);
    expect(btn).toHaveAttribute("aria-expanded", "true");
    expect(btn).toHaveAttribute("aria-controls", PROMPTS_PANEL_ID);
  });
});
