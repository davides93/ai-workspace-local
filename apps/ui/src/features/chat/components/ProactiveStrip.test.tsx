import { afterEach, describe, expect, it, vi } from "vitest";
import { MockTransport } from "../../../shared/api/mock";
import type { BackgroundTask, ProactiveStatus, Proposal } from "../../../shared/api/types";
import { setLanguageSetting } from "../../../shared/i18n";
import { renderIn, screen, waitFor, within } from "../../../test-utils/render";
import { ProactiveStrip } from "./ProactiveStrip";

const NOW = "2026-12-14T12:00:00.000Z";

const statusOn: ProactiveStatus = {
  level: "propose",
  budget_used_minutes: 2.5,
  budget_minutes: 15,
  open_proposals: 0,
  stopped_by_kill_switch: false,
};

const makeTask = (over: Partial<BackgroundTask> & Pick<BackgroundTask, "id" | "title" | "status">): BackgroundTask => ({
  agent_id: "operator",
  origin: "proposal",
  instruction: "Lavoro",
  session_id: "ses_1",
  auto_resume: false,
  stopping: false,
  forced: false,
  segments: 1,
  run_ids: ["run_1"],
  limits: {},
  progress: { turns: 1, tokens: 500, seconds: 30 },
  instructions: [],
  notes: [],
  created_at: NOW,
  updated_at: NOW,
  ...over,
});

const makeProposal = (id: string): Proposal => ({
  id,
  kind: "proposal",
  source: "heartbeat",
  title: "Proposta",
  noticed: "Nota",
  instruction: "Fai qualcosa",
  agent_id: "operator",
  status: "open",
  created_at: NOW,
  expires_at: "2026-12-15T12:00:00.000Z",
});

afterEach(() => {
  setLanguageSetting("it");
});

describe("ProactiveStrip", () => {
  it("surfaces running tasks when no open proposals exist and opens the drawer on click", async () => {
    setLanguageSetting("en");
    const api = new MockTransport();
    api.proactiveStatus = async () => statusOn;
    api.proposals = async () => [];
    api.tasks = async () => [makeTask({ id: "tsk_1", title: "Sort PDFs", status: "running" })];

    const onOpenDrawer = vi.fn();
    const { user } = renderIn(<ProactiveStrip onOpenDrawer={onOpenDrawer} />, api);

    const strip = await screen.findByRole("region", { name: "Updates from your assistant" });
    expect(within(strip).getByText("1 task running")).toBeInTheDocument();

    await user.click(within(strip).getByRole("button", { name: "Review" }));
    expect(onOpenDrawer).toHaveBeenCalledTimes(1);
  });

  it("surfaces pending write-tool confirmations when no open proposals exist", async () => {
    setLanguageSetting("en");
    const api = new MockTransport();
    api.proactiveStatus = async () => statusOn;
    api.proposals = async () => [];
    api.tasks = async () => [
      makeTask({
        id: "tsk_wait",
        title: "Move invoices",
        status: "running",
        waiting_approval: {
          id: "apv_1",
          run_id: "run_1",
          tool: "write_file",
          args: { path: "invoices/a.pdf" },
          reason: "Move invoice file",
          risk: "medium",
        },
      }),
    ];

    const onOpenDrawer = vi.fn();
    const { user } = renderIn(<ProactiveStrip onOpenDrawer={onOpenDrawer} />, api);

    const strip = await screen.findByRole("region", { name: "Updates from your assistant" });
    expect(within(strip).getByText("1 confirmation waiting")).toBeInTheDocument();

    await user.click(within(strip).getByRole("button", { name: "Review" }));
    expect(onOpenDrawer).toHaveBeenCalledTimes(1);
  });

  it("combines running task and waiting proposal counts", async () => {
    setLanguageSetting("en");
    const api = new MockTransport();
    api.proactiveStatus = async () => ({ ...statusOn, open_proposals: 1 });
    api.proposals = async () => [makeProposal("prp_1")];
    api.tasks = async () => [makeTask({ id: "tsk_1", title: "Sort PDFs", status: "running" })];

    renderIn(<ProactiveStrip onOpenDrawer={vi.fn()} />, api);
    const strip = await screen.findByRole("region", { name: "Updates from your assistant" });
    expect(within(strip).getByText("1 task running")).toBeInTheDocument();
    expect(within(strip).getByText("1 proposal waiting")).toBeInTheDocument();
  });

  it("stays hidden when calm (no briefing, no open proposals, no running or confirmation-waiting tasks)", async () => {
    const api = new MockTransport();
    api.proactiveStatus = async () => statusOn;
    api.proposals = async () => [];
    api.tasks = async () => [
      makeTask({ id: "tsk_paused", title: "Paused", status: "paused" }),
      makeTask({ id: "tsk_done", title: "Done", status: "succeeded", finished_at: NOW }),
    ];

    const { container, client } = renderIn(<ProactiveStrip onOpenDrawer={vi.fn()} />, api);
    await waitFor(() => expect(client.isFetching()).toBe(0));
    expect(container.firstChild).toBeNull();
  });
});
