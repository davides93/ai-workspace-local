import { screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { MockTransport } from "../../shared/api/mock";
import type { Proposal } from "../../shared/api/types";
import { renderApp } from "../../test-utils/render";

const NOW = "2026-12-14T12:00:00.000Z";

const makeProposal = (over: Partial<Proposal> & Pick<Proposal, "id" | "title" | "status">): Proposal => ({
  kind: "proposal",
  source: "heartbeat",
  noticed: "Ho trovato documenti da sistemare.",
  instruction: "Sistema i documenti.",
  agent_id: "operator",
  created_at: NOW,
  expires_at: "2026-12-15T12:00:00.000Z",
  ...over,
});

describe("InboxView automation hub", () => {
  it("opens on the Suggestions tab with counts, compact Workflows link, and no stacked task or routines panels", async () => {
    const { user } = await renderApp({ route: "/inbox", mode: "developer" });
    const suggestionsTab = await screen.findByRole("tab", { name: /^Proposte/ });
    const tasksTab = screen.getByRole("tab", { name: /^Lavori in background/ });
    expect(suggestionsTab).toHaveAttribute("aria-selected", "true");
    expect(tasksTab).toHaveAttribute("aria-selected", "false");
    expect(within(suggestionsTab).getByText("2")).toBeInTheDocument();
    await waitFor(() => expect(within(tasksTab).getByText("4")).toBeInTheDocument());

    // Suggestions tab shows briefing, proposals, and a single compact Workflows link — not TasksPanel, AutomationSafetyBar, or ScheduledRoutinesPanel.
    expect(await screen.findByLabelText("Da guardare")).toBeInTheDocument();
    expect(screen.queryByRole("region", { name: "Sicurezza in background" })).toBeNull();
    expect(screen.queryByRole("region", { name: "Lavori in background" })).toBeNull();
    expect(screen.queryByRole("region", { name: "Routine programmate" })).toBeNull();

    const workflowsLink = await screen.findByRole("link", { name: /Gestisci le routine programmate in Workflow/ });
    expect(workflowsLink).toHaveAttribute("href", "#/workflows");

    // Clicking the Background tasks tab updates the route to #/inbox/tasks and mounts AutomationSafetyBar and TasksPanel.
    await user.click(tasksTab);
    expect(location.hash).toBe("#/inbox/tasks");
    const bar = await screen.findByRole("region", { name: "Sicurezza in background" });
    expect(within(bar).getByText("Attiva")).toBeInTheDocument();
    expect(within(bar).getByText("Orario di silenzio spento")).toBeInTheDocument();
    expect(within(bar).getByText("Collegato")).toBeInTheDocument();
    expect(within(bar).getByText(/Budget giornaliero/)).toBeInTheDocument();
    expect(await screen.findByRole("region", { name: "Lavori in background" })).toBeInTheDocument();
  });

  it("opens the Background tasks tab directly when visiting /inbox/tasks", async () => {
    await renderApp({ route: "/inbox/tasks", mode: "developer" });
    const tasksTab = await screen.findByRole("tab", { name: /^Lavori in background/ });
    expect(tasksTab).toHaveAttribute("aria-selected", "true");
    expect(await screen.findByRole("region", { name: "Sicurezza in background" })).toBeInTheDocument();
    expect(await screen.findByRole("region", { name: "Lavori in background" })).toBeInTheDocument();
    expect(screen.queryByRole("region", { name: "Routine programmate" })).toBeNull();
  });

  it("reflects the emergency kill switch with a compact halted banner in Suggestions and inline Resume in Background tasks", async () => {
    const { api, unmount } = await renderApp({ route: "/inbox", mode: "developer" });
    await screen.findByRole("tab", { name: /^Proposte/ });
    await api.kill();
    unmount();

    const { user } = await renderApp({ route: "/inbox", mode: "developer", api });
    expect(await screen.findByText("Assistente proattivo fermato dal Kill switch")).toBeInTheDocument();

    await user.click(screen.getByRole("tab", { name: /^Lavori in background/ }));
    const bar = await screen.findByRole("region", { name: "Sicurezza in background" });
    expect(within(bar).getByText(/Fermata dal pulsante di emergenza/)).toBeInTheDocument();
    expect(within(bar).queryByText(/impostazioni/i)).toBeNull();
    const resumeBtn = within(bar).getByRole("button", { name: "Riprendi" });
    await user.click(resumeBtn);
    await waitFor(() => expect(within(bar).queryByRole("button", { name: "Riprendi" })).toBeNull());
    expect(within(bar).getByText("Attiva")).toBeInTheDocument();
  });

  it("approves an open proposal and moves it to the done list", async () => {
    const proposals: Proposal[] = [
      makeProposal({ id: "prp_approve_1", title: "Organizza le ricevute", status: "open" }),
    ];
    const api = new MockTransport();
    api.proposals = async () => structuredClone(proposals);
    api.approveProposal = async (id, instruction) => {
      const p = proposals.find((x) => x.id === id)!;
      p.status = "approved";
      p.session_id = "ses_inbox_approve";
      p.decided_at = NOW;
      if (instruction) p.instruction = instruction;
      return structuredClone(p);
    };
    const approveSpy = vi.spyOn(api, "approveProposal");

    const { user } = await renderApp({ route: "/inbox", mode: "developer", api });
    const openList = await screen.findByLabelText("Da guardare");
    await user.click(within(openList).getByRole("button", { name: "Approva" }));

    await waitFor(() => expect(approveSpy).toHaveBeenCalledWith("prp_approve_1", undefined));
    await waitFor(() => expect(screen.queryByLabelText("Da guardare")).toBeNull());
    expect(await screen.findByText("Nessuna proposta per ora")).toBeInTheDocument();
    expect(screen.getByText("Organizza le ricevute")).toBeInTheDocument();
  });

  it("dismisses an open proposal from the inbox list", async () => {
    const proposals: Proposal[] = [
      makeProposal({ id: "prp_dismiss_1", title: "Pulisci bozze vecchie", status: "open" }),
    ];
    const api = new MockTransport();
    api.proposals = async () => structuredClone(proposals);
    api.dismissProposal = async (id) => {
      const p = proposals.find((x) => x.id === id)!;
      p.status = "dismissed";
      p.decided_at = NOW;
      return structuredClone(p);
    };
    const dismissSpy = vi.spyOn(api, "dismissProposal");

    const { user } = await renderApp({ route: "/inbox", mode: "developer", api });
    const openList = await screen.findByLabelText("Da guardare");
    await user.click(within(openList).getByRole("button", { name: "Scarta" }));

    await waitFor(() => expect(dismissSpy).toHaveBeenCalledWith("prp_dismiss_1"));
    await waitFor(() => expect(screen.queryByLabelText("Da guardare")).toBeNull());
    expect(await screen.findByText("Nessuna proposta per ora")).toBeInTheDocument();
  });

  it("dismisses the morning briefing panel", async () => {
    const proposals: Proposal[] = [
      makeProposal({
        id: "brf_inbox_1",
        kind: "briefing",
        title: "Buongiorno dal tuo assistente",
        noticed: "Tre scadenze questa settimana.",
        status: "open",
      }),
    ];
    const api = new MockTransport();
    api.proposals = async () => structuredClone(proposals);
    api.dismissProposal = async (id) => {
      const p = proposals.find((x) => x.id === id)!;
      p.status = "dismissed";
      p.decided_at = NOW;
      return structuredClone(p);
    };
    const dismissSpy = vi.spyOn(api, "dismissProposal");

    const { user } = await renderApp({ route: "/inbox", mode: "developer", api });
    expect(await screen.findByText("Buongiorno dal tuo assistente")).toBeInTheDocument();
    expect(screen.getByText("Tre scadenze questa settimana.")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Fatto" }));
    await waitFor(() => expect(dismissSpy).toHaveBeenCalledWith("brf_inbox_1"));
    await waitFor(() => expect(screen.queryByText("Buongiorno dal tuo assistente")).toBeNull());
  });

  it("shows pending spinner and aria-busy on Check now while a proactive tick is in flight", async () => {
    const api = new MockTransport();
    const origTick = api.proactiveTick.bind(api);
    let release!: () => void;
    api.proactiveTick = () =>
      new Promise((resolve) => {
        release = () => void origTick().then(resolve);
      });

    const { user } = await renderApp({ route: "/inbox", mode: "developer", api });
    const btn = await screen.findByRole("button", { name: "Controlla adesso" });
    await user.click(btn);

    await waitFor(() => expect(btn).toHaveAttribute("aria-busy", "true"));
    expect(btn).not.toBeDisabled();
    expect(btn).toHaveAttribute("aria-disabled", "true");
    expect(btn).toHaveFocus();
    expect(btn.querySelector(".btn-spinner")).not.toBeNull();

    release();
    await waitFor(() => expect(btn).not.toHaveAttribute("aria-busy"));
    expect(btn).not.toHaveAttribute("aria-disabled");
    expect(btn).not.toBeDisabled();
  });
});
