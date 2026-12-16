import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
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
