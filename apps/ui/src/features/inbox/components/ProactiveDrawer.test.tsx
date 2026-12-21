import { afterEach, describe, expect, it, vi } from "vitest";
import { onOpenMenu } from "../../../app/shell/openMenu";
import { ApiError } from "../../../shared/api/http";
import { MockTransport } from "../../../shared/api/mock";
import type { BackgroundTask, ProactiveStatus, Proposal } from "../../../shared/api/types";
import { setLanguageSetting } from "../../../shared/i18n";
import { renderIn, screen, waitFor, within } from "../../../test-utils/render";
import { onOpenCollaboratorsSheet } from "../../collaborators/openCollaboratorsSheet";
import { ProactiveDrawer } from "./ProactiveDrawer";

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

const makeTask = (
  over: Partial<BackgroundTask> & Pick<BackgroundTask, "id" | "title" | "status" | "session_id">,
): BackgroundTask => ({
  agent_id: "operator",
  origin: "proposal",
  instruction: "Lavoro in corso",
  auto_resume: false,
  stopping: false,
  forced: false,
  segments: 1,
  run_ids: ["run_1"],
  limits: { max_seconds: 1800 },
  progress: { turns: 2, tokens: 1200, seconds: 60, last_tool: "list_dir" },
  instructions: [],
  notes: [],
  created_at: NOW,
  updated_at: NOW,
  ...over,
});

const statusOn: ProactiveStatus = {
  level: "propose",
  budget_used_minutes: 2.5,
  budget_minutes: 15,
  open_proposals: 1,
  stopped_by_kill_switch: false,
};

const statusOff: ProactiveStatus = {
  level: "off",
  budget_used_minutes: 0,
  budget_minutes: 15,
  open_proposals: 0,
  stopped_by_kill_switch: false,
};

afterEach(() => {
  setLanguageSetting("it");
  location.hash = "";
});

describe("ProactiveDrawer", () => {
  it("keeps the drawer open after approving the last proposal, shows a compact background tasks summary without duplicate TaskCard rows, and shows Done with chat links", async () => {
    const proposals: Proposal[] = [makeProposal({ id: "prp_last", title: "Riordinare le fatture", status: "open" })];
    const tasks: BackgroundTask[] = [];

    const api = new MockTransport();
    api.proactiveStatus = async () => ({
      ...statusOn,
      open_proposals: proposals.filter((p) => p.status === "open").length,
    });
    api.proposals = async () => structuredClone(proposals);
    api.tasks = async () => structuredClone(tasks);
    api.approveProposal = async (id) => {
      const p = proposals.find((x) => x.id === id)!;
      p.status = "approved";
      p.session_id = "ses_approved_1";
      p.decided_at = NOW;
      tasks.push(
        makeTask({
          id: "tsk_approved_1",
          title: p.title,
          status: "running",
          session_id: "ses_approved_1",
          proposal_id: id,
        }),
      );
      return structuredClone(p);
    };

    const onClose = vi.fn();
    const { user } = renderIn(<ProactiveDrawer onClose={onClose} />, api);

    const drawer = await screen.findByRole("dialog", { name: "Dal tuo assistente" });
    await user.click(await within(drawer).findByRole("button", { name: "Approva" }));

    // Drawer stays open, EmptyState is not shown, compact tasks summary row appears without duplicating TaskCard rows, and Done shows the approved work.
    await waitFor(() => expect(within(drawer).queryByRole("button", { name: "Approva" })).toBeNull());
    expect(onClose).not.toHaveBeenCalled();
    expect(within(drawer).queryByText("Nessuna proposta per ora")).toBeNull();

    const tasksRegion = await within(drawer).findByRole("region", { name: "Lavori in background" });
    expect(within(tasksRegion).getByText("1 lavoro in corso")).toBeInTheDocument();
    expect(within(tasksRegion).queryByRole("article")).toBeNull();

    const doneRegion = within(drawer).getByRole("region", { name: "Fatte" });
    expect(within(doneRegion).getByText("Riordinare le fatture")).toBeInTheDocument();
    expect(within(doneRegion).getByRole("link", { name: "Apri la chat" })).toHaveAttribute(
      "href",
      "#/chat/ses_approved_1",
    );
  });

  it("opens CollaboratorsSheet from the compact task summary row and closes the drawer when clicking Open the chat on DoneRow", async () => {
    const api = new MockTransport();
    api.proactiveStatus = async () => ({ ...statusOn, open_proposals: 0 });
    api.proposals = async () => [
      makeProposal({
        id: "prp_done",
        title: "Proposta approvata",
        status: "done",
        session_id: "ses_done_row",
        decided_at: NOW,
      }),
    ];
    api.tasks = async () => [
      makeTask({ id: "tsk_run", title: "Lavoro attivo", status: "running", session_id: "ses_task_card" }),
      makeTask({
        id: "tsk_fin",
        title: "Lavoro finito",
        status: "succeeded",
        session_id: "ses_task_done",
        finished_at: NOW,
      }),
    ];

    const openedCollab = vi.fn();
    const unsub = onOpenCollaboratorsSheet(openedCollab);
    const onClose = vi.fn();

    try {
      const { user } = renderIn(<ProactiveDrawer onClose={onClose} />, api);
      const drawer = await screen.findByRole("dialog", { name: "Dal tuo assistente" });

      // 1. Compact task summary row (no TaskCard articles duplicated inside the drawer)
      const tasksRegion = await within(drawer).findByRole("region", { name: "Lavori in background" });
      expect(within(tasksRegion).queryByRole("article")).toBeNull();
      expect(within(tasksRegion).getByText("1 lavoro in corso")).toBeInTheDocument();
      await user.click(within(tasksRegion).getByRole("button", { name: "Gestisci" }));
      expect(onClose).toHaveBeenCalledTimes(1);
      expect(openedCollab).toHaveBeenCalledTimes(1);

      // 2. DoneRow link
      const doneRow = within(drawer).getByText("Proposta approvata").closest("li")!;
      const doneLink = within(doneRow).getByRole("link", { name: "Apri la chat" });
      expect(doneLink).toHaveAttribute("href", "#/chat/ses_done_row");
      await user.click(doneLink);
      expect(onClose).toHaveBeenCalledTimes(2);
    } finally {
      unsub();
    }
  });

  it("keeps approved proposals reachable in Done with Open the chat even when the tasks endpoint returns 404", async () => {
    const api = new MockTransport();
    api.proactiveStatus = async () => ({ ...statusOn, open_proposals: 0 });
    api.proposals = async () => [
      makeProposal({
        id: "prp_old_engine",
        title: "Sposta fatture",
        status: "approved",
        session_id: "ses_legacy",
        decided_at: NOW,
      }),
    ];
    api.tasks = async () => {
      throw new ApiError(404, "not found");
    };

    const onClose = vi.fn();
    const { user } = renderIn(<ProactiveDrawer onClose={onClose} />, api);
    const drawer = await screen.findByRole("dialog", { name: "Dal tuo assistente" });

    const doneRegion = await within(drawer).findByRole("region", { name: "Fatte" });
    expect(within(drawer).queryByText("Nessuna proposta per ora")).toBeNull();
    expect(within(drawer).queryByRole("region", { name: "Lavori in background" })).toBeNull();

    const chatLink = within(doneRegion).getByRole("link", { name: "Apri la chat" });
    expect(chatLink).toHaveAttribute("href", "#/chat/ses_legacy");
    await user.click(chatLink);
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("shows Simple-mode Menu copy and an Open Menu button when proactive is off and nothing is active (IT & EN)", async () => {
    const api = new MockTransport();
    api.proactiveStatus = async () => statusOff;
    api.proposals = async () => [];
    api.tasks = async () => [];
    api.workflows = async () => [];
    api.workflowRuns = async () => [];

    const openedMenu = vi.fn();
    const unsub = onOpenMenu(openedMenu);
    const onClose = vi.fn();

    try {
      const { user, unmount } = renderIn(<ProactiveDrawer onClose={onClose} />, api);
      const drawerIt = await screen.findByRole("dialog", { name: "Dal tuo assistente" });
      expect(await within(drawerIt).findByText("Nessuna proposta per ora")).toBeInTheDocument();
      expect(within(drawerIt).getByText(/menu Altro/)).toBeInTheDocument();

      await user.click(within(drawerIt).getByRole("button", { name: "Apri il menu" }));
      expect(onClose).toHaveBeenCalledTimes(1);
      expect(openedMenu).toHaveBeenCalledTimes(1);
      unmount();

      // Verify English copy too.
      setLanguageSetting("en");
      const { user: userEn } = renderIn(<ProactiveDrawer onClose={onClose} />, api);
      const drawerEn = await screen.findByRole("dialog", { name: "From your assistant" });
      expect(await within(drawerEn).findByText("No suggestions for now")).toBeInTheDocument();
      expect(within(drawerEn).getByText(/from the Menu/)).toBeInTheDocument();
      await userEn.click(within(drawerEn).getByRole("button", { name: "Open Menu" }));
      expect(onClose).toHaveBeenCalledTimes(2);
      expect(openedMenu).toHaveBeenCalledTimes(2);
    } finally {
      unsub();
    }
  });

  it("renders AutomationSafetyBar with Settings trigger and ScheduledRoutinesPanel without EmptyState when only routines exist", async () => {
    setLanguageSetting("en");
    const api = new MockTransport();
    api.proactiveStatus = async () => ({
      ...statusOn,
      open_proposals: 0,
      quiet_hours: "22:00-07:00",
      in_quiet_hours: true,
      on_power: false,
      budget_used_minutes: 4,
      budget_minutes: 15,
      workflow_skipped_reason: "Quiet hours active (22:00-07:00): resumes automatically at 07:00.",
    });
    api.proposals = async () => [];
    api.tasks = async () => [];

    const openedMenu = vi.fn();
    const unsub = onOpenMenu(openedMenu);
    const onClose = vi.fn();

    try {
      const { user } = renderIn(<ProactiveDrawer onClose={onClose} />, api);
      const drawer = await screen.findByRole("dialog", { name: "From your assistant" });

      const safetyBar = await within(drawer).findByRole("status", { name: "Background safety" });
      expect(within(safetyBar).getByText("Active")).toBeInTheDocument();
      expect(within(safetyBar).getByText("Quiet hours active (22:00-07:00)")).toBeInTheDocument();
      expect(within(safetyBar).getByText("On battery")).toBeInTheDocument();
      expect(within(safetyBar).getByText("Daily budget 4 / 15 min")).toBeInTheDocument();
      expect(
        within(safetyBar).getByText("Quiet hours active (22:00-07:00): resumes automatically at 07:00."),
      ).toBeInTheDocument();

      const routines = await within(drawer).findByRole("region", { name: "Scheduled routines" });
      expect(within(routines).getByRole("button", { name: "Resume" })).toBeInTheDocument();
      expect(within(drawer).queryByText("No suggestions for now")).toBeNull();

      await user.click(within(safetyBar).getByRole("button", { name: "Settings" }));
      expect(onClose).toHaveBeenCalledTimes(1);
      expect(openedMenu).toHaveBeenCalledTimes(1);
    } finally {
      unsub();
    }
  });

  it("preserves proactive.level = off when clicking Resume on the halted banner inside the drawer", async () => {
    setLanguageSetting("en");
    const api = new MockTransport();
    await api.setConfig("global", "proactive.level", "off");
    await api.kill();
    api.proposals = async () => [];
    api.tasks = async () => [];
    api.workflows = async () => [];
    api.workflowRuns = async () => [];
    const setConfigSpy = vi.spyOn(api, "setConfig");

    const { user } = renderIn(<ProactiveDrawer onClose={vi.fn()} />, api);
    const drawer = await screen.findByRole("dialog", { name: "From your assistant" });
    await user.click(await within(drawer).findByRole("button", { name: "Resume" }));

    await waitFor(() => expect(setConfigSpy).toHaveBeenCalledWith("global", "proactive.level", "off"));
    const nextStatus = await api.proactiveStatus();
    expect(nextStatus.stopped_by_kill_switch).toBe(false);
    expect(nextStatus.level).toBe("off");
  });

  it("soft-disables Check now with pending, aria-busy, aria-disabled, and retains focus while ticking", async () => {
    setLanguageSetting("en");
    const api = new MockTransport();
    api.proactiveStatus = async () => statusOn;
    api.proposals = async () => [];
    api.tasks = async () => [];
    api.workflows = async () => [];
    api.workflowRuns = async () => [];
    const origTick = api.proactiveTick.bind(api);
    let release!: () => void;
    const tickSpy = vi.fn(
      () =>
        new Promise<Awaited<ReturnType<typeof origTick>>>((resolve) => {
          release = () => void origTick().then(resolve);
        }),
    );
    api.proactiveTick = tickSpy;

    const { user } = renderIn(<ProactiveDrawer onClose={vi.fn()} />, api);
    const drawer = await screen.findByRole("dialog", { name: "From your assistant" });
    const checkBtn = await within(drawer).findByRole("button", { name: "Check now" });
    await user.click(checkBtn);

    await waitFor(() => expect(checkBtn).toHaveAttribute("aria-busy", "true"));
    expect(checkBtn).not.toBeDisabled();
    expect(checkBtn).toHaveAttribute("aria-disabled", "true");
    expect(checkBtn).toHaveFocus();
    expect(checkBtn.querySelector(".btn-spinner")).not.toBeNull();

    await user.click(checkBtn);
    expect(tickSpy).toHaveBeenCalledTimes(1);

    release();
    await waitFor(() => expect(checkBtn).not.toHaveAttribute("aria-busy"));
    expect(checkBtn).not.toHaveAttribute("aria-disabled");
  });
});
