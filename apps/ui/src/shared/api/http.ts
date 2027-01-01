import { getLocale, t } from "../i18n";
import { type ErrorParams, parseApiErrorBody } from "./errors";
import { safeStorage, serverOrigin, storeToken } from "./tokens";
import type { RunSubscriptionCallbacks, Transport, TransportCapabilities } from "./transport";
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

export const RUN_STREAM_MAX_RETRIES = 5;
export const RUN_STREAM_MAX_EMPTY_CLOSES = 3;
export const RUN_STREAM_STABILITY_MS = 3_000;

export class ApiError extends Error {
  constructor(
    public status: number,
    message: string,
    public code?: string,
    public params?: ErrorParams,
  ) {
    super(message);
  }
}

export const DEFAULT_TIMEOUT_MS = 30_000;
export const LONG_TIMEOUT_MS = 60_000;
/** A request that lasts as long as a model's answer and may also wait for the user to approve a remote model. */
export const MODEL_TIMEOUT_MS = 30 * 60_000;

export class RequestTimeoutError extends Error {
  constructor(message = t("common.error_timeout")) {
    super(message);
    this.name = "TimeoutError";
  }
}

export interface RequestOptions {
  timeoutMs?: number;
  signal?: AbortSignal;
}

async function fetchTextWithTimeout(
  url: string,
  init: RequestInit,
  timeoutMs: number,
  externalSignal?: AbortSignal,
): Promise<{ res: Response; text: string }> {
  const controller = new AbortController();
  let timedOut = false;
  const onExternalAbort = () => controller.abort(externalSignal?.reason);
  if (externalSignal) {
    if (externalSignal.aborted) {
      controller.abort(externalSignal.reason);
    } else {
      externalSignal.addEventListener("abort", onExternalAbort, { once: true });
    }
  }
  const timer = setTimeout(() => {
    timedOut = true;
    controller.abort(new RequestTimeoutError());
  }, timeoutMs);
  try {
    const res = await fetch(url, { ...init, signal: controller.signal });
    const text = await res.text();
    return { res, text };
  } catch (err) {
    if (timedOut) throw new RequestTimeoutError();
    throw err;
  } finally {
    clearTimeout(timer);
    externalSignal?.removeEventListener("abort", onExternalAbort);
  }
}

function parseApiError(status: number, text: string, statusText: string): ApiError {
  try {
    const { message, code, params } = parseApiErrorBody(JSON.parse(text), text);
    return new ApiError(status, message || statusText, code, params);
  } catch {
    /* plain text error */
    return new ApiError(status, text || statusText);
  }
}

const enc = encodeURIComponent;

/** Builds `?a=1&b=2`, skipping undefined and empty values. */
export function queryString(params: Record<string, string | number | undefined | null>): string {
  const q = new URLSearchParams();
  for (const [k, v] of Object.entries(params)) {
    if (v !== undefined && v !== null && v !== "") q.set(k, String(v));
  }
  const s = q.toString();
  return s ? `?${s}` : "";
}

/** Body of POST /api/models/pull for the string form (id of a curated catalog entry). */
export function pullBody(req: string | PullRequest): PullRequest {
  return typeof req === "string" ? { id: req } : req;
}

/** Body of PUT /api/models/providers/{id}/auth: an absent field is left unchanged, `token: null` removes the token. */
export function authBody(
  token: string | null | undefined,
  endpoint?: string,
): { token?: string | null; endpoint?: string } {
  const body: { token?: string | null; endpoint?: string } = {};
  if (token !== undefined) body.token = token;
  if (endpoint !== undefined) body.endpoint = endpoint;
  return body;
}

/** REST + SSE carrier for `aiw serve` (same routes the Tauri shell dispatches in-process). */
/** Who this browser says it is when it pairs: a stable id (kept in storage) and a readable name, so the host lists and can revoke it. */
export function browserIdentity(): { device_id?: string; name: string } {
  const ua = typeof navigator !== "undefined" ? navigator.userAgent : "";
  const os = /iPhone|iPad/.test(ua)
    ? "iPhone/iPad"
    : /Android/.test(ua)
      ? "Android"
      : /Mac/.test(ua)
        ? "Mac"
        : /Windows/.test(ua)
          ? "Windows"
          : /Linux/.test(ua)
            ? "Linux"
            : "Dispositivo";
  const browser = /Firefox/.test(ua)
    ? "Firefox"
    : /Edg/.test(ua)
      ? "Edge"
      : /Chrome/.test(ua)
        ? "Chrome"
        : /Safari/.test(ua)
          ? "Safari"
          : "browser";
  const name = `${os} · ${browser}`;
  const storage = safeStorage();
  try {
    let id = storage?.getItem("aiw.deviceId") ?? "";
    if (!id) {
      id = `web-${crypto.randomUUID().slice(0, 12)}`;
      storage?.setItem("aiw.deviceId", id);
    }
    return { device_id: id, name };
  } catch {
    return { name };
  }
}

export class HttpTransport implements Transport {
  readonly kind: "http" | "tauri" = "http";
  readonly capabilities: TransportCapabilities = { demo: false, native: false, pairing: true };

  /** `origin` = origin of `base`, used to store the token obtained by pairing for this server only. */
  constructor(
    protected base: string,
    protected token: string | null,
    protected origin: string | null = null,
  ) {}

  protected async req<T>(method: string, path: string, body?: unknown, opts?: RequestOptions): Promise<T> {
    const headers: Record<string, string> = { Accept: "application/json", "Accept-Language": getLocale() };
    if (body !== undefined) headers["Content-Type"] = "application/json";
    if (this.token) headers.Authorization = `Bearer ${this.token}`;
    const { res, text } = await fetchTextWithTimeout(
      `${this.base}/api${path}`,
      {
        method,
        headers,
        body: body === undefined ? undefined : JSON.stringify(body),
      },
      opts?.timeoutMs ?? DEFAULT_TIMEOUT_MS,
      opts?.signal,
    );
    if (!res.ok) throw parseApiError(res.status, text, res.statusText);
    return (text ? JSON.parse(text) : undefined) as T;
  }

  system = () => this.req<SystemInfo>("GET", "/system");
  telemetry = () => this.req<SystemTelemetry>("GET", "/system/telemetry");
  containers = () => this.req<ContainerStatus>("GET", "/containers");
  folders = () => this.req<FoldersInfo>("GET", "/folders");
  kill = () => this.req<KillResult>("POST", "/kill");

  runtimes = () => this.req<RuntimeInfo[]>("GET", "/runtimes");
  refreshRuntimes = () => this.req<RuntimeInfo[]>("POST", "/runtimes/refresh");
  runtimeAction = (id: string, action: "start" | "stop" | "refresh" | "unload", opts?: { model?: string }) =>
    this.req<RuntimeInfo>("POST", `/runtimes/${enc(id)}/${action}`, opts ?? {});
  updateRuntimeSettings = (id: string, settings: Record<string, unknown>) =>
    this.req<RuntimeInfo>("PUT", `/runtimes/${enc(id)}/settings`, settings);
  runtimeLogs = (id: string) => this.req<string[]>("GET", `/runtimes/${enc(id)}/logs`);
  runtimeInstallPlan = (id: string) => this.req<InstallPlan>("GET", `/runtimes/${enc(id)}/install-plan`);
  previewSystemModel = (id: string, prompt: string) => this.req<string>("POST", "/model-preview", { id, prompt });
  installRuntime = (id: string, start = false) =>
    this.req<InstallJob>("POST", `/runtimes/${enc(id)}/install${start ? "?start=true" : ""}`, {});
  runtimeInstall = (id: string) => this.req<InstallJob | null>("GET", `/runtimes/${enc(id)}/install`);

  updateStatus = () => this.req<UpdateStatus>("GET", "/update");
  checkUpdate = () => this.req<UpdateStatus>("POST", "/update/check", {});
  downloadUpdate = () => this.req<UpdateStatus>("POST", "/update/download", {});
  createBackup = (includeSecrets: boolean) =>
    this.req<BackupFile>("POST", "/backup", { include_secrets: includeSecrets }, { timeoutMs: LONG_TIMEOUT_MS });
  inspectBackup = (data: string) =>
    this.req<BackupInspect>("POST", "/backup/inspect", { data }, { timeoutMs: LONG_TIMEOUT_MS });
  diagnostics = () => this.req<Record<string, unknown>>("GET", "/diagnostics");
  installUpdate = () => this.req<UpdateStatus>("POST", "/update/install", {});

  models = () => this.req<LocalModel[]>("GET", "/models");
  catalog = () => this.req<CatalogModel[]>("GET", "/models/catalog");
  recommend = () => this.req<Recommendations>("GET", "/recommend");
  route = (model: string, context?: number, remote?: boolean) =>
    this.req<RouteDecision>(
      "GET",
      `/route?model=${enc(model)}${context ? `&context=${context}` : ""}${remote ? "&remote=true" : ""}`,
    );
  modelProviders = () => this.req<ModelProviderInfo[]>("GET", "/models/providers");
  setProviderAuth = (id: string, token: string | null | undefined, endpoint?: string) =>
    this.req<ModelProviderInfo>("PUT", `/models/providers/${enc(id)}/auth`, authBody(token, endpoint));
  searchModels = (p: ModelSearchParams) =>
    this.req<SearchPage>(
      "GET",
      `/models/search${queryString({ provider: p.provider, q: p.q, format: p.format, sort: p.sort, limit: p.limit, cursor: p.cursor })}`,
    );
  remoteModel = (provider: string, model: string, revision?: string) =>
    this.req<RemoteModelDetail>("GET", `/models/remote${queryString({ provider, model, revision })}`);
  pullModel = (req: string | PullRequest) =>
    this.req<DownloadProgress>("POST", "/models/pull", pullBody(req), { timeoutMs: LONG_TIMEOUT_MS });
  downloads = () => this.req<DownloadProgress[]>("GET", "/models/downloads");
  cancelDownload = (id: string) => this.req<DownloadProgress>("POST", `/models/downloads/${enc(id)}/cancel`);
  clearDownload = (id: string) => this.req<void>("DELETE", `/models/downloads/${enc(id)}`);
  deleteModel = (id: string) => this.req<void>("DELETE", `/models/${enc(id)}`);
  setModelLoadConfig = (id: string, config: ModelLoadConfig) =>
    this.req<ModelLoadConfig | null>("PUT", `/models/${enc(id)}/load-config`, config);
  deleteModelLoadConfig = (id: string) => this.req<void>("DELETE", `/models/${enc(id)}/load-config`);

  profiles = () => this.req<InferenceProfile[]>("GET", "/profiles");
  saveProfile = (p: InferenceProfile) => this.req<InferenceProfile>("PUT", `/profiles/${enc(p.id)}`, p);
  deleteProfile = (id: string) => this.req<void>("DELETE", `/profiles/${enc(id)}`);
  agents = () => this.req<AgentProfile[]>("GET", "/agents");
  saveAgent = (a: AgentProfile) => this.req<AgentProfile>("PUT", `/agents/${enc(a.id)}`, a);
  deleteAgent = (id: string) => this.req<void>("DELETE", `/agents/${enc(id)}`);
  agentRouting = (id: string) => this.req<RoutingStats>("GET", `/agents/${enc(id)}/routing`);
  resetAgentRouting = (id: string) => this.req<void>("DELETE", `/agents/${enc(id)}/routing`);
  remoteAgents = () => this.req<RemoteAgent[]>("GET", "/remote-agents");
  saveRemoteAgent = (r: RemoteAgent) => this.req<RemoteAgent>("PUT", `/remote-agents/${enc(r.id)}`, r);
  deleteRemoteAgent = (id: string) => this.req<void>("DELETE", `/remote-agents/${enc(id)}`);
  teams = () => this.req<TeamDef[]>("GET", "/teams");
  saveTeam = (t: TeamDef) => this.req<TeamDef>("PUT", `/teams/${enc(t.id)}`, t);
  deleteTeam = (id: string) => this.req<void>("DELETE", `/teams/${enc(id)}`);

  sessions = (query?: { q?: string; include_archived?: boolean }) =>
    this.req<Session[]>(
      "GET",
      `/sessions${queryString({ q: query?.q?.trim() || undefined, include_archived: query?.include_archived ? "true" : undefined })}`,
    );
  searchSessions = (query: SessionSearchQuery, options?: { signal?: AbortSignal }) =>
    this.req<SessionSearchHit[]>(
      "GET",
      `/sessions/search${queryString({
        q: query.q.trim() || undefined,
        limit: query.limit !== undefined ? String(query.limit) : undefined,
        include_archived: query.include_archived ? "true" : undefined,
      })}`,
      undefined,
      options,
    );
  getSession = (id: string) => this.req<Session>("GET", `/sessions/${enc(id)}`);
  createSession = (input: { agent_id: string; title?: string; isolation?: "none" | "worktree"; temporary?: boolean }) =>
    this.req<Session>("POST", "/sessions", input);
  saveSession = (id: string) => this.req<Session>("POST", `/sessions/${enc(id)}/save`);
  renameSession = (id: string, title: string) => this.req<Session>("PATCH", `/sessions/${enc(id)}`, { title });
  setSessionProfile = (id: string, profile: string | null) =>
    this.req<Session>("PATCH", `/sessions/${enc(id)}`, { profile: profile ?? "" });
  setSessionMode = (id: string, mode: PolicyMode | null) =>
    this.req<Session>("PATCH", `/sessions/${enc(id)}`, { mode: mode ?? "" });
  setSessionRoutingMode = (id: string, mode: RoutingMode | null) =>
    this.req<Session>("PATCH", `/sessions/${enc(id)}`, { routing_mode: mode ?? "" });
  patchSession = (id: string, patch: SessionPatchInput) =>
    this.req<Session>("PATCH", `/sessions/${enc(id)}`, {
      ...patch,
      ...(patch.profile !== undefined ? { profile: patch.profile ?? "" } : {}),
      ...(patch.mode !== undefined ? { mode: patch.mode ?? "" } : {}),
      ...(patch.routing_mode !== undefined ? { routing_mode: patch.routing_mode ?? "" } : {}),
      ...(patch.inference_overrides !== undefined ? { inference_overrides: patch.inference_overrides } : {}),
      ...(patch.system_prompt !== undefined ? { system_prompt: patch.system_prompt ?? "" } : {}),
      ...(patch.topic !== undefined ? { topic: patch.topic ?? "" } : {}),
    });
  branchSession = (id: string, input: BranchSessionInput = {}) =>
    this.req<Session>("POST", `/sessions/${enc(id)}/branch`, input);
  deleteSession = (id: string) => this.req<void>("DELETE", `/sessions/${enc(id)}`);
  exportSession = (id: string, format: ChatExportFormat) =>
    this.req<ChatExportFile>("GET", `/sessions/${enc(id)}/export${queryString({ format })}`);
  exportAllSessions = (opts?: { include_archived?: boolean }) =>
    this.req<ChatExportFile>(
      "GET",
      `/sessions/export${queryString({ include_archived: opts?.include_archived ? "true" : undefined })}`,
    );
  importSessions = (req: ChatImportRequest) => this.req<ChatImportReport>("POST", "/sessions/import", req);
  mesh = () => this.req<MeshState>("GET", "/mesh");
  pairPeer = (address: string, code: string, fingerprint?: string) =>
    this.req<PeerDevice>("POST", "/mesh/pair", { address, code, fingerprint });
  removePeer = (id: string) => this.req<void>("DELETE", `/mesh/peers/${enc(id)}`);
  pairingQr = () => this.req<{ url: string; svg: string }>("GET", "/pairing/qr");
  apiTokens = () => this.req<ApiTokenInfo[]>("GET", "/tokens");
  createApiToken = (r: ApiTokenCreate) => this.req<ApiTokenCreated>("POST", "/tokens", r);
  revokeApiToken = (id: string) => this.req<void>("DELETE", `/tokens/${enc(id)}`);
  rotateApiToken = (id: string) => this.req<ApiTokenCreated>("POST", `/tokens/${enc(id)}/rotate`, {});
  tlsStatus = () => this.req<TlsStatus>("GET", "/tls");
  secretsAtRest = () => this.req<SecretsAtRest>("GET", "/security/secrets");
  tlsCa = () => this.req<{ pem: string }>("GET", "/tls/ca");

  voice = () => this.req<VoiceStatus>("GET", "/voice");

  /** Raw audio body (no JSON/base64 overhead). The Tauri carrier overrides it. */
  async transcribe(wav: Blob, language?: string): Promise<Transcript> {
    const headers: Record<string, string> = {
      Accept: "application/json",
      "Accept-Language": getLocale(),
      "Content-Type": wav.type || "audio/wav",
    };
    if (this.token) headers.Authorization = `Bearer ${this.token}`;
    const { res, text } = await fetchTextWithTimeout(
      `${this.base}/api/voice/transcribe${queryString({ language: language !== "auto" ? language : undefined })}`,
      {
        method: "POST",
        headers,
        body: wav,
      },
      LONG_TIMEOUT_MS,
    );
    if (!res.ok) throw parseApiError(res.status, text, res.statusText);
    return JSON.parse(text) as Transcript;
  }

  /** JSON in, base64 WAV out: the same on the web and over the app's IPC bridge. */
  speak = (req: SpeakRequest, signal?: AbortSignal) => this.req<Speech>("POST", "/voice/speak", req, { signal });

  worktreeStatus = (sessionId: string) => this.req<WorktreeStatus>("GET", `/sessions/${enc(sessionId)}/worktree`);
  worktreeApply = (sessionId: string) => this.req<WorktreeStatus>("POST", `/sessions/${enc(sessionId)}/worktree/apply`);
  worktreeDiscard = (sessionId: string) => this.req<void>("DELETE", `/sessions/${enc(sessionId)}/worktree`);
  messages = (sessionId: string) => this.req<ChatMessage[]>("GET", `/sessions/${enc(sessionId)}/messages`);
  editMessage = (
    sessionId: string,
    messageId: string,
    content: string,
    thinking?: ThinkingMode,
    webSearch?: WebSearchMode,
    knowledgeCollections?: string[],
  ) =>
    this.req<{ run_id: string }>("POST", `/sessions/${enc(sessionId)}/messages/${enc(messageId)}/edit`, {
      content,
      ...(thinking ? { thinking } : {}),
      ...(webSearch ? { web_search: webSearch } : {}),
      ...(knowledgeCollections?.length ? { knowledge_collections: knowledgeCollections } : {}),
    });
  regenerateMessage = (
    sessionId: string,
    messageId: string,
    thinking?: ThinkingMode,
    webSearch?: WebSearchMode,
    knowledgeCollections?: string[],
  ) =>
    this.req<{ run_id: string }>("POST", `/sessions/${enc(sessionId)}/messages/${enc(messageId)}/regenerate`, {
      ...(thinking ? { thinking } : {}),
      ...(webSearch ? { web_search: webSearch } : {}),
      ...(knowledgeCollections?.length ? { knowledge_collections: knowledgeCollections } : {}),
    });
  retryRun = (sessionId: string, thinking?: ThinkingMode, webSearch?: WebSearchMode, knowledgeCollections?: string[]) =>
    this.req<{ run_id: string }>("POST", `/sessions/${enc(sessionId)}/runs/retry`, {
      ...(thinking ? { thinking } : {}),
      ...(webSearch ? { web_search: webSearch } : {}),
      ...(knowledgeCollections?.length ? { knowledge_collections: knowledgeCollections } : {}),
    });
  messageVersions = (sessionId: string, messageId: string) =>
    this.req<TurnVersionsResponse>("GET", `/sessions/${enc(sessionId)}/messages/${enc(messageId)}/versions`);
  sessionVersions = (sessionId: string) =>
    this.req<Record<string, TurnVersionsResponse>>("GET", `/sessions/${enc(sessionId)}/versions`);
  sessionCompares = (sessionId: string) => this.req<CompareGroup[]>("GET", `/sessions/${enc(sessionId)}/compare`);
  startCompare = (
    sessionId: string,
    input: string,
    profileIds: string[],
    thinking?: ThinkingMode,
    attachments?: AttachmentUpload[],
    knowledgeCollections?: string[],
    webSearch?: WebSearchMode,
  ) =>
    this.req<CompareGroup>("POST", `/sessions/${enc(sessionId)}/compare`, {
      input,
      profile_ids: profileIds,
      ...(thinking ? { thinking } : {}),
      ...(webSearch ? { web_search: webSearch } : {}),
      ...(attachments?.length ? { attachments } : {}),
      ...(knowledgeCollections?.length ? { knowledge_collections: knowledgeCollections } : {}),
    });
  selectCompareCandidate = (sessionId: string, groupId: string, candidateId: string) =>
    this.req<CompareResolveResponse>("POST", `/sessions/${enc(sessionId)}/compare/${enc(groupId)}/select`, {
      candidate_id: candidateId,
    });
  mergeCompareResponses = (sessionId: string, groupId: string) =>
    this.req<CompareResolveResponse>(
      "POST",
      `/sessions/${enc(sessionId)}/compare/${enc(groupId)}/merge`,
      {},
      {
        timeoutMs: MODEL_TIMEOUT_MS,
      },
    );
  activateMessageVersion = (sessionId: string, messageId: string, versionId: string) =>
    this.req<TurnVersionsResponse>(
      "POST",
      `/sessions/${enc(sessionId)}/messages/${enc(messageId)}/versions/${enc(versionId)}/activate`,
    );
  sessionFeedback = (sessionId: string) => this.req<Feedback[]>("GET", `/sessions/${enc(sessionId)}/feedback`);
  setFeedback = (sessionId: string, messageId: string, rating: 1 | -1, note?: string) =>
    this.req<Feedback>(
      "PUT",
      `/sessions/${enc(sessionId)}/messages/${enc(messageId)}/feedback`,
      note ? { rating, note } : { rating },
    );
  deleteFeedback = (sessionId: string, messageId: string) =>
    this.req<void>("DELETE", `/sessions/${enc(sessionId)}/messages/${enc(messageId)}/feedback`);
  startRun = (
    sessionId: string,
    input: string,
    kind?: "a2ui.action",
    thinking?: ThinkingMode,
    attachments?: AttachmentUpload[],
    knowledgeCollections?: string[],
    webSearch?: WebSearchMode,
    overrides?: RunOverrides,
  ) =>
    this.req<{ run_id: string }>("POST", `/sessions/${enc(sessionId)}/runs`, {
      input,
      ...(kind ? { kind } : {}),
      ...(thinking ? { thinking } : {}),
      ...(attachments?.length ? { attachments } : {}),
      ...(knowledgeCollections?.length ? { knowledge_collections: knowledgeCollections } : {}),
      ...(webSearch ? { web_search: webSearch } : {}),
      ...(overrides?.inference_overrides ? { inference_overrides: overrides.inference_overrides } : {}),
      ...(overrides?.system_prompt !== undefined ? { system_prompt: overrides.system_prompt } : {}),
    });
  getAttachment = (sessionId: string, attachmentId: string) =>
    this.req<AttachmentData>("GET", `/sessions/${enc(sessionId)}/attachments/${enc(attachmentId)}`);
  sessionCheckpoints = (sessionId: string) =>
    this.req<CheckpointInfo[]>("GET", `/sessions/${enc(sessionId)}/checkpoints`);
  rewindRun = (runId: string) => this.req<RewindResult>("POST", `/runs/${enc(runId)}/rewind`);
  cancelRun = (runId: string) => this.req<void>("POST", `/runs/${enc(runId)}/cancel`);
  sessionImages = (sessionId: string) => this.req<SessionImage[]>("GET", `/sessions/${enc(sessionId)}/images`);
  activeRun = async (sessionId: string) =>
    (await this.req<{ run_id: string | null }>("GET", `/sessions/${enc(sessionId)}/active-run`)).run_id;
  sessionQueue = (sessionId: string) => this.req<QueuedMessage[]>("GET", `/sessions/${enc(sessionId)}/queue`);
  enqueueMessage = (sessionId: string, body: EnqueueMessageBody) =>
    this.req<QueuedMessage>("POST", `/sessions/${enc(sessionId)}/queue`, body);
  updateQueuedMessage = (sessionId: string, itemId: string, body: UpdateQueuedMessageBody) =>
    this.req<QueuedMessage>("PATCH", `/sessions/${enc(sessionId)}/queue/${enc(itemId)}`, body);
  deleteQueuedMessage = (sessionId: string, itemId: string) =>
    this.req<void>("DELETE", `/sessions/${enc(sessionId)}/queue/${enc(itemId)}`);
  sendQueuedMessageNow = (sessionId: string, itemId: string) =>
    this.req<{ run_id: string }>("POST", `/sessions/${enc(sessionId)}/queue/${enc(itemId)}/send-now`);
  runEvents = async (runId: string) =>
    (await this.req<{ seq: number; event: AgEvent }[]>("GET", `/runs/${enc(runId)}/events.json`)).map((e) => e.event);
  approvals = () => this.req<ApprovalRequest[]>("GET", "/approvals");
  respondApproval = (id: string, decision: "allow" | "deny", remember?: boolean) =>
    this.req<void>("POST", `/approvals/${enc(id)}`, { decision, remember: !!remember });
  questions = () => this.req<Question[]>("GET", "/questions");
  answerQuestion = (id: string, reply: QuestionReply) => this.req<void>("POST", `/questions/${enc(id)}`, reply);
  browserState = () => this.req<BrowserState>("GET", "/browser");
  browserFrame = () => this.req<BrowserFrame>("GET", "/browser/frame");
  browserViewRequest = () => this.req<BrowserViewStatus>("POST", "/browser/view/request");
  browserViewStatus = () => this.req<BrowserViewStatus>("GET", "/browser/view");
  browserViewFrame = () => this.req<BrowserFrame>("GET", "/browser/view/frame");
  browserViewRequests = () => this.req<BrowserViewRequests>("GET", "/browser/view/requests");
  browserViewDecide = (id: string, approve: boolean) =>
    this.req<void>("POST", `/browser/view/requests/${encodeURIComponent(id)}/${approve ? "approve" : "deny"}`);
  browserViewRevoke = () => this.req<void>("POST", "/browser/view/revoke");
  browserControl = (action: BrowserControlAction) => this.req<BrowserState>("POST", "/browser/control", { action });
  browserInput = (input: BrowserInput) => this.req<void>("POST", "/browser/input", input);
  browserDialog = (reply: BrowserDialogReply) => this.req<void>("POST", "/browser/dialog", reply);
  secretRequests = () => this.req<SecretRequest[]>("GET", "/secret-requests");
  answerSecretRequest = (id: string, reply: SecretReply) =>
    this.req<{ stored?: boolean }>("POST", `/secret-requests/${enc(id)}`, reply);

  /**
   * Streams the AG-UI events of a run over SSE. The server replays the whole history on every
   * connection, so events whose `seq` (the SSE event id) was already delivered are dropped; on a
   * network error the stream is reopened with `?after=<last seq>` (Last-Event-ID semantics, which
   * EventSource cannot express for a manually created reconnect).
   */
  subscribeRun(runId: string, onEvent: (e: AgEvent) => void, callbacks?: RunSubscriptionCallbacks): () => void {
    if (typeof EventSource === "undefined") {
      const err = new Error("EventSource is not available");
      callbacks?.onError?.(err);
      callbacks?.onStatus?.("disconnected", { attempt: 0, maxAttempts: RUN_STREAM_MAX_RETRIES, error: err });
      return () => {};
    }
    let lastSeq = callbacks?.afterSeq !== undefined && callbacks.afterSeq >= 0 ? callbacks.afterSeq : -1;
    let es: EventSource | null = null;
    let timer: ReturnType<typeof setTimeout> | null = null;
    let stabilityTimer: ReturnType<typeof setTimeout> | null = null;
    let closed = false;
    let attempt = 0;
    let emptyCloses = 0;
    let connected = false;

    const clearStability = () => {
      if (stabilityTimer) {
        clearTimeout(stabilityTimer);
        stabilityTimer = null;
      }
    };

    const markConnected = () => {
      attempt = 0;
      emptyCloses = 0;
      if (!connected) {
        connected = true;
        callbacks?.onStatus?.("connected");
      }
    };

    const connect = () => {
      if (closed) return;
      let opened = false;
      let gotEvent = false;
      // EventSource cannot set headers, so the token travels in the query (the server accepts it).
      const q = queryString({ token: this.token, after: lastSeq >= 0 ? lastSeq : undefined });
      const currentEs = new EventSource(`${this.base}/api/runs/${enc(runId)}/events${q}`);
      es = currentEs;
      currentEs.onopen = () => {
        if (closed || es !== currentEs) return;
        opened = true;
        clearStability();
        if (attempt === 0) {
          connected = true;
          callbacks?.onStatus?.("connected");
        }
        // Do not reset retry counters until an event arrives or the stream stays open past the stability window.
        stabilityTimer = setTimeout(() => {
          stabilityTimer = null;
          if (closed || es !== currentEs) return;
          markConnected();
        }, RUN_STREAM_STABILITY_MS);
      };
      currentEs.onmessage = (m) => {
        if (closed || es !== currentEs) return;
        gotEvent = true;
        clearStability();
        markConnected();
        const seq = m.lastEventId === "" ? NaN : Number(m.lastEventId);
        if (!Number.isNaN(seq) && seq <= lastSeq) return;
        let ev: AgEvent;
        try {
          ev = JSON.parse(m.data) as AgEvent;
        } catch {
          return; // keep-alive frame
        }
        if (!Number.isNaN(seq)) {
          lastSeq = seq;
          callbacks?.onSeq?.(seq);
        }
        onEvent(ev);
        if (ev.type === "RUN_FINISHED" || ev.type === "RUN_ERROR") stop();
      };
      currentEs.onerror = () => {
        clearStability();
        // Take over from EventSource's own reconnect so the retry carries `after`.
        currentEs.close();
        if (es === currentEs) es = null;
        if (closed) return;
        connected = false;
        if (opened && !gotEvent) emptyCloses++;
        else emptyCloses = 0;
        attempt++;
        if (attempt > RUN_STREAM_MAX_RETRIES || emptyCloses >= RUN_STREAM_MAX_EMPTY_CLOSES) {
          closed = true;
          const err = new Error(
            emptyCloses >= RUN_STREAM_MAX_EMPTY_CLOSES
              ? "Run event stream closed repeatedly without events"
              : "Run event stream disconnected",
          );
          callbacks?.onError?.(err);
          callbacks?.onStatus?.("disconnected", { attempt, maxAttempts: RUN_STREAM_MAX_RETRIES, error: err });
          return;
        }
        callbacks?.onStatus?.("reconnecting", { attempt, maxAttempts: RUN_STREAM_MAX_RETRIES });
        timer = setTimeout(
          () => {
            timer = null;
            connect();
          },
          Math.min(5000, 500 * 2 ** Math.min(attempt, 4)),
        );
      };
    };

    const stop = () => {
      closed = true;
      clearStability();
      if (timer) {
        clearTimeout(timer);
        timer = null;
      }
      es?.close();
      es = null;
    };
    connect();
    return stop;
  }

  /**
   * Streams lightweight workspace invalidation events over a single SSE connection (`GET /api/events`).
   * Reconnects with exponential backoff on transient failures; stops permanently if the server returns 404
   * (older backend without `/api/events`) so the UI falls back cleanly to periodic polling.
   */
  subscribeWorkspaceEvents(
    onEvent: (event: WorkspaceEvent) => void,
    onStatus?: (connected: boolean) => void,
  ): () => void {
    if (typeof EventSource === "undefined") {
      onStatus?.(false);
      return () => {};
    }
    let es: EventSource | null = null;
    let timer: ReturnType<typeof setTimeout> | null = null;
    let closed = false;
    let everOpened = false;
    let attempt = 0;

    const scheduleReconnect = () => {
      if (closed) return;
      const delay = Math.min(30_000, 1_000 * 2 ** Math.min(attempt, 5));
      attempt++;
      timer = setTimeout(connect, delay);
    };

    const connect = () => {
      if (closed) return;
      const q = queryString({ token: this.token });
      const url = `${this.base}/api/events${q}`;
      es = new EventSource(url);
      es.onopen = () => {
        if (closed) return;
        everOpened = true;
        attempt = 0;
        onStatus?.(true);
      };
      es.onmessage = (m) => {
        if (closed) return;
        let ev: WorkspaceEvent;
        try {
          ev = JSON.parse(m.data) as WorkspaceEvent;
        } catch {
          return; // keep-alive or malformed frame
        }
        if (ev && typeof ev.topic === "string") onEvent(ev);
      };
      es.onerror = () => {
        es?.close();
        es = null;
        onStatus?.(false);
        if (closed) return;
        if (!everOpened && typeof fetch === "function") {
          const headers: Record<string, string> = {};
          if (this.token) headers.Authorization = `Bearer ${this.token}`;
          void fetch(url, { method: "HEAD", headers })
            .then((res) => {
              if (closed) return;
              if (res.status === 404 || res.status === 405 || res.status === 501) {
                closed = true;
                onStatus?.(false);
                return;
              }
              scheduleReconnect();
            })
            .catch(() => scheduleReconnect());
          return;
        }
        scheduleReconnect();
      };
    };

    connect();
    return () => {
      closed = true;
      if (timer) clearTimeout(timer);
      es?.close();
      es = null;
      onStatus?.(false);
    };
  }

  workflows = () => this.req<WorkflowDef[]>("GET", "/workflows");
  saveWorkflow = (w: WorkflowDef) => this.req<WorkflowDef>("PUT", `/workflows/${enc(w.id)}`, w);
  deleteWorkflow = (id: string) => this.req<void>("DELETE", `/workflows/${enc(id)}`);
  runWorkflow = (id: string, inputs?: Record<string, unknown>, opts?: { confirm_kill_switch?: boolean }) =>
    this.req<WorkflowRun>(
      "POST",
      `/workflows/${enc(id)}/run`,
      { inputs: inputs ?? {}, ...(opts?.confirm_kill_switch ? { confirm_kill_switch: true } : {}) },
      { timeoutMs: LONG_TIMEOUT_MS },
    );
  workflowRuns = () => this.req<WorkflowRun[]>("GET", "/workflows/runs");
  resumeWorkflowRun = (id: string, opts?: { force?: boolean }) =>
    this.req<WorkflowRun>("POST", `/workflows/runs/${enc(id)}/resume`, opts ?? {}, { timeoutMs: LONG_TIMEOUT_MS });
  cancelWorkflowRun = (id: string) => this.req<WorkflowRun>("POST", `/workflows/runs/${enc(id)}/cancel`, {});

  lessons = (status?: LessonStatus) =>
    this.req<Lesson[]>("GET", status ? `/lessons?status=${enc(status)}` : "/lessons");
  approveLesson = (id: string, edit?: { title?: string; content?: string }) =>
    this.req<Lesson>("POST", `/lessons/${enc(id)}/approve`, edit ?? {});
  rejectLesson = (id: string) => this.req<Lesson>("POST", `/lessons/${enc(id)}/reject`, {});
  reflectSession = (sessionId: string) => this.req<Lesson>("POST", `/sessions/${enc(sessionId)}/reflect`, {});
  memories = (query?: MemoryQuery) => {
    const p = new URLSearchParams();
    if (query?.status) p.set("status", query.status);
    if (query?.kind) p.set("kind", query.kind);
    if (query?.q?.trim()) p.set("q", query.q.trim());
    const qs = p.toString();
    return this.req<Memory[]>("GET", qs ? `/memories?${qs}` : "/memories");
  };
  createMemory = (body: MemoryCreate) => this.req<Memory>("POST", "/memories", body);
  updateMemory = (id: string, patch: MemoryPatch) => this.req<Memory>("PATCH", `/memories/${enc(id)}`, patch);
  forgetMemory = (id: string) => this.req<Memory>("POST", `/memories/${enc(id)}/forget`, {});
  restoreMemory = (id: string) => this.req<Memory>("POST", `/memories/${enc(id)}/restore`, {});
  approveMemory = (id: string) => this.req<Memory>("POST", `/memories/${enc(id)}/approve`, {});
  rejectMemory = (id: string) => this.req<Memory>("POST", `/memories/${enc(id)}/reject`, {});
  deleteMemory = (id: string) => this.req<void>("DELETE", `/memories/${enc(id)}`);
  kbCollections = () => this.req<KbCollection[]>("GET", "/kb/collections");
  createKbCollection = (body: KbCollectionCreate) => this.req<KbCollection>("POST", "/kb/collections", body);
  updateKbCollection = (id: string, patch: KbCollectionPatch) =>
    this.req<KbCollection>("PATCH", `/kb/collections/${enc(id)}`, patch);
  deleteKbCollection = (id: string) => this.req<void>("DELETE", `/kb/collections/${enc(id)}`);
  kbDocuments = (collectionId: string) =>
    this.req<KbDocument[]>("GET", `/kb/collections/${enc(collectionId)}/documents`);
  addKbFiles = (collectionId: string, files: AttachmentUpload[]) =>
    this.req<KbAddResult>(
      "POST",
      `/kb/collections/${enc(collectionId)}/documents`,
      { files },
      { timeoutMs: LONG_TIMEOUT_MS },
    );
  addKbPath = (collectionId: string, path: string) =>
    this.req<KbAddResult>(
      "POST",
      `/kb/collections/${enc(collectionId)}/documents`,
      { path },
      { timeoutMs: LONG_TIMEOUT_MS },
    );
  kbWatchedFolders = (collectionId: string) =>
    this.req<KbWatchedFolder[]>("GET", `/kb/collections/${enc(collectionId)}/folders`);
  addKbWatchedFolder = (collectionId: string, body: KbWatchedFolderCreate) =>
    this.req<KbWatchedFolderAddResult>("POST", `/kb/collections/${enc(collectionId)}/folders`, body, {
      timeoutMs: LONG_TIMEOUT_MS,
    });
  updateKbWatchedFolder = (id: string, patch: KbWatchedFolderPatch) =>
    this.req<KbWatchedFolder>("PATCH", `/kb/folders/${enc(id)}`, patch);
  deleteKbWatchedFolder = (id: string) => this.req<void>("DELETE", `/kb/folders/${enc(id)}`);
  syncKbWatchedFolder = (id: string) =>
    this.req<KbAddResult>("POST", `/kb/folders/${enc(id)}/sync`, {}, { timeoutMs: LONG_TIMEOUT_MS });
  addKbUrls = (collectionId: string, urls: string[]) =>
    this.req<KbAddResult>(
      "POST",
      `/kb/collections/${enc(collectionId)}/documents`,
      { urls },
      { timeoutMs: LONG_TIMEOUT_MS },
    );
  fetchKbUrl = (url: string) =>
    this.req<KbFetchUrlResult>("POST", "/kb/fetch-url", { url }, { timeoutMs: LONG_TIMEOUT_MS });
  reindexKbCollection = (collectionId: string, body?: KbReindexBody) =>
    this.req<KbAddResult>("POST", `/kb/collections/${enc(collectionId)}/reindex`, body ?? {}, {
      timeoutMs: LONG_TIMEOUT_MS,
    });
  deleteKbDocument = (id: string) => this.req<void>("DELETE", `/kb/documents/${enc(id)}`);
  kbSearch = (body: KbSearchBody) => this.req<KbSearchResult>("POST", "/kb/search", body);
  kbStatus = () => this.req<KbStatus>("GET", "/kb/status");
  cancelKbJob = (jobId: string) => this.req<void>("POST", `/kb/jobs/${enc(jobId)}/cancel`, {});
  channels = () => this.req<ChannelInfo[]>("GET", "/channels");
  createChannel = (body: ChannelCreate) => this.req<ChannelInfo>("POST", "/channels", body);
  updateChannel = (id: string, patch: ChannelPatch) => this.req<ChannelInfo>("PATCH", `/channels/${enc(id)}`, patch);
  deleteChannel = (id: string) => this.req<void>("DELETE", `/channels/${enc(id)}`);
  testChannel = (id: string) => this.req<ChannelTestResult>("POST", `/channels/${enc(id)}/test`, {});
  pairChannel = (id: string) => this.req<ChannelPairing>("POST", `/channels/${enc(id)}/pair`, {});
  channelStatus = (id: string) => this.req<ChannelStatus>("GET", `/channels/${enc(id)}/status`);
  contexts = () => this.req<ContextInfo[]>("GET", "/contexts");
  createContext = (body: ContextCreate) => this.req<ContextInfo>("POST", "/contexts", body);
  updateContext = (id: string, patch: ContextPatch) => this.req<ContextInfo>("PATCH", `/contexts/${enc(id)}`, patch);
  deleteContext = (id: string) => this.req<void>("DELETE", `/contexts/${enc(id)}`);
  emailDrafts = (status?: DraftStatus) =>
    this.req<EmailDraft[]>("GET", `/email-drafts${status ? `?status=${enc(status)}` : ""}`);
  createEmailDraft = (body: EmailDraftCreate) => this.req<EmailDraft>("POST", "/email-drafts", body);
  updateEmailDraft = (id: string, patch: EmailDraftPatch) =>
    this.req<EmailDraft>("PATCH", `/email-drafts/${enc(id)}`, patch);
  deleteEmailDraft = (id: string) => this.req<void>("DELETE", `/email-drafts/${enc(id)}`);
  sendEmailDraft = (id: string, body: EmailDraftSend) =>
    this.req<EmailDraft>("POST", `/email-drafts/${enc(id)}/send`, body);
  rejectEmailDraft = (id: string, reason?: string) =>
    this.req<EmailDraft>("POST", `/email-drafts/${enc(id)}/reject`, reason ? { reason } : {});
  cancelEmailDraft = (id: string) => this.req<EmailDraft>("POST", `/email-drafts/${enc(id)}/cancel`, {});
  mailAccounts = () => this.req<MailAccount[]>("GET", "/connectors/mail/accounts");
  setMailAccounts = (accounts: MailAccount[]) => this.req<MailAccount[]>("PUT", "/connectors/mail/accounts", accounts);
  testMailAccount = (account: MailAccount) => this.req<MailAccountTest>("POST", "/connectors/mail/test", account);
  proposals = (query?: ProposalQuery) => {
    const qs = new URLSearchParams();
    if (query?.status) qs.set("status", query.status);
    if (query?.kind) qs.set("kind", query.kind);
    return this.req<Proposal[]>("GET", qs.size ? `/proposals?${qs}` : "/proposals");
  };
  approveProposal = (id: string, instruction?: string) =>
    this.req<Proposal>("POST", `/proposals/${enc(id)}/approve`, instruction ? { instruction } : {});
  dismissProposal = (id: string) => this.req<Proposal>("POST", `/proposals/${enc(id)}/dismiss`, {});
  proactiveStatus = () => this.req<ProactiveStatus>("GET", "/proactive/status");
  proactiveTick = () => this.req<TickResult>("POST", "/proactive/tick", {});
  proactiveBackgroundTick = (req: BackgroundRequest = {}) =>
    this.req<BackgroundSummary>("POST", "/proactive/background-tick", req);
  tasks = (query?: TaskQuery) => this.req<BackgroundTask[]>("GET", `/tasks${queryString({ status: query?.status })}`);
  createTask = (body: TaskCreate) => this.req<BackgroundTask>("POST", "/tasks", body);
  task = (id: string) => this.req<BackgroundTask>("GET", `/tasks/${enc(id)}`);
  pauseTask = (id: string) => this.req<BackgroundTask>("POST", `/tasks/${enc(id)}/pause`, {});
  resumeTask = (id: string, body: TaskResume = {}) =>
    this.req<BackgroundTask>("POST", `/tasks/${enc(id)}/resume`, body);
  sendTaskInstruction = (id: string, text: string, source: "user" | "voice" = "user") =>
    this.req<BackgroundTask>("POST", `/tasks/${enc(id)}/instructions`, { text, source });
  cancelTask = (id: string) => this.req<BackgroundTask>("POST", `/tasks/${enc(id)}/cancel`, {});
  deleteAllMemories = () => this.req<{ deleted: number }>("DELETE", "/memories?confirm=true");
  evalSuites = () => this.req<EvalSuite[]>("GET", "/evals");
  saveEvalSuite = (s: EvalSuite) => this.req<EvalSuite>("PUT", `/evals/${enc(s.id)}`, s);
  deleteEvalSuite = (id: string) => this.req<void>("DELETE", `/evals/${enc(id)}`);
  startEval = (suiteId: string, req?: EvalRunRequest) =>
    this.req<EvalReport>("POST", `/evals/${enc(suiteId)}/runs`, req ?? {});
  evalReports = () => this.req<EvalReport[]>("GET", "/eval-runs");
  evalReport = (id: string) => this.req<EvalReport>("GET", `/eval-runs/${enc(id)}`);
  compareEvalReports = (a: string, b: string) =>
    this.req<EvalComparison>("GET", `/eval-runs/compare?a=${enc(a)}&b=${enc(b)}`);
  startPromptOptimization = (suiteId: string, req: OptimizeRequest) =>
    this.req<PromptOptimization>("POST", `/evals/${enc(suiteId)}/optimize`, req);
  promptOptimizations = () => this.req<PromptOptimization[]>("GET", "/prompt-optimizations");
  promptOptimization = (id: string) => this.req<PromptOptimization>("GET", `/prompt-optimizations/${enc(id)}`);
  applyPromptOptimization = (id: string, variant: number) =>
    this.req<PromptOptimization>("POST", `/prompt-optimizations/${enc(id)}/apply`, { variant });

  trainDoctor = () => this.req<TrainDoctor>("GET", "/train/doctor");
  installTrainer = (id: string) => this.req<InstallJob>("POST", `/trainers/${enc(id)}/install`);
  trainerInstall = (id: string) => this.req<InstallJob | null>("GET", `/trainers/${enc(id)}/install`);
  datasets = () => this.req<DatasetInfo[]>("GET", "/datasets");
  importSftDataset = (name: string, jsonl: string) => this.req<DatasetInfo>("POST", "/dataset-import", { name, jsonl });
  buildDataset = (spec: DatasetSpec) => this.req<DatasetInfo>("POST", "/datasets", spec);
  deleteDataset = (id: string) => this.req<void>("DELETE", `/datasets/${enc(id)}`);
  trainJobs = () => this.req<TrainJob[]>("GET", "/train/jobs");
  startTrainJob = (req: TrainJobRequest) => this.req<TrainJob>("POST", "/train/jobs", req);
  cancelTrainJob = (id: string) => this.req<TrainJob>("POST", `/train/jobs/${enc(id)}/cancel`);
  trainJobLog = async (id: string, lines = 200) =>
    (await this.req<{ lines: string[] }>("GET", `/train/jobs/${enc(id)}/log?lines=${lines}`)).lines;
  adapters = () => this.req<AdapterInfo[]>("GET", "/adapters");
  deleteAdapter = (id: string) => this.req<void>("DELETE", `/adapters/${enc(id)}`);

  tools = () => this.req<ToolInfo[]>("GET", "/tools");
  setToolEnabled = (name: string, enabled: boolean) => this.req<void>("PUT", `/tools/${enc(name)}`, { enabled });
  mcpServers = () => this.req<McpServer[]>("GET", "/mcp/servers");
  saveMcpServer = (s: Partial<McpServer> & { name: string; transport: "stdio" | "http" }) =>
    this.req<McpServer>("POST", "/mcp/servers", s);
  removeMcpServer = (id: string) => this.req<void>("DELETE", `/mcp/servers/${enc(id)}`);
  reconnectMcpServer = (id: string) => this.req<McpServer>("POST", `/mcp/servers/${enc(id)}/reconnect`);
  approveMcpServer = (id: string, hash: string) =>
    this.req<McpServer>("POST", `/mcp/servers/${enc(id)}/approve`, { hash });
  mcpOAuthStart = (id: string) =>
    this.req<{ authorization_url: string }>("POST", `/mcp/servers/${enc(id)}/oauth/start`);
  mcpOAuthSignout = (id: string) => this.req<void>("DELETE", `/mcp/servers/${enc(id)}/oauth`);
  mcpPrompts = () => this.req<McpPromptInfo[]>("GET", "/mcp/prompts");
  mcpPromptGet = (serverId: string, name: string, args: Record<string, string>) =>
    this.req<McpPromptResult>("POST", "/mcp/prompts/get", { server_id: serverId, name, arguments: args });
  prompts = () => this.req<SavedPrompt[]>("GET", "/prompts");
  createPrompt = (input: SavedPromptCreate) => this.req<SavedPrompt>("POST", "/prompts", input);
  updatePrompt = (id: string, patch: SavedPromptPatch) => this.req<SavedPrompt>("PATCH", `/prompts/${enc(id)}`, patch);
  deletePrompt = (id: string) => this.req<void>("DELETE", `/prompts/${enc(id)}`);
  mcpElicitations = () => this.req<McpElicitation[]>("GET", "/mcp/elicitations");
  respondMcpElicitation = (id: string, answer: McpElicitationAnswer) =>
    this.req<void>("POST", `/mcp/elicitations/${enc(id)}`, answer);

  policy = () => this.req<{ rules: PolicyRule[] }>("GET", "/policy");
  analyzeCommand = (command: string) => this.req<CommandAnalysis>("POST", "/policy/analyze", { command });
  setPolicy = (rules: PolicyRule[]) => this.req<{ rules: PolicyRule[] }>("PUT", "/policy", { rules });
  hooks = () => this.req<{ hooks: HookConfig[] }>("GET", "/hooks");
  setHooks = (hooks: HookConfig[]) => this.req<{ hooks: HookConfig[] }>("PUT", "/hooks", { hooks });

  harnesses = () => this.req<HarnessSummary[]>("GET", "/harness");
  importHarness = (agentId: string) => this.req<HarnessSummary>("POST", "/harness/import", { agent_id: agentId });
  harnessVersion = (id: string, version: number) =>
    this.req<HarnessVersionFiles>("GET", `/harness/${enc(id)}/versions/${version}`);
  saveHarnessVersion = (id: string, files: Record<string, string>, origin: HarnessOrigin, parent?: HarnessRefInfo) =>
    this.req<{ version: number }>(
      "POST",
      `/harness/${enc(id)}/versions`,
      parent ? { files, origin, parent } : { files, origin },
    );
  activateHarness = (id: string, version: number, expectedActive: number | null) =>
    this.req<HarnessSummary>("POST", `/harness/${enc(id)}/activate`, { version, expected_active: expectedActive });
  agentHarness = (agentId: string) => this.req<AgentHarnessBinding>("GET", `/agents/${enc(agentId)}/harness`);

  config = () => this.req<ConfigView>("GET", "/config");
  setConfig = (layer: "global" | "device" | "workspace", key: string, value: unknown) =>
    this.req<ConfigView>("PUT", "/config", { layer, key, value });
  audit = () => this.req<AuditEntry[]>("GET", "/audit");

  gatewayLogs = () => this.req<GatewayLogSnapshot>("GET", "/gateway/logs");
  clearGatewayLogs = () => this.req<{ cleared: number }>("DELETE", "/gateway/logs");
  setGatewayLogCapture = (enabled: boolean) =>
    this.req<{ capture_payloads: boolean }>("PUT", "/gateway/logs/capture", { enabled });

  /**
   * Opens a native `EventSource` to `/api/gateway/logs/stream` for live `/v1/*` gateway request logs.
   * Reconnects with exponential backoff on transient failures; stops permanently on 403/404/405/501.
   */
  subscribeGatewayLogs(
    onEntry: (entry: GatewayLogEntry) => void,
    onStatus?: (connected: boolean) => void,
    onLagged?: () => void,
  ): () => void {
    if (typeof EventSource === "undefined") {
      onStatus?.(false);
      return () => {};
    }
    let es: EventSource | null = null;
    let timer: ReturnType<typeof setTimeout> | null = null;
    let closed = false;
    let everOpened = false;
    let attempt = 0;

    const scheduleReconnect = () => {
      if (closed) return;
      const delay = Math.min(30_000, 1_000 * 2 ** Math.min(attempt, 5));
      attempt++;
      timer = setTimeout(connect, delay);
    };

    const connect = () => {
      if (closed) return;
      const q = queryString({ token: this.token });
      const url = `${this.base}/api/gateway/logs/stream${q}`;
      es = new EventSource(url);
      es.onopen = () => {
        if (closed) return;
        everOpened = true;
        const again = attempt > 0;
        attempt = 0;
        onStatus?.(true);
        // What happened while it was down was never sent here.
        if (again) onLagged?.();
      };
      const handleFrame = (m: MessageEvent) => {
        if (closed) return;
        let entry: GatewayLogEntry;
        try {
          entry = JSON.parse(String(m.data)) as GatewayLogEntry;
        } catch {
          return;
        }
        if (entry && typeof entry.id === "string") onEntry(entry);
      };
      es.onmessage = handleFrame;
      es.addEventListener("gateway_log", handleFrame as EventListener);
      es.addEventListener("lagged", () => {
        if (!closed) onLagged?.();
      });
      es.onerror = () => {
        es?.close();
        es = null;
        onStatus?.(false);
        if (closed) return;
        if (!everOpened && typeof fetch === "function") {
          const headers: Record<string, string> = {};
          if (this.token) headers.Authorization = `Bearer ${this.token}`;
          void fetch(url, { method: "HEAD", headers })
            .then((res) => {
              if (closed) return;
              if (
                res.status === 401 ||
                res.status === 403 ||
                res.status === 404 ||
                res.status === 405 ||
                res.status === 501
              ) {
                closed = true;
                onStatus?.(false);
                return;
              }
              scheduleReconnect();
            })
            .catch(() => scheduleReconnect());
          return;
        }
        scheduleReconnect();
      };
    };

    connect();
    return () => {
      closed = true;
      if (timer) clearTimeout(timer);
      es?.close();
      es = null;
      onStatus?.(false);
    };
  }

  /** Exchanges the 6-digit pairing code shown on the host device for the API token. */
  async pair(code: string): Promise<void> {
    const r = await this.req<{ token: string }>("POST", "/pair", { code, ...browserIdentity() });
    this.token = r.token;
    storeToken(safeStorage(), this.origin ?? serverOrigin(this.base, location.href), r.token);
  }
}
