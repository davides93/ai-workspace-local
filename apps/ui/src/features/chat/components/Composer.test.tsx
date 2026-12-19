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

  it("shows Cloud · Masked badge and clickable privacy summary in simple mode", () => {
    const onOpenPrivacy = vi.fn();
    render(
      <Composer
        value="" onChange={() => {}} onSend={() => {}} onStop={() => {}} running={false} disabled={false}
        placeholder="" focusKey={null} voice={voice} simple
        routing="cloud" cloudMasked localOnly={false}
        privacySummary="Privacy: Maschera · Immagini: Chiedi"
        onOpenPrivacy={onOpenPrivacy}
      />,
    );
    expect(screen.getByText("Cloud · Mascherato")).toBeInTheDocument();
    const btn = screen.getByRole("button", { name: "Privacy: Maschera · Immagini: Chiedi" });
    btn.click();
    expect(onOpenPrivacy).toHaveBeenCalledTimes(1);
  });
});

describe("Composer active run parallel action", () => {
  it("keeps the textarea editable while running and enables «Chiedi in un nuovo branch» when text is present", () => {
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
  });
});

describe("Composer web search toggle", () => {
  it("renders the globe toggle in Simple mode and toggles between auto and on", () => {
    const onChange = vi.fn();
    const { rerender } = render(
      <Composer
        value="" onChange={() => {}} onSend={() => {}} onStop={() => {}} running={false} disabled={false}
        placeholder="" focusKey={null} simple
        webSearch={{ value: "auto", onChange }}
      />,
    );
    const btn = screen.getByRole("button", { name: "Ricerca web" });
    expect(btn).toBeEnabled();
    expect(btn).toHaveAttribute("aria-pressed", "false");
    fireEvent.click(btn);
    expect(onChange).toHaveBeenCalledWith("on");

    rerender(
      <Composer
        value="" onChange={() => {}} onSend={() => {}} onStop={() => {}} running={false} disabled={false}
        placeholder="" focusKey={null} simple
        webSearch={{ value: "on", onChange }}
      />,
    );
    expect(screen.getByRole("button", { name: "Ricerca web" })).toHaveAttribute("aria-pressed", "true");
    fireEvent.click(screen.getByRole("button", { name: "Ricerca web" }));
    expect(onChange).toHaveBeenLastCalledWith("auto");
  });

  it("renders both the globe toggle and the Auto/On/Off selector in Developer mode", () => {
    const onChange = vi.fn();
    render(
      <Composer
        value="" onChange={() => {}} onSend={() => {}} onStop={() => {}} running={false} disabled={false}
        placeholder="" focusKey={null} simple={false}
        webSearch={{ value: "auto", onChange }}
      />,
    );
    expect(screen.getByRole("button", { name: "Ricerca web" })).toBeEnabled();
    const select = screen.getByRole("combobox", { name: "Ricerca web" });
    expect(select).toHaveValue("auto");
    fireEvent.change(select, { target: { value: "off" } });
    expect(onChange).toHaveBeenCalledWith("off");
  });

  it("disables the toggle with a tooltip when global search.provider is off (Local only)", () => {
    const onChange = vi.fn();
    render(
      <Composer
        value="" onChange={() => {}} onSend={() => {}} onStop={() => {}} running={false} disabled={false}
        placeholder="" focusKey={null} simple
        webSearch={{ value: "on", onChange, disabled: true, disabledReason: "Ricerca web disattivata in Solo locale" }}
      />,
    );
    const btn = screen.getByRole("button", { name: "Ricerca web" });
    expect(btn).toBeDisabled();
    expect(btn).toHaveAttribute("aria-pressed", "false");
    expect(btn).toHaveAttribute("title", "Ricerca web disattivata in Solo locale");
  });
});
