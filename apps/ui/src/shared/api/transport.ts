import { t } from "../i18n";
import { isUiMode } from "../lib/uiMode";
import { HttpTransport } from "./http";
import { safeStorage, serverOrigin, storedToken, storeToken } from "./tokens";
import type {
  AdapterInfo,
  AgEvent,
  AgentHarnessBinding,
  AgentProfile,
  ApiTokenCreate,
  ApiTokenCreated,
  ApiTokenInfo,
  ApprovalRequest,
  AttachmentData,
  AttachmentUpload,
  AuditEntry,
  BackgroundRequest,
  BackgroundStatus,
  BackgroundSummary,
  BackgroundTask,
  BackupFile,
  BackupInspect,
  BranchSessionInput,
  BrowserControlAction,
  BrowserDialogReply,
  BrowserFrame,
  BrowserInput,
  BrowserState,
  BrowserViewRequests,
  BrowserViewStatus,
  CatalogModel,
  ChannelCreate,
  ChannelInfo,
  ChannelPairing,
  ChannelPatch,
  ChannelStatus,
  ChannelTestResult,
  ChatExportFile,
  ChatExportFormat,
  ChatImportReport,
  ChatImportRequest,
  ChatMessage,
  CheckpointInfo,
  CommandAnalysis,
  CompareGroup,
  CompareResolveResponse,
  ConfigView,
  ContainerStatus,
  ContextCreate,
  ContextInfo,
  ContextPatch,
  DatasetInfo,
  DatasetSpec,
  DownloadProgress,
  DraftStatus,
  EmailDraft,
  EmailDraftCreate,
  EmailDraftPatch,
  EmailDraftSend,
  EnqueueMessageBody,
  EvalComparison,
  EvalReport,
  EvalRunRequest,
  EvalSuite,
  Feedback,
  FoldersAdded,
  FoldersInfo,
  GatewayLogEntry,
  GatewayLogSnapshot,
  HarnessOrigin,
  HarnessRefInfo,
  HarnessSummary,
  HarnessVersionFiles,
  HookConfig,
  InferenceProfile,
  InstallJob,
  InstallPlan,
  KbAddResult,
  KbCollection,
  KbCollectionCreate,
  KbCollectionPatch,
  KbDocument,
  KbFetchUrlResult,
  KbReindexBody,
  KbSearchBody,
  KbSearchResult,
  KbStatus,
  KbWatchedFolder,
  KbWatchedFolderAddResult,
  KbWatchedFolderCreate,
  KbWatchedFolderPatch,
  KillResult,
  Lesson,
  LessonStatus,
  LocalModel,
  MailAccount,
  MailAccountTest,
  McpElicitation,
  McpElicitationAnswer,
  McpPromptInfo,
  McpPromptResult,
  McpServer,
  Memory,
  MemoryCreate,
  MemoryPatch,
  MemoryQuery,
  MeshState,
  ModelLoadConfig,
  ModelProviderInfo,
  ModelSearchParams,
  OptimizeRequest,
  PeerDevice,
  PolicyMode,
  PolicyRule,
  ProactiveStatus,
  PromptOptimization,
  Proposal,
  ProposalQuery,
  PullRequest,
  Question,
  QuestionReply,
  QueuedMessage,
  Recommendations,
  RemoteAgent,
  RemoteModelDetail,
  RewindResult,
  RouteDecision,
  RoutingMode,
  RoutingStats,
  RunOverrides,
  RuntimeInfo,
  SavedPrompt,
  SavedPromptCreate,
  SavedPromptPatch,
  SearchPage,
  SecretReply,
  SecretRequest,
  SecretsAtRest,
  Session,
  SessionImage,
  SessionPatchInput,
  SessionSearchHit,
  SessionSearchQuery,
  SessionsQuery,
  SpeakRequest,
  Speech,
  SystemInfo,
  SystemTelemetry,
  TaskCreate,
  TaskQuery,
  TaskResume,
  TeamDef,
  ThinkingMode,
  TickResult,
  TlsStatus,
  ToolInfo,
  TrainDoctor,
  TrainJob,
  TrainJobRequest,
  Transcript,
  TurnVersionsResponse,
  UpdateQueuedMessageBody,
  UpdateStatus,
  VoiceStatus,
  WebSearchMode,
  WorkflowDef,
  WorkflowRun,
  WorkspaceEvent,
  WorktreeStatus,
} from "./types";

export type RunStreamStatus = "connected" | "reconnecting" | "disconnected" | "error";

export interface RunSubscriptionCallbacks {
  /** Resume after this already-delivered sequence number (`?after=` / `Last-Event-ID` semantics). */
  afterSeq?: number;
  /** Called whenever a sequenced run event is delivered to `onEvent`. */
  onSeq?: (seq: number) => void;
  onStatus?: (status: RunStreamStatus, detail?: { attempt?: number; maxAttempts?: number; error?: unknown }) => void;
  onError?: (error: unknown) => void;
}

/** What the current carrier can do; the UI branches on this instead of sniffing `kind`. */
export interface TransportCapabilities {
  /** Sample data, no real backend: the shell shows the demo banner. */
  demo: boolean;
  /** Running inside the Tauri shell (native dialogs, notifications). */
  native: boolean;
  /** This carrier exchanges a pairing code for an API token (browser on another device). */
  pairing: boolean;
}

/**
 * One API, three carriers (ADR 0002):
 *  - TauriTransport: in-app IPC (desktop + mobile shells)
 *  - HttpTransport:  REST + SSE against `aiw serve` (browser, LAN devices, dev server)
 *  - MockTransport:  scripted demo data (interactive mockup, offline previews)
 */
export interface Transport {
  readonly kind: "tauri" | "http" | "mock";
  readonly capabilities: TransportCapabilities;
  /** Shown in the demo banner (e.g. why the app fell back to the demo). */
  readonly notice?: string;
  /** Exchanges the 6-digit pairing code shown on the host device for the API token. */
  pair?(code: string): Promise<void>;
  /**
   * Shows the agent's native browser again, on the page it has (mobile and Mac App Store).
   * Resolves to false when this device has none.
   */
  openBrowser?(): Promise<boolean>;
  /**
   * Opens the macOS panel and adds the folders the person picks (Mac App Store build). Only the native
   * app has it, and only a click of the person reaches it: the agents cannot widen their own access.
   */
  addFolders?(message: string, prompt: string): Promise<FoldersAdded>;
  /** Takes a folder off the list and gives up its permission (native app only). */
  removeFolder?(id: string): Promise<FoldersInfo>;

  system(): Promise<SystemInfo>;
  telemetry(): Promise<SystemTelemetry>;
  /** Docker/Podman on the computer: installed, running, with compose (read-only: GET /api/containers). */
  containers(): Promise<ContainerStatus>;
  /** The folders of the computer handed to the agents besides the workspace (read-only: GET /api/folders). */
  folders(): Promise<FoldersInfo>;
  kill(): Promise<KillResult>;

  runtimes(): Promise<RuntimeInfo[]>;
  /** Re-runs detection of every runtime (POST /api/runtimes/refresh). */
  refreshRuntimes(): Promise<RuntimeInfo[]>;
  runtimeAction(
    id: string,
    action: "start" | "stop" | "refresh" | "unload",
    opts?: { model?: string },
  ): Promise<RuntimeInfo>;
  updateRuntimeSettings(id: string, settings: Record<string, unknown>): Promise<RuntimeInfo>;
  runtimeLogs(id: string): Promise<string[]>;
  /** Steps and missing prerequisites of installing a runtime. */
  runtimeInstallPlan(id: string): Promise<InstallPlan>;
  /** Starts installing a runtime in the background (no further confirmation). */
  previewSystemModel(id: string, prompt: string): Promise<string>;
  installRuntime(id: string, start?: boolean): Promise<InstallJob>;
  /** The last installation of a runtime, or null when none ran. */
  runtimeInstall(id: string): Promise<InstallJob | null>;

  /** Self-update from the GitHub releases (GET /api/update). */
  updateStatus(): Promise<UpdateStatus>;
  /** Looks for a newer release in the configured channel. */
  checkUpdate(): Promise<UpdateStatus>;
  /** Downloads the installer and verifies it against the published SHA-256 sums. */
  downloadUpdate(): Promise<UpdateStatus>;
  /** Hands the verified installer to the operating system. */
  installUpdate(): Promise<UpdateStatus>;

  /** Backup of the data folder as a `.tar.gz` (base64). Restoring is only `aiw backup restore`, with the app closed. */
  createBackup(includeSecrets: boolean): Promise<BackupFile>;
  /** Checks a backup (`data` is the file as base64) without restoring it. */
  inspectBackup(data: string): Promise<BackupInspect>;
  /** The diagnostics document: system, hardware, runtimes, settings without secrets, database; no chats, documents or mail. */
  diagnostics(): Promise<Record<string, unknown>>;

  models(): Promise<LocalModel[]>;
  catalog(): Promise<CatalogModel[]>;
  /** The model adviser: the best installed and the best to download model for each task. */
  recommend(): Promise<Recommendations>;
  /** The runtimes that can run `model` here, best first, with the reason for each rank and exclusion. */
  route(model: string, context?: number, remote?: boolean): Promise<RouteDecision>;
  modelProviders(): Promise<ModelProviderInfo[]>;
  /**
   * `token: null` removes the stored token, `undefined` leaves it as it is; the token never comes back
   * from the server. `endpoint` omitted leaves it as it is, `""` restores the provider's default.
   */
  setProviderAuth(id: string, token: string | null | undefined, endpoint?: string): Promise<ModelProviderInfo>;
  searchModels(p: ModelSearchParams): Promise<SearchPage>;
  remoteModel(provider: string, model: string, revision?: string): Promise<RemoteModelDetail>;
  /** A string is the id of a curated catalog entry. */
  pullModel(req: string | PullRequest): Promise<DownloadProgress>;
  downloads(): Promise<DownloadProgress[]>;
  cancelDownload(id: string): Promise<DownloadProgress>;
  /** Removes a finished job from the list. */
  clearDownload(id: string): Promise<void>;
  deleteModel(id: string): Promise<void>;
  setModelLoadConfig(id: string, config: ModelLoadConfig): Promise<ModelLoadConfig | null>;
  deleteModelLoadConfig(id: string): Promise<void>;

  profiles(): Promise<InferenceProfile[]>;
  saveProfile(p: InferenceProfile): Promise<InferenceProfile>;
  deleteProfile(id: string): Promise<void>;
  agents(): Promise<AgentProfile[]>;
  saveAgent(a: AgentProfile): Promise<AgentProfile>;
  deleteAgent(id: string): Promise<void>;
  /** What the bandit router learned about the candidate profiles of an agent. */
  agentRouting(id: string): Promise<RoutingStats>;
  /** Forgets it. */
  resetAgentRouting(id: string): Promise<void>;
  remoteAgents(): Promise<RemoteAgent[]>;
  /** A token equal to `SECRET_MASK` keeps the stored one. */
  saveRemoteAgent(r: RemoteAgent): Promise<RemoteAgent>;
  /** Refused (409) while a team uses it. */
  deleteRemoteAgent(id: string): Promise<void>;
  teams(): Promise<TeamDef[]>;
  saveTeam(t: TeamDef): Promise<TeamDef>;
  /** A team can always be deleted; the sessions that use it can no longer continue. */
  deleteTeam(id: string): Promise<void>;

  sessions(query?: SessionsQuery): Promise<Session[]>;
  searchSessions(query: SessionSearchQuery, options?: { signal?: AbortSignal }): Promise<SessionSearchHit[]>;
  getSession(id: string): Promise<Session>;
  createSession(input: {
    agent_id: string;
    title?: string;
    isolation?: "none" | "worktree";
    temporary?: boolean;
  }): Promise<Session>;
  /** Promotes an in-memory temporary session into persistent SQLite history. */
  saveSession(id: string): Promise<Session>;
  renameSession(id: string, title: string): Promise<Session>;
  /** Switches the model of a conversation (a profile id); `null` goes back to the agent's own profile. */
  setSessionProfile(id: string, profile: string | null): Promise<Session>;
  /** Overrides the approval mode of a conversation; `null` goes back to the agent's own mode. */
  setSessionMode(id: string, mode: PolicyMode | null): Promise<Session>;
  /** Sets or clears the hybrid routing override; `null` inherits the effective mode. A chat can only tighten it. */
  setSessionRoutingMode(id: string, mode: RoutingMode | null): Promise<Session>;
  patchSession(id: string, patch: SessionPatchInput): Promise<Session>;
  branchSession(id: string, input?: BranchSessionInput): Promise<Session>;
  deleteSession(id: string): Promise<void>;
  /** Exports one session as portable JSON, Markdown, or plain text. */
  exportSession(id: string, format: ChatExportFormat): Promise<ChatExportFile>;
  /** Exports all user sessions as one portable JSON file (optionally including archived chats). */
  exportAllSessions(opts?: { include_archived?: boolean }): Promise<ChatExportFile>;
  /** Imports chats from portable workspace JSON, Open WebUI JSON, or ChatGPT JSON. */
  importSessions(req: ChatImportRequest): Promise<ChatImportReport>;
  worktreeStatus(sessionId: string): Promise<WorktreeStatus>;
  worktreeApply(sessionId: string): Promise<WorktreeStatus>;
  worktreeDiscard(sessionId: string): Promise<void>;
  /** Checkpoints of the runs of a session, newest first (only runs that saved or created files). */
  sessionCheckpoints(sessionId: string): Promise<CheckpointInfo[]>;
  /** Restores the originals saved by a run and deletes the files it created. */
  rewindRun(runId: string): Promise<RewindResult>;
  messages(sessionId: string): Promise<ChatMessage[]>;
  /** Edits a persisted user message in place, snapshots the replaced tail, truncates later rows, and starts a new run. */
  editMessage(
    sessionId: string,
    messageId: string,
    content: string,
    thinking?: ThinkingMode,
    webSearch?: WebSearchMode,
    knowledgeCollections?: string[],
  ): Promise<{ run_id: string }>;
  /** Snapshots the target assistant turn, truncates from that turn onward, and re-runs the preceding user prompt. */
  regenerateMessage(
    sessionId: string,
    messageId: string,
    thinking?: ThinkingMode,
    webSearch?: WebSearchMode,
    knowledgeCollections?: string[],
  ): Promise<{ run_id: string }>;
  /** Clears trailing run errors and incomplete output and restarts the last user prompt in place. */
  retryRun(
    sessionId: string,
    thinking?: ThinkingMode,
    webSearch?: WebSearchMode,
    knowledgeCollections?: string[],
  ): Promise<{ run_id: string }>;
  /** Saved and active versions for the turn containing `messageId`. */
  messageVersions(sessionId: string, messageId: string): Promise<TurnVersionsResponse>;
  /** Batch map of message ID -> version info for turns in `sessionId` that have more than one version. */
  sessionVersions(sessionId: string): Promise<Record<string, TurnVersionsResponse>>;
  /** Restores a previously saved turn version snapshot in place. */
  activateMessageVersion(sessionId: string, messageId: string, versionId: string): Promise<TurnVersionsResponse>;
  /** The ratings of a session (thumbs up/down on assistant messages). */
  sessionFeedback(sessionId: string): Promise<Feedback[]>;
  /** Rates an assistant message; rating again replaces the previous rating (and its note). */
  setFeedback(sessionId: string, messageId: string, rating: 1 | -1, note?: string): Promise<Feedback>;
  deleteFeedback(sessionId: string, messageId: string): Promise<void>;
  /** The lessons the agents proposed, most recent first. */
  lessons(status?: LessonStatus): Promise<Lesson[]>;
  /** Approving writes the lesson (AGENTS.md or a new skill); title and content can be changed first. */
  approveLesson(id: string, edit?: { title?: string; content?: string }): Promise<Lesson>;
  rejectLesson(id: string): Promise<Lesson>;
  /** Asks the agent for a lesson on this conversation now (the answer waits for the model). */
  reflectSession(sessionId: string): Promise<Lesson>;
  /** What the assistant remembers: pinned first, then the most recently changed (a search `q` ranks by relevance). */
  memories(query?: MemoryQuery): Promise<Memory[]>;
  createMemory(body: MemoryCreate): Promise<Memory>;
  updateMemory(id: string, patch: MemoryPatch): Promise<Memory>;
  /** Soft delete: `restoreMemory` brings it back. */
  forgetMemory(id: string): Promise<Memory>;
  restoreMemory(id: string): Promise<Memory>;
  /** Confirms what the assistant proposed. */
  approveMemory(id: string): Promise<Memory>;
  /** Discards a proposal for good. */
  rejectMemory(id: string): Promise<Memory>;
  /** Deletes for good. */
  deleteMemory(id: string): Promise<void>;
  /** Deletes every memory for good; returns how many. */
  deleteAllMemories(): Promise<{ deleted: number }>;
  // ---- documents (local knowledge base)
  kbCollections(): Promise<KbCollection[]>;
  createKbCollection(body: KbCollectionCreate): Promise<KbCollection>;
  updateKbCollection(id: string, patch: KbCollectionPatch): Promise<KbCollection>;
  /** Deletes the collection with its documents and passages. */
  deleteKbCollection(id: string): Promise<void>;
  kbDocuments(collectionId: string): Promise<KbDocument[]>;
  /** Sends files (up to 8, 25 MB in all, per call); the work goes on in the background: see `kbStatus`. */
  addKbFiles(collectionId: string, files: AttachmentUpload[]): Promise<KbAddResult>;
  /** A file or folder on this computer (only from this device); the work goes on in the background. */
  addKbPath(collectionId: string, path: string): Promise<KbAddResult>;
  /** Persisted local folders linked to a collection (read-only on remote paired devices). */
  kbWatchedFolders(collectionId: string): Promise<KbWatchedFolder[]>;
  /** Links a local folder to a collection and starts its initial incremental sync (local host only). */
  addKbWatchedFolder(collectionId: string, body: KbWatchedFolderCreate): Promise<KbWatchedFolderAddResult>;
  /** Updates auto-sync toggle or cadence for a watched folder (local host only). */
  updateKbWatchedFolder(id: string, patch: KbWatchedFolderPatch): Promise<KbWatchedFolder>;
  /** Unlinks a watched folder without deleting files on disk (local host only). */
  deleteKbWatchedFolder(id: string): Promise<void>;
  /** Triggers an immediate incremental sync for a watched folder (local host only). */
  syncKbWatchedFolder(id: string): Promise<KbAddResult>;
  /** Public web page URLs (up to 8 per call) fetched by the backend engine; the work goes on in the background. */
  addKbUrls(collectionId: string, urls: string[]): Promise<KbAddResult>;
  /** Fetches a single public web page through the backend anti-SSRF fetcher for inline chat attachment. */
  fetchKbUrl(url: string): Promise<KbFetchUrlResult>;
  /** Reads the files again and computes the vectors again. */
  reindexKbCollection(collectionId: string, body?: KbReindexBody): Promise<KbAddResult>;
  deleteKbDocument(id: string): Promise<void>;
  kbSearch(body: KbSearchBody): Promise<KbSearchResult>;
  /** The embedding model in use (absent: keywords only) and the indexing jobs. */
  kbStatus(): Promise<KbStatus>;
  cancelKbJob(jobId: string): Promise<void>;
  /** What the proactive assistant noticed, newest first (`status`/`kind` narrow it). */
  /** Channels to talk to the assistant from outside (Telegram, Slack, email). Secrets come back masked. */
  channels(): Promise<ChannelInfo[]>;
  createChannel(body: ChannelCreate): Promise<ChannelInfo>;
  updateChannel(id: string, patch: ChannelPatch): Promise<ChannelInfo>;
  deleteChannel(id: string): Promise<void>;
  testChannel(id: string): Promise<ChannelTestResult>;
  /** A one-time code (valid ten minutes) to send to the Telegram bot. */
  pairChannel(id: string): Promise<ChannelPairing>;
  channelStatus(id: string): Promise<ChannelStatus>;
  /** IMAP accounts of the mail connector (read-only). */
  /** Shared contexts: the owner links accounts of several channels into one conversation. */
  contexts(): Promise<ContextInfo[]>;
  createContext(body: ContextCreate): Promise<ContextInfo>;
  updateContext(id: string, patch: ContextPatch): Promise<ContextInfo>;
  deleteContext(id: string): Promise<void>;
  /** Email drafts waiting for the owner. Sending needs the hash of the content they saw; a stale hash is a 409. */
  emailDrafts(status?: DraftStatus): Promise<EmailDraft[]>;
  createEmailDraft(body: EmailDraftCreate): Promise<EmailDraft>;
  updateEmailDraft(id: string, patch: EmailDraftPatch): Promise<EmailDraft>;
  deleteEmailDraft(id: string): Promise<void>;
  sendEmailDraft(id: string, body: EmailDraftSend): Promise<EmailDraft>;
  rejectEmailDraft(id: string, reason?: string): Promise<EmailDraft>;
  cancelEmailDraft(id: string): Promise<EmailDraft>;
  mailAccounts(): Promise<MailAccount[]>;
  setMailAccounts(accounts: MailAccount[]): Promise<MailAccount[]>;
  testMailAccount(account: MailAccount): Promise<MailAccountTest>;
  proposals(query?: ProposalQuery): Promise<Proposal[]>;
  /** Approving starts a normal run in a new session; `instruction` replaces the proposed one. */
  approveProposal(id: string, instruction?: string): Promise<Proposal>;
  dismissProposal(id: string): Promise<Proposal>;
  proactiveStatus(): Promise<ProactiveStatus>;
  /** Wakes the assistant once, now (the same gates apply: off, quiet hours, budget). */
  proactiveTick(): Promise<TickResult>;
  /** The same check under a hard time budget, as the phone's operating system wakes it (POST /api/proactive/background-tick). */
  proactiveBackgroundTick(req?: BackgroundRequest): Promise<BackgroundSummary>;
  /** Background tasks: what the assistant does while the person is elsewhere, newest first (`status` narrows it). */
  tasks(query?: TaskQuery): Promise<BackgroundTask[]>;
  /** Starts a task by hand (approving a proposal starts one too). */
  createTask(body: TaskCreate): Promise<BackgroundTask>;
  task(id: string): Promise<BackgroundTask>;
  /** Stops between two steps: a task at work answers `stopping: true` and pauses when the step ends; one waiting for a confirmation pauses at once. */
  pauseTask(id: string): Promise<BackgroundTask>;
  /** 409 with a sentence when a rule prevents it (quiet hours, battery, the day's time, the task's budget): `force` / `extend` go past it. */
  resumeTask(id: string, body?: TaskResume): Promise<BackgroundTask>;
  /** Says something to a task: it reads it at its next step (up to `MAX_TASK_INSTRUCTION_CHARS`). */
  sendTaskInstruction(id: string, text: string, source?: "user" | "voice"): Promise<BackgroundTask>;
  cancelTask(id: string): Promise<BackgroundTask>;
  /**
   * The phone's side of the background checks (only the Tauri shell on iOS/Android, and the demo): what the system
   * allows, asking for the notification permission, scheduling the checks from the settings, and «Controlla adesso»
   * as a job that also finishes when the app is left.
   */
  backgroundStatus?(): Promise<BackgroundStatus>;
  backgroundRequestNotifications?(): Promise<BackgroundStatus>;
  backgroundConfigure?(): Promise<BackgroundStatus>;
  backgroundCheckNow?(): Promise<BackgroundStatus>;
  /** `kind: "a2ui.action"` when an A2UI surface reports a user action. */
  /** `thinking` is the reasoning of this run only: it wins over the profile's. */
  /** `attachments`: files sent with the message (the text may be empty when there are some). */
  /** `knowledgeCollections`: Knowledge Base collection IDs selected for this turn only. */
  /** `webSearch` overrides web search for this run (`auto` | `on` | `off`). */
  startRun(
    sessionId: string,
    input: string,
    kind?: "a2ui.action",
    thinking?: ThinkingMode,
    attachments?: AttachmentUpload[],
    knowledgeCollections?: string[],
    webSearch?: WebSearchMode,
    overrides?: RunOverrides,
  ): Promise<{ run_id: string }>;
  /** Persisted compare turns for a session (oldest first). */
  sessionCompares(sessionId: string): Promise<CompareGroup[]>;
  /** Starts a multi-model compare turn for 2 or 3 ordered inference profiles. */
  startCompare(
    sessionId: string,
    input: string,
    profileIds: string[],
    thinking?: ThinkingMode,
    attachments?: AttachmentUpload[],
    knowledgeCollections?: string[],
    webSearch?: WebSearchMode,
  ): Promise<CompareGroup>;
  /** Promotes one compare candidate into linear chat history and archives unselected siblings into turn versions. */
  selectCompareCandidate(sessionId: string, groupId: string, candidateId: string): Promise<CompareResolveResponse>;
  /** Synthesizes one combined assistant reply from completed compare siblings using the active profile. */
  mergeCompareResponses(sessionId: string, groupId: string): Promise<CompareResolveResponse>;
  /** An attachment of a stored message (thumbnails, downloads). 404 when it is gone. */
  getAttachment(sessionId: string, attachmentId: string): Promise<AttachmentData>;
  cancelRun(runId: string): Promise<void>;
  subscribeRun(runId: string, onEvent: (e: AgEvent) => void, callbacks?: RunSubscriptionCallbacks): () => void;
  /**
   * Subscribes to workspace-level topic invalidation events (`GET /api/events` over SSE or
   * `aiw://workspace-event` in Tauri). `onStatus` reports whether the push channel is currently connected.
   */
  subscribeWorkspaceEvents?(
    onEvent: (event: WorkspaceEvent) => void,
    onStatus?: (connected: boolean) => void,
  ): () => void;

  /** Snapshot of the in-memory `/v1/*` gateway request ring buffer (`GET /api/gateway/logs`). */
  gatewayLogs(): Promise<GatewayLogSnapshot>;
  /** Clears the in-memory `/v1/*` gateway request ring buffer (`DELETE /api/gateway/logs`). */
  clearGatewayLogs(): Promise<{ cleared: number }>;
  /** Enables or disables in-memory request/response body capture for the active session (`PUT /api/gateway/logs/capture`). */
  setGatewayLogCapture(enabled: boolean): Promise<{ capture_payloads: boolean }>;
  /**
   * Live SSE stream of `/v1/*` gateway request entries (`GET /api/gateway/logs/stream`).
   * `onLagged`: the server skipped entries for this reader, take the snapshot again.
   */
  subscribeGatewayLogs?(
    onEntry: (entry: GatewayLogEntry) => void,
    onStatus?: (connected: boolean) => void,
    onLagged?: () => void,
  ): () => void;
  activeRun(sessionId: string): Promise<string | null>;
  /** Lists queued follow-up messages for a session in FIFO order. */
  sessionQueue?(sessionId: string): Promise<QueuedMessage[]>;
  /** Appends a follow-up message to the session queue. */
  enqueueMessage?(sessionId: string, body: EnqueueMessageBody): Promise<QueuedMessage>;
  /** Updates an existing queued message. */
  updateQueuedMessage?(sessionId: string, itemId: string, body: UpdateQueuedMessageBody): Promise<QueuedMessage>;
  /** Removes a queued message without disturbing any active run. */
  deleteQueuedMessage?(sessionId: string, itemId: string): Promise<void>;
  /** Cancels any active run on the session and starts the selected queued message immediately. */
  sendQueuedMessageNow?(sessionId: string, itemId: string): Promise<{ run_id: string }>;
  /** The screenshots tools took in a session's runs (oldest first), to show them again after a reload. 404 when the session is gone. */
  sessionImages(sessionId: string): Promise<SessionImage[]>;
  /** The events of a run so far (a sub-agent's run included), in order: the trace of a card. */
  runEvents(runId: string): Promise<AgEvent[]>;
  approvals(): Promise<ApprovalRequest[]>;
  respondApproval(id: string, decision: "allow" | "deny", remember?: boolean): Promise<void>;
  /** Questions of the agent waiting for the person (GET /api/questions). */
  questions(): Promise<Question[]>;
  /** Answers a question, or declines it («Non ora»). 400: the answer does not fit (the question stays open); 404: already closed. */
  answerQuestion(id: string, reply: QuestionReply): Promise<void>;
  /** Requests for a secret waiting for the person (GET /api/secret-requests): never with a value. */
  secretRequests(): Promise<SecretRequest[]>;
  /**
   * Provides the secret asked for, or declines. The value goes in this call and is kept nowhere (not in a cache, not in
   * the stored conversation). 400/401: the destination refused it (the request stays open); 403: this device may not
   * provide secrets; 404: already closed.
   */
  answerSecretRequest(id: string, reply: SecretReply): Promise<{ stored?: boolean }>;

  /**
   * The live view of the controlled browser and the human takeover (owner only: a `device` token gets 403, an older backend 404).
   * Nothing of what goes through these calls is kept: the frames, the keys and the text are the caller's to forget.
   */
  browserState(): Promise<BrowserState>;
  /** One frame of the page. 409: a window of the site waits for an answer (keep the last frame). */
  browserFrame(): Promise<BrowserFrame>;
  /** `pause`, `resume` (from a pause), `take` (the person drives), `give_back` (also ends the agent's request for a handover). */
  browserControl(action: BrowserControlAction): Promise<BrowserState>;
  /** A click, a scroll, a key or some text of the person in the page; 409 (with the reason in Italian) unless they drive and the agent is idle. */
  browserInput(input: BrowserInput): Promise<void>;
  /** The person answers a window of the site (only while they drive). */
  browserDialog(reply: BrowserDialogReply): Promise<void>;
  /** A paired phone asks to look at the browser, and follows its request (`device` token; the computer has to say yes). */
  browserViewRequest(): Promise<BrowserViewStatus>;
  browserViewStatus(): Promise<BrowserViewStatus>;
  /** One frame for a phone that has the computer's yes (403 without it). Read-only: nothing else of the browser opens. */
  browserViewFrame(): Promise<BrowserFrame>;
  /** On the computer (owner only): the requests waiting for a yes, the answer to one, and «Basta» for all. */
  browserViewRequests(): Promise<BrowserViewRequests>;
  browserViewDecide(id: string, approve: boolean): Promise<void>;
  browserViewRevoke(): Promise<void>;

  workflows(): Promise<WorkflowDef[]>;
  saveWorkflow(w: WorkflowDef): Promise<WorkflowDef>;
  deleteWorkflow(id: string): Promise<void>;
  runWorkflow(
    id: string,
    inputs?: Record<string, unknown>,
    opts?: { confirm_kill_switch?: boolean },
  ): Promise<WorkflowRun>;
  workflowRuns(): Promise<WorkflowRun[]>;
  resumeWorkflowRun(id: string, opts?: { force?: boolean }): Promise<WorkflowRun>;
  cancelWorkflowRun(id: string): Promise<WorkflowRun>;

  evalSuites(): Promise<EvalSuite[]>;
  /** The server checks the suite (tasks, graders, agents and profiles named) and refuses it with the reason. */
  saveEvalSuite(s: EvalSuite): Promise<EvalSuite>;
  deleteEvalSuite(id: string): Promise<void>;
  /** Starts a run in the background: the report comes back as `running` and is polled with `evalReport`. */
  startEval(suiteId: string, req?: EvalRunRequest): Promise<EvalReport>;
  evalReports(): Promise<EvalReport[]>;
  evalReport(id: string): Promise<EvalReport>;
  compareEvalReports(a: string, b: string): Promise<EvalComparison>;
  /** Tries variants of the agent's prompt on the suite in the background: the record comes back as `running` and is polled with `promptOptimization`. Nothing is applied. */
  startPromptOptimization(suiteId: string, req: OptimizeRequest): Promise<PromptOptimization>;
  promptOptimizations(): Promise<PromptOptimization[]>;
  promptOptimization(id: string): Promise<PromptOptimization>;
  /** Saves the prompt of a variant (index in `variants`) as the agent's system prompt. */
  applyPromptOptimization(id: string, variant: number): Promise<PromptOptimization>;

  /** Device, trainers and what can be trained here. */
  trainDoctor(): Promise<TrainDoctor>;
  installTrainer(id: string): Promise<InstallJob>;
  trainerInstall(id: string): Promise<InstallJob | null>;
  datasets(): Promise<DatasetInfo[]>;
  /** The server refuses with the reason when there are too few examples. */
  buildDataset(spec: DatasetSpec): Promise<DatasetInfo>;
  importSftDataset(name: string, jsonl: string): Promise<DatasetInfo>;
  deleteDataset(id: string): Promise<void>;
  trainJobs(): Promise<TrainJob[]>;
  /** Starts a fine-tuning in the background: the job comes back `queued` and is polled with `trainJobs`. */
  startTrainJob(req: TrainJobRequest): Promise<TrainJob>;
  cancelTrainJob(id: string): Promise<TrainJob>;
  /** The last `lines` lines of the log. */
  trainJobLog(id: string, lines?: number): Promise<string[]>;
  adapters(): Promise<AdapterInfo[]>;
  deleteAdapter(id: string): Promise<void>;

  tools(): Promise<ToolInfo[]>;
  setToolEnabled(name: string, enabled: boolean): Promise<void>;
  mcpServers(): Promise<McpServer[]>;
  saveMcpServer(s: Partial<McpServer> & { name: string; transport: "stdio" | "http" }): Promise<McpServer>;
  removeMcpServer(id: string): Promise<void>;
  /** «Riconnetti»: a new attempt now, with the backoff starting over. */
  reconnectMcpServer(id: string): Promise<McpServer>;
  /** «Accedi»: the page of the authorization server, to open in the system browser. */
  /** Confirms the command of a stdio server (`hash` is the `approval_hash` the person saw). */
  approveMcpServer(id: string, hash: string): Promise<McpServer>;
  mcpOAuthStart(id: string): Promise<{ authorization_url: string }>;
  mcpOAuthSignout(id: string): Promise<void>;
  /** The prompts of the connected servers. */
  mcpPrompts(): Promise<McpPromptInfo[]>;
  mcpPromptGet(serverId: string, name: string, args: Record<string, string>): Promise<McpPromptResult>;
  /** Personal saved prompts persisted in SQLite. */
  prompts(): Promise<SavedPrompt[]>;
  createPrompt(input: SavedPromptCreate): Promise<SavedPrompt>;
  updatePrompt(id: string, patch: SavedPromptPatch): Promise<SavedPrompt>;
  deletePrompt(id: string): Promise<void>;
  /** Questions of MCP servers waiting for the person. */
  mcpElicitations(): Promise<McpElicitation[]>;
  respondMcpElicitation(id: string, answer: McpElicitationAnswer): Promise<void>;

  policy(): Promise<{ rules: PolicyRule[] }>;
  setPolicy(rules: PolicyRule[]): Promise<{ rules: PolicyRule[] }>;
  /** How a shell command line is split into simple commands, the way the backend's policy reads it. */
  analyzeCommand(command: string): Promise<CommandAnalysis>;
  hooks(): Promise<{ hooks: HookConfig[] }>;
  setHooks(hooks: HookConfig[]): Promise<{ hooks: HookConfig[] }>;

  mesh(): Promise<MeshState>;
  /** `fingerprint`: SHA-256 of the other device's certificate, required for an https:// address. */
  pairPeer(address: string, code: string, fingerprint?: string): Promise<PeerDevice>;
  removePeer(id: string): Promise<void>;
  /** Link that pairs a phone in one step (its camera opens the web UI) and its QR as SVG. */
  pairingQr(): Promise<{ url: string; svg: string }>;
  /** Access tokens (owner only on the server). */
  apiTokens(): Promise<ApiTokenInfo[]>;
  createApiToken(req: ApiTokenCreate): Promise<ApiTokenCreated>;
  revokeApiToken(id: string): Promise<void>;
  rotateApiToken(id: string): Promise<ApiTokenCreated>;
  tlsStatus(): Promise<TlsStatus>;
  /** Whether the secrets are encrypted on disk, with counts (full access only). */
  secretsAtRest(): Promise<SecretsAtRest>;
  /** The authority certificate (self-signed TLS), to install in a browser on another device. */
  tlsCa(): Promise<{ pem: string }>;

  /** Voice mode: the speech-to-text backend that would be used, and the voice settings. */
  voice(): Promise<VoiceStatus>;
  /** Speech to text of a 16 kHz mono WAV recorded by the app; `language` overrides the setting. */
  transcribe(wav: Blob, language?: string): Promise<Transcript>;
  /** Text to speech with the neural engine (rejects with 422 when the system voices are the ones to use). */
  speak(req: SpeakRequest, signal?: AbortSignal): Promise<Speech>;

  harnesses(): Promise<HarnessSummary[]>;
  importHarness(agentId: string): Promise<HarnessSummary>;
  harnessVersion(id: string, version: number): Promise<HarnessVersionFiles>;
  saveHarnessVersion(
    id: string,
    files: Record<string, string>,
    origin: HarnessOrigin,
    parent?: HarnessRefInfo,
  ): Promise<{ version: number }>;
  activateHarness(id: string, version: number, expectedActive: number | null): Promise<HarnessSummary>;
  agentHarness(agentId: string): Promise<AgentHarnessBinding>;

  config(): Promise<ConfigView>;
  setConfig(layer: "global" | "device" | "workspace", key: string, value: unknown): Promise<ConfigView>;
  audit(): Promise<AuditEntry[]>;
}

declare const __AIW_FORCE_MOCK__: boolean;

export interface BootTransport {
  api: Transport;
  initialSystem?: SystemInfo;
  initialConfig?: ConfigView;
}

/**
 * Picks the carrier for the current environment and, in HTTP mode, preserves the initial
 * `/api/system` and `/api/config` payloads fetched in parallel during boot so the app can
 * seed TanStack Query before mounting.
 */
export async function createBootTransport(): Promise<BootTransport> {
  const params = new URLSearchParams(location.search);
  if (
    (typeof __AIW_FORCE_MOCK__ !== "undefined" && __AIW_FORCE_MOCK__) ||
    (import.meta.env.DEV && params.get("demo") === "1")
  ) {
    const { MockTransport } = await import("./mock");
    const { applyMockScenario, applyMockUiMode, isMockScenario, transportForScenario } = await import(
      "./mock/scenario"
    );
    // `?scenario=first-run`: a demo that starts empty (used by the end-to-end tests).
    const scenario = params.get("scenario");
    const named = isMockScenario(scenario) ? scenario : null;
    if (named) applyMockScenario(named);
    // `?ui=developer`: the demo starts in Developer mode (every section); the default is the simple interface.
    const ui = params.get("ui");
    if (isUiMode(ui)) applyMockUiMode(ui);
    const demo = new MockTransport();
    // `?scope=device`: the demo as a paired device, which may not provide secrets (the end-to-end tests of the card that says so).
    if (params.get("scope") === "device") demo.secretScope = "device";
    // `?scenario=offline` and `?scenario=unpaired` change how the connection answers, not the data.
    return { api: transportForScenario(demo, named) };
  }
  if ((window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__) {
    const { TauriTransport } = await import("./tauri");
    return { api: new TauriTransport() };
  }
  // The API token may arrive in the URL (…/?token=…): keep it in storage and drop it from the
  // address bar so it does not end up in the history, in screenshots or in shared links.
  const server = params.get("server") ?? "";
  const origin = serverOrigin(server, location.href);
  const urlToken = params.get("token");
  if (urlToken) {
    storeToken(safeStorage(), origin, urlToken);
    params.delete("token");
  }
  // A stored token only goes back to the origin that issued it (never to a `?server=` elsewhere).
  const http = new HttpTransport(server, urlToken ?? storedToken(safeStorage(), origin, location.origin), origin);
  // Opened from the pairing QR (…/?pair=123456): pair at once, then drop the code from the URL.
  const pairCode = params.get("pair");
  if (pairCode && /^\d{6}$/.test(pairCode)) {
    try {
      await http.pair(pairCode);
    } catch {
      /* expired code: the pairing screen asks for a new one */
    }
    params.delete("pair");
  }
  if (urlToken || pairCode) {
    const q = params.toString();
    history.replaceState(null, "", `${location.pathname}${q ? `?${q}` : ""}${location.hash}`);
  }
  // Start `/api/config` in parallel with `/api/system`, discarding config failures so `http.system()`
  // remains the sole authority for 401 pairing, dev fallback, and production BootError.
  const configPromise = http.config().catch(() => undefined);
  try {
    const initialSystem = await http.system();
    const initialConfig = await configPromise;
    return { api: http, initialSystem, initialConfig };
  } catch (e) {
    // 401 = we are on another device of the LAN: the app shows the pairing screen.
    if ((e as { status?: number }).status === 401) return { api: http };
    // No backend reachable: in development fall back to the demo so the UI is still explorable;
    // in production rethrow so BootError shows the error with a retry button.
    if (import.meta.env.DEV) {
      const { MockTransport } = await import("./mock");
      return { api: new MockTransport(() => t("shell.backend_unreachable_demo")) };
    }
    throw e;
  }
}

/** Picks the carrier for the current environment. */
export async function createTransport(): Promise<Transport> {
  return (await createBootTransport()).api;
}
