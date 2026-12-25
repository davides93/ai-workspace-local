import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { useState } from "react";
import { describe, expect, it, vi } from "vitest";
import { MockTransport } from "../../../shared/api/mock";
import type { ApprovalRequest } from "../../../shared/api/types";
import { qk } from "../../../shared/query/keys";
import { renderIn } from "../../../test-utils/render";
import { ApprovalDrawer } from "./ApprovalDrawer";

const standardRequest = (over: Partial<ApprovalRequest> = {}): ApprovalRequest => ({
  id: "ap_shell",
  run_id: "run_1",
  tool: "shell",
  args: { command: "rm -rf tmp" },
  reason: "Rimuove file temporanei.",
  risk: "high",
  ...over,
});

const privacyRequest = (over: Partial<ApprovalRequest> = {}): ApprovalRequest => ({
  id: "ap_privacy",
  run_id: "run_2",
  tool: "cloud_image_consent",
  args: { runtime: "remote-openai", runtime_name: "OpenAI", model: "gpt-4o", image_count: 1 },
  reason: "1 attached image held",
  risk: "medium",
  ...over,
});

const cloudRequest = (over: Partial<ApprovalRequest> = {}): ApprovalRequest => ({
  id: "ap_cloud",
  run_id: "run_3",
  tool: "cloud_escalation",
  args: {
    runtime: "remote-openai",
    runtime_name: "OpenAI Remote",
    model: "gpt-4o",
    reason: "Contesto lungo",
  },
  reason: "Invio al cloud",
  risk: "low",
  ...over,
});

function DrawerHarness({
  initial,
  bindSetter,
}: {
  initial: ApprovalRequest[];
  bindSetter: (setter: React.Dispatch<React.SetStateAction<ApprovalRequest[]>>) => void;
}) {
  const [items, setItems] = useState(initial);
  bindSetter(setItems);
  return <ApprovalDrawer items={items} onClose={vi.fn()} />;
}

function createControlledDrawer(initial: ApprovalRequest[], opts: { failRespond?: boolean } = {}) {
  const api = new MockTransport();
  let setExternalItems!: React.Dispatch<React.SetStateAction<ApprovalRequest[]>>;
  const respondSpy = vi.fn(async (id: string) => {
    if (opts.failRespond) throw new Error("network error");
    setExternalItems((prev) => prev.filter((item) => item.id !== id));
  });
  api.respondApproval = respondSpy;

  const view = renderIn(
    <DrawerHarness
      initial={initial}
      bindSetter={(setter) => {
        setExternalItems = setter;
      }}
    />,
    api,
  );
  view.client.setQueryData(qk.approvals(), initial);
  return {
    ...view,
    respondSpy,
    setItems: (updater: ApprovalRequest[] | ((prev: ApprovalRequest[]) => ApprovalRequest[])) =>
      setExternalItems(updater),
  };
}

describe("ApprovalDrawer", () => {
  it("moves DOM focus, scrolls into view, and updates LiveStatus on ArrowDown/ArrowUp across all three card variants", async () => {
    const items = [standardRequest(), privacyRequest(), cloudRequest()];
    const { user } = createControlledDrawer(items);

    const dialog = screen.getByRole("dialog", { name: "Conferme in attesa (3)" });
    const status = dialog.querySelector<HTMLElement>(".apv-status")!;
    expect(status).toHaveAttribute("role", "status");
    expect(status).toHaveAttribute("aria-live", "polite");
    expect(status).toHaveAttribute("aria-atomic", "true");

    const cards = Array.from(dialog.querySelectorAll<HTMLElement>("[data-approval-card]"));
    expect(cards).toHaveLength(3);
    const scrollSpies = cards.map((card) => {
      const spy = vi.fn();
      card.scrollIntoView = spy;
      return spy;
    });

    // ArrowDown -> privacy consent card (2 of 3)
    await user.keyboard("{ArrowDown}");
    expect(document.activeElement).toBe(cards[1]);
    expect(cards[1]).toHaveAttribute("aria-current", "true");
    expect(scrollSpies[1]).toHaveBeenCalledWith({ block: "nearest" });
    expect(status).toHaveTextContent(
      "Richiesta 2 di 3: Privacy cloud · Immagine in attesa, rischio medio. 3 conferme in attesa.",
    );

    // ArrowDown -> cloud escalation card (3 of 3)
    await user.keyboard("{ArrowDown}");
    expect(document.activeElement).toBe(cards[2]);
    expect(cards[2]).toHaveAttribute("aria-current", "true");
    expect(scrollSpies[2]).toHaveBeenCalledWith({ block: "nearest" });
    expect(status).toHaveTextContent(
      "Richiesta 3 di 3: Inviare questa richiesta a un modello cloud?, rischio basso. 3 conferme in attesa.",
    );

    // ArrowDown wraps to standard card (1 of 3)
    await user.keyboard("{ArrowDown}");
    expect(document.activeElement).toBe(cards[0]);
    expect(cards[0]).toHaveAttribute("aria-current", "true");
    expect(scrollSpies[0]).toHaveBeenCalledWith({ block: "nearest" });
    expect(status).toHaveTextContent("Richiesta 1 di 3: shell, rischio alto. 3 conferme in attesa.");

    // ArrowUp wraps back to cloud escalation card (3 of 3)
    await user.keyboard("{ArrowUp}");
    expect(document.activeElement).toBe(cards[2]);
    expect(cards[2]).toHaveAttribute("aria-current", "true");
    expect(status).toHaveTextContent(
      "Richiesta 3 di 3: Inviare questa richiesta a un modello cloud?, rischio basso. 3 conferme in attesa.",
    );
  });

  it("keeps focus on a card button or details summary when focused directly without pulling focus back to article", async () => {
    const items = [standardRequest(), cloudRequest()];
    const { user } = createControlledDrawer(items);

    const dialog = screen.getByRole("dialog", { name: "Conferme in attesa (2)" });
    const cards = Array.from(dialog.querySelectorAll<HTMLElement>("[data-approval-card]"));
    const secondSummary = cards[1].querySelector<HTMLElement>("summary")!;

    await user.click(secondSummary);
    expect(document.activeElement).toBe(secondSummary);
    expect(cards[1]).toHaveAttribute("aria-current", "true");

    const firstAllow = within(cards[0]).getByRole("button", { name: "Consenti" });
    act(() => {
      firstAllow.focus();
    });
    expect(document.activeElement).toBe(firstAllow);
    expect(cards[0]).toHaveAttribute("aria-current", "true");
  });

  it("restores focus to the next card, previous card, and drawer fallback as cards are resolved and announces each change", async () => {
    const items = [
      standardRequest({ id: "ap_1", tool: "shell", risk: "high" }),
      standardRequest({ id: "ap_2", tool: "fs_write", risk: "medium" }),
      standardRequest({ id: "ap_3", tool: "git_push", risk: "low" }),
    ];
    const { user } = createControlledDrawer(items);

    const dialog = screen.getByRole("dialog");
    const status = dialog.querySelector<HTMLElement>(".apv-status")!;

    // Select middle card ("fs_write") with ArrowDown, then resolve it via Alt+Shift+A
    await user.keyboard("{ArrowDown}");
    expect(document.activeElement).toBe(within(dialog).getByRole("article", { name: "fs_write" }));

    fireEvent.keyDown(window, { key: "A", code: "KeyA", altKey: true, shiftKey: true });

    await waitFor(() => {
      expect(within(dialog).queryByRole("article", { name: "fs_write" })).toBeNull();
    });
    // Focus moves to the next card ("git_push", now index 1 of 2)
    expect(document.activeElement).toBe(within(dialog).getByRole("article", { name: "git_push" }));
    expect(status).toHaveTextContent("Richiesta 2 di 2: git_push, rischio basso. 2 conferme in attesa.");

    // Resolve the last card ("git_push") via its Deny button -> focus moves to previous card ("shell")
    const gitPushCard = within(dialog).getByRole("article", { name: "git_push" });
    await user.click(within(gitPushCard).getByRole("button", { name: "Nega" }));

    await waitFor(() => {
      expect(within(dialog).queryByRole("article", { name: "git_push" })).toBeNull();
    });
    expect(document.activeElement).toBe(within(dialog).getByRole("article", { name: "shell" }));
    expect(status).toHaveTextContent("Richiesta 1 di 1: shell, rischio alto. 1 conferma in attesa.");

    // Resolve the only remaining card ("shell") while mounted -> focus moves to drawer fallback container
    const shellCard = within(dialog).getByRole("article", { name: "shell" });
    await user.click(within(shellCard).getByRole("button", { name: "Consenti" }));

    await waitFor(() => {
      expect(within(dialog).queryByRole("article", { name: "shell" })).toBeNull();
    });
    expect(dialog.contains(document.activeElement)).toBe(true);
    expect(document.activeElement).toHaveAttribute("tabindex", "-1");
    expect(status).toHaveTextContent("0 conferme in attesa");
  });

  it("leaves focus intact when respond fails and does not steal focus when a background poll shrinks items", async () => {
    const items = [standardRequest({ id: "ap_1", tool: "shell" }), standardRequest({ id: "ap_2", tool: "fs_write" })];
    const { user, setItems } = createControlledDrawer(items, { failRespond: true });

    const dialog = screen.getByRole("dialog");
    const closeBtn = within(dialog).getByRole("button", { name: "Chiudi" });
    const allowBtn = within(within(dialog).getByRole("article", { name: "shell" })).getByRole("button", {
      name: "Consenti",
    });

    // Clicking Allow when respond fails keeps the card in items and does not move focus to another card
    await user.click(allowBtn);
    await waitFor(() => expect(allowBtn).toBeEnabled());
    expect(within(dialog).getByRole("article", { name: "shell" })).toBeInTheDocument();
    expect(document.activeElement).not.toBe(within(dialog).getByRole("article", { name: "fs_write" }));

    // Background poll removes a card without markRemoved -> focus stays on the Close button
    act(() => {
      closeBtn.focus();
    });
    expect(document.activeElement).toBe(closeBtn);
    act(() => {
      setItems((prev) => prev.slice(0, 1));
    });
    await waitFor(() => {
      expect(within(dialog).queryByRole("article", { name: "fs_write" })).toBeNull();
    });
    expect(document.activeElement).toBe(closeBtn);
  });
});
