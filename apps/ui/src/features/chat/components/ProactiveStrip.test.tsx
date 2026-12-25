import { afterEach, describe, expect, it, vi } from "vitest";
import { MockTransport } from "../../../shared/api/mock";
import type { BackgroundTask, ProactiveStatus, Proposal, WorkflowDef, WorkflowRun } from "../../../shared/api/types";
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

const statusOff: ProactiveStatus = {
  ...statusOn,
  level: "off",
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

const makeRun = (over: Partial<WorkflowRun> & Pick<WorkflowRun, "id" | "workflow_id" | "status">): WorkflowRun => ({
  started_at: NOW,
  steps: [],
  ...over,
});

const makeWorkflow = (
  over: Partial<WorkflowDef> & Pick<WorkflowDef, "id" | "name" | "enabled" | "trigger">,
): WorkflowDef => ({
  inputs: {},
  steps: [],
  ...over,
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
    api.workflowRuns = async () => [];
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
    api.workflowRuns = async () => [];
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
    api.workflowRuns = async () => [];
    api.tasks = async () => [makeTask({ id: "tsk_1", title: "Sort PDFs", status: "running" })];

    renderIn(<ProactiveStrip onOpenDrawer={vi.fn()} />, api);
    const strip = await screen.findByRole("region", { name: "Updates from your assistant" });
    expect(within(strip).getByText("1 task running")).toBeInTheDocument();
    expect(within(strip).getByText("1 proposal waiting")).toBeInTheDocument();
  });

  it("surfaces paused tasks, paused routines, and active quiet hours when no proposals exist", async () => {
    setLanguageSetting("en");
    const api = new MockTransport();
    api.proactiveStatus = async () => ({
      ...statusOn,
      quiet_hours: "22:00-07:00",
      in_quiet_hours: true,
      workflow_skipped_reason: "Quiet hours active (22:00-07:00): resumes automatically at 07:00.",
    });
    api.proposals = async () => [];
    api.tasks = async () => [makeTask({ id: "tsk_paused", title: "Archive invoices", status: "paused" })];
    api.workflowRuns = async () => [makeRun({ id: "wfr_1", workflow_id: "wf_digest", status: "paused" })];

    const onOpenDrawer = vi.fn();
    const { user } = renderIn(<ProactiveStrip onOpenDrawer={onOpenDrawer} />, api);

    const strip = await screen.findByRole("region", { name: "Updates from your assistant" });
    expect(within(strip).getByText("1 task paused")).toBeInTheDocument();
    expect(within(strip).getByText("1 routine paused")).toBeInTheDocument();
    expect(within(strip).getByText("Quiet hours active")).toBeInTheDocument();

    await user.click(within(strip).getByRole("button", { name: "Review" }));
    expect(onOpenDrawer).toHaveBeenCalledTimes(1);
  });

  it("surfaces a queued task even when no proposals or running tasks exist", async () => {
    setLanguageSetting("en");
    const api = new MockTransport();
    api.proactiveStatus = async () => statusOn;
    api.proposals = async () => [];
    api.workflowRuns = async () => [];
    api.tasks = async () => [makeTask({ id: "tsk_queued", title: "Queued work", status: "queued" })];

    renderIn(<ProactiveStrip onOpenDrawer={vi.fn()} />, api);
    const strip = await screen.findByRole("region", { name: "Updates from your assistant" });
    expect(within(strip).getByText("1 task paused")).toBeInTheDocument();
    expect(within(strip).getByRole("button", { name: "Review" })).toBeInTheDocument();
  });

  it("surfaces battery block, exhausted daily budget, and fallback workflow_skipped_reason", async () => {
    setLanguageSetting("en");
    const api = new MockTransport();
    api.proactiveStatus = async () => ({
      ...statusOn,
      only_on_power: true,
      on_power: false,
      budget_used_minutes: 15,
      budget_minutes: 15,
    });
    api.proposals = async () => [];
    api.tasks = async () => [];
    api.workflowRuns = async () => [];

    const { unmount } = renderIn(<ProactiveStrip onOpenDrawer={vi.fn()} />, api);
    const strip = await screen.findByRole("region", { name: "Updates from your assistant" });
    expect(within(strip).getByText("Paused on battery")).toBeInTheDocument();
    expect(within(strip).getByText("Daily budget reached")).toBeInTheDocument();
    unmount();

    api.proactiveStatus = async () => ({
      ...statusOn,
      workflow_skipped_reason: "Routine delayed until power returns.",
    });
    renderIn(<ProactiveStrip onOpenDrawer={vi.fn()} />, api);
    const fallbackStrip = await screen.findByRole("region", { name: "Updates from your assistant" });
    expect(within(fallbackStrip).getByText("Routine delayed until power returns.")).toBeInTheDocument();
  });

  it("preserves proactive.level = off when resuming from a Kill Switch halt", async () => {
    setLanguageSetting("en");
    const api = new MockTransport();
    await api.setConfig("global", "proactive.level", "off");
    await api.kill();
    api.proposals = async () => [];
    api.tasks = async () => [];
    api.workflowRuns = async () => [];
    const setConfigSpy = vi.spyOn(api, "setConfig");

    const { user } = renderIn(<ProactiveStrip onOpenDrawer={vi.fn()} />, api);
    const strip = await screen.findByRole("region", { name: "Updates from your assistant" });
    const status = screen.getByRole("status");
    expect(status).toHaveTextContent("Proactive assistant halted by Kill Switch");
    expect(within(status).queryByRole("button")).toBeNull();
    expect(strip.querySelector(".ws-proactive-bar.is-halted")).not.toHaveAttribute("role");
    await user.click(within(strip).getByRole("button", { name: "Resume" }));

    await waitFor(() => expect(setConfigSpy).toHaveBeenCalledWith("global", "proactive.level", "off"));
    const nextStatus = await api.proactiveStatus();
    expect(nextStatus.stopped_by_kill_switch).toBe(false);
    expect(nextStatus.level).toBe("off");
  });

  it("stays visually hidden when calm while keeping the polite LiveStatus region mounted and empty", async () => {
    const api = new MockTransport();
    api.proactiveStatus = async () => statusOn;
    api.proposals = async () => [];
    api.workflows = async () => [];
    api.workflowRuns = async () => [];
    api.tasks = async () => [makeTask({ id: "tsk_done", title: "Done", status: "succeeded", finished_at: NOW })];

    const { client } = renderIn(<ProactiveStrip onOpenDrawer={vi.fn()} />, api);
    await waitFor(() => expect(client.isFetching()).toBe(0));
    expect(screen.queryByRole("region")).toBeNull();
    const status = screen.getByRole("status");
    expect(status).toHaveClass("sr-only");
    expect(status).toHaveTextContent("");
  });

  it("stays hidden when proactive.level is off and passive soft-gate flags are active without active automation", async () => {
    setLanguageSetting("en");
    const api = new MockTransport();
    api.proactiveStatus = async () => ({
      ...statusOff,
      only_on_power: true,
      on_power: false,
      quiet_hours: "22:00-07:00",
      in_quiet_hours: true,
      budget_used_minutes: 15,
      budget_minutes: 15,
    });
    api.proposals = async () => [];
    api.tasks = async () => [makeTask({ id: "tsk_done", title: "Done", status: "succeeded", finished_at: NOW })];
    api.workflowRuns = async () => [];
    api.workflows = async () => [
      makeWorkflow({
        id: "wf_disabled_cron",
        name: "Disabled cron",
        enabled: false,
        trigger: { kind: "cron", expr: "0 8 * * *" },
      }),
      makeWorkflow({
        id: "wf_webhook",
        name: "Webhook",
        enabled: true,
        trigger: { kind: "webhook" },
      }),
    ];

    const { client } = renderIn(<ProactiveStrip onOpenDrawer={vi.fn()} />, api);
    await waitFor(() => expect(client.isFetching()).toBe(0));
    expect(screen.queryByRole("region")).toBeNull();
    expect(screen.getByRole("status")).toHaveTextContent("");
  });

  it("surfaces soft-gate banners when proactive.level is off and an enabled cron or interval workflow exists", async () => {
    setLanguageSetting("en");
    const api = new MockTransport();
    api.proactiveStatus = async () => ({
      ...statusOff,
      only_on_power: true,
      on_power: false,
      quiet_hours: "22:00-07:00",
      in_quiet_hours: true,
      budget_used_minutes: 15,
      budget_minutes: 15,
    });
    api.proposals = async () => [];
    api.tasks = async () => [];
    api.workflowRuns = async () => [];
    api.workflows = async () => [
      makeWorkflow({
        id: "wf_cron",
        name: "Morning digest",
        enabled: true,
        trigger: { kind: "cron", expr: "0 8 * * *" },
      }),
    ];

    const onOpenDrawer = vi.fn();
    const { user, unmount } = renderIn(<ProactiveStrip onOpenDrawer={onOpenDrawer} />, api);
    const cronStrip = await screen.findByRole("region", { name: "Updates from your assistant" });
    expect(within(cronStrip).getByText("Quiet hours active")).toBeInTheDocument();
    expect(within(cronStrip).getByText("Paused on battery")).toBeInTheDocument();
    expect(within(cronStrip).getByText("Daily budget reached")).toBeInTheDocument();
    await user.click(within(cronStrip).getByRole("button", { name: "Review" }));
    expect(onOpenDrawer).toHaveBeenCalledTimes(1);
    unmount();

    api.workflows = async () => [
      makeWorkflow({
        id: "wf_interval",
        name: "Price watch",
        enabled: true,
        trigger: { kind: "interval", seconds: 3600 },
      }),
    ];
    renderIn(<ProactiveStrip onOpenDrawer={vi.fn()} />, api);
    const intervalStrip = await screen.findByRole("region", { name: "Updates from your assistant" });
    expect(within(intervalStrip).getByText("Paused on battery")).toBeInTheDocument();
  });

  it("surfaces soft-gate banners when proactive.level is off and a paused background task exists", async () => {
    setLanguageSetting("en");
    const api = new MockTransport();
    api.proactiveStatus = async () => ({
      ...statusOff,
      only_on_power: true,
      on_power: false,
    });
    api.proposals = async () => [];
    api.workflows = async () => [];
    api.workflowRuns = async () => [];
    api.tasks = async () => [makeTask({ id: "tsk_paused", title: "Sort PDFs", status: "paused" })];

    const onOpenDrawer = vi.fn();
    const { user } = renderIn(<ProactiveStrip onOpenDrawer={onOpenDrawer} />, api);
    const strip = await screen.findByRole("region", { name: "Updates from your assistant" });
    expect(within(strip).getByText("1 task paused")).toBeInTheDocument();
    expect(within(strip).getByText("Paused on battery")).toBeInTheDocument();
    await user.click(within(strip).getByRole("button", { name: "Review" }));
    expect(onOpenDrawer).toHaveBeenCalledTimes(1);
  });

  it("still surfaces workflow_skipped_reason when proactive.level is off and no other automation is active", async () => {
    setLanguageSetting("en");
    const api = new MockTransport();
    api.proactiveStatus = async () => ({
      ...statusOff,
      only_on_power: true,
      on_power: false,
      workflow_skipped_reason: "Routine delayed until power returns.",
    });
    api.proposals = async () => [];
    api.tasks = async () => [];
    api.workflows = async () => [];
    api.workflowRuns = async () => [];

    renderIn(<ProactiveStrip onOpenDrawer={vi.fn()} />, api);
    const strip = await screen.findByRole("region", { name: "Updates from your assistant" });
    expect(within(strip).getByText("Routine delayed until power returns.")).toBeInTheDocument();
    expect(within(strip).queryByText("Paused on battery")).not.toBeInTheDocument();
  });

  it("surfaces open proposals when proactive.level is off without appending passive soft-gate labels", async () => {
    setLanguageSetting("en");
    const api = new MockTransport();
    api.proactiveStatus = async () => ({
      ...statusOff,
      open_proposals: 1,
      only_on_power: true,
      on_power: false,
      in_quiet_hours: true,
      budget_used_minutes: 15,
      budget_minutes: 15,
    });
    api.proposals = async () => [makeProposal("prp_1")];
    api.tasks = async () => [];
    api.workflows = async () => [];
    api.workflowRuns = async () => [];

    renderIn(<ProactiveStrip onOpenDrawer={vi.fn()} />, api);
    const strip = await screen.findByRole("region", { name: "Updates from your assistant" });
    expect(within(strip).getByText("1 proposal waiting")).toBeInTheDocument();
    expect(within(strip).queryByText("Paused on battery")).not.toBeInTheDocument();
    expect(within(strip).queryByText("Quiet hours active")).not.toBeInTheDocument();
    expect(within(strip).queryByText("Daily budget reached")).not.toBeInTheDocument();
  });

  it("keeps soft-gate banners active when proactive.level is act_readonly", async () => {
    setLanguageSetting("en");
    const api = new MockTransport();
    api.proactiveStatus = async () => ({
      ...statusOn,
      level: "act_readonly",
      only_on_power: true,
      on_power: false,
    });
    api.proposals = async () => [];
    api.tasks = async () => [];
    api.workflows = async () => [];
    api.workflowRuns = async () => [];

    renderIn(<ProactiveStrip onOpenDrawer={vi.fn()} />, api);
    const strip = await screen.findByRole("region", { name: "Updates from your assistant" });
    expect(within(strip).getByText("Paused on battery")).toBeInTheDocument();
  });

  it("restores focus to #composer when resuming from halted strip with no remaining items", async () => {
    setLanguageSetting("en");
    const api = new MockTransport();
    await api.setConfig("global", "proactive.level", "propose");
    await api.kill();
    api.proposals = async () => [];
    api.tasks = async () => [];
    api.workflowRuns = async () => [];

    const { user } = renderIn(
      <>
        <ProactiveStrip onOpenDrawer={vi.fn()} />
        <textarea id="composer" aria-label="Message" />
      </>,
      api,
    );

    const resumeBtn = await screen.findByRole("button", { name: "Resume" });
    resumeBtn.focus();
    await user.keyboard("{Enter}");

    await waitFor(() => expect(screen.queryByRole("button", { name: "Resume" })).toBeNull());
    expect(document.activeElement).toBe(screen.getByRole("textbox", { name: "Message" }));
  });

  it("restores focus to Review button when resuming from halted strip while items remain", async () => {
    setLanguageSetting("en");
    const api = new MockTransport();
    await api.setConfig("global", "proactive.level", "propose");
    await api.kill();
    api.proposals = async () => [makeProposal("prp_1")];
    api.tasks = async () => [];
    api.workflowRuns = async () => [];

    const { user } = renderIn(<ProactiveStrip onOpenDrawer={vi.fn()} />, api);

    const resumeBtn = await screen.findByRole("button", { name: "Resume" });
    resumeBtn.focus();
    await user.keyboard("{Enter}");

    await waitFor(() => expect(screen.queryByRole("button", { name: "Resume" })).toBeNull());
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Review" }));
  });

  it("soft-disables Resume with pending, aria-busy, aria-disabled, and retains focus while resuming", async () => {
    setLanguageSetting("en");
    const api = new MockTransport();
    await api.kill();
    api.proposals = async () => [];
    api.tasks = async () => [];
    api.workflowRuns = async () => [];
    const origSetConfig = api.setConfig.bind(api);
    let release!: () => void;
    const setConfigSpy = vi.fn(
      (layer: Parameters<typeof origSetConfig>[0], key: string, value: unknown) =>
        new Promise<Awaited<ReturnType<typeof origSetConfig>>>((resolve) => {
          release = () => void origSetConfig(layer, key, value).then(resolve);
        }),
    );
    api.setConfig = setConfigSpy;

    const { user } = renderIn(<ProactiveStrip onOpenDrawer={vi.fn()} />, api);
    const strip = await screen.findByRole("region", { name: "Updates from your assistant" });
    const resumeBtn = within(strip).getByRole("button", { name: "Resume" });
    await user.click(resumeBtn);

    await waitFor(() => expect(resumeBtn).toHaveAttribute("aria-busy", "true"));
    expect(resumeBtn).not.toBeDisabled();
    expect(resumeBtn).toHaveAttribute("aria-disabled", "true");
    expect(resumeBtn).toHaveFocus();
    expect(resumeBtn.querySelector(".btn-spinner")).not.toBeNull();

    await user.click(resumeBtn);
    expect(setConfigSpy).toHaveBeenCalledTimes(1);

    release();
    await waitFor(() => expect(screen.queryByRole("button", { name: "Resume" })).toBeNull());
  });
});
