import type { UseQueryResult } from "@tanstack/react-query";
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

const readyQuery = (data: Proposal[]): UseQueryResult<Proposal[]> => ({
  data,
  error: null,
  isPending: false,
  isError: false,
  isFetching: false,
  refetch: vi.fn(),
}) as unknown as UseQueryResult<Proposal[]>;

describe("ProposalSections", () => {
  it("renders page variant with briefing Panel, open proposals, and done list sliced to doneLimit", async () => {
    const onApprove = vi.fn();
    const onDismiss = vi.fn();
    const doneProposals = Array.from({ length: 23 }, (_, i) =>
      makeProposal({
        id: `prp_done_${i}`,
        title: `Decisa ${i}`,
        status: "done",
        decided_at: `2026-12-14T12:${String(i).padStart(2, "0")}:00.000Z`,
      }),
    );
    const list: Proposal[] = [
      makeProposal({ id: "brf_1", kind: "briefing", title: "Buongiorno", noticed: "Riepilogo del mattino", instruction: "", status: "open" }),
      makeProposal({ id: "prp_open", title: "Archivia ricevute", status: "open" }),
      ...doneProposals,
    ];

    const { user } = renderIn(
      <ProposalSections
        proposals={readyQuery(list)}
        variant="page"
        doneLimit={20}
        onApprove={onApprove}
        onDismiss={onDismiss}
        emptyState={<div>Vuoto</div>}
      />,
    );

    // Briefing Panel with dismiss action
    expect(screen.getByText("Buongiorno")).toBeInTheDocument();
    expect(screen.getByText("Riepilogo del mattino")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Fatto" }));
    expect(onDismiss).toHaveBeenCalledWith("brf_1");

    // Open proposal approve and dismiss
    await user.click(screen.getByRole("button", { name: "Approva" }));
    expect(onApprove).toHaveBeenCalledWith("prp_open", undefined);
    await user.click(screen.getByRole("button", { name: "Scarta" }));
    expect(onDismiss).toHaveBeenCalledWith("prp_open");

    // Done list sliced to 20
    const doneItems = screen.getAllByRole("listitem");
    expect(doneItems).toHaveLength(20);
  });

  it("renders emptyState in page variant when there are no open proposals even if done items exist", () => {
    const list: Proposal[] = [
      makeProposal({ id: "prp_done_1", title: "Già fatta", status: "done", decided_at: NOW }),
    ];

    renderIn(
      <ProposalSections
        proposals={readyQuery(list)}
        variant="page"
        doneLimit={20}
        onApprove={vi.fn()}
        onDismiss={vi.fn()}
        emptyState={<div>Nessuna proposta aperta</div>}
      />,
    );

    expect(screen.getByText("Nessuna proposta aperta")).toBeInTheDocument();
    expect(screen.getByText("Già fatta")).toBeInTheDocument();
  });

  it("renders drawer variant with briefing card, middleSlot, doneLimit=10 slicing, and onNavigate on DoneRow", async () => {
    const onDismiss = vi.fn();
    const onNavigate = vi.fn();
    const doneProposals = Array.from({ length: 13 }, (_, i) =>
      makeProposal({
        id: `prp_done_${i}`,
        title: `Completata ${i}`,
        status: "done",
        session_id: `ses_${i}`,
        decided_at: `2026-12-14T12:${String(i).padStart(2, "0")}:00.000Z`,
      }),
    );
    const list: Proposal[] = [
      makeProposal({ id: "brf_drawer", kind: "briefing", title: "Briefing mattutino", noticed: "Tutto pronto", instruction: "", status: "open" }),
      ...doneProposals,
    ];

    const { user } = renderIn(
      <ProposalSections
        proposals={readyQuery(list)}
        variant="drawer"
        doneLimit={10}
        onApprove={vi.fn()}
        onDismiss={onDismiss}
        middleSlot={<div data-testid="middle-slot">Tasks slot</div>}
        onNavigate={onNavigate}
        emptyState={<div>Vuoto</div>}
      />,
    );

    expect(screen.queryByText("Vuoto")).toBeNull();
    const briefingCard = screen.getByRole("article", { name: "Briefing mattutino" });
    expect(briefingCard).toHaveClass("ib-briefing-card");
    await user.click(within(briefingCard).getByRole("button", { name: "Fatto" }));
    expect(onDismiss).toHaveBeenCalledWith("brf_drawer");

    expect(screen.getByTestId("middle-slot")).toBeInTheDocument();

    const doneSection = screen.getByRole("region", { name: "Fatte" });
    const doneItems = within(doneSection).getAllByRole("listitem");
    expect(doneItems).toHaveLength(10);

    const firstChatLink = within(doneItems[0]).getByRole("link", { name: "Apri la chat" });
    await user.click(firstChatLink);
    expect(onNavigate).toHaveBeenCalledTimes(1);
  });

  it("shows drawer emptyState only when nothing is present and hasMiddleContent is false", () => {
    const { rerender } = renderIn(
      <ProposalSections
        proposals={readyQuery([])}
        variant="drawer"
        doneLimit={10}
        onApprove={vi.fn()}
        onDismiss={vi.fn()}
        hasMiddleContent={false}
        middleSlot={<div data-testid="middle-slot">Tasks slot</div>}
        emptyState={<div>Drawer vuoto</div>}
      />,
    );

    expect(screen.getByText("Drawer vuoto")).toBeInTheDocument();
    expect(screen.queryByTestId("middle-slot")).toBeNull();

    rerender(
      <ProposalSections
        proposals={readyQuery([])}
        variant="drawer"
        doneLimit={10}
        onApprove={vi.fn()}
        onDismiss={vi.fn()}
        hasMiddleContent={true}
        middleSlot={<div data-testid="middle-slot">Tasks slot</div>}
        emptyState={<div>Drawer vuoto</div>}
      />,
    );

    expect(screen.queryByText("Drawer vuoto")).toBeNull();
    expect(screen.getByTestId("middle-slot")).toBeInTheDocument();
  });
});
