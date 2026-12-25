import { act, fireEvent, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { MockTransport } from "../../../shared/api/mock";
import type { Memory } from "../../../shared/api/types";
import { renderIn, screen, within } from "../../../test-utils/render";
import { MemoryPanel } from "./MemoryPanel";

const NOW = "2026-12-14T12:00:00.000Z";

const makeMemory = (over: Partial<Memory> & Pick<Memory, "id" | "text">): Memory => ({
  kind: "preference",
  scope: "all",
  status: "active",
  pinned: false,
  created_at: NOW,
  updated_at: NOW,
  ...over,
});

afterEach(() => {
  vi.useRealTimers();
});

describe("MemoryPanel and MemoryItem keyboard focus and undo timer", () => {
  it("moves focus into inline editor and restores focus to Edit button on cancel and save", async () => {
    const api = new MockTransport();
    const list = [makeMemory({ id: "m1", text: "Bevo caffe amaro" })];
    api.memories = async () => list;
    api.updateMemory = async (id, patch) => {
      const idx = list.findIndex((m) => m.id === id);
      list[idx] = { ...list[idx], ...patch };
      return list[idx];
    };

    const { user } = renderIn(<MemoryPanel />, api);
    const editBtn = await screen.findByRole("button", { name: "Modifica il ricordo" });
    editBtn.focus();
    await user.keyboard("{Enter}");

    const textarea = screen.getByRole("textbox", { name: "Testo del ricordo" });
    expect(document.activeElement).toBe(textarea);

    // Cancel returns focus to the Edit button
    await user.click(screen.getByRole("button", { name: "Annulla" }));
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Modifica il ricordo" }));

    // Re-open, edit, and Save -> returns focus to the Edit button
    await user.keyboard("{Enter}");
    const editBox = screen.getByRole("textbox", { name: "Testo del ricordo" });
    expect(document.activeElement).toBe(editBox);
    await user.clear(editBox);
    await user.type(editBox, "Bevo te verde");
    await user.click(screen.getByRole("button", { name: "Salva" }));
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Modifica il ricordo" }));
  });

  it("moves focus to the adjacent memory or search input when forgetting memories or deciding proposals", async () => {
    const api = new MockTransport();
    let list = [
      makeMemory({ id: "p1", text: "Proposta uno", status: "proposed" }),
      makeMemory({ id: "p2", text: "Proposta due", status: "proposed" }),
      makeMemory({ id: "m1", text: "Ricordo uno" }),
      makeMemory({ id: "m2", text: "Ricordo due" }),
    ];
    api.memories = async () => [...list];
    api.rejectMemory = async (id) => {
      const target = list.find((m) => m.id === id) ?? makeMemory({ id, text: "" });
      list = list.filter((m) => m.id !== id);
      return { ...target, status: "forgotten" };
    };
    api.forgetMemory = async (id) => {
      const target = list.find((m) => m.id === id) ?? makeMemory({ id, text: "" });
      list = list.filter((m) => m.id !== id);
      return { ...target, status: "forgotten" };
    };

    const { user } = renderIn(<MemoryPanel />, api);
    const proposalsSection = await screen.findByRole("region", { name: "Da confermare" });

    // Reject first proposal -> focus moves to second proposal's Conferma button
    const rejectBtns = within(proposalsSection).getAllByRole("button", { name: "Scarta" });
    rejectBtns[0].focus();
    await user.keyboard("{Enter}");
    await waitFor(() => {
      expect(within(proposalsSection).queryByText("Proposta uno")).toBeNull();
    });
    expect(document.activeElement).toBe(within(proposalsSection).getByRole("button", { name: "Conferma" }));

    // Forget first known memory -> focus moves to remaining memory's Dimentica button
    const forgetBtns = screen.getAllByRole("button", { name: "Dimentica" });
    expect(forgetBtns).toHaveLength(2);
    forgetBtns[0].focus();
    await user.keyboard("{Enter}");
    await waitFor(() => expect(screen.queryByText("Ricordo uno")).toBeNull());
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Dimentica" }));

    // Forget last known memory -> focus moves to search input
    await user.keyboard("{Enter}");
    await waitFor(() => expect(screen.queryByText("Ricordo due")).toBeNull());
    expect(document.activeElement).toBe(screen.getByRole("searchbox", { name: "Cerca tra i ricordi" }));
  });

  it("pauses the 8-second undo timer on hover and focus, resumes when both end, and restores focus on close", async () => {
    const api = new MockTransport();
    let list = [makeMemory({ id: "m1", text: "Ricordo da dimenticare" })];
    api.memories = async () => [...list];
    api.forgetMemory = async (id) => {
      const target = list.find((m) => m.id === id) ?? makeMemory({ id, text: "" });
      list = list.filter((m) => m.id !== id);
      return { ...target, status: "forgotten" };
    };

    renderIn(<MemoryPanel />, api);
    const forgetBtn = await screen.findByRole("button", { name: "Dimentica" });

    vi.useFakeTimers();
    await act(async () => {
      fireEvent.click(forgetBtn);
    });

    const undoBar = screen.getByText(/Dimenticato/).closest(".th-undo") as HTMLElement;
    expect(undoBar).toBeInTheDocument();
    const undoBtn = within(undoBar).getByRole("button", { name: "Annulla" });
    const closeBtn = within(undoBar).getByRole("button", { name: "Chiudi" });

    // Advance 4s, then hover: stays visible indefinitely while hovered
    act(() => vi.advanceTimersByTime(4000));
    fireEvent.mouseEnter(undoBar);
    act(() => vi.advanceTimersByTime(20_000));
    expect(screen.getByText(/Dimenticato/)).toBeInTheDocument();

    // Focus Undo button while hovered, then mouseLeave: stays paused while focused
    fireEvent.focus(undoBtn);
    fireEvent.mouseLeave(undoBar);
    act(() => vi.advanceTimersByTime(20_000));
    expect(screen.getByText(/Dimenticato/)).toBeInTheDocument();

    // Blur out of the undo bar: remaining ~4000ms resumes
    fireEvent.blur(undoBtn, { relatedTarget: document.body });
    act(() => vi.advanceTimersByTime(3500));
    expect(screen.getByText(/Dimenticato/)).toBeInTheDocument();

    // Focus close button before expiry and dismiss via Escape -> unmounts and restores focus to search input
    closeBtn.focus();
    fireEvent.keyDown(closeBtn, { key: "Escape" });
    expect(screen.queryByText(/Dimenticato/)).toBeNull();
    expect(document.activeElement).toBe(screen.getByRole("searchbox", { name: "Cerca tra i ricordi" }));
  });
});
