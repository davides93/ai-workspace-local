import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen } from "@testing-library/react";
import { type ReactNode, useState } from "react";
import { describe, expect, it, vi } from "vitest";
import { ApiProvider } from "../../../shared/api/context";
import { MockTransport } from "../../../shared/api/mock";
import type { KbCollection } from "../../../shared/api/types";
import { Markdown } from "../../../shared/ui/Markdown";
import type { Item, KbCitation } from "../model/items";
import { CitationDrawer } from "./CitationDrawer";
import { Composer } from "./Composer";
import { ItemView } from "./ItemView";

const sampleCitations: KbCitation[] = [
  {
    index: 1,
    chunk_id: "c-1",
    document_name: "contratto-2026.pdf",
    collection_name: "Contratti",
    part: 3,
    score: 0.92,
    text: "Il recesso anticipato richiede un preavviso scritto di almeno 30 giorni.",
  },
  {
    index: 2,
    chunk_id: "c-2",
    document_name: "policy-spese.md",
    collection_name: "Manuali",
    part: 1,
    score: 0.85,
    text: "Le trasferte devono essere approvate prima della partenza.",
  },
];

describe("Markdown citation rendering safety", () => {
  it("renders inline [N] citations only in prose, leaving code blocks, inline code, and markdown links untouched", () => {
    const onCite = vi.fn();
    const md = [
      "Secondo il contratto [1] e la policy [2], oppure un link [1](https://example.com) e codice `[1]`.",
      "",
      "```ts",
      "const arr = items[1];",
      "```",
    ].join("\n");

    const { container } = render(
      <Markdown
        text={md}
        renderCitation={(n) => (
          <button type="button" className="ws-cite-pill" onClick={() => onCite(n)}>
            [{n}]
          </button>
        )}
      />,
    );

    const pills = container.querySelectorAll("button.ws-cite-pill");
    expect(pills).toHaveLength(2);
    fireEvent.click(pills[0]);
    expect(onCite).toHaveBeenCalledWith(1);

    const link = screen.getByRole("link", { name: "1" });
    expect(link).toHaveAttribute("href", "https://example.com");

    const inlineCode = container.querySelector("code:not(pre code)");
    expect(inlineCode?.textContent).toBe("[1]");
    expect(inlineCode?.querySelector("button")).toBeNull();

    const codeBlock = container.querySelector("pre");
    expect(codeBlock?.textContent).toContain("items[1]");
    expect(codeBlock?.querySelector("button")).toBeNull();
  });
});

function withApi(ui: ReactNode) {
  const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return (
    <QueryClientProvider client={qc}>
      <ApiProvider api={new MockTransport()}>{ui}</ApiProvider>
    </QueryClientProvider>
  );
}

describe("ItemView citations and CitationDrawer", () => {
  it("renders clickable inline citation pills and a Sources strip that open the passage drawer", () => {
    const onSelect = vi.fn();
    const item: Item = {
      id: "t1",
      kind: "text",
      text: "Serve un preavviso di 30 giorni [1].",
      streaming: false,
      citations: sampleCitations,
    };

    render(
      withApi(<ItemView it={item} onRespond={() => {}} onAction={() => {}} busy={false} onSelectCitation={onSelect} />),
    );

    // Inline pill [1] + Sources strip button both open citation 1
    const cite1Buttons = screen.getAllByRole("button", { name: /contratto-2026\.pdf/i });
    expect(cite1Buttons).toHaveLength(2);
    fireEvent.click(cite1Buttons[0]);
    expect(onSelect).toHaveBeenCalledWith(sampleCitations[0]);

    // Sources strip shows both sources
    expect(screen.getByText("Fonti")).toBeInTheDocument();
    const secondSource = screen.getByText("policy-spese.md").closest("button");
    expect(secondSource).not.toBeNull();
    fireEvent.click(secondSource!);
    expect(onSelect).toHaveBeenCalledWith(sampleCitations[1]);
  });

  it("renders no Sources strip when an assistant reply has no citations", () => {
    const item: Item = {
      id: "t2",
      kind: "text",
      text: "Risposta normale senza citazioni [1].",
      streaming: false,
    };

    const { container } = render(withApi(<ItemView it={item} onRespond={() => {}} onAction={() => {}} busy={false} />));
    expect(screen.queryByText("Fonti")).toBeNull();
    expect(container.querySelector(".ws-sources")).toBeNull();
    expect(container.querySelector(".ws-cite-pill")).toBeNull();
  });

  it("displays document title, collection, part number, and excerpt in CitationDrawer", () => {
    render(<CitationDrawer citation={sampleCitations[0]} onClose={() => {}} />);
    expect(screen.getByText("contratto-2026.pdf")).toBeInTheDocument();
    expect(screen.getByText("Contratti")).toBeInTheDocument();
    expect(screen.getByText("Parte 3")).toBeInTheDocument();
    expect(screen.getByText(sampleCitations[0].text)).toBeInTheDocument();
  });
});

function ComposerHarness({
  collections,
  onAttachUrl,
}: {
  collections: KbCollection[];
  onAttachUrl?: (url: string) => void;
}) {
  const [value, setValue] = useState("");
  const [selected, setSelected] = useState<KbCollection[]>([]);
  return (
    <Composer
      value={value}
      onChange={setValue}
      onSend={() => {}}
      onStop={() => {}}
      running={false}
      disabled={false}
      placeholder="Scrivi…"
      focusKey={null}
      knowledge={{
        collections,
        selected,
        onToggle: (col) =>
          setSelected((prev) =>
            prev.some((c) => c.id === col.id) ? prev.filter((c) => c.id !== col.id) : [...prev, col],
          ),
        onRemove: (id) => setSelected((prev) => prev.filter((c) => c.id !== id)),
        onAttachUrl,
      }}
    />
  );
}

describe("Composer # collection scoping", () => {
  const collections: KbCollection[] = [
    {
      id: "col-contratti",
      name: "Contratti",
      description: "Contratti attivi",
      documents: 4,
      chunks: 24,
      embedded_chunks: 24,
      chunk_size: 1200,
      chunk_overlap: 150,
      top_k: 5,
      min_similarity: 0.25,
      created_at: "2026-12-16T10:00:00Z",
    },
    {
      id: "col-manuali",
      name: "Manuali",
      description: "Procedure interne",
      documents: 2,
      chunks: 11,
      embedded_chunks: 11,
      chunk_size: 1200,
      chunk_overlap: 150,
      top_k: 5,
      min_similarity: 0.25,
      created_at: "2026-12-16T10:00:00Z",
    },
  ];

  it("opens the collection picker on #, filters, selects with Enter, strips #query, and removes chips", () => {
    render(<ComposerHarness collections={collections} />);
    const textarea = screen.getByRole("textbox", { name: "Messaggio" }) as HTMLTextAreaElement;

    // Typing #con triggers the popover filtered to Contratti
    fireEvent.change(textarea, { target: { value: "Controlla #con", selectionStart: 14 } });
    expect(screen.getByRole("listbox", { name: "Scegli una raccolta" })).toBeInTheDocument();
    expect(screen.getByRole("option", { name: /Contratti/ })).toBeInTheDocument();
    expect(screen.queryByRole("option", { name: /Manuali/ })).toBeNull();

    // Pressing Enter selects Contratti, strips #con, and adds a removable chip
    fireEvent.keyDown(textarea, { key: "Enter" });
    expect(textarea.value).toBe("Controlla ");
    const removeBtn = screen.getByRole("button", { name: /Rimuovi.*Contratti/i });
    expect(removeBtn).toBeInTheDocument();

    // Clicking remove removes the chip
    fireEvent.click(removeBtn);
    expect(screen.queryByRole("button", { name: /Rimuovi.*Contratti/i })).toBeNull();

    // Toolbar button also opens the collection picker
    fireEvent.click(screen.getByRole("button", { name: "Allega documenti" }));
    expect(screen.getByRole("listbox", { name: "Scegli una raccolta" })).toBeInTheDocument();
  });

  it("offers Attach webpage on #https://..., strips the token, and calls onAttachUrl", () => {
    const onAttachUrl = vi.fn();
    render(<ComposerHarness collections={collections} onAttachUrl={onAttachUrl} />);
    const textarea = screen.getByRole("textbox", { name: "Messaggio" }) as HTMLTextAreaElement;

    const draft = "Riassumi #https://docs.example.com/guide";
    fireEvent.change(textarea, { target: { value: draft, selectionStart: draft.length } });
    expect(screen.getByRole("option", { name: /Allega pagina web/ })).toBeInTheDocument();

    fireEvent.keyDown(textarea, { key: "Enter" });
    expect(textarea.value).toBe("Riassumi ");
    expect(onAttachUrl).toHaveBeenCalledWith("https://docs.example.com/guide");
  });
});
