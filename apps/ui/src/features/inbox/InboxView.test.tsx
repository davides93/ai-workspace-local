import { screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { MockTransport } from "../../shared/api/mock";
import type { Proposal } from "../../shared/api/types";
import { renderApp } from "../../test-utils/render";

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

describe("InboxView automation hub", () => {
  it("shows the shared automation safety bar and scheduled routines alongside tasks", async () => {
    await renderApp({ route: "/inbox", mode: "developer" });
    const bar = await screen.findByRole("status", { name: "Sicurezza in background" });
    expect(within(bar).getByText("Attiva")).toBeInTheDocument();
    expect(within(bar).getByText("Orario di silenzio spento")).toBeInTheDocument();
    expect(within(bar).getByText("Collegato")).toBeInTheDocument();
    expect(within(bar).getByText(/Budget giornaliero/)).toBeInTheDocument();

    const routines = await screen.findByRole("region", { name: "Routine programmate" });
    expect(within(routines).getByText("Routine programmate")).toBeInTheDocument();
    expect(within(routines).getByText("In pausa")).toBeInTheDocument();
    expect(within(routines).getByRole("button", { name: "Riprendi" })).toBeInTheDocument();
    expect(within(routines).getByRole("button", { name: "Annulla" })).toBeInTheDocument();
  });

  it("resumes a paused workflow run from ScheduledRoutinesPanel", async () => {
    const { user, api } = await renderApp({ route: "/inbox", mode: "developer" });
    const resumeSpy = vi.spyOn(api, "resumeWorkflowRun");
    const routines = await screen.findByRole("region", { name: "Routine programmate" });
    await user.click(within(routines).getByRole("button", { name: "Riprendi" }));
    await waitFor(() => expect(resumeSpy).toHaveBeenCalledWith("wfr_paused_digest", undefined));
    await waitFor(() => expect(within(routines).queryByRole("button", { name: "Riprendi" })).toBeNull());
  });

  it("reflects the emergency kill switch in the safety bar and scheduled routines", async () => {
    const { api, unmount } = await renderApp({ route: "/inbox", mode: "developer" });
    await screen.findByRole("status", { name: "Sicurezza in background" });
    await api.kill();
    unmount();
    await renderApp({ route: "/inbox", mode: "developer", api });
    const bar = await screen.findByRole("status", { name: "Sicurezza in background" });
    expect(within(bar).getByText(/Fermata dal pulsante di emergenza/)).toBeInTheDocument();
  });

  it("approves and dismisses proposals and dismisses the open briefing", async () => {
    const proposals: Proposal[] = [
      makeProposal({ id: "brf_inbox", kind: "briefing", title: "Riepilogo del mattino", noticed: "Due cose pronte.", instruction: "", status: "open" }),
      makeProposal({ id: "prp_approve", title: "Ordina le fatture", status: "open" }),
      makeProposal({ id: "prp_dismiss", title: "Archivia vecchie note", status: "open" }),
    ];
    const api = new MockTransport();
    api.proposals = async () => structuredClone(proposals);
    api.approveProposal = async (id) => {
      const p = proposals.find((x) => x.id === id)!;
      p.status = "approved";
      p.session_id = "ses_inbox_approved";
      p.decided_at = NOW;
      return structuredClone(p);
    };
    api.dismissProposal = async (id) => {
      const p = proposals.find((x) => x.id === id)!;
      p.status = "dismissed";
      p.decided_at = NOW;
      return structuredClone(p);
    };

    const approveSpy = vi.spyOn(api, "approveProposal");
    const dismissSpy = vi.spyOn(api, "dismissProposal");

    const { user } = await renderApp({ route: "/inbox", mode: "developer", api });

    // Dismiss briefing
    await screen.findByText("Riepilogo del mattino");
    await user.click(screen.getByRole("button", { name: "Fatto" }));
    await waitFor(() => expect(dismissSpy).toHaveBeenCalledWith("brf_inbox"));
    await waitFor(() => expect(screen.queryByText("Riepilogo del mattino")).toBeNull());

    // Approve first open proposal
    const approveCard = (await screen.findByText("Ordina le fatture")).closest("article")!;
    await user.click(within(approveCard).getByRole("button", { name: "Approva" }));
    await waitFor(() => expect(approveSpy).toHaveBeenCalledWith("prp_approve", undefined));

    // Dismiss second open proposal
    const dismissCard = (await screen.findByText("Archivia vecchie note")).closest("article")!;
    await user.click(within(dismissCard).getByRole("button", { name: "Scarta" }));
    await waitFor(() => expect(dismissSpy).toHaveBeenCalledWith("prp_dismiss"));

    // Both decided proposals appear in the Done list and EmptyState is shown for open proposals
    expect(await screen.findByText("Nessuna proposta per ora")).toBeInTheDocument();
    expect(screen.getByText("Ordina le fatture")).toBeInTheDocument();
    expect(screen.getByText("Archivia vecchie note")).toBeInTheDocument();
  });
});
