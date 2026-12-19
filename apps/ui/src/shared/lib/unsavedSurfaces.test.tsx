import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { ProfileDialog } from "../../features/agents/components/ProfileDialog";
import { McpServerDrawer } from "../../features/capabilities/components/McpServerDrawer";
import { ChannelCard } from "../../features/channels/components/ChannelCard";
import { DraftEditor } from "../../features/channels/components/DraftEditor";
import { MailAccountsEditor } from "../../features/channels/components/MailAccountsEditor";
import { SuiteDetail } from "../../features/evals/components/SuiteDetail";
import { RemoteAgentsPanel } from "../../features/integrations/components/RemoteAgentsPanel";
import { ProviderAuthDialog } from "../../features/models/components/ProviderAuthDialog";
import { RuntimeDrawer } from "../../features/runtimes/components/RuntimeDrawer";
import { SettingsView } from "../../features/settings/SettingsView";
import { renderIn } from "../../test-utils/render";
import { MockTransport } from "../api/mock";
import { applyMockUiMode } from "../api/mock/scenario";
import type {
  AgentProfile,
  ChannelInfo,
  EmailDraft,
  EvalSuite,
  InferenceProfile,
  LocalModel,
  McpServer,
  ModelProviderInfo,
  RemoteAgent,
  RuntimeInfo,
} from "../api/types";
import { navGate } from "./navGate";

function expectBeforeUnload(expected: boolean) {
  const ev = new Event("beforeunload", { cancelable: true });
  window.dispatchEvent(ev);
  expect(ev.defaultPrevented).toBe(expected);
}

function triggerHashNav(to: string): boolean {
  let allowed = true;
  act(() => {
    location.hash = to;
    allowed = navGate.check();
  });
  return allowed;
}

const sampleSuite: EvalSuite = {
  id: "smoke",
  name: "Smoke Suite",
  description: "Basic checks",
  tasks: [{ id: "t1", prompt: "Say hi", graders: [{ kind: "contains", text: "hi" }] }],
};

const sampleChannel: ChannelInfo = {
  id: "ch-1",
  kind: "telegram",
  name: "Bot principale",
  enabled: false,
  agent_id: "a1",
  mode: "read_only",
  briefing: false,
  allowed: ["@alice"],
  settings: {},
  secrets: { bot_token: "••••••" },
  status: { state: "connected", detail: "", handled: 0, conversations: 0, ignored: 0 },
  downgraded: false,
};

const sampleAgent: AgentProfile = {
  id: "a1",
  name: "Assistente",
  description: "",
  inference_profile: "p1",
  system_prompt: "",
  tools: [],
  mode: "ask",
  sandbox: "workspace-write",
  max_turns: 10,
};

const sampleDraft: EmailDraft = {
  id: "d1",
  channel_id: "em1",
  from: "me@example.com",
  to: ["dest@example.com"],
  cc: [],
  bcc: [],
  subject: "Preventivo",
  body: "Ciao!",
  attachments: [],
  status: "draft",
  created_by: "user",
  source: "user",
  created_at: "2026-01-01T00:00:00Z",
  updated_at: "2026-01-01T00:00:00Z",
  revision: 1,
  content_hash: "abc12345",
};

const sampleEmailChannel: ChannelInfo = {
  ...sampleChannel,
  id: "em1",
  kind: "email",
  name: "Posta",
};

const sampleRuntime: RuntimeInfo = {
  id: "llama-cpp",
  name: "llama.cpp server",
  kind: "sidecar",
  description: "Local runtime",
  platforms: ["linux"],
  accelerators: ["cpu"],
  formats: ["gguf"],
  api: "openai",
  status: "available",
  capabilities: ["chat"],
  loaded_models: [],
  settings_schema: {
    type: "object",
    properties: {
      ctx_size: { type: "integer", title: "Context window", default: 4096 },
    },
  },
  settings: { ctx_size: 4096 },
};

const sampleModel: LocalModel = {
  id: "m1",
  name: "Gemma 4B",
  format: "gguf",
  size_bytes: 2_000_000_000,
  capabilities: ["chat"],
  runtimes: ["llama-cpp"],
  runtime_compat: [{ id: "llama-cpp", name: "llama.cpp server", available: true, reason: "" }],
  origin: "manual",
  removable: true,
  fit: "",
  fit_detail: "OK",
};

const sampleProfile: InferenceProfile = {
  id: "p1",
  name: "Veloce",
  runtime_id: "llama-cpp",
  model: "m1",
  params: { temperature: 0.7, context: 4096 },
};

const sampleMcpServer: McpServer = {
  id: "fs",
  name: "filesystem",
  transport: "stdio",
  command: "npx",
  args: ["-y", "server"],
  env: {},
  enabled: true,
  sandbox: "workspace-write",
  sandbox_network: true,
  sampling: false,
  status: "connected",
  tools: [],
};

const sampleProvider: ModelProviderInfo = {
  id: "hf",
  name: "Hugging Face",
  description: "Models hub",
  homepage: "https://huggingface.co",
  capabilities: ["search", "files", "auth"],
  formats: ["gguf"],
  auth: "optional",
  auth_configured: false,
  endpoint: "https://huggingface.co",
};

const sampleRemote: RemoteAgent = {
  id: "r1",
  name: "Remoto",
  url: "http://127.0.0.1:7777",
  token: "",
  description: "Worker",
};

describe("unsaved guard across all nine editors and overlays", () => {
  beforeEach(() => {
    applyMockUiMode("developer");
    location.hash = "#/start";
    navGate.check();
  });

  it("1. SuiteDetail: blocks navigation when dirty, supports Keep editing, Discard, and Save and continue", async () => {
    const api = new MockTransport();
    const saveSpy = vi.spyOn(api, "saveEvalSuite").mockResolvedValue({ ...sampleSuite, name: "Edited" });
    renderIn(<SuiteDetail suiteId="smoke" suites={[sampleSuite]} />, api);

    const textarea = screen.getByLabelText("Suite");
    expectBeforeUnload(false);

    // Edit JSON
    const updated = JSON.stringify({ ...sampleSuite, name: "Edited" }, null, 2);
    fireEvent.change(textarea, { target: { value: updated } });
    expectBeforeUnload(true);

    // Attempt route change -> blocked and dialog shown
    expect(triggerHashNav("#/evals/reports")).toBe(false);
    const dlg = await screen.findByRole("dialog", { name: "Modifiche non salvate" });
    fireEvent.click(within(dlg).getByRole("button", { name: "Continua a modificare" }));
    expect((textarea as HTMLTextAreaElement).value).toBe(updated);

    // Save and continue
    expect(triggerHashNav("#/evals/reports")).toBe(false);
    const dlg2 = await screen.findByRole("dialog", { name: "Modifiche non salvate" });
    fireEvent.click(within(dlg2).getByRole("button", { name: "Salva e continua" }));
    await waitFor(() => expect(saveSpy).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(location.hash).toBe("#/evals/reports"));
  });

  it("2. ChannelCard: blocks navigation when dirty and supports Discard", async () => {
    const api = new MockTransport();
    renderIn(<ChannelCard channel={sampleChannel} agents={[sampleAgent]} />, api);

    const nameInput = screen.getByLabelText("Nome");
    expectBeforeUnload(false);
    fireEvent.change(nameInput, { target: { value: "Bot modificato" } });
    expectBeforeUnload(true);

    expect(triggerHashNav("#/settings")).toBe(false);
    const dlg = await screen.findByRole("dialog", { name: "Modifiche non salvate" });
    fireEvent.click(within(dlg).getByRole("button", { name: "Scarta" }));
    await waitFor(() => expect(location.hash).toBe("#/settings"));
    expect((nameInput as HTMLInputElement).value).toBe("Bot principale");
  });

  it("3. DraftEditor: clean Close proceeds immediately; dirty Close prompts and supports Keep editing and Save and continue", async () => {
    const api = new MockTransport();
    const updateSpy = vi.spyOn(api, "updateEmailDraft").mockResolvedValue({ ...sampleDraft, body: "Nuovo testo" });
    const onDone = vi.fn();

    // Clean close
    const { unmount } = renderIn(
      <DraftEditor draft={sampleDraft} channels={[sampleEmailChannel]} onDone={onDone} />,
      api,
    );
    fireEvent.click(screen.getByRole("button", { name: "Chiudi senza salvare" }));
    expect(onDone).toHaveBeenCalledTimes(1);
    unmount();

    // Dirty close
    onDone.mockClear();
    renderIn(<DraftEditor draft={sampleDraft} channels={[sampleEmailChannel]} onDone={onDone} />, api);
    const bodyInput = screen.getByLabelText("Testo");
    fireEvent.change(bodyInput, { target: { value: "Nuovo testo" } });
    expectBeforeUnload(true);

    fireEvent.click(screen.getByRole("button", { name: "Chiudi senza salvare" }));
    expect(onDone).not.toHaveBeenCalled();
    const dlg = await screen.findByRole("dialog", { name: "Modifiche non salvate" });
    fireEvent.click(within(dlg).getByRole("button", { name: "Continua a modificare" }));
    expect((bodyInput as HTMLTextAreaElement).value).toBe("Nuovo testo");

    fireEvent.click(screen.getByRole("button", { name: "Chiudi senza salvare" }));
    const dlg2 = await screen.findByRole("dialog", { name: "Modifiche non salvate" });
    fireEvent.click(within(dlg2).getByRole("button", { name: "Salva e continua" }));
    await waitFor(() => expect(updateSpy).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(onDone).toHaveBeenCalledTimes(1));
  });

  it("4. MailAccountsEditor & SettingsView: preserves unsaved IMAP edits across search filtering and shows compact notice", async () => {
    const api = new MockTransport();
    vi.spyOn(api, "mailAccounts").mockResolvedValue([]);
    renderIn(<SettingsView />, api);

    const addBtn = await screen.findByRole("button", { name: "Aggiungi un account" });
    fireEvent.click(addBtn);
    const hostInput = await screen.findByLabelText("Server IMAP");
    fireEvent.change(hostInput, { target: { value: "imap.azienda.it" } });
    expectBeforeUnload(true);

    // Filter out the connectors section with a non-matching search query
    const search = screen.getByLabelText("Cerca un'impostazione");
    fireEvent.change(search, { target: { value: "zzzz-no-match" } });

    // Compact notice appears while connectors section is hidden (still mounted!)
    expect(await screen.findByText(/Hai modifiche non salvate negli account di posta/)).toBeInTheDocument();
    expectBeforeUnload(true);

    // Clicking "Mostra sezione" clears search and draft is still intact
    fireEvent.click(screen.getByRole("button", { name: "Mostra sezione" }));
    await waitFor(() =>
      expect((screen.getByLabelText("Server IMAP") as HTMLInputElement).value).toBe("imap.azienda.it"),
    );

    // Leaving route while dirty prompts
    expect(triggerHashNav("#/chat")).toBe(false);
    expect(await screen.findByRole("dialog", { name: "Modifiche non salvate" })).toBeInTheDocument();
  });

  it("4b. MailAccountsEditor standalone: Discard resets edits", async () => {
    const api = new MockTransport();
    vi.spyOn(api, "mailAccounts").mockResolvedValue([]);
    renderIn(<MailAccountsEditor />, api);

    fireEvent.click(await screen.findByRole("button", { name: "Aggiungi un account" }));
    expectBeforeUnload(true);
    expect(triggerHashNav("#/chat")).toBe(false);
    const dlg = await screen.findByRole("dialog", { name: "Modifiche non salvate" });
    fireEvent.click(within(dlg).getByRole("button", { name: "Scarta" }));
    await waitFor(() => expect(location.hash).toBe("#/chat"));
  });

  it("5. RuntimeDrawer: clean close is immediate; dirty Escape/Cancel/backdrop prompt on top of Drawer", async () => {
    const api = new MockTransport();
    const saveSpy = vi.spyOn(api, "updateRuntimeSettings").mockResolvedValue(sampleRuntime);
    const onClose = vi.fn();

    // Clean close
    const { unmount } = renderIn(
      <RuntimeDrawer
        runtime={sampleRuntime}
        models={[sampleModel]}
        deviceAccels={new Set(["cpu"])}
        onClose={onClose}
      />,
      api,
    );
    fireEvent.keyDown(document, { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(1);
    unmount();

    // Dirty close via Escape, backdrop, Cancel
    onClose.mockClear();
    renderIn(
      <RuntimeDrawer
        runtime={sampleRuntime}
        models={[sampleModel]}
        deviceAccels={new Set(["cpu"])}
        onClose={onClose}
      />,
      api,
    );
    const ctxInput = screen.getByLabelText(/Context window/i);
    fireEvent.change(ctxInput, { target: { value: "8192" } });
    expectBeforeUnload(true);

    // Escape opens UnsavedChangesDialog stacked above Drawer
    fireEvent.keyDown(document, { key: "Escape" });
    expect(onClose).not.toHaveBeenCalled();
    const dlg = await screen.findByRole("dialog", { name: "Modifiche non salvate" });
    const drawerOverlay = document.querySelector(".overlay-drawer") as HTMLElement;
    expect(drawerOverlay).toHaveAttribute("aria-hidden", "true");

    // Keep editing closes only UnsavedChangesDialog and un-isolates Drawer
    fireEvent.click(within(dlg).getByRole("button", { name: "Continua a modificare" }));
    expect(screen.queryByRole("dialog", { name: "Modifiche non salvate" })).toBeNull();
    expect(drawerOverlay).not.toHaveAttribute("aria-hidden");
    expect((ctxInput as HTMLInputElement).value).toBe("8192");

    // Backdrop click also prompts -> Save and continue saves and closes
    const backdrop = drawerOverlay.querySelector(".overlay-backdrop") as HTMLElement;
    fireEvent.click(backdrop);
    const dlg2 = await screen.findByRole("dialog", { name: "Modifiche non salvate" });
    fireEvent.click(within(dlg2).getByRole("button", { name: "Salva e continua" }));
    await waitFor(() => expect(saveSpy).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
  });

  it("6. McpServerDrawer: clean Cancel closes immediately; dirty Cancel prompts and blocks Save and continue when invalid", async () => {
    const onSave = vi.fn(async () => true);
    const onClose = vi.fn();

    // Clean
    const { unmount } = renderIn(
      <McpServerDrawer server={sampleMcpServer} others={[]} saving={false} onSave={onSave} onClose={onClose} />,
    );
    fireEvent.click(screen.getByRole("button", { name: "Annulla" }));
    expect(onClose).toHaveBeenCalledTimes(1);
    unmount();

    // Dirty with invalid empty command -> Save and continue disabled
    onClose.mockClear();
    renderIn(<McpServerDrawer server={sampleMcpServer} others={[]} saving={false} onSave={onSave} onClose={onClose} />);
    const cmdInput = screen.getByLabelText("Comando");
    fireEvent.change(cmdInput, { target: { value: "" } });
    expectBeforeUnload(true);

    fireEvent.click(screen.getByRole("button", { name: "Annulla" }));
    const dlg = await screen.findByRole("dialog", { name: "Modifiche non salvate" });
    expect(within(dlg).getByRole("button", { name: "Salva e continua" })).toBeDisabled();
    fireEvent.click(within(dlg).getByRole("button", { name: "Scarta" }));
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("7. ProfileDialog: dirty Escape prompts and Save and continue keeps dialog open if save fails", async () => {
    const onSave = vi.fn(async () => false);
    const onClose = vi.fn();
    renderIn(
      <ProfileDialog
        profile={sampleProfile}
        profiles={[sampleProfile]}
        runtimes={[sampleRuntime]}
        models={[sampleModel]}
        saving={false}
        onSave={onSave}
        onClose={onClose}
      />,
    );

    const nameInput = screen.getByLabelText("Nome");
    fireEvent.change(nameInput, { target: { value: "Veloce v2" } });
    expectBeforeUnload(true);

    fireEvent.keyDown(document, { key: "Escape" });
    const dlg = await screen.findByRole("dialog", { name: "Modifiche non salvate" });
    fireEvent.click(within(dlg).getByRole("button", { name: "Salva e continua" }));
    await waitFor(() => expect(onSave).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Modifiche non salvate" })).toBeNull());
    // Form stays open because save returned false
    expect(onClose).not.toHaveBeenCalled();
    expect((screen.getByLabelText("Nome") as HTMLInputElement).value).toBe("Veloce v2");
  });

  it("8. ProviderAuthDialog: dirty X button prompts and Discard closes", async () => {
    const api = new MockTransport();
    vi.spyOn(api, "modelProviders").mockResolvedValue([sampleProvider]);
    const onClose = vi.fn();
    renderIn(<ProviderAuthDialog providerId="hf" onClose={onClose} />, api);

    const tokenInput = await screen.findByLabelText("Token di accesso");
    expectBeforeUnload(false);
    fireEvent.change(tokenInput, { target: { value: "hf_secret_123" } });
    expectBeforeUnload(true);

    fireEvent.click(screen.getByRole("button", { name: "Chiudi" }));
    expect(onClose).not.toHaveBeenCalled();
    const dlg = await screen.findByRole("dialog", { name: "Modifiche non salvate" });
    fireEvent.click(within(dlg).getByRole("button", { name: "Scarta" }));
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("9. RemoteAgentDialog: dirty Cancel prompts and Save and continue saves and closes", async () => {
    const api = new MockTransport();
    vi.spyOn(api, "remoteAgents").mockResolvedValue([sampleRemote]);
    const saveSpy = vi.spyOn(api, "saveRemoteAgent").mockResolvedValue({ ...sampleRemote, name: "Remoto 2" });
    renderIn(<RemoteAgentsPanel />, api);

    fireEvent.click(await screen.findByRole("button", { name: /Modifica Remoto/i }));
    const nameInput = await screen.findByLabelText("Nome");
    fireEvent.change(nameInput, { target: { value: "Remoto 2" } });
    expectBeforeUnload(true);

    fireEvent.click(screen.getByRole("button", { name: "Annulla" }));
    const dlg = await screen.findByRole("dialog", { name: "Modifiche non salvate" });
    fireEvent.click(within(dlg).getByRole("button", { name: "Salva e continua" }));
    await waitFor(() => expect(saveSpy).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });
});
