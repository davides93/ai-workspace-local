import { fireEvent, render, screen } from "@testing-library/react";
import { useRef, useState } from "react";
import { describe, expect, it, vi } from "vitest";
import type { QueuedMessage } from "../../../shared/api/types";
import { Composer } from "./Composer";
import { QueuedMessagesTray } from "./QueuedMessagesTray";

const sampleItems: QueuedMessage[] = [
  {
    id: "q-1",
    session_id: "s-1",
    seq: 1,
    input: "Riassumi i punti chiave",
    created_at: "2026-12-31T10:00:00Z",
    updated_at: "2026-12-31T10:00:00Z",
  },
  {
    id: "q-2",
    session_id: "s-1",
    seq: 2,
    input: "Aggiungi una tabella di confronto",
    attachments: [{ name: "report.pdf", mime: "application/pdf", size: 1024 }],
    created_at: "2026-12-31T10:01:00Z",
    updated_at: "2026-12-31T10:01:00Z",
  },
];

function RemoveFocusHarness() {
  const [items, setItems] = useState<QueuedMessage[]>([sampleItems[0]]);
  const ref = useRef<HTMLTextAreaElement>(null);
  return (
    <div>
      <QueuedMessagesTray
        items={items}
        fallbackRef={ref}
        onSendNow={vi.fn()}
        onEdit={vi.fn()}
        onDelete={(id) => setItems((prev) => prev.filter((x) => x.id !== id))}
      />
      <textarea ref={ref} aria-label="Messaggio" />
    </div>
  );
}

describe("QueuedMessagesTray", () => {
  it("renders numbered FIFO items, scope badge, attachment count, and row actions", () => {
    const onSendNow = vi.fn();
    const onEdit = vi.fn().mockResolvedValue(true);
    const onDelete = vi.fn();

    render(<QueuedMessagesTray items={sampleItems} onSendNow={onSendNow} onEdit={onEdit} onDelete={onDelete} />);

    expect(screen.getByRole("region", { name: "Messaggi in coda" })).toBeInTheDocument();
    expect(screen.getByText("Messaggi in coda (2)")).toBeInTheDocument();
    expect(screen.getByText("Salvati nella sessione")).toBeInTheDocument();
    expect(screen.getByText("Riassumi i punti chiave")).toBeInTheDocument();
    expect(screen.getByText("Aggiungi una tabella di confronto")).toBeInTheDocument();
    expect(screen.getByText("1 file")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: /Invia ora: Riassumi i punti chiave/i }));
    expect(onSendNow).toHaveBeenCalledWith("q-1");

    fireEvent.click(screen.getByRole("button", { name: /Elimina messaggio in coda: Aggiungi una tabella/i }));
    expect(onDelete).toHaveBeenCalledWith("q-2");
  });

  it("shows temporary scope label for ephemeral sessions", () => {
    render(
      <QueuedMessagesTray items={[sampleItems[0]]} ephemeral onSendNow={vi.fn()} onEdit={vi.fn()} onDelete={vi.fn()} />,
    );
    expect(screen.getByText("Solo in memoria (temporanea)")).toBeInTheDocument();
  });

  it("supports inline edit with Enter to save and Escape to cancel", async () => {
    const onEdit = vi.fn().mockResolvedValue(true);

    render(<QueuedMessagesTray items={[sampleItems[0]]} onSendNow={vi.fn()} onEdit={onEdit} onDelete={vi.fn()} />);

    fireEvent.click(screen.getByRole("button", { name: /Modifica messaggio in coda/i }));
    const editor = screen.getByRole("textbox", { name: "Modifica messaggio in coda" });
    expect(editor).toHaveValue("Riassumi i punti chiave");

    // Escape cancels without saving.
    fireEvent.change(editor, { target: { value: "Modifica annullata" } });
    fireEvent.keyDown(editor, { key: "Escape" });
    expect(onEdit).not.toHaveBeenCalled();
    expect(screen.queryByRole("textbox", { name: "Modifica messaggio in coda" })).toBeNull();

    // Enter saves the edited text.
    fireEvent.click(screen.getByRole("button", { name: /Modifica messaggio in coda/i }));
    const editor2 = screen.getByRole("textbox", { name: "Modifica messaggio in coda" });
    fireEvent.change(editor2, { target: { value: "Riassunto aggiornato" } });
    fireEvent.keyDown(editor2, { key: "Enter" });
    expect(onEdit).toHaveBeenCalledWith("q-1", "Riassunto aggiornato");
  });

  it("restores focus to fallback composer when the last queued item is removed", () => {
    render(<RemoveFocusHarness />);
    fireEvent.click(screen.getByRole("button", { name: /Elimina messaggio in coda/i }));
    expect(screen.queryByRole("region", { name: "Messaggi in coda" })).toBeNull();
    expect(screen.getByRole("textbox", { name: "Messaggio" })).toHaveFocus();
  });
});

describe("Composer queue mode", () => {
  it("submits to queue on plain Enter and Queue click while running, preserving Ctrl+Enter branch and Esc stop", () => {
    const onSend = vi.fn();
    const onQueue = vi.fn();
    const onBranchSend = vi.fn();
    const onStop = vi.fn();

    render(
      <Composer
        value="Domanda in coda"
        onChange={() => {}}
        onSend={onSend}
        onQueue={onQueue}
        onBranchSend={onBranchSend}
        onStop={onStop}
        running={true}
        disabled={false}
        placeholder="Scrivi…"
        focusKey={null}
        queue={{
          items: sampleItems,
          onSendNow: vi.fn(),
          onEdit: vi.fn(),
          onDelete: vi.fn(),
        }}
      />,
    );

    const textbox = screen.getByRole("textbox", { name: "Messaggio" });
    const queueBtn = screen.getByRole("button", { name: "Accoda" });
    expect(queueBtn).toBeEnabled();
    expect(screen.getByRole("button", { name: "Ferma" })).toBeInTheDocument();
    expect(screen.getByRole("region", { name: "Messaggi in coda" })).toBeInTheDocument();

    fireEvent.click(queueBtn);
    expect(onQueue).toHaveBeenCalledWith("Domanda in coda");
    expect(onSend).not.toHaveBeenCalled();

    fireEvent.keyDown(textbox, { key: "Enter" });
    expect(onQueue).toHaveBeenCalledTimes(2);
    expect(onBranchSend).not.toHaveBeenCalled();

    fireEvent.keyDown(textbox, { key: "Enter", ctrlKey: true });
    expect(onBranchSend).toHaveBeenCalledWith("Domanda in coda");
    expect(onQueue).toHaveBeenCalledTimes(2);

    fireEvent.keyDown(textbox, { key: "Escape" });
    expect(onStop).toHaveBeenCalledTimes(1);
  });

  it("hides Queue and keeps Send active when paused on an interactive prompt", () => {
    const onSend = vi.fn();
    const onQueue = vi.fn();

    render(
      <Composer
        value="Risposta al prompt"
        onChange={() => {}}
        onSend={onSend}
        onQueue={onQueue}
        onStop={vi.fn()}
        running={true}
        waitingPrompt={true}
        disabled={false}
        placeholder="Scrivi…"
        focusKey={null}
      />,
    );

    expect(screen.queryByRole("button", { name: "Accoda" })).toBeNull();
    expect(screen.getByRole("button", { name: "Invia" })).toBeEnabled();

    fireEvent.keyDown(screen.getByRole("textbox", { name: "Messaggio" }), { key: "Enter" });
    expect(onSend).toHaveBeenCalledWith("Risposta al prompt");
    expect(onQueue).not.toHaveBeenCalled();
  });
});
