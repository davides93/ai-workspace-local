import type { UseQueryResult } from "@tanstack/react-query";
import { useState } from "react";
import { describe, expect, it, vi } from "vitest";
import type { Proposal } from "../../../shared/api/types";
import { renderIn, screen, within } from "../../../test-utils/render";
import { ProposalSections } from "./ProposalSections";

const NOW = "2026-12-14T12:00:00.000Z";

const makeProposal = (over: Partial<Proposal> & Pick<Proposal, "id" | "title" | "status">): Proposal => ({
  kind: "proposal",
  source: "heartbeat",
  noticed: "Qualcosa di utile da fare.",
  instruction: "Esegui il controllo.",
  agent_id: "operator",
  created_at: NOW,
  expires_at: "2026-12-15T12:00:00.000Z",
  ...over,
});

const readyQuery = (data: Proposal[]): UseQueryResult<Proposal[]> =>
  ({
    data,
    isPending: false,
    isError: false,
    error: null,
    refetch: vi.fn(),
  }) as unknown as UseQueryResult<Proposal[]>;

function ProposalFocusHarness({ initial }: { initial: Proposal[] }) {
  const [items, setItems] = useState(initial);
  return (
    <ProposalSections
      proposals={readyQuery(items)}
      variant="page"
      doneLimit={10}
      busyId={undefined}
      onApprove={(id) => setItems((prev) => prev.filter((p) => p.id !== id))}
      onDismiss={(id) => setItems((prev) => prev.filter((p) => p.id !== id))}
      emptyState={<button type="button">Nessuna proposta rimasta</button>}
    />
  );
}

describe("ProposalSections", () => {
  it("renders page variant with briefing, open proposals, and slices done rows to doneLimit (20)", async () => {
    const briefing = makeProposal({
      id: "brf_1",
      kind: "briefing",
      title: "Briefing del mattino",
      noticed: "Tutto tranquillo.",
      status: "open",
    });
    const open = makeProposal({ id: "prp_open", title: "Aggiorna archivio", status: "open" });
    const done = Array.from({ length: 25 }, (_, i) =>
      makeProposal({
        id: `prp_done_${i}`,
        title: `Proposta completata ${i}`,
        status: "done",
        decided_at: `2026-12-14T12:${String(i).padStart(2, "0")}:00.000Z`,
      }),
    );

    const onApprove = vi.fn();
    const onDismiss = vi.fn();
    const { user } = renderIn(
      <ProposalSections
        proposals={readyQuery([briefing, open, ...done])}
        variant="page"
        doneLimit={20}
        busyId={undefined}
        onApprove={onApprove}
        onDismiss={onDismiss}
        emptyState={<div>Nessuna proposta</div>}
      />,
    );

    expect(screen.getByText("Briefing del mattino")).toBeInTheDocument();
    expect(screen.getByText("Tutto tranquillo.")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Fatto" }));
    expect(onDismiss).toHaveBeenCalledWith("brf_1");

    const openStack = screen.getByLabelText("Da guardare");
    await user.click(within(openStack).getByRole("button", { name: "Approva" }));
    expect(onApprove).toHaveBeenCalledWith("prp_open", undefined);
    await user.click(within(openStack).getByRole("button", { name: "Scarta" }));
    expect(onDismiss).toHaveBeenCalledWith("prp_open");

    const doneItems = screen.getAllByText(/^Proposta completata /);
    expect(doneItems).toHaveLength(20);
  });

  it("renders emptyState in page variant when open proposals are empty even if done proposals exist", () => {
    const done = [makeProposal({ id: "prp_done_1", title: "Archiviata", status: "done", decided_at: NOW })];
    renderIn(
      <ProposalSections
        proposals={readyQuery(done)}
        variant="page"
        doneLimit={20}
        busyId={undefined}
        onApprove={vi.fn()}
        onDismiss={vi.fn()}
        emptyState={<div>Empty page state</div>}
      />,
    );

    expect(screen.getByText("Empty page state")).toBeInTheDocument();
    expect(screen.getByText("Archiviata")).toBeInTheDocument();
  });

  it("renders drawer variant with briefing card, middleSlot, doneLimit (10), and onNavigate", async () => {
    const briefing = makeProposal({
      id: "brf_drawer",
      kind: "briefing",
      title: "Riepilogo",
      noticed: "Due cose pronte.",
      status: "open",
    });
    const done = Array.from({ length: 15 }, (_, i) =>
      makeProposal({
        id: `prp_d_${i}`,
        title: `Decisione ${i}`,
        status: "done",
        session_id: `ses_${i}`,
        decided_at: `2026-12-14T12:${String(i).padStart(2, "0")}:00.000Z`,
      }),
    );

    const onDismiss = vi.fn();
    const onNavigate = vi.fn();
    const { user } = renderIn(
      <ProposalSections
        proposals={readyQuery([briefing, ...done])}
        variant="drawer"
        doneLimit={10}
        busyId={undefined}
        onApprove={vi.fn()}
        onDismiss={onDismiss}
        emptyState={<div>Empty drawer state</div>}
        middleSlot={<div data-testid="middle-slot">Tasks slot</div>}
        onNavigate={onNavigate}
      />,
    );

    const briefingCard = screen.getByRole("article", { name: "Riepilogo" });
    expect(briefingCard).toHaveClass("ib-briefing-card");
    await user.click(within(briefingCard).getByRole("button", { name: "Fatto" }));
    expect(onDismiss).toHaveBeenCalledWith("brf_drawer");

    expect(screen.getByTestId("middle-slot")).toBeInTheDocument();
    expect(screen.queryByText("Empty drawer state")).toBeNull();

    const doneRegion = screen.getByRole("region", { name: "Fatte" });
    const doneItems = within(doneRegion).getAllByRole("listitem");
    expect(doneItems).toHaveLength(10);

    await user.click(within(doneItems[0]!).getByRole("link", { name: "Apri la chat" }));
    expect(onNavigate).toHaveBeenCalledTimes(1);
  });

  it("respects canShowEmpty in drawer variant", () => {
    const { rerender } = renderIn(
      <ProposalSections
        proposals={readyQuery([])}
        variant="drawer"
        doneLimit={10}
        busyId={undefined}
        onApprove={vi.fn()}
        onDismiss={vi.fn()}
        canShowEmpty={false}
        emptyState={<div>Empty drawer state</div>}
        middleSlot={<div data-testid="tasks-middle">Active task</div>}
      />,
    );

    expect(screen.queryByText("Empty drawer state")).toBeNull();
    expect(screen.getByTestId("tasks-middle")).toBeInTheDocument();

    rerender(
      <ProposalSections
        proposals={readyQuery([])}
        variant="drawer"
        doneLimit={10}
        busyId={undefined}
        onApprove={vi.fn()}
        onDismiss={vi.fn()}
        canShowEmpty
        emptyState={<div>Empty drawer state</div>}
        middleSlot={<div data-testid="tasks-middle">Active task</div>}
      />,
    );

    expect(screen.getByText("Empty drawer state")).toBeInTheDocument();
    expect(screen.queryByTestId("tasks-middle")).toBeNull();
  });

  it("manages focus across ProposalCard inline edit and proposal card removals", async () => {
    const initial = [
      makeProposal({ id: "prp_1", title: "Prima proposta", status: "open" }),
      makeProposal({ id: "prp_2", title: "Seconda proposta", status: "open" }),
    ];

    const { user } = renderIn(<ProposalFocusHarness initial={initial} />);
    const firstCard = screen.getByRole("article", { name: "Prima proposta" });

    // Entering inline edit moves focus to the textarea; canceling returns focus to Modifica
    const editBtn = within(firstCard).getByRole("button", { name: "Modifica" });
    editBtn.focus();
    await user.keyboard("{Enter}");
    expect(document.activeElement).toBe(within(firstCard).getByRole("textbox", { name: "Cosa faccio" }));

    await user.click(within(firstCard).getByRole("button", { name: "Annulla le modifiche" }));
    expect(document.activeElement).toBe(within(firstCard).getByRole("button", { name: "Modifica" }));

    // Dismissing the first proposal moves focus to the second proposal's Approva button
    const dismissFirst = within(firstCard).getByRole("button", { name: "Scarta" });
    dismissFirst.focus();
    await user.keyboard("{Enter}");
    const secondCard = screen.getByRole("article", { name: "Seconda proposta" });
    expect(document.activeElement).toBe(within(secondCard).getByRole("button", { name: "Approva" }));

    // Approving the last proposal moves focus to the empty state button (not document.body)
    await user.keyboard("{Enter}");
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Nessuna proposta rimasta" }));
  });
});
