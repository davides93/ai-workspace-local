import { useState } from "react";
import { describe, expect, it, vi } from "vitest";
import type { KbCollection } from "../../../shared/api/types";
import { renderIn, screen } from "../../../test-utils/render";
import type { PendingFile } from "../model/pending";
import { Composer } from "./Composer";

const NOW = "2026-12-14T12:00:00.000Z";

const makeCol = (id: string, name: string): KbCollection => ({
  id,
  name,
  description: "",
  created_at: NOW,
  documents: 1,
  chunks: 4,
  chunk_size: 800,
  chunk_overlap: 100,
  top_k: 5,
  min_similarity: 0,
  embedded_chunks: 4,
});

const makePending = (key: string, name: string): PendingFile => ({
  key,
  name,
  mime: "text/plain",
  size: 128,
  kind: "text",
  file: new File(["hello"], name, { type: "text/plain" }),
});

function KnowledgeChipHarness({ initial }: { initial: KbCollection[] }) {
  const [selected, setSelected] = useState(initial);
  return (
    <Composer
      value=""
      onChange={vi.fn()}
      onSend={vi.fn()}
      onStop={vi.fn()}
      running={false}
      disabled={false}
      placeholder="Scrivi"
      focusKey={null}
      knowledge={{
        collections: initial,
        selected,
        onToggle: vi.fn(),
        onRemove: (id) => setSelected((prev) => prev.filter((c) => c.id !== id)),
      }}
    />
  );
}

function AttachmentChipHarness({ initial }: { initial: PendingFile[] }) {
  const [items, setItems] = useState(initial);
  return (
    <Composer
      value=""
      onChange={vi.fn()}
      onSend={vi.fn()}
      onStop={vi.fn()}
      running={false}
      disabled={false}
      placeholder="Scrivi"
      focusKey={null}
      attachments={{
        items,
        onAdd: vi.fn(),
        onRemove: (key) => setItems((prev) => prev.filter((f) => f.key !== key)),
      }}
    />
  );
}

describe("Composer knowledge and attachment chip removal focus", () => {
  it("moves focus to adjacent knowledge chip and then to the composer textarea", async () => {
    const cols = [makeCol("kb_1", "Contratti"), makeCol("kb_2", "Fatture")];

    const { user } = renderIn(<KnowledgeChipHarness initial={cols} />);
    const removeFirst = screen.getByRole("button", { name: /Rimuovi .*Contratti/i });
    removeFirst.focus();
    await user.keyboard("{Enter}");

    const removeSecond = screen.getByRole("button", { name: /Rimuovi .*Fatture/i });
    expect(document.activeElement).toBe(removeSecond);

    await user.keyboard("{Enter}");
    expect(document.activeElement).toBe(screen.getByRole("textbox", { name: "Messaggio" }));
  });

  it("moves focus to adjacent pending file chip and then to the composer textarea", async () => {
    const initial = [makePending("f1", "a.txt"), makePending("f2", "b.txt")];

    const { user } = renderIn(<AttachmentChipHarness initial={initial} />);
    const removeFirst = screen.getByRole("button", { name: /Rimuovi .*a\.txt/i });
    removeFirst.focus();
    await user.keyboard("{Enter}");

    const removeSecond = screen.getByRole("button", { name: /Rimuovi .*b\.txt/i });
    expect(document.activeElement).toBe(removeSecond);

    await user.keyboard("{Enter}");
    expect(document.activeElement).toBe(screen.getByRole("textbox", { name: "Messaggio" }));
  });
});
