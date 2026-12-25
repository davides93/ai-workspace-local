import type { UseQueryResult } from "@tanstack/react-query";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { RoutingSection } from "../../features/agents/components/RoutingSection";
import { McpTab } from "../../features/capabilities/components/McpTab";
import { CheckpointPanel } from "../../features/chat/components/CheckpointPanel";
import { DeleteSessionDialog } from "../../features/chat/components/DeleteSessionDialog";
import { PeersPanel } from "../../features/devices/components/PeersPanel";
import { ScheduledRoutinesPanel } from "../../features/inbox/components/ScheduledRoutinesPanel";
import { type TaskActions, TaskCard } from "../../features/inbox/components/TaskCard";
import { DeleteModelDialog } from "../../features/models/components/DeleteModelDialog";
import { ProviderAuthDialog } from "../../features/models/components/ProviderAuthDialog";
import { AccessPanel } from "../../features/security/components/AccessPanel";
import { FoldersPanel } from "../../features/settings/components/FoldersPanel";
import { JobsTab } from "../../features/training/components/JobsTab";
import { RunDrawer } from "../../features/workflows/components/RunDrawer";
import { renderIn } from "../../test-utils/render";
import { ApiError } from "../api/http";
import { MockTransport } from "../api/mock";
import type {
  AgentProfile,
  ApiTokenCreated,
  ApiTokenInfo,
  BackgroundTask,
  CheckpointInfo,
  FoldersInfo,
  InferenceProfile,
  LocalModel,
  McpServer,
  ModelProviderInfo,
  PeerDevice,
  Session,
  TrainDoctor,
  TrainJob,
  WorkflowDef,
  WorkflowRun,
} from "../api/types";
import { setLanguageSetting } from "../i18n";
import { setStoredUiMode } from "../lib/uiMode";

const NOW = "2026-12-14T12:00:00.000Z";

afterEach(() => {
  setLanguageSetting("it");
  setStoredUiMode("simple");
  localStorage.clear();
});

describe("Previously unconfirmed destructive actions require DecisionDialog and retain errors", () => {
  it("ProviderAuthDialog confirms token removal in a nested dialog, respects Escape ordering, and retries on failure", async () => {
    setLanguageSetting("en");
    const api = new MockTransport();
    const provider: ModelProviderInfo = {
      id: "hf",
      name: "Hugging Face",
      description: "Public hub",
      homepage: "https://huggingface.co",
      auth: "optional",
      auth_configured: true,
      endpoint: "https://huggingface.co",
      capabilities: ["search"],
      formats: ["gguf"],
    };
    api.modelProviders = async () => [provider];
    let calls = 0;
    api.setProviderAuth = vi.fn(async () => {
      calls += 1;
      if (calls === 1) throw new ApiError(500, "Keychain locked");
      return { ...provider, auth_configured: false };
    });
    const onClose = vi.fn();

    const { user } = renderIn(<ProviderAuthDialog providerId="hf" onClose={onClose} />, api);
    const removeBtn = await screen.findByRole("button", { name: "Remove the token" });
    await user.click(removeBtn);

    // Clicking Remove token opens nested confirmation without calling API yet.
    expect(api.setProviderAuth).not.toHaveBeenCalled();
    expect(screen.getByRole("dialog", { name: "Remove the token" })).toBeInTheDocument();

    // Escape closes only the confirmation dialog, leaving ProviderAuthDialog open.
    fireEvent.keyDown(document, { key: "Escape" });
    expect(screen.queryByRole("dialog", { name: "Remove the token" })).toBeNull();
    expect(screen.getByRole("dialog", { name: "Access to Hugging Face" })).toBeInTheDocument();
    expect(onClose).not.toHaveBeenCalled();

    // Open again, fail on first confirm, verify inline alert, then retry successfully.
    await user.click(screen.getByRole("button", { name: "Remove the token" }));
    const confirmDialog2 = screen.getByRole("dialog", { name: "Remove the token" });
    await user.click(within(confirmDialog2).getByRole("button", { name: "Remove the token" }));

    expect(await within(confirmDialog2).findByRole("alert")).toHaveTextContent("Keychain locked");
    expect(onClose).not.toHaveBeenCalled();

    await user.click(within(confirmDialog2).getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
    expect(api.setProviderAuth).toHaveBeenCalledTimes(2);
    expect(api.setProviderAuth).toHaveBeenLastCalledWith("hf", null, undefined);
  });

  it("RoutingSection styles Reset as danger, opens DecisionDialog, retains errors, and retries", async () => {
    setLanguageSetting("en");
    const api = new MockTransport();
    api.agentRouting = async () => ({
      enabled: true,
      candidates: [{ profile: "fast", n: 4, reward_sum: 3, mean: 0.75 }],
    });
    let calls = 0;
    api.resetAgentRouting = vi.fn(async () => {
      calls += 1;
      if (calls === 1) throw new ApiError(500, "Database busy");
    });

    const agent: AgentProfile = {
      id: "assistant",
      name: "Assistant",
      description: "",
      inference_profile: "fast",
      system_prompt: "",
      candidate_profiles: ["fast"],
      tools: [],
      mode: "ask",
      sandbox: "workspace-write",
      max_turns: 10,
    };
    const profiles: InferenceProfile[] = [
      { id: "fast", name: "Fast", runtime_id: "llama-server", model: "qwen", params: {} },
    ];

    const { user } = renderIn(
      <RoutingSection agent={agent} savedAgent={agent} profiles={profiles} onChange={vi.fn()} />,
      api,
    );

    const resetBtn = await screen.findByRole("button", { name: "Reset" });
    await waitFor(() => expect(resetBtn).toBeEnabled());
    expect(resetBtn).toHaveClass("danger");

    await user.click(resetBtn);
    expect(api.resetAgentRouting).not.toHaveBeenCalled();

    const dialog = screen.getByRole("dialog", { name: "Reset router statistics" });
    await user.click(within(dialog).getByRole("button", { name: "Reset" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("Database busy");

    await user.click(within(dialog).getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(api.resetAgentRouting).toHaveBeenCalledTimes(2);
  });

  it("JobsTab confirms stopping an active fine-tuning job, retains errors, and retries", async () => {
    setLanguageSetting("en");
    const api = new MockTransport();
    const activeJob: TrainJob = {
      id: "job_1",
      name: "Customer support LoRA",
      method: "sft",
      trainer: "trl",
      base_model: "qwen3-4b",
      dataset_id: "ds_1",
      status: "running",
      created_at: NOW,
      progress: 0.25,
      params: {},
      log_path: "",
    };
    let calls = 0;
    api.cancelTrainJob = vi.fn(async () => {
      calls += 1;
      if (calls === 1) throw new ApiError(500, "Worker unresponsive");
      return { ...activeJob, status: "cancelled" as const };
    });

    const doctor = { data: undefined, isPending: true, isError: false } as unknown as UseQueryResult<TrainDoctor>;
    const jobs = { data: [activeJob], isPending: false, isError: false } as unknown as UseQueryResult<TrainJob[]>;

    const { user } = renderIn(<JobsTab doctor={doctor} jobs={jobs} datasets={[]} />, api);
    await user.click(screen.getByRole("button", { name: "Stop" }));
    expect(api.cancelTrainJob).not.toHaveBeenCalled();

    const dialog = screen.getByRole("dialog", { name: "Stop fine-tuning job" });
    await user.click(within(dialog).getByRole("button", { name: "Stop" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("Worker unresponsive");

    await user.click(within(dialog).getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(api.cancelTrainJob).toHaveBeenCalledTimes(2);
    expect(api.cancelTrainJob).toHaveBeenCalledWith("job_1");
  });

  it("RunDrawer confirms cancelling a paused workflow run in a nested dialog with Escape isolation and error retry", async () => {
    setLanguageSetting("en");
    const api = new MockTransport();
    let calls = 0;
    api.cancelWorkflowRun = vi.fn(async (id: string) => {
      calls += 1;
      if (calls === 1) throw new ApiError(500, "Could not reach runner");
      return { ...pausedRun, id, status: "cancelled" as const };
    });

    const workflow: WorkflowDef = {
      id: "wf_1",
      name: "Nightly sync",
      description: "",
      enabled: true,
      inputs: {},
      trigger: { kind: "manual" },
      steps: [],
    };
    const pausedRun: WorkflowRun = {
      id: "run_paused",
      workflow_id: "wf_1",
      status: "paused",
      pause_reason: "restart",
      started_at: NOW,
      steps: [],
    };
    const onClose = vi.fn();

    const { user } = renderIn(<RunDrawer run={pausedRun} workflow={workflow} onClose={onClose} />, api);
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(api.cancelWorkflowRun).not.toHaveBeenCalled();

    expect(screen.getByRole("dialog", { name: "Cancel paused run" })).toBeInTheDocument();
    fireEvent.keyDown(document, { key: "Escape" });
    expect(screen.queryByRole("dialog", { name: "Cancel paused run" })).toBeNull();
    expect(onClose).not.toHaveBeenCalled();

    await user.click(screen.getByRole("button", { name: "Cancel" }));
    const confirmDialog2 = screen.getByRole("dialog", { name: "Cancel paused run" });
    await user.click(within(confirmDialog2).getByRole("button", { name: "Cancel run" }));
    expect(await within(confirmDialog2).findByRole("alert")).toHaveTextContent("Could not reach runner");

    await user.click(within(confirmDialog2).getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Cancel paused run" })).toBeNull());
    expect(api.cancelWorkflowRun).toHaveBeenCalledTimes(2);
  });

  it("ScheduledRoutinesPanel styles Cancel as danger, confirms cancellation, retains errors, and retries", async () => {
    setLanguageSetting("en");
    const api = new MockTransport();
    const pausedRun: WorkflowRun = {
      id: "wfr_1",
      workflow_id: "wf_digest",
      status: "paused",
      pause_reason: "restart",
      started_at: NOW,
      steps: [],
    };
    api.workflows = async () => [
      {
        id: "wf_digest",
        name: "Morning digest",
        description: "",
        enabled: true,
        inputs: {},
        trigger: { kind: "cron", expr: "0 8 * * *" },
        steps: [],
      },
    ];
    api.workflowRuns = async () => [pausedRun];
    let calls = 0;
    api.cancelWorkflowRun = vi.fn(async () => {
      calls += 1;
      if (calls === 1) throw new ApiError(500, "Cancel rejected");
      return { ...pausedRun, status: "cancelled" as const };
    });

    const { user } = renderIn(<ScheduledRoutinesPanel />, api);
    const region = await screen.findByRole("region", { name: "Scheduled routines" });
    const cancelBtn = within(region).getByRole("button", { name: "Cancel" });
    expect(cancelBtn).toHaveClass("danger");

    await user.click(cancelBtn);
    expect(api.cancelWorkflowRun).not.toHaveBeenCalled();

    const dialog = screen.getByRole("dialog", { name: "Cancel paused run" });
    await user.click(within(dialog).getByRole("button", { name: "Cancel run" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("Cancel rejected");

    await user.click(within(dialog).getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(api.cancelWorkflowRun).toHaveBeenCalledTimes(2);
  });

  it("FoldersPanel styles Remove as danger, confirms removal, retains errors, and retries", async () => {
    setLanguageSetting("en");
    const api = new MockTransport();
    const initialFolders: FoldersInfo = {
      supported: true,
      folders: [{ id: "f1", name: "Invoices", path: "/Users/me/Invoices", added: NOW, available: true }],
    };
    api.folders = async () => initialFolders;
    api.addFolders = async () => ({ ...initialFolders, added: 0, refused: [] });
    let calls = 0;
    api.removeFolder = vi.fn(async () => {
      calls += 1;
      if (calls === 1) throw new ApiError(500, "Bookmark in use");
      return { supported: true, folders: [] };
    });

    const { user } = renderIn(<FoldersPanel workspace="/Users/me/workspace" />, api);
    const removeBtn = await screen.findByRole("button", { name: "Remove “Invoices”" });
    expect(removeBtn).toHaveClass("danger");

    await user.click(removeBtn);
    expect(api.removeFolder).not.toHaveBeenCalled();

    const dialog = screen.getByRole("dialog", { name: "Remove folder permission" });
    await user.click(within(dialog).getByRole("button", { name: "Remove" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("Bookmark in use");

    await user.click(within(dialog).getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(api.removeFolder).toHaveBeenCalledTimes(2);
    expect(api.removeFolder).toHaveBeenCalledWith("f1");
  });
});

describe("Migrated confirmation dialogs retain errors on failure and allow retry", () => {
  it("McpTab keeps removal dialog open on error and clears error on reopen", async () => {
    setLanguageSetting("en");
    const api = new MockTransport();
    const server: McpServer = {
      id: "mcp_1",
      name: "Filesystem",
      transport: "stdio",
      command: "mcp-fs",
      args: [],
      enabled: true,
      status: "connected",
      tools: ["read_file"],
    };
    api.mcpServers = async () => [server];
    api.tools = async () => [];
    let calls = 0;
    api.removeMcpServer = vi.fn(async () => {
      calls += 1;
      if (calls === 1) throw new ApiError(500, "Server busy");
    });

    const { user } = renderIn(<McpTab />, api);
    const removeTrigger = await screen.findByRole("button", { name: "Remove Filesystem" });
    await user.click(removeTrigger);

    const dialog = screen.getByRole("dialog", { name: "Remove the MCP server" });
    await user.click(within(dialog).getByRole("button", { name: "Remove" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("Server busy");

    // Cancel and reopen: no stale error.
    await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("dialog")).toBeNull();

    await user.click(screen.getByRole("button", { name: "Remove Filesystem" }));
    const reopened = screen.getByRole("dialog", { name: "Remove the MCP server" });
    expect(within(reopened).queryByRole("alert")).toBeNull();

    await user.click(within(reopened).getByRole("button", { name: "Remove" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(api.removeMcpServer).toHaveBeenCalledTimes(2);
  });

  it("PeersPanel keeps device removal dialog open on error and retries", async () => {
    setLanguageSetting("en");
    const api = new MockTransport();
    let calls = 0;
    api.removePeer = vi.fn(async () => {
      calls += 1;
      if (calls === 1) throw new ApiError(500, "Peer unreachable");
    });

    const peer: PeerDevice = {
      id: "peer_1",
      name: "iPhone",
      os: "ios",
      address: "192.168.1.20:7777",
      status: "online",
      shared_runtimes: ["llama"],
    };

    const { user } = renderIn(<PeersPanel peers={[peer]} />, api);
    await user.click(screen.getByRole("button", { name: "Remove iPhone" }));

    const dialog = screen.getByRole("dialog", { name: "Remove the device" });
    await user.click(within(dialog).getByRole("button", { name: "Remove" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("Peer unreachable");

    await user.click(within(dialog).getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(api.removePeer).toHaveBeenCalledTimes(2);
  });

  it("AccessPanel keeps revoke and rotate dialogs open on error and shows rotated token on success", async () => {
    setLanguageSetting("en");
    setStoredUiMode("developer");
    const api = new MockTransport();
    const token: ApiTokenInfo = {
      id: "tok_1",
      name: "Editor",
      prefix: "aiw_abc",
      kind: "gateway",
      scopes: ["v1"],
      created_at: NOW,
    };
    api.apiTokens = async () => [token];
    let revokeCalls = 0;
    api.revokeApiToken = vi.fn(async () => {
      revokeCalls += 1;
      if (revokeCalls === 1) throw new ApiError(500, "Revoke failed");
    });
    let rotateCalls = 0;
    const rotated: ApiTokenCreated = { ...token, token: "aiw_secret_new_value" };
    api.rotateApiToken = vi.fn(async () => {
      rotateCalls += 1;
      if (rotateCalls === 1) throw new ApiError(500, "Rotate failed");
      return rotated;
    });

    const { user } = renderIn(<AccessPanel />, api);

    // 1. Revoke fails then retries.
    const revokeBtn = await screen.findByRole("button", { name: "Revoke" });
    await user.click(revokeBtn);
    const revokeDialog = screen.getByRole("dialog", { name: "Revoke the token" });
    await user.click(within(revokeDialog).getByRole("button", { name: "Revoke" }));
    expect(await within(revokeDialog).findByRole("alert")).toHaveTextContent("Revoke failed");
    await user.click(within(revokeDialog).getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Revoke the token" })).toBeNull());

    // 2. Rotate fails then retries and reveals the new token dialog.
    await user.click(screen.getByRole("button", { name: "Rotate" }));
    const rotateDialog = screen.getByRole("dialog", { name: "Rotate the token" });
    await user.click(within(rotateDialog).getByRole("button", { name: "Rotate" }));
    expect(await within(rotateDialog).findByRole("alert")).toHaveTextContent("Rotate failed");
    await user.click(within(rotateDialog).getByRole("button", { name: "Try again" }));

    const revealDialog = await screen.findByRole("dialog", { name: "Copy the token now" });
    expect(within(revealDialog).getByDisplayValue("aiw_secret_new_value")).toBeInTheDocument();
  });

  it("TaskCard keeps cancel DecisionDialog open on error and retries", async () => {
    setLanguageSetting("en");
    const task: BackgroundTask = {
      id: "tsk_1",
      title: "Sort PDFs",
      instruction: "Sort PDFs",
      agent_id: "default",
      session_id: "ses_1",
      origin: "user",
      status: "paused",
      auto_resume: true,
      stopping: false,
      forced: false,
      segments: 1,
      run_ids: ["run_1"],
      limits: { max_turns: 10, max_seconds: 600, max_tokens: 40_000 },
      progress: { turns: 1, tokens: 100, seconds: 10 },
      instructions: [],
      notes: [],
      created_at: NOW,
      updated_at: NOW,
    };
    let calls = 0;
    const actions: TaskActions = {
      pause: vi.fn(),
      resume: vi.fn(),
      cancel: vi.fn((_id, done) => {
        calls += 1;
        if (calls === 1) done?.onError?.(new Error("Task already finalizing"));
        else done?.onSuccess?.();
      }),
      send: vi.fn(),
      respond: vi.fn(),
    };

    const { user } = renderIn(<TaskCard task={task} busy={false} actions={actions} />);
    await user.click(screen.getByRole("button", { name: "Cancel" }));

    const dialog = screen.getByRole("dialog", { name: "Cancel the task?" });
    await user.click(within(dialog).getByRole("button", { name: "Cancel the task" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("Task already finalizing");

    await user.click(within(dialog).getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(actions.cancel).toHaveBeenCalledTimes(2);
  });

  it("DeleteModelDialog renders inline error on failure and retries successfully", async () => {
    setLanguageSetting("en");
    const api = new MockTransport();
    const model: LocalModel = {
      id: "qwen3-4b",
      name: "Qwen3 4B",
      format: "gguf",
      size_bytes: 2_500_000_000,
      origin: "aiw",
      path: "models/qwen3-4b.gguf",
      capabilities: ["chat"],
      runtimes: ["llama-server"],
      removable: true,
      runtime_compat: [],
      fit: "",
      fit_detail: "Fits in VRAM",
    };
    api.profiles = async () => [
      { id: "bal", name: "Balanced", runtime_id: "llama-server", model: "qwen3-4b", params: {} },
    ];
    let calls = 0;
    api.deleteModel = vi.fn(async () => {
      calls += 1;
      if (calls === 1) throw new ApiError(409, "Model is currently loaded by llama.cpp server.");
    });
    const onClose = vi.fn();

    const { user } = renderIn(<DeleteModelDialog model={model} onClose={onClose} />, api);
    const dialog = screen.getByRole("dialog", { name: "Delete the model" });
    await user.click(within(dialog).getByRole("button", { name: "Delete from disk" }));

    await waitFor(() =>
      expect(within(dialog).getByText("Model is currently loaded by llama.cpp server.")).toBeInTheDocument(),
    );
    expect(onClose).not.toHaveBeenCalled();

    await user.click(within(dialog).getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
    expect(api.deleteModel).toHaveBeenCalledTimes(2);
  });

  it("DeleteSessionDialog renders inline error on failure and retries successfully", async () => {
    setLanguageSetting("en");
    const api = new MockTransport();
    const session: Session = {
      id: "ses_1",
      title: "Project notes",
      agent_id: "default",
      created_at: NOW,
      updated_at: NOW,
    };
    let calls = 0;
    api.deleteSession = vi.fn(async () => {
      calls += 1;
      if (calls === 1) throw new ApiError(500, "Session locked");
    });
    const onClose = vi.fn();
    const onDeleted = vi.fn();

    const { user } = renderIn(<DeleteSessionDialog session={session} onClose={onClose} onDeleted={onDeleted} />, api);
    const dialog = screen.getByRole("dialog", { name: "Delete the chat" });
    await user.click(within(dialog).getByRole("button", { name: "Delete" }));

    expect(await within(dialog).findByRole("alert")).toHaveTextContent("Session locked");
    expect(onDeleted).not.toHaveBeenCalled();
    expect(onClose).not.toHaveBeenCalled();

    await user.click(within(dialog).getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(onDeleted).toHaveBeenCalledWith("ses_1"));
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("CheckpointPanel RewindDialog renders inline error on failure and retries successfully", async () => {
    setLanguageSetting("en");
    const api = new MockTransport();
    const ckpt: CheckpointInfo = {
      run_id: "run_42",
      restore: ["README.md"],
      delete: ["notes.md"],
      external: [],
    };
    api.sessionCheckpoints = async () => [ckpt];
    let calls = 0;
    api.rewindRun = vi.fn(async () => {
      calls += 1;
      if (calls === 1) throw new ApiError(500, "File is open in another program");
      return { run_id: "run_42", restored: ["README.md"], deleted: ["notes.md"], external: [], failed: [] };
    });

    const { user } = renderIn(<CheckpointPanel sessionId="ses_1" running={false} />, api);
    await user.click(await screen.findByRole("button", { name: "Restore files" }));

    const dialog = screen.getByRole("dialog", { name: "Restore files" });
    await user.click(within(dialog).getByRole("button", { name: "Restore" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("File is open in another program");

    await user.click(within(dialog).getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(api.rewindRun).toHaveBeenCalledTimes(2);
  });
});
