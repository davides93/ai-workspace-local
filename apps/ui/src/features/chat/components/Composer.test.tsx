import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { Composer } from "./Composer";
import type { VoiceController } from "../useVoice";

// Dictation in the simple interface is a labelled button; in the developer interface it stays the bare microphone icon.
const voice = { supported: true, available: true, dictation: "off", level: 0, status: undefined, toggleDictation: vi.fn(), toggleConvo: vi.fn(), convo: "off" } as unknown as VoiceController;
const mount = (simple: boolean) => render(
  <Composer value="" onChange={() => {}} onSend={() => {}} onStop={() => {}} running={false} disabled={false} placeholder="" focusKey={null} voice={voice} simple={simple} />,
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

  it("suppresses routing and model metadata in simple mode while keeping the clickable privacy summary", () => {
    const onOpenPrivacy = vi.fn();
    render(
      <Composer
        value="" onChange={() => {}} onSend={() => {}} onStop={() => {}} running={false} disabled={false}
        placeholder="" focusKey={null} voice={voice} simple
        routing="cloud" cloudMasked localOnly={false}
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
        value="" onChange={() => {}} onSend={() => {}} onStop={() => {}} running={false} disabled={false}
        placeholder="" focusKey={null} voice={voice} simple={false}
        routing="cloud" cloudMasked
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
        value="Testo" onChange={() => {}} onSend={() => {}} onBranchSend={onBranchSend} onStop={() => {}}
        running={false} disabled={false} placeholder="Scrivi…" focusKey={null} simple
      />,
    );
    expect(screen.queryByRole("button", { name: "Chiedi in un nuovo branch" })).toBeNull();

    rerender(
      <Composer
        value="Testo" onChange={() => {}} onSend={() => {}} onBranchSend={onBranchSend} onStop={() => {}}
        running={true} waitingPrompt={true} disabled={false} placeholder="Scrivi…" focusKey={null} simple
      />,
    );
    expect(screen.queryByRole("button", { name: "Chiedi in un nuovo branch" })).toBeNull();
  });

  it("keeps the textarea editable while running, enables «Chiedi in un nuovo branch» when text is present, and preserves the Enter shortcut", () => {
    const onBranchSend = vi.fn();
    const { rerender } = render(
      <Composer
        value="" onChange={() => {}} onSend={() => {}} onBranchSend={onBranchSend} onStop={() => {}}
        running={true} disabled={false} placeholder="Scrivi…" focusKey={null}
      />,
    );
    expect(screen.getByRole("textbox", { name: "Messaggio" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Ferma" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Chiedi in un nuovo branch" })).toBeDisabled();

    rerender(
      <Composer
        value="Quante fatture ci sono?" onChange={() => {}} onSend={() => {}} onBranchSend={onBranchSend} onStop={() => {}}
        running={true} disabled={false} placeholder="Scrivi…" focusKey={null}
      />,
    );
    const btn = screen.getByRole("button", { name: "Chiedi in un nuovo branch" });
    expect(btn).toBeEnabled();
    fireEvent.click(btn);
    expect(onBranchSend).toHaveBeenCalledTimes(1);

    fireEvent.keyDown(screen.getByRole("textbox", { name: "Messaggio" }), { key: "Enter" });
    expect(onBranchSend).toHaveBeenCalledTimes(2);
  });
});
