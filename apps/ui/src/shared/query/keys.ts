import type { ModelSearchParams } from "../api/types";

/**
 * Query key factory. Every key starts with its domain so a whole domain can be invalidated with
 * `queryClient.invalidateQueries({ queryKey: qk.models.all() })`. Keys are shared across features
 * (a download that finishes invalidates `models.installed` from the models feature, the home
 * page reads the same entries), so they live here and nowhere else.
 */
export const qk = {
  system: () => ["system"] as const,
  telemetry: () => ["system", "telemetry"] as const,
  containers: () => ["containers"] as const,
  folders: () => ["folders"] as const,

  runtimes: {
    all: () => ["runtimes"] as const,
    list: () => ["runtimes", "list"] as const,
    logs: (id: string) => ["runtimes", "logs", id] as const,
    installPlan: (id: string) => ["runtimes", "install-plan", id] as const,
    install: (id: string) => ["runtimes", "install", id] as const,
  },

  models: {
    all: () => ["models"] as const,
    installed: () => ["models", "installed"] as const,
    catalog: () => ["models", "catalog"] as const,
    recommend: () => ["models", "recommend"] as const,
    route: (model: string, context: number | undefined, remote: boolean) =>
      ["models", "route", model, context ?? 0, remote] as const,
    providers: () => ["models", "providers"] as const,
    search: (p: Omit<ModelSearchParams, "cursor">) => ["models", "search", p] as const,
    remoteAll: () => ["models", "remote"] as const,
    remote: (provider: string, model: string, revision?: string) =>
      ["models", "remote", provider, model, revision ?? ""] as const,
    downloads: () => ["models", "downloads"] as const,
  },

  profiles: () => ["profiles"] as const,
  agents: () => ["agents"] as const,
  agentRouting: (id: string) => ["agents", "routing", id] as const,
  teams: () => ["teams"] as const,
  remoteAgents: () => ["remote-agents"] as const,

  sessions: {
    all: () => ["sessions"] as const,
    list: (query?: { q?: string; include_archived?: boolean }) =>
      query && (query.q?.trim() || query.include_archived)
        ? (["sessions", "list", query.q?.trim() ?? "", !!query.include_archived] as const)
        : (["sessions", "list"] as const),
    search: (q: string, opts?: { limit?: number; include_archived?: boolean }) =>
      ["sessions", "search", q.trim(), opts?.limit ?? 20, !!opts?.include_archived] as const,
    detail: (id: string) => ["sessions", "detail", id] as const,
    messages: (id: string) => ["sessions", "messages", id] as const,
    versions: (id: string) => ["sessions", "versions", id] as const,
    messageVersions: (id: string, messageId: string) => ["sessions", "versions", id, messageId] as const,
    attachment: (id: string, attachmentId: string) => ["sessions", "attachment", id, attachmentId] as const,
    feedback: (id: string) => ["sessions", "feedback", id] as const,
    worktree: (id: string) => ["sessions", "worktree", id] as const,
    checkpoints: (id: string) => ["sessions", "checkpoints", id] as const,
  },

  approvals: () => ["approvals"] as const,
  /** Questions of the agent and requests for a secret (`features/ask`). */
  questions: () => ["questions"] as const,
  secretRequests: () => ["secret-requests"] as const,
  /** The state of the controlled browser (`features/browser`): who drives it and the page in front. Never a frame: those live in the component. */
  browser: () => ["browser"] as const,
  /** Who asks to look at the browser, and who looks (`features/browser/view`). Status and requests only, never a frame. */
  browserView: () => ["browser-view"] as const,
  runEvents: (runId: string) => ["runs", "events", runId] as const,

  lessons: {
    all: () => ["lessons"] as const,
    list: (status?: string) => ["lessons", "list", status ?? "all"] as const,
  },

  proposals: {
    all: () => ["proposals"] as const,
    list: (query?: { status?: string; kind?: string }) =>
      ["proposals", "list", query?.status ?? "", query?.kind ?? ""] as const,
  },
  proactive: () => ["proactive"] as const,

  /** Background tasks (`features/inbox`). */
  tasks: {
    all: () => ["tasks"] as const,
    list: (query?: { status?: string }) => ["tasks", "list", query?.status ?? ""] as const,
  },

  memories: {
    all: () => ["memories"] as const,
    list: (query?: { status?: string; kind?: string; q?: string }) =>
      ["memories", "list", query?.status ?? "", query?.kind ?? "", query?.q ?? ""] as const,
  },

  channels: {
    all: () => ["channels"] as const,
    list: () => ["channels", "list"] as const,
  },
  contexts: { all: () => ["contexts"] as const, list: () => ["contexts", "list"] as const },
  emailDrafts: { all: () => ["email-drafts"] as const, list: () => ["email-drafts", "list"] as const },
  mailAccounts: () => ["mail-accounts"] as const,

  kb: {
    all: () => ["kb"] as const,
    collections: () => ["kb", "collections"] as const,
    documents: (collectionId: string) => ["kb", "documents", collectionId] as const,
    folders: (collectionId: string) => ["kb", "folders", collectionId] as const,
    status: () => ["kb", "status"] as const,
  },

  workflows: {
    all: () => ["workflows"] as const,
    list: () => ["workflows", "list"] as const,
    runs: () => ["workflows", "runs"] as const,
  },

  evals: {
    all: () => ["evals"] as const,
    suites: () => ["evals", "suites"] as const,
    reports: () => ["evals", "reports"] as const,
    report: (id: string) => ["evals", "reports", id] as const,
    compare: (a: string, b: string) => ["evals", "compare", a, b] as const,
    optimizations: () => ["evals", "optimizations"] as const,
    optimization: (id: string) => ["evals", "optimizations", id] as const,
  },

  training: {
    all: () => ["training"] as const,
    doctor: () => ["training", "doctor"] as const,
    datasets: () => ["training", "datasets"] as const,
    jobs: () => ["training", "jobs"] as const,
    log: (id: string) => ["training", "jobs", id, "log"] as const,
    adapters: () => ["training", "adapters"] as const,
  },

  tools: () => ["tools"] as const,
  mcp: () => ["mcp", "servers"] as const,
  mcpPrompts: () => ["mcp", "prompts"] as const,
  mcpElicitations: () => ["mcp", "elicitations"] as const,
  prompts: () => ["prompts"] as const,

  mesh: () => ["mesh"] as const,
  pairingQr: (address: string | null, code: string | undefined) => ["mesh", "qr", address, code ?? ""] as const,

  tokens: () => ["tokens"] as const,
  tls: () => ["tls"] as const,
  secretsAtRest: () => ["secrets-at-rest"] as const,

  voice: () => ["voice"] as const,

  config: () => ["config"] as const,
  update: () => ["update"] as const,
  audit: () => ["audit"] as const,
  policy: () => ["security", "policy"] as const,
  hooks: () => ["security", "hooks"] as const,
};
