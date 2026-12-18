import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiError } from "../../../shared/api/http";
import { MockTransport } from "../../../shared/api/mock";
import type { ProactiveStatus, WorkflowDef, WorkflowRun } from "../../../shared/api/types";
import { setLanguageSetting } from "../../../shared/i18n";
import { renderIn, screen, waitFor, within } from "../../../test-utils/render";
import { ScheduledRoutinesPanel } from "./ScheduledRoutinesPanel";

const NOW = "2026-12-14T12:00:00.000Z";

const statusOn: ProactiveStatus = {
  level: "propose",
  budget_used_minutes: 4,
  budget_minutes: 15,
  open_proposals: 0,
  stopped_by_kill_switch: false,
  quiet_hours: "22:00-07:00",
  in_quiet_hours: true,
};

const wfDigest: WorkflowDef = {
  id: "wf_digest",
  name: "Morning digest",
  description: "Daily digest",
  enabled: true,
  inputs: {},
  trigger: { kind: "cron", expr: "0 8 * * *" },
  steps: [],
};

const pausedRun: WorkflowRun = {
  id: "wfr_paused_1",
  workflow_id: "wf_digest",
  status: "paused",
  pause_reason: "restart",
  started_at: NOW,
  steps: [],
};

afterEach(() => {
  setLanguageSetting("it");
});

describe("ScheduledRoutinesPanel", () => {
  it("shows inline 409 conflict reason and reveals Resume anyway which forces resume and clears the error", async () => {
    setLanguageSetting("en");
    const runs: WorkflowRun[] = [structuredClone(pausedRun)];
    const api = new MockTransport();
    api.proactiveStatus = async () => statusOn;
    api.workflows = async () => [wfDigest];
    api.workflowRuns = async () => structuredClone(runs);
    api.resumeWorkflowRun = vi.fn(async (id: string, opts?: { force?: boolean }) => {
      if (!opts?.force) {
        throw new ApiError(409, "Quiet hours active (22:00-07:00): resumes automatically at 07:00.");
      }
      const run = runs.find((r) => r.id === id)!;
      run.status = "running";
      run.pause_reason = undefined;
      return structuredClone(run);
    });

    const { user } = renderIn(<ScheduledRoutinesPanel />, api);
    const region = await screen.findByRole("region", { name: "Scheduled routines" });

    // Initially Resume anyway is hidden.
    expect(within(region).queryByRole("button", { name: "Resume anyway" })).toBeNull();

    // Plain resume hits 409 soft gate: shows inline conflict alert and reveals Resume anyway.
    await user.click(within(region).getByRole("button", { name: "Resume" }));
    expect(api.resumeWorkflowRun).toHaveBeenCalledWith("wfr_paused_1", undefined);
    const alert = await within(region).findByRole("alert");
    expect(alert).toHaveTextContent("Quiet hours active (22:00-07:00): resumes automatically at 07:00.");
    const forceBtn = within(region).getByRole("button", { name: "Resume anyway" });
    expect(forceBtn).toBeEnabled();

    // Clicking Resume anyway passes { force: true } and clears the inline error on success.
    await user.click(forceBtn);
    await waitFor(() => expect(api.resumeWorkflowRun).toHaveBeenCalledWith("wfr_paused_1", { force: true }));
    await waitFor(() => expect(within(region).queryByText(/Quiet hours active/)).toBeNull());
    expect(within(region).queryByRole("button", { name: "Resume anyway" })).toBeNull();
  });

  it("keeps Resume disabled and hides Resume anyway when the Kill Switch is active", async () => {
    setLanguageSetting("en");
    const api = new MockTransport();
    api.proactiveStatus = async () => ({ ...statusOn, stopped_by_kill_switch: true });
    api.workflows = async () => [wfDigest];
    api.workflowRuns = async () => [structuredClone(pausedRun)];

    renderIn(<ScheduledRoutinesPanel />, api);
    const region = await screen.findByRole("region", { name: "Scheduled routines" });
    expect(within(region).getByRole("button", { name: "Resume" })).toBeDisabled();
    expect(within(region).queryByRole("button", { name: "Resume anyway" })).toBeNull();
  });
});
