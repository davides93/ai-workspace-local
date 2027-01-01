import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { type DownloadProgress, SECRET_MASK } from "../types";
import { MockTransport, urlDest } from "./index";

// Basic contract of the demo transport for the model hub (docs/architecture/model-hub.md §3-§4).

describe("MockTransport capabilities", () => {
  it("is a demo carrier", () => {
    const api = new MockTransport("nota");
    expect(api.kind).toBe("mock");
    expect(api.capabilities).toEqual({ demo: true, native: false, pairing: false });
    expect(api.notice).toBe("nota");
  });
});

describe("model hub: providers and search", () => {
  const api = new MockTransport();

  it("lists the five providers with their auth model", async () => {
    const list = await api.modelProviders();
    expect(list.map((p) => p.id)).toEqual(["catalog", "hf", "modelscope", "ollama", "url"]);
    const hf = list.find((p) => p.id === "hf")!;
    expect(hf.auth).toBe("optional");
    expect(hf.capabilities).toContain("multi_file");
    expect(hf.formats).toEqual(expect.arrayContaining(["gguf", "mlx", "onnx", "safetensors"]));
    expect(list.find((p) => p.id === "ollama")!.auth).toBe("none");
  });

  it("stores a provider token without ever returning it", async () => {
    const r = await api.setProviderAuth("modelscope", "secret-token", "https://mirror.example");
    expect(r.auth_configured).toBe(true);
    expect(r.endpoint).toBe("https://mirror.example");
    expect(JSON.stringify(r)).not.toContain("secret-token");
    expect((await api.setProviderAuth("modelscope", null)).auth_configured).toBe(false);
    await expect(api.setProviderAuth("ollama", "x")).rejects.toThrow();
  });

  it("searches Hugging Face and respects the format filter", async () => {
    const all = await api.searchModels({ provider: "hf", q: "", limit: 50 });
    expect(all.items.length).toBeGreaterThanOrEqual(10);
    expect(all.items.every((m) => m.provider === "hf")).toBe(true);
    expect(all.items[0].downloads!).toBeGreaterThanOrEqual(all.items[1].downloads!);
    const mlx = await api.searchModels({ provider: "hf", q: "", format: "mlx" });
    expect(mlx.items.length).toBeGreaterThan(0);
    expect(mlx.items.every((m) => m.formats.includes("mlx"))).toBe(true);
    const qwen = await api.searchModels({ provider: "hf", q: "qwen" });
    expect(qwen.items.length).toBeGreaterThan(0);
    expect(
      qwen.items.every((m) => /qwen/i.test(`${m.id} ${m.name} ${m.publisher}`) || m.tags.some((t) => /qwen/i.test(t))),
    ).toBe(true);
  });

  it("covers about twenty results across hf, modelscope and ollama", async () => {
    const counts = await Promise.all(
      ["hf", "modelscope", "ollama"].map(
        async (provider) => (await api.searchModels({ provider, q: "", limit: 50 })).items.length,
      ),
    );
    const total = counts.reduce((a, b) => a + b, 0);
    expect(total).toBeGreaterThanOrEqual(20);
    expect(total).toBeLessThanOrEqual(30);
  });

  it("pages with a cursor", async () => {
    const first = await api.searchModels({ provider: "hf", q: "", limit: 5 });
    expect(first.items).toHaveLength(5);
    expect(first.next_cursor).toBeDefined();
    const second = await api.searchModels({ provider: "hf", q: "", limit: 5, cursor: first.next_cursor });
    expect(second.items).toHaveLength(5);
    expect(second.items[0].id).not.toBe(first.items[0].id);
  });

  it("searches the curated catalog and returns nothing for the url provider", async () => {
    expect((await api.searchModels({ provider: "catalog", q: "gemma" })).items.length).toBeGreaterThan(0);
    expect((await api.searchModels({ provider: "url", q: "x" })).items).toEqual([]);
  });

  it("accepts an exact owner/name repository on Hugging Face", async () => {
    const r = await api.searchModels({ provider: "hf", q: "someone/Brand-New-7B-GGUF" });
    expect(r.items).toHaveLength(1);
    expect(r.items[0].id).toBe("someone/Brand-New-7B-GGUF");
  });
});

describe("model hub: remote model variants", () => {
  const api = new MockTransport();

  it("offers Q4_K_M (recommended), Q5_K_M, Q8_0 and F16 for a GGUF repository", async () => {
    const d = await api.remoteModel("hf", "Qwen/Qwen3-4B-GGUF");
    expect(d.model.id).toBe("Qwen/Qwen3-4B-GGUF");
    expect(d.revision).toBe("main");
    expect(d.variants.map((v) => v.id)).toEqual(["Q4_K_M", "Q5_K_M", "Q8_0", "F16"]);
    expect(d.variants.filter((v) => v.recommended)).toHaveLength(1);
    expect(d.variants.find((v) => v.recommended)!.id).toBe("Q4_K_M");
    for (const v of d.variants) {
      expect(v.size_bytes).toBe(v.files.reduce((s, f) => s + f.size_bytes, 0));
      expect(["great", "ok", "tight", "no"]).toContain(v.fit);
      expect(v.runtimes.length).toBeGreaterThan(0);
      expect(v.runtimes.some((r) => r.available)).toBe(true);
      expect(v.files.every((f) => f.role === "weights")).toBe(true);
    }
    // Sizes grow with the precision.
    const sizes = d.variants.map((v) => v.size_bytes);
    expect([...sizes].sort((a, b) => a - b)).toEqual(sizes);
  });

  it("adds the mmproj file to every variant of a vision model", async () => {
    const d = await api.remoteModel("hf", "google/gemma-4-27b-it-GGUF");
    expect(d.model.capabilities).toContain("vision");
    for (const v of d.variants) expect(v.files.some((f) => f.role === "mmproj")).toBe(true);
  });

  it("splits very large variants into shards and marks what does not fit", async () => {
    const d = await api.remoteModel("hf", "bartowski/Llama-3.3-70B-Instruct-GGUF");
    const f16 = d.variants.find((v) => v.id === "F16")!;
    expect(f16.files.length).toBeGreaterThan(1);
    expect(f16.files[0].path).toMatch(/-00001-of-0000\d\.gguf$/);
    expect(f16.fit).toBe("no");
    // Only a variant that fits comfortably (or at least fits) is ever recommended: at most one.
    expect(d.variants.filter((v) => v.recommended).length).toBeLessThanOrEqual(1);
    expect(d.variants.filter((v) => v.recommended).every((v) => v.fit === "great" || v.fit === "ok")).toBe(true);
  });

  it("returns the MLX repository as a single variant that needs macOS", async () => {
    const d = await api.remoteModel("hf", "mlx-community/Qwen3-4B-4bit");
    expect(d.variants).toHaveLength(1);
    const v = d.variants[0];
    expect(v.id).toBe("repo");
    expect(v.format).toBe("mlx");
    expect(v.fit).toBe("no");
    expect(v.runtimes.every((r) => !r.available)).toBe(true);
    expect(v.runtimes.find((r) => r.id === "mlx-lm")!.reason).toMatch(/macOS/);
    expect(v.files.map((f) => f.role)).toEqual(expect.arrayContaining(["config", "tokenizer", "weights"]));
  });

  it("describes Ollama tags with their projector", async () => {
    const d = await api.remoteModel("ollama", "llava:7b");
    expect(d.variants[0].files.map((f) => f.path)).toEqual(["model.gguf", "mmproj.gguf"]);
    expect(d.variants.some((v) => v.recommended)).toBe(true);
  });

  it("rejects an unknown provider", async () => {
    await expect(api.remoteModel("nope", "x/y")).rejects.toThrow();
  });
});

describe("model hub: downloads", () => {
  let api: MockTransport;
  beforeEach(() => {
    vi.useFakeTimers();
    api = new MockTransport();
  });
  afterEach(() => vi.useRealTimers());

  const find = async (id: string): Promise<DownloadProgress> => (await api.downloads()).find((d) => d.id === id)!;
  const sleep = async (ms: number) => void (await vi.advanceTimersByTimeAsync(ms));

  it("walks a multi-file job through queued/running/verifying/done and registers the model", async () => {
    const before = (await api.models()).length;
    const job = await api.pullModel({ provider: "hf", model: "google/gemma-4-27b-it-GGUF", variant: "Q4_K_M" });
    expect(job.provider).toBe("hf");
    expect(job.model_ref).toBe("google/gemma-4-27b-it-GGUF");
    expect(job.variant).toBe("Q4_K_M");
    expect(job.files_total).toBe(2);
    expect(job.total).toBeGreaterThan(10 * 1024 ** 3);
    expect(["queued", "running"]).toContain(job.status);

    await sleep(2000);
    const mid = await find(job.id);
    expect(mid.status).toBe("running");
    expect(mid.received).toBeGreaterThan(0);
    expect(mid.received).toBeLessThan(mid.total);
    expect(mid.speed_bps).toBeGreaterThan(0);

    await sleep(8000);
    const verifying = await find(job.id);
    expect(["verifying", "done"]).toContain(verifying.status);
    expect(verifying.files_done).toBeGreaterThanOrEqual(1);
    await sleep(2000);
    const done = await find(job.id);
    expect(done.status).toBe("done");
    expect(done.received).toBe(done.total);
    expect(done.files_done).toBe(done.files_total);

    const models = await api.models();
    expect(models.length).toBe(before + 1);
    const added = models.find((m) => m.id === "gemma-4-27b-it-gguf-q4_k_m")!;
    expect(added.origin).toBe("aiw");
    expect(added.removable).toBe(true);
    expect(added.runtime_compat.length).toBeGreaterThan(0);
    // The variant is now flagged as installed.
    const [detail] = await Promise.all([
      api.remoteModel("hf", "google/gemma-4-27b-it-GGUF"),
      vi.advanceTimersByTimeAsync(500),
    ]);
    expect(detail.variants.find((v) => v.id === "Q4_K_M")!.installed).toBe(true);
  });

  it("cancels a running job and clears finished ones", async () => {
    const job = await api.pullModel({ provider: "ollama", model: "qwen3:4b", variant: "4b" });
    await sleep(1000);
    expect((await find(job.id)).status).toBe("running");
    const cancelled = await api.cancelDownload(job.id);
    expect(cancelled.status).toBe("cancelled");
    await sleep(5000);
    expect((await find(job.id)).received).toBeLessThan(cancelled.total);
    await api.clearDownload(job.id);
    expect(await find(job.id)).toBeUndefined();
  });

  it("refuses to clear an active job", async () => {
    const job = await api.pullModel("gemma-4-27b");
    await expect(api.clearDownload(job.id)).rejects.toThrow();
    await api.cancelDownload(job.id);
  });

  it("runs at most two jobs at once and queues the rest", async () => {
    const a = await api.pullModel({ url: "https://example.org/a.gguf" });
    const b = await api.pullModel({ url: "https://example.org/b.gguf" });
    const c = await api.pullModel({ url: "https://example.org/c.gguf" });
    const list = await api.downloads();
    expect(list.filter((d) => d.status === "running")).toHaveLength(2);
    expect((await find(c.id)).status).toBe("queued");
    await api.cancelDownload(a.id);
    await api.cancelDownload(b.id);
    expect((await find(c.id)).status).toBe("running");
    await api.cancelDownload(c.id);
  });

  it("reports a gated repository without a token as an error right away", async () => {
    const job = await api.pullModel({ provider: "hf", model: "meta-llama/Llama-3.2-3B-Instruct", variant: "repo" });
    const d = await find(job.id);
    expect(d.status).toBe("error");
    expect(d.error).toMatch(/gated/);
  });

  it("surfaces a failing transfer as an error with a message", async () => {
    const job = await api.pullModel({ url: "https://example.org/fail.gguf" });
    await sleep(4000);
    const d = await find(job.id);
    expect(d.status).toBe("error");
    expect(d.error).toBeTruthy();
  });

  it("accepts the legacy {repo,file} form and the catalog id string", async () => {
    const legacy = await api.pullModel({ repo: "Qwen/Qwen3-4B-GGUF", file: "Qwen3-4B-Q4_K_M.gguf" });
    expect(legacy.provider).toBe("hf");
    expect(legacy.file).toBe("Qwen3-4B-Q4_K_M.gguf");
    await api.cancelDownload(legacy.id);
    await expect(api.pullModel("apple-fm-system")).rejects.toThrow(/sistema/);
    await expect(api.pullModel("qwen3-coder-480b")).rejects.toThrow();
  });

  it("deletes only removable models", async () => {
    const models = await api.models();
    const external = models.find((m) => !m.removable)!;
    await expect(api.deleteModel(external.id)).rejects.toThrow();
    const mine = models.find((m) => m.id === "qwen3-embedding-0.6b-q8_0")!;
    expect(mine.removable).toBe(true);
    await api.deleteModel(mine.id);
    expect((await api.models()).some((m) => m.id === mine.id)).toBe(false);
    await expect(api.deleteModel("does-not-exist")).rejects.toThrow();
  });
});

describe("other v0.4 methods", () => {
  const api = new MockTransport();

  it("round-trips policy and hooks", async () => {
    const { rules } = await api.policy();
    expect(rules.length).toBeGreaterThan(0);
    expect(rules.every((r) => ["allow", "ask", "deny"].includes(r.action))).toBe(true);
    const saved = await api.setPolicy([...rules, { tool: "web_fetch", pattern: "*.example.org", action: "deny" }]);
    expect(saved.rules).toHaveLength(rules.length + 1);
    expect((await api.policy()).rules.at(-1)!.tool).toBe("web_fetch");
    await api.setPolicy(rules);

    const { hooks } = await api.hooks();
    expect(hooks[0]).toMatchObject({
      event: expect.any(String),
      command: expect.any(String),
      timeout_s: expect.any(Number),
    });
    expect((await api.setHooks([])).hooks).toEqual([]);
    expect((await api.hooks()).hooks).toEqual([]);
    await api.setHooks(hooks);
  });

  it("renames, reads and deletes agents, profiles, sessions and workflows", async () => {
    const renamed = await api.renameSession("ses_pdf", "  Nuovo titolo ");
    expect(renamed.title).toBe("Nuovo titolo");
    expect((await api.getSession("ses_pdf")).title).toBe("Nuovo titolo");
    await expect(api.renameSession("ses_pdf", "  ")).rejects.toThrow();
    await expect(api.getSession("nope")).rejects.toThrow();

    // The model of one conversation: another profile, back to the agent's own, an unknown one refused.
    const other = (await api.profiles()).find((p) => p.id !== "default") ?? (await api.profiles())[0];
    expect((await api.setSessionProfile("ses_pdf", other.id)).profile).toBe(other.id);
    expect((await api.getSession("ses_pdf")).profile).toBe(other.id);
    expect((await api.setSessionProfile("ses_pdf", null)).profile).toBeUndefined();
    await expect(api.setSessionProfile("ses_pdf", "non-esiste")).rejects.toThrow();

    // Pinned and archived timestamps roundtrip and clear cleanly.
    expect((await api.patchSession("ses_pdf", { pinned: true })).pinned_at).toBeTruthy();
    expect((await api.getSession("ses_pdf")).pinned_at).toBeTruthy();
    expect((await api.patchSession("ses_pdf", { archived: true })).archived_at).toBeTruthy();
    const clearedFlags = await api.patchSession("ses_pdf", { pinned: false, archived: false });
    expect(clearedFlags.pinned_at).toBeUndefined();
    expect(clearedFlags.archived_at).toBeUndefined();

    await api.saveProfile({
      id: "p-tmp",
      name: "Temporaneo",
      runtime_id: "llama-server",
      model: "gemma-4-e4b-q4_k_m",
      params: {},
    });
    await api.saveAgent({
      id: "a-tmp",
      name: "Tmp",
      description: "",
      inference_profile: "p-tmp",
      system_prompt: "",
      tools: [],
      mode: "ask",
      sandbox: "read-only",
      max_turns: 5,
    });
    await expect(api.deleteProfile("p-tmp")).rejects.toThrow(/Tmp/);
    await api.deleteAgent("a-tmp");
    await api.deleteProfile("p-tmp");
    expect((await api.agents()).some((a) => a.id === "a-tmp")).toBe(false);
    expect((await api.profiles()).some((p) => p.id === "p-tmp")).toBe(false);

    await api.saveWorkflow({
      id: "wf-tmp",
      name: "Tmp",
      enabled: false,
      trigger: { kind: "manual" },
      inputs: {},
      steps: [],
    });
    await api.deleteWorkflow("wf-tmp");
    expect((await api.workflows()).some((w) => w.id === "wf-tmp")).toBe(false);
  });

  it("keeps remote agents like the engine: the token is masked and kept, and a team protects the agent", async () => {
    const demo = await api.remoteAgents();
    expect(demo[0]).toMatchObject({ id: "studio", token: SECRET_MASK });
    const base = { id: "tmp", name: "Tmp", url: "http://h:7777", token: "segreto", description: "" };
    await expect(api.saveRemoteAgent({ ...base, id: "a b" })).rejects.toMatchObject({ status: 400 });
    await expect(api.saveRemoteAgent({ ...base, id: "peer-x" })).rejects.toMatchObject({
      message: expect.stringContaining("riservati"),
    });
    await expect(api.saveRemoteAgent({ ...base, name: " " })).rejects.toMatchObject({
      message: "il nome dell'agente remoto è obbligatorio",
    });
    await expect(api.saveRemoteAgent({ ...base, url: "ftp://x" })).rejects.toMatchObject({
      message: expect.stringContaining("http(s)"),
    });
    const saved = await api.saveRemoteAgent(base);
    expect(saved.token).toBe(SECRET_MASK);
    // Sending the mask back keeps the stored token: nothing leaks, nothing is lost.
    await api.saveRemoteAgent({ ...saved, description: "nuova" });
    expect((await api.remoteAgents()).find((r) => r.id === "tmp")).toMatchObject({
      token: SECRET_MASK,
      description: "nuova",
    });

    await api.saveTeam({
      id: "t-rem",
      name: "Con remoto",
      description: "",
      strategy: "parallel",
      members: [{ agent: "remote:tmp", role: "" }],
    });
    await expect(api.deleteRemoteAgent("tmp")).rejects.toMatchObject({
      status: 409,
      message: expect.stringContaining("Con remoto"),
    });
    await api.deleteTeam("t-rem");
    await api.deleteRemoteAgent("tmp");
    await expect(api.deleteRemoteAgent("tmp")).rejects.toMatchObject({ status: 404 });
  });

  it("saves, validates and deletes teams like the engine, and protects the agents they use", async () => {
    const demo = await api.teams();
    expect(demo.map((t) => t.id)).toContain("revisione");
    const base = {
      id: "t-tmp",
      name: "Tmp",
      description: "",
      strategy: "pipeline" as const,
      members: [{ agent: "coder", role: "scrive" }],
    };
    await expect(api.saveTeam({ ...base, strategy: "coro" as never })).rejects.toMatchObject({
      status: 400,
      message: expect.stringContaining("strategia non valida"),
    });
    await expect(api.saveTeam({ ...base, members: [] })).rejects.toMatchObject({
      message: "un team ha da 1 a 8 membri",
    });
    await expect(api.saveTeam({ ...base, members: [base.members[0], base.members[0]] })).rejects.toMatchObject({
      message: expect.stringContaining("compare più volte"),
    });
    await expect(api.saveTeam({ ...base, members: [{ agent: "ghost", role: "" }] })).rejects.toMatchObject({
      message: "l'agente `ghost` non esiste",
    });
    await expect(api.saveTeam({ ...base, strategy: "supervisor" })).rejects.toMatchObject({
      message: expect.stringContaining("richiede un supervisore"),
    });
    await expect(api.saveTeam({ ...base, strategy: "supervisor", supervisor: "coder" })).rejects.toMatchObject({
      message: expect.stringContaining("non può essere anche un membro"),
    });
    await expect(api.saveTeam({ ...base, budget: { max_tokens: 0 } })).rejects.toMatchObject({
      message: expect.stringContaining("budget.max_tokens"),
    });
    await expect(api.saveTeam({ ...base, members: [{ agent: "remote:r1", role: "" }] })).resolves.toBeDefined();

    await api.saveTeam({ ...base, members: [{ agent: "browser", role: "" }] });
    await expect(api.deleteAgent("browser")).rejects.toMatchObject({
      status: 409,
      message: expect.stringMatching(/usato dai team: .*Tmp/),
    });
    await api.deleteTeam("t-tmp");
    await expect(api.deleteTeam("t-tmp")).rejects.toMatchObject({ status: 404 });
    expect((await api.teams()).some((t) => t.id === "t-tmp")).toBe(false);
  });

  it("saves, runs and compares evaluation suites like the engine does", async () => {
    const suite = {
      id: "ev-tmp",
      name: "Tmp",
      tasks: [{ id: "t", prompt: "crea note.md", graders: [{ kind: "file_exists", path: "note.md" }] }],
    };
    expect((await api.evalSuites()).some((s) => s.id === "esempio")).toBe(true);
    expect((await api.saveEvalSuite(suite)).id).toBe("ev-tmp");
    // Refused with the reason, as the server does.
    await expect(api.saveEvalSuite({ ...suite, tasks: [] })).rejects.toThrow(/almeno un task/);
    await expect(
      api.saveEvalSuite({ ...suite, tasks: [{ id: "t", prompt: "x", graders: [{ kind: "judge", criteria: " " }] }] }),
    ).rejects.toThrow(/criteri/);
    await expect(
      api.saveEvalSuite({ ...suite, tasks: [{ id: "t", prompt: "x", graders: [{ kind: "command", run: "ls" }] }] }),
    ).rejects.toThrow(/command/);
    await expect(api.saveEvalSuite({ ...suite, agent: "fantasma" })).rejects.toThrow(/fantasma/);

    vi.useFakeTimers();
    const started = await api.startEval("ev-tmp", { repeat: 2 });
    expect(started).toMatchObject({ status: "running", suite_id: "ev-tmp", repeat: 2 });
    await vi.advanceTimersByTimeAsync(3000);
    vi.useRealTimers();
    const done = await api.evalReport(started.id);
    expect(done.status).toBe("completed");
    expect(done.tasks).toHaveLength(2);
    expect(done.summary.total).toBe(2);
    expect((await api.evalReports())[0].id).toBe(started.id);
    await expect(api.startEval("ev-tmp", { repeat: 0 })).rejects.toThrow(/repeat/);
    await expect(api.startEval("ev-tmp", { profile: "fantasma" })).rejects.toThrow(/profilo/);
    await expect(api.startEval("nessuna")).rejects.toThrow(/non trovata/);
    await expect(api.evalReport("evr_none")).rejects.toThrow(/non trovato/);

    // B against A: the demo reports differ on one task.
    const c = await api.compareEvalReports("evr_demo_a", "evr_demo_b");
    expect(c.tasks.map((t) => t.task_id)).toEqual(["crea-nota", "riassunto", "json"]);
    expect(c.tasks[1]).toMatchObject({ pass_rate_delta: 1 });
    expect(c.pass_rate_delta).toBeCloseTo(1 / 3);
    expect(c.total_a.attempts).toBe(3);

    await api.deleteEvalSuite("ev-tmp");
    await expect(api.deleteEvalSuite("ev-tmp")).rejects.toThrow(/non trovata/);
  });

  it("proposes lessons after a thumbs down and writes them only when approved, like the engine does", async () => {
    const pending = await api.lessons("pending");
    expect(pending.length).toBeGreaterThan(0);
    expect(pending.every((l) => l.status === "pending")).toBe(true);
    expect((await api.lessons()).length).toBeGreaterThan(pending.length);

    // A thumbs down proposes a lesson (one waiting per session); a thumbs up does not.
    const before = (await api.lessons("pending")).filter((l) => l.session_id === "ses_ui").length;
    await api.setFeedback("ses_ui", "m1", 1);
    expect((await api.lessons("pending")).filter((l) => l.session_id === "ses_ui")).toHaveLength(before);
    await api.setFeedback("ses_ui", "m1", -1);
    await api.setFeedback("ses_ui", "m2", -1);
    const proposed = (await api.lessons("pending")).filter((l) => l.session_id === "ses_ui");
    expect(proposed).toHaveLength(Math.max(before, 1));

    // Approved with edits; deciding twice or editing to nothing is refused with the reason.
    const id = proposed[0].id;
    await expect(api.approveLesson(id, { title: " " })).rejects.toThrow(/vuoti/);
    const done = await api.approveLesson(id, { title: "Titolo nuovo", content: "Contenuto nuovo" });
    expect(done).toMatchObject({ status: "approved", title: "Titolo nuovo", content: "Contenuto nuovo" });
    expect(done.decided_at).toBeTruthy();
    await expect(api.approveLesson(id)).rejects.toThrow(/già stata approvata/);
    await expect(api.rejectLesson(id)).rejects.toThrow(/già stata/);
    expect((await api.lessons("pending")).some((l) => l.id === id)).toBe(false);

    const other = (await api.reflectSession("ses_cv")).id;
    expect((await api.rejectLesson(other)).status).toBe("rejected");
    await expect(api.rejectLesson("les_none")).rejects.toThrow(/non trovata/);
    await expect(api.reflectSession("ses_none")).rejects.toThrow(/non trovata/);
  });

  it("keeps proposals like the engine: filtered, approved into a new session once, dismissed, a briefing only read", async () => {
    await expect(api.proposals({ status: "boh" as never })).rejects.toThrow(/stato non valido/);
    await expect(api.proposals({ kind: "boh" as never })).rejects.toThrow(/tipo non valido/);
    const open = await api.proposals({ status: "open", kind: "proposal" });
    expect(open.length).toBeGreaterThanOrEqual(2);
    const [a, b] = open;
    const approved = await api.approveProposal(a.id, "Fai solo l'elenco");
    expect(approved.status).toBe("approved");
    expect(approved.run_id && approved.session_id).toBeTruthy();
    expect((await api.sessions()).some((s) => s.id === approved.session_id)).toBe(true);
    await expect(api.approveProposal(a.id)).rejects.toThrow(/non è più in attesa/);
    expect((await api.dismissProposal(b.id)).status).toBe("dismissed");
    await expect(api.dismissProposal(b.id)).rejects.toThrow(/non è più in attesa/);
    const briefing = (await api.proposals({ kind: "briefing" }))[0];
    await expect(api.approveProposal(briefing.id)).rejects.toThrow(/riepilogo/);
    await expect(api.approveProposal("prp_none")).rejects.toThrow(/non trovata/);
    expect((await api.proactiveStatus()).level).toBe("propose");
    expect((await api.proactiveTick()).outcome).toBe("nothing");
  });

  it("offers the calendar and mail tools only while their switch is on, and keeps the settings in a section of their own", async () => {
    const api = new MockTransport();
    const connector = async () => (await api.tools()).filter((t) => /^(calendar|mail)_/.test(t.name));
    expect((await connector()).map((t) => [t.name, t.risk, t.available])).toEqual([
      ["calendar_today", "read", false],
      ["calendar_upcoming", "read", false],
      ["mail_recent", "read", false],
      ["mail_search", "read", false],
    ]);
    expect((await connector())[0].unavailable_reason).toMatch(/Calendario e posta/);
    const schema = (await api.config()).schema.properties;
    expect(schema["connectors.calendar.enabled"].default).toBe(false);
    expect(schema["connectors.mail.sources"].type).toBe("array");
    await api.setConfig("global", "connectors.calendar.enabled", true);
    await api.setConfig("global", "connectors.calendar.sources", ["~/Calendari/lavoro.ics"]);
    const after = await connector();
    expect(after.filter((t) => t.available).map((t) => t.name)).toEqual(["calendar_today", "calendar_upcoming"]);
    expect((await api.config()).effective["connectors.calendar.sources"]).toEqual(["~/Calendari/lavoro.ics"]);
    await api.setConfig("global", "connectors.calendar.enabled", null);
    await api.setConfig("global", "connectors.calendar.sources", null);
  });

  it("offers web_search, hides it when the provider is off and never returns the Brave key", async () => {
    const api = new MockTransport();
    const search = async () => (await api.tools()).find((t) => t.name === "web_search")!;
    expect(await search()).toMatchObject({ risk: "network", available: true });
    const schema = (await api.config()).schema.properties;
    expect(schema["search.provider"].enum).toEqual(["auto", "off", "searxng", "brave", "duckduckgo"]);
    expect(schema["search.provider"].default).toBe("auto");
    expect(schema["search.brave_api_key"].secret).toBe(true);
    await api.setConfig("global", "search.provider", "off");
    expect(await search()).toMatchObject({ available: false });
    expect((await search()).unavailable_reason).toMatch(/Ricerca web/);
    await api.setConfig("global", "search.provider", null);
    expect((await search()).available).toBe(true);

    const view = await api.setConfig("global", "search.brave_api_key", "chiave-segreta");
    expect(JSON.stringify(view)).not.toContain("chiave-segreta");
    expect(view.effective["search.brave_api_key"]).toBe(SECRET_MASK);
    // Sending the mask back keeps the stored key.
    await api.setConfig("global", "search.brave_api_key", SECRET_MASK);
    expect((await api.config()).effective["search.brave_api_key"]).toBe(SECRET_MASK);
    await api.setConfig("global", "search.brave_api_key", null);
    expect((await api.config()).effective["search.brave_api_key"]).toBe("");
  });

  it("answers the background check like the engine and keeps the phone side in step with the settings", async () => {
    const api = new MockTransport();
    // The demo runs on a computer: no background jobs, no notification permission.
    expect(await api.backgroundStatus()).toMatchObject({
      platform: "desktop",
      supported: false,
      notifications: "unsupported",
      scheduled: false,
    });
    api.phone = "android";
    expect(await api.backgroundStatus()).toMatchObject({
      platform: "android",
      supported: true,
      notifications: "not_determined",
      scheduled: false,
    });
    expect((await api.backgroundConfigure()).scheduled).toBe(true);
    expect((await api.backgroundRequestNotifications()).notifications).toBe("granted");
    expect((await api.backgroundCheckNow()).platform).toBe("android");

    const quiet = await api.proactiveBackgroundTick({ reason: "interval" });
    expect(quiet).toMatchObject({ outcome: "nothing", model_step: "not_needed", new_proposals: 0, timed_out: false });
    expect(quiet.briefing).toBeUndefined();
    expect((await api.proactiveBackgroundTick({ reason: "briefing" })).briefing).toMatch(/Buongiorno/);

    await api.setConfig("global", "proactive.level", "off");
    const off = await api.proactiveBackgroundTick({ reason: "shortcut" });
    expect(off).toMatchObject({ outcome: "skipped", model_step: "skipped", reason: "shortcut" });
    expect(off.skipped_reason).toMatch(/spento/);
    expect((await api.backgroundConfigure()).scheduled).toBe(false);
    await api.setConfig("global", "proactive.level", null);
  });

  it("keeps memories like the engine: validated, deduplicated, searched, forgotten and restored, proposals approved or dropped", async () => {
    const all = await api.memories();
    expect(all.some((m) => m.status === "forgotten")).toBe(false);
    expect(all[0].pinned).toBe(true);
    expect(new Set(all.map((m) => m.kind)).size).toBe(5);
    expect(all.some((m) => m.status === "proposed")).toBe(true);

    await expect(api.createMemory({ text: "  " })).rejects.toThrow(/vuoto/);
    await expect(api.createMemory({ text: "x", kind: "boh" as never })).rejects.toThrow(/tipo di ricordo/);
    await expect(api.createMemory({ text: "x".repeat(1001) })).rejects.toThrow(/troppo lungo/);
    await expect(api.memories({ status: "boh" as never })).rejects.toThrow(/stato non valido/);
    await expect(api.updateMemory("mem_none", { text: "x" })).rejects.toThrow(/non trovato/);

    const a = await api.createMemory({ text: "Ho   due gatti", kind: "about_you" });
    expect(a).toMatchObject({ text: "Ho due gatti", status: "active", scope: "all", pinned: false });
    expect((await api.createMemory({ text: "ho DUE gatti" })).id).toBe(a.id);

    const found = await api.memories({ q: "gatt" });
    expect(found.map((m) => m.id)).toEqual([a.id]);
    expect(found[0].score).toBeGreaterThan(0);
    expect((await api.memories({ q: "caffe" }))[0].text).toMatch(/caffè/);
    expect(await api.memories({ q: "zebra" })).toEqual([]);

    const u = await api.updateMemory(a.id, { text: "Ho tre gatti", pinned: true });
    expect(u).toMatchObject({ text: "Ho tre gatti", pinned: true });
    await expect(api.updateMemory(a.id, { kind: "boh" as never })).rejects.toThrow(/tipo/);

    expect((await api.forgetMemory(a.id)).status).toBe("forgotten");
    await expect(api.forgetMemory(a.id)).rejects.toThrow(/non è attivo/);
    expect((await api.memories()).some((m) => m.id === a.id)).toBe(false);
    expect((await api.memories({ status: "forgotten" })).map((m) => m.id)).toContain(a.id);
    expect((await api.restoreMemory(a.id)).status).toBe("active");
    await expect(api.restoreMemory(a.id)).rejects.toThrow(/non è dimenticato/);

    const proposed = (await api.memories({ status: "proposed" }))[0];
    await expect(api.approveMemory(a.id)).rejects.toThrow(/in attesa/);
    expect((await api.approveMemory(proposed.id)).status).toBe("active");
    const guess = await api.createMemory({ text: "Qualcosa di nuovo" });
    await api.forgetMemory(guess.id);
    await expect(api.rejectMemory(guess.id)).rejects.toThrow(/in attesa/);

    await api.deleteMemory(a.id);
    await expect(api.deleteMemory(a.id)).rejects.toThrow(/non trovato/);
    const { deleted } = await api.deleteAllMemories();
    expect(deleted).toBeGreaterThan(3);
    expect(await api.memories({ status: "all" })).toEqual([]);
  });

  it("runs the Insegnante: saves memories through tool calls and announces each change", async () => {
    const session = await api.createSession({ agent_id: "teacher" });
    const before = (await api.memories()).length;
    const events: { type: string; name?: string }[] = [];
    const { run_id } = await api.startRun(session.id, "Mi chiamo Giulia e preferisco risposte brevi.");
    await new Promise<void>((done) => {
      const stop = api.subscribeRun(run_id, (e) => {
        events.push(e as { type: string; name?: string });
        if (e.type === "RUN_FINISHED") {
          stop();
          done();
        }
      });
    });
    expect(events.some((e) => e.type === "CUSTOM" && e.name === "aiw.memory")).toBe(true);
    expect(events.some((e) => e.type === "TOOL_CALL_START")).toBe(true);
    expect((await api.memories()).length).toBeGreaterThan(before);
  });

  it("optimizes a prompt in the background and applies a variant only on request, like the engine does", async () => {
    await expect(api.startPromptOptimization("esempio", { agent: "fantasma" })).rejects.toThrow(/non trovato/);
    await expect(api.startPromptOptimization("nessuna", { agent: "operator" })).rejects.toThrow(/non trovata/);
    await expect(api.startPromptOptimization("esempio", { agent: "operator", variants: 6 })).rejects.toThrow(
      /variants/,
    );
    await expect(api.startPromptOptimization("esempio", { agent: "operator", repeat: 0 })).rejects.toThrow(/repeat/);

    const promptBefore = (await api.agents()).find((a) => a.id === "operator")!.system_prompt;
    vi.useFakeTimers();
    const started = await api.startPromptOptimization("esempio", { agent: "operator", variants: 2 });
    expect(started).toMatchObject({
      status: "running",
      suite_id: "esempio",
      agent_id: "operator",
      base_prompt: promptBefore,
    });
    await expect(api.applyPromptOptimization(started.id, 0)).rejects.toThrow(/in corso/);
    await vi.advanceTimersByTimeAsync(4000);
    vi.useRealTimers();
    const done = await api.promptOptimization(started.id);
    expect(done.status).toBe("done");
    expect(done.variants).toHaveLength(2);
    expect(done.best).toBe(1);
    expect(done.variants[1].diff).toContain("+");
    expect((await api.promptOptimizations())[0].id).toBe(started.id);
    // Not applied by itself.
    expect((await api.agents()).find((a) => a.id === "operator")!.system_prompt).toBe(promptBefore);

    await expect(api.applyPromptOptimization(started.id, 7)).rejects.toThrow(/non esiste/);
    const applied = await api.applyPromptOptimization(started.id, 1);
    expect(applied).toMatchObject({ status: "applied", applied: 1 });
    expect((await api.agents()).find((a) => a.id === "operator")!.system_prompt).toBe(done.variants[1].prompt);
    await expect(api.applyPromptOptimization(started.id, 1)).rejects.toThrow(/già stata applicata/);
    await expect(api.promptOptimization("opt_none")).rejects.toThrow(/non trovata/);

    // The demo has one result where nothing wins: no `best`, so nothing to propose.
    const none = (await api.promptOptimizations()).find((o) => o.id === "opt_demo_none")!;
    expect(none.best).toBeUndefined();
  });

  it("re-detects runtimes", async () => {
    vi.useFakeTimers();
    const p = api.refreshRuntimes();
    await vi.advanceTimersByTimeAsync(1000);
    expect((await p).length).toBeGreaterThan(5);
    vi.useRealTimers();
  });
});

// What the mockup shows of the backend fixes of v0.4 (crates/aiw-core/src/api.rs, aiw-engine).
describe("backend fixes in the demo", () => {
  it("lists the tools of the agent loop as internal, always on, and refuses to switch them (400)", async () => {
    const api = new MockTransport();
    const internal = (await api.tools()).filter((t) => t.source === "internal");
    expect(internal.map((t) => t.name).sort()).toEqual([
      "agent",
      "code",
      "handoff",
      "kb_search",
      "memory_forget",
      "memory_save",
      "memory_search",
      "memory_update",
      "render_ui",
      "skill",
      "team_state",
      "todo",
    ]);
    expect(internal.every((t) => t.enabled && t.available && t.risk === "read")).toBe(true);
    await expect(api.setToolEnabled("todo", false)).rejects.toMatchObject({
      status: 400,
      message: expect.stringContaining("strumento interno"),
    });
    await expect(api.setToolEnabled("nope", false)).rejects.toMatchObject({ status: 404 });
    await api.setToolEnabled("shell", false);
    await api.setToolEnabled("shell", true);
  });

  it("supports reconnection, sign-in, prompts and questions of MCP servers", async () => {
    const api = new MockTransport();
    const list = await api.mcpServers();
    const pg = list.find((s) => s.name === "postgres")!;
    const notes = list.find((s) => s.name === "appunti")!;
    expect([pg.status, notes.status]).toEqual(["unreachable", "auth_required"]);
    expect(list.find((s) => s.name === "github")!.capabilities).toEqual({
      tools: true,
      resources: false,
      prompts: true,
    });
    expect((await api.reconnectMcpServer(pg.id)).status).toBe("connected");
    await expect(api.reconnectMcpServer("nope")).rejects.toMatchObject({ status: 404 });
    expect(await api.mcpOAuthStart(notes.id)).toEqual({ authorization_url: "" });
    const after = (await api.mcpServers()).find((s) => s.name === "appunti")!;
    expect([after.status, after.signed_in]).toEqual(["connected", true]);
    await api.mcpOAuthSignout(notes.id);
    expect((await api.mcpServers()).find((s) => s.name === "appunti")!.signed_in).toBe(false);
    await expect(api.mcpOAuthStart("mcp_fs")).rejects.toMatchObject({ status: 400 });
    const prompts = await api.mcpPrompts();
    expect(prompts[0]).toMatchObject({ server: "github", name: "rivedi_pr" });
    expect((await api.mcpPromptGet("mcp_gh", "rivedi_pr", { numero: "42" })).text).toContain("#42");
    await expect(api.mcpPromptGet("mcp_gh", "rivedi_pr", {})).rejects.toMatchObject({ status: 400 });
    expect(await api.mcpElicitations()).toEqual([]);
  });

  it("masks the secrets of MCP servers and keeps the stored value when the mask comes back", async () => {
    const api = new MockTransport();
    const gh = (await api.mcpServers()).find((s) => s.name === "github")!;
    expect(gh.headers).toEqual({ Authorization: "••••••" });
    const pg = (await api.mcpServers()).find((s) => s.name === "postgres")!;
    expect(pg.env).toEqual({ PGPASSWORD: "••••••" });
    const fs = (await api.mcpServers()).find((s) => s.name === "filesystem")!;
    expect(fs.env).toEqual({ LOG_LEVEL: "info" });
    // Saved back unchanged (and with an added header): the stored token survives, the new header is kept.
    const saved = await api.saveMcpServer({ ...gh, headers: { ...gh.headers, Accept: "application/json" } });
    expect(saved.headers).toEqual({ Authorization: "••••••", Accept: "application/json" });
    // Changed: the new value replaces the stored one (and is hidden again on the way out).
    const changed = await api.saveMcpServer({ ...gh, headers: { Authorization: "Bearer nuovo" } });
    expect(changed.headers).toEqual({ Authorization: "••••••" });
    // A mask with nothing behind it is dropped.
    const fresh = await api.saveMcpServer({
      name: "x",
      transport: "http",
      url: "http://127.0.0.1:1/mcp",
      headers: { "X-Token": "••••••" },
    });
    expect(fresh.headers).toEqual({});
  });

  it("validates an MCP server like the engine", async () => {
    const api = new MockTransport();
    await expect(api.saveMcpServer({ name: " ", transport: "stdio", command: "npx" })).rejects.toMatchObject({
      status: 400,
      message: "serve un nome",
    });
    await expect(api.saveMcpServer({ name: "a", transport: "stdio" })).rejects.toMatchObject({
      message: "un server MCP stdio richiede il comando da avviare",
    });
    await expect(api.saveMcpServer({ name: "a", transport: "http" })).rejects.toMatchObject({
      message: "un server MCP http richiede l'indirizzo (url)",
    });
    await expect(api.saveMcpServer({ name: "a", transport: "http", url: "ftp://x" })).rejects.toMatchObject({
      message: expect.stringContaining("indirizzo MCP non valido: ftp://x"),
    });
    await expect(api.saveMcpServer({ name: "a", transport: "ws" as never })).rejects.toMatchObject({
      message: expect.stringContaining("non valido: usa stdio o http"),
    });
  });

  it("validates an agent like the engine", async () => {
    const api = new MockTransport();
    const base = (await api.agents())[0];
    await expect(api.saveAgent({ ...base, max_turns: 0 })).rejects.toMatchObject({
      status: 400,
      message: "max_turns deve essere almeno 1",
    });
    await expect(api.saveAgent({ ...base, inference_profile: "ghost" })).rejects.toMatchObject({
      message: "il profilo di inferenza `ghost` non esiste",
    });
    await expect(api.saveAgent({ ...base, tools: ["read_file", "writ_file", "ghost"] })).rejects.toMatchObject({
      message: expect.stringContaining("strumenti sconosciuti: writ_file, ghost"),
    });
    await expect(
      api.saveAgent({ ...base, tools: ["*", "mcp__x__y", "todo", "render_ui", "code"] }),
    ).resolves.toBeDefined();
  });

  it("answers 404 for a session that is gone", async () => {
    const api = new MockTransport();
    const s = await api.createSession({ agent_id: "operator" });
    await expect(api.messages(s.id)).resolves.toEqual([]);
    await api.deleteSession(s.id);
    await expect(api.messages(s.id)).rejects.toMatchObject({ status: 404 });
    await expect(api.activeRun(s.id)).rejects.toMatchObject({ status: 404 });
    await expect(api.startRun(s.id, "ciao")).rejects.toMatchObject({ status: 404 });
    await expect(api.deleteSession(s.id)).rejects.toMatchObject({ status: 404 });
    await expect(api.removeMcpServer("nope")).rejects.toMatchObject({ status: 404 });
  });

  it("takes the reasoning of a run and keeps it optional", async () => {
    const api = new MockTransport();
    const s = await api.createSession({ agent_id: "operator" });
    const a = await api.startRun(s.id, "uno", undefined, "deep");
    const b = await api.startRun(s.id, "due");
    expect(api.runThinking).toEqual([
      { runId: a.run_id, thinking: "deep" },
      { runId: b.run_id, thinking: undefined },
    ]);
  });

  it("persists, validates, branches, and clears session inference_overrides and system_prompt", async () => {
    const api = new MockTransport();
    const s = await api.createSession({ agent_id: "operator" });
    await expect(api.patchSession(s.id, { inference_overrides: { temperature: 2.5 } })).rejects.toMatchObject({
      status: 400,
    });
    await expect(api.patchSession(s.id, { inference_overrides: { top_p: 1.5 } })).rejects.toMatchObject({
      status: 400,
    });
    await expect(api.patchSession(s.id, { inference_overrides: { max_tokens: 0 } })).rejects.toMatchObject({
      status: 400,
    });
    await expect(api.patchSession(s.id, { inference_overrides: { context: -1 } })).rejects.toMatchObject({
      status: 400,
    });

    const patched = await api.patchSession(s.id, {
      mode: "auto",
      inference_overrides: { temperature: 0.3, top_p: 0.9, max_tokens: 4096, context: 32768 },
      system_prompt: "Rispondi in modo conciso.",
    });
    expect(patched.mode).toBe("auto");
    expect(patched.inference_overrides).toEqual({ temperature: 0.3, top_p: 0.9, max_tokens: 4096, context: 32768 });
    expect(patched.system_prompt).toBe("Rispondi in modo conciso.");

    const branch = await api.branchSession(s.id);
    expect(branch.mode).toBe("auto");
    expect(branch.inference_overrides).toEqual({ temperature: 0.3, top_p: 0.9, max_tokens: 4096, context: 32768 });
    expect(branch.system_prompt).toBe("Rispondi in modo conciso.");

    const reset = await api.patchSession(s.id, { mode: null, inference_overrides: null, system_prompt: null });
    expect(reset.mode).toBeUndefined();
    expect(reset.inference_overrides).toBeUndefined();
    expect(reset.system_prompt).toBeUndefined();
  });

  it("takes the web_search override of a run and keeps it optional", async () => {
    const api = new MockTransport();
    const s = await api.createSession({ agent_id: "operator" });
    const a = await api.startRun(s.id, "uno", undefined, undefined, [], undefined, "on");
    const b = await api.startRun(s.id, "due", undefined, undefined, [], undefined, "off");
    const c = await api.startRun(s.id, "tre");
    expect(api.runWebSearch).toEqual([
      { runId: a.run_id, webSearch: "on" },
      { runId: b.run_id, webSearch: "off" },
      { runId: c.run_id, webSearch: undefined },
    ]);
  });

  it("keeps attachments in memory and refuses what the backend refuses", async () => {
    const api = new MockTransport();
    const s = await api.createSession({ agent_id: "operator" });
    const png = btoa("\x89PNG....");
    const { run_id } = await api.startRun(s.id, "", undefined, undefined, [
      { name: "../foto.png", mime: "image/png", data: png },
      { name: "note.md", mime: "", data: btoa("# Ciao") },
    ]);
    expect(run_id).toMatch(/^run_/);
    const [m] = await api.messages(s.id);
    expect(m.content).toBe("");
    expect(m.attachments).toMatchObject([
      { name: "foto.png", mime: "image/png", kind: "image" },
      { name: "note.md", kind: "text", size: 6 },
    ]);
    expect(JSON.stringify(m)).not.toContain(png);
    expect(await api.getAttachment(s.id, m.attachments![0].id)).toEqual({
      name: "foto.png",
      mime: "image/png",
      data: png,
    });
    expect((await api.sessions()).find((x) => x.id === s.id)?.title).toBe("foto.png");
    await expect(api.getAttachment(s.id, "att_none")).rejects.toMatchObject({ status: 404 });
    // limits and empty messages
    const many = Array.from({ length: 9 }, (_, i) => ({ name: `${i}.txt`, mime: "", data: btoa("x") }));
    await expect(api.startRun(s.id, "ciao", undefined, undefined, many)).rejects.toMatchObject({
      status: 400,
      message: expect.stringContaining("al massimo 8 file"),
    });
    const big = btoa("a".repeat(10 * 1024 * 1024 + 1));
    await expect(
      api.startRun(s.id, "ciao", undefined, undefined, [{ name: "grande.txt", mime: "", data: big }]),
    ).rejects.toMatchObject({ status: 400 });
    await expect(api.startRun(s.id, "  ")).rejects.toMatchObject({ status: 400 });
    await api.deleteSession(s.id);
    await expect(api.getAttachment(s.id, m.attachments![0].id)).rejects.toMatchObject({ status: 404 });
  });

  it("keeps one rating per reply, like the engine", async () => {
    const api = new MockTransport();
    const msgs = await api.messages("ses_bug");
    const answer = msgs.find((m) => m.role === "assistant")!;
    const first = await api.setFeedback("ses_bug", answer.id, -1, "  troppo lunga  ");
    expect(first).toMatchObject({ session_id: "ses_bug", message_id: answer.id, rating: -1, note: "troppo lunga" });
    const second = await api.setFeedback("ses_bug", answer.id, 1);
    expect(second.id).toBe(first.id);
    expect(second.note).toBeUndefined();
    expect(await api.sessionFeedback("ses_bug")).toEqual([second]);
    await expect(api.setFeedback("ses_bug", msgs.find((m) => m.role === "user")!.id, 1)).rejects.toMatchObject({
      status: 400,
    });
    await expect(api.setFeedback("ses_bug", answer.id, 2 as never)).rejects.toMatchObject({ status: 400 });
    await expect(api.setFeedback("ses_bug", answer.id, -1, "x".repeat(2001))).rejects.toMatchObject({ status: 400 });
    await expect(api.setFeedback("ses_none", answer.id, 1)).rejects.toMatchObject({ status: 404 });
    await api.deleteFeedback("ses_bug", answer.id);
    await api.deleteFeedback("ses_bug", answer.id);
    expect(await api.sessionFeedback("ses_bug")).toEqual([]);
    await expect(api.sessionFeedback("ses_none")).rejects.toMatchObject({ status: 404 });
  });

  it("has a session whose history ends with the persisted run error", async () => {
    const api = new MockTransport();
    const msgs = await api.messages("ses_bug");
    const last = msgs[msgs.length - 1];
    expect(last).toMatchObject({ role: "system", name: "aiw.run_error" });
    expect(last.content).toMatch(/^Errore del runtime: /);
    expect((await api.sessions()).find((s) => s.id === "ses_bug")?.last_status).toBe("failed");
  });
});

describe("the scripted browser run", () => {
  it("sends one aiw.image (a PNG, base64 without prefix) for the screenshot tool, before its result", async () => {
    vi.useFakeTimers();
    try {
      const api = new MockTransport();
      const { run_id } = await api.startRun("ses_cv", "Apri la pagina dei preventivi");
      const events: import("../types").AgEvent[] = [];
      api.subscribeRun(run_id, (e) => events.push(e));
      await vi.advanceTimersByTimeAsync(20_000);
      expect(events.at(-1)?.type).toBe("RUN_FINISHED");
      const images = events.filter((e) => e.type === "CUSTOM" && e.name === "aiw.image");
      expect(images).toHaveLength(1);
      const v = (images[0] as { value: { toolCallId: string; mime: string; data: string } }).value;
      expect(v.mime).toBe("image/png");
      expect(v.data.startsWith("data:")).toBe(false);
      expect([...atob(v.data).slice(0, 8)].map((c) => c.charCodeAt(0).toString(16).padStart(2, "0")).join("")).toBe(
        "89504e470d0a1a0a",
      );
      const start = events.findIndex((e) => e.type === "TOOL_CALL_START" && e.toolCallId === v.toolCallId);
      const result = events.findIndex((e) => e.type === "TOOL_CALL_RESULT" && e.toolCallId === v.toolCallId);
      const at = events.indexOf(images[0]);
      expect(start).toBeLessThan(at);
      expect(at).toBeLessThan(result);
      expect(events.find((e) => e.type === "TOOL_CALL_START" && e.toolCallId === v.toolCallId)).toMatchObject({
        toolCallName: "browser_screenshot",
      });
    } finally {
      vi.useRealTimers();
    }
  });

  it("lists the screenshots of a session's runs, and nothing for another session or an unknown one", async () => {
    vi.useFakeTimers();
    try {
      const api = new MockTransport();
      expect(await api.sessionImages("ses_cv")).toEqual([]);
      const { run_id } = await api.startRun("ses_cv", "Apri la pagina dei preventivi");
      await vi.advanceTimersByTimeAsync(20_000);
      const images = await api.sessionImages("ses_cv");
      expect(images).toHaveLength(1);
      expect(images[0]).toMatchObject({ run_id, mime: "image/png" });
      expect(images[0].toolCallId).toMatch(/^call/);
      expect(images[0].data.startsWith("data:")).toBe(false);
      expect(await api.sessionImages("ses_pdf")).toEqual([]);
      await expect(api.sessionImages("ses_none")).rejects.toMatchObject({ status: 404 });
    } finally {
      vi.useRealTimers();
    }
  });

  it("leaves the other agents' scripted run without screenshots", async () => {
    vi.useFakeTimers();
    try {
      const api = new MockTransport();
      const { run_id } = await api.startRun("ses_pdf", "Ordina i PDF");
      const events: import("../types").AgEvent[] = [];
      api.subscribeRun(run_id, (e) => events.push(e));
      await vi.advanceTimersByTimeAsync(2_000);
      expect(events.some((e) => e.type === "CUSTOM" && e.name === "aiw.image")).toBe(false);
      expect(events.some((e) => e.type === "TOOL_CALL_START")).toBe(true);
    } finally {
      vi.useRealTimers();
    }
  });
});

describe("direct URL downloads", () => {
  it("land in a folder of their own per URL: url/<host>[_<port>]/<name>-<hash>/<file>", () => {
    const a = urlDest("https://modelli.example.org/m/qwen3-4b-Q4_K_M.gguf", "qwen3-4b-Q4_K_M.gguf");
    const b = urlDest("https://modelli.example.org/altro/qwen3-4b-Q4_K_M.gguf", "qwen3-4b-Q4_K_M.gguf");
    expect(a).toMatch(
      /^~\/\.aiw\/models\/url\/modelli\.example\.org\/qwen3-4b-Q4_K_M-[0-9a-f]{8}\/qwen3-4b-Q4_K_M\.gguf$/,
    );
    expect(a).not.toBe(b);
    expect(urlDest("http://192.168.1.5:8080/x/m.gguf", "m.gguf")).toMatch(
      /\/url\/192\.168\.1\.5_8080\/m-[0-9a-f]{8}\/m\.gguf$/,
    );
  });
});

describe("voice mode (demo)", () => {
  it("reports an available backend with the voice settings", async () => {
    const api = new MockTransport();
    const v = await api.voice();
    expect(v.available).toBe(true);
    expect(v.runtime).toBe("whisper-server");
    expect(v.models).toContain("ggml-large-v3-turbo-q5_0");
    expect(v.language).toBe("it");
    const view = await api.config();
    expect(Object.keys(view.schema.properties).filter((k) => k.startsWith("voice."))).toEqual([
      "voice.language",
      "voice.stt_runtime",
      "voice.stt_model",
      "voice.tts_voice",
      "voice.tts.engine",
      "voice.tts.voice",
      "voice.tts.speed",
      "voice.tts.server_url",
      "voice.tts.server_model",
    ]);
  });

  it("offers the interface mode, simple by default, and saves a change in a layer", async () => {
    const api = new MockTransport();
    const view = await api.config();
    expect(view.schema.properties["ui.mode"]).toMatchObject({
      enum: ["simple", "developer"],
      default: "simple",
      title: "Modalità dell'interfaccia",
    });
    expect(view.effective["ui.mode"] ?? view.schema.properties["ui.mode"].default).toBe("simple");
    expect((await api.setConfig("global", "ui.mode", "developer")).effective["ui.mode"]).toBe("developer");
    expect((await api.setConfig("global", "ui.mode", null)).effective["ui.mode"]).toBe("simple");
  });

  it("transcribes with a plausible sentence per request and the duration of the audio", async () => {
    vi.useFakeTimers();
    try {
      const api = new MockTransport();
      const wav = new Blob([new Uint8Array(44 + 32_000)], { type: "audio/wav" });
      const first = api.transcribe(wav);
      await vi.advanceTimersByTimeAsync(700);
      const a = await first;
      expect(a.text).not.toBe("");
      expect(a.duration_ms).toBe(1000);
      const second = api.transcribe(wav);
      await vi.advanceTimersByTimeAsync(700);
      expect((await second).text).not.toBe(a.text);
    } finally {
      vi.useRealTimers();
    }
  });

  it("keeps the speech models and runtime out of the chat profiles' choices (they are listed as models)", async () => {
    const api = new MockTransport();
    const whisper = (await api.models()).find((m) => m.id === "ggml-large-v3-turbo-q5_0")!;
    expect(whisper.capabilities).toEqual(["stt"]);
    expect(whisper.runtime_compat.map((c) => c.id)).toEqual(["whisper-server"]);
  });
});

describe("runtime installation (demo)", () => {
  it("shows the plan, installs by itself and leaves the runtime ready", async () => {
    vi.useFakeTimers();
    try {
      const api = new MockTransport();
      const plan = await api.runtimeInstallPlan("vllm");
      expect(plan.automatic).toBe(true);
      expect(plan.steps.length).toBe(2);
      expect(await api.runtimeInstall("vllm")).toBeNull();
      const job = await api.installRuntime("vllm");
      expect(job.state).toBe("running");
      await vi.advanceTimersByTimeAsync(2000);
      const done = await api.runtimeInstall("vllm");
      expect(done?.state).toBe("done");
      expect(done?.log.at(-1)).toContain("completata");
      expect((await api.runtimes()).find((r) => r.id === "vllm")?.status).toBe("available");
    } finally {
      vi.useRealTimers();
    }
  });

  it("refuses runtimes that are installed by hand, and unknown ones", async () => {
    const api = new MockTransport();
    expect((await api.runtimeInstallPlan("lmstudio")).automatic).toBe(false);
    await expect(api.installRuntime("lmstudio")).rejects.toThrow(/manuale/);
    await expect(api.installRuntime("nope")).rejects.toThrow(/non trovato/);
  });
});

describe("updates (demo)", () => {
  it("checks, downloads with progress, then hands the installer over", async () => {
    vi.useFakeTimers();
    try {
      const api = new MockTransport();
      const first = await api.updateStatus();
      expect(first.state).toBe("idle");
      expect(first.available ?? null).toBeNull();
      await expect(api.downloadUpdate()).rejects.toThrow(/controlla prima/);
      await expect(api.installUpdate()).rejects.toThrow(/verificato/);
      const check = api.checkUpdate();
      await vi.advanceTimersByTimeAsync(700);
      const found = await check;
      expect(found.available?.version).toBe("0.5.0-beta.3");
      expect(found.checked_at).toBeTruthy();
      expect((await api.downloadUpdate()).state).toBe("downloading");
      await vi.advanceTimersByTimeAsync(2500);
      const ready = await api.updateStatus();
      expect(ready.state).toBe("ready");
      expect(ready.received).toBe(ready.total);
      expect(ready.file).toContain("0.5.0-beta.3");
      expect((await api.installUpdate()).message).toMatch(/Applicazioni/);
    } finally {
      vi.useRealTimers();
    }
  });

  it("lists the update settings in the demo configuration", async () => {
    const view = await new MockTransport().config();
    expect(view.schema.properties["update.channel"].enum).toEqual(["auto", "stable", "beta", "alpha"]);
    expect(view.effective["update.auto_check"]).toBe(true);
    expect(view.effective["update.auto_download"]).toBe(false);
  });
});

describe("fine-tuning", () => {
  let api: MockTransport;
  beforeEach(() => {
    vi.useFakeTimers();
    api = new MockTransport();
  });
  afterEach(() => vi.useRealTimers());

  const sleep = async (ms: number) => void (await vi.advanceTimersByTimeAsync(ms));

  it("explains the device and refuses a dataset with too few examples", async () => {
    const d = await api.trainDoctor();
    expect(d.trainers.map((t) => t.id)).toEqual(["mlx-lm-lora", "trl", "unsloth"]);
    await expect(api.buildDataset({ method: "sft", agent: "planner" })).rejects.toThrow(
      /almeno 10 esempi.*ne ho trovati 3/,
    );
    await expect(api.buildDataset({ method: "sft", sources: ["eval"] })).rejects.toThrow(/report di valutazione/);
    await expect(api.buildDataset({ method: "sft", sources: ["boh"] })).rejects.toThrow(/sorgente/);
    const ds = await api.buildDataset({ method: "sft", name: "Nuovo" });
    expect(ds.examples).toBe(ds.train + ds.valid);
    expect((await api.datasets())[0].id).toBe(ds.id);
    await api.deleteDataset(ds.id);
    await expect(api.deleteDataset(ds.id)).rejects.toThrow(/non trovato/);
  });

  it("serves the router statistics of the candidates and refuses wrong ones", async () => {
    const base = (await api.agents()).find((a) => a.id === "operator")!;
    await expect(api.saveAgent({ ...base, candidate_profiles: ["balanced", "balanced"] })).rejects.toThrow(/due volte/);
    await expect(api.saveAgent({ ...base, candidate_profiles: ["fantasma"] })).rejects.toThrow(/non esiste/);
    await api.saveAgent({ ...base, candidate_profiles: ["balanced", "fast-local"] });
    const stats = await api.agentRouting("operator");
    expect(stats.candidates).toEqual([
      { profile: "balanced", n: 12, reward_sum: 9, mean: 0.75 },
      { profile: "fast-local", n: 0, reward_sum: 0 },
    ]);
    await api.resetAgentRouting("operator");
    expect((await api.agentRouting("operator")).candidates[0]).toMatchObject({ n: 0 });
    await expect(api.agentRouting("nessuno")).rejects.toThrow(/non trovato/);
    await api.saveAgent(base);
  });

  it("builds a GRPO dataset from the prompts of a suite", async () => {
    await expect(api.buildDataset({ method: "grpo" })).rejects.toThrow(/suite/);
    await expect(api.buildDataset({ method: "grpo", suite: "esempio" })).rejects.toThrow(/ne ho trovati 5.*repeat/);
    const ds = await api.buildDataset({ method: "grpo", suite: "esempio", repeat: 2 });
    expect([ds.examples, ds.sources]).toEqual([10, ["suite:esempio"]]);
    await api.deleteDataset(ds.id);
  });

  it("runs a job to the adapter, one at a time, and can cancel it", async () => {
    const ds = await api.buildDataset({ method: "sft" });
    const job = await api.startTrainJob({
      method: "sft",
      base_model: "Qwen/Qwen3-4B",
      dataset_id: ds.id,
      params: { iters: 3 },
      name: "Prova",
    });
    expect(job.status).toBe("queued");
    await expect(api.startTrainJob({ method: "sft", base_model: "x", dataset_id: ds.id })).rejects.toThrow(
      /già un addestramento/,
    );
    await expect(api.deleteDataset(ds.id)).rejects.toThrow(/in uso/);
    await sleep(3000);
    const done = (await api.trainJobs()).find((j) => j.id === job.id)!;
    expect(done.status).toBe("succeeded");
    expect(done.adapter_id).toBeTruthy();
    expect((await api.adapters())[0]).toMatchObject({ id: done.adapter_id, name: "Prova", method: "sft" });
    expect((await api.trainJobLog(job.id, 2)).at(-1)).toBe("Addestramento completato.");

    const second = await api.startTrainJob({
      method: "sft",
      base_model: "x",
      dataset_id: ds.id,
      params: { iters: 50 },
    });
    await sleep(1200);
    await api.cancelTrainJob(second.id);
    await sleep(800);
    expect((await api.trainJobs()).find((j) => j.id === second.id)!.status).toBe("cancelled");
    await expect(api.cancelTrainJob(second.id)).rejects.toThrow(/non è in corso/);
    await api.deleteAdapter(done.adapter_id!);
    await expect(api.deleteAdapter(done.adapter_id!)).rejects.toThrow(/non trovato/);
  });

  it("refuses a trainer that is missing or cannot run here", async () => {
    const ds = await api.buildDataset({ method: "sft" });
    await expect(
      api.startTrainJob({ method: "sft", trainer: "unsloth", base_model: "x", dataset_id: ds.id }),
    ).rejects.toThrow(/non è installato/);
    await expect(
      api.startTrainJob({ method: "sft", trainer: "mlx-lm-lora", base_model: "x", dataset_id: ds.id }),
    ).rejects.toThrow(/non si può usare qui/);
    await expect(api.startTrainJob({ method: "dpo", base_model: "x", dataset_id: ds.id })).rejects.toThrow(/è per SFT/);
    const install = await api.installTrainer("unsloth");
    expect(install.state).toBe("running");
    await sleep(2000);
    expect((await api.trainerInstall("unsloth"))?.state).toBe("done");
    expect((await api.trainDoctor()).trainers.find((t) => t.id === "unsloth")!.state).toBe("ready");
  });
});

describe("checkpoint rewind", () => {
  it("lists the demo checkpoint, rewinds it once and then has nothing left", async () => {
    const api = new MockTransport();
    expect(await api.sessionCheckpoints("ses_altra")).toEqual([]);
    const [ck] = await api.sessionCheckpoints("ses_bug");
    expect(ck).toMatchObject({
      run_id: "run_bug",
      restore: ["crates/aiw-models/src/gguf.rs"],
      delete: ["crates/aiw-models/tests/header.rs"],
    });
    const res = await api.rewindRun(ck.run_id);
    expect(res).toMatchObject({ restored: ck.restore, deleted: ck.delete, failed: [] });
    expect(await api.sessionCheckpoints("ses_bug")).toEqual([]);
    await expect(api.rewindRun(ck.run_id)).rejects.toMatchObject({ status: 404 });
  });
});

describe("the model adviser of the demo", () => {
  it("answers one entry per task, and only suggests a download when nothing installed is suited", async () => {
    const r = await new MockTransport().recommend();
    for (const task of ["chat", "agent", "reasoning", "vision", "embeddings"] as const) {
      // The demo models are shared with the tests that delete them: only the invariant is stable.
      expect(r[task].installed && r[task].download, task).toBeFalsy();
    }
    expect(r.tier).toBe("xl");
  });
});

describe("the runtime router in the demo", () => {
  it("ranks ready runtimes first, leaves out the ones that cannot run, and keeps remote devices for the profiles that allow them", async () => {
    const api = new MockTransport();
    const gguf = (await api.models()).find((m) => m.format === "gguf")!;
    const local = await api.route(gguf.id, 4096);
    expect(local.wanted_context).toBe(4096);
    expect(local.candidates.length).toBeGreaterThan(0);
    expect(local.candidates.map((c) => c.rank)).toEqual(local.candidates.map((_, i) => i + 1));
    expect(local.candidates.every((c) => !c.remote && c.reason !== "")).toBe(true);
    expect(local.excluded.some((x) => x.runtime_name !== "" && x.reason !== "")).toBe(true);
    const remote = await api.route(gguf.id, undefined, true);
    expect(remote.wanted_context).toBe(8192);
    expect((await api.route("sconosciuto")).candidates).toEqual([]);
  });
});

describe("voice: neural speech demo", () => {
  it("reports Piper with voices, and follows the engine setting", async () => {
    const api = new MockTransport();
    const st = await api.voice();
    expect(st.tts).toMatchObject({ setting: "auto", engine: "piper", neural: true, max_chars: 4000 });
    expect(st.tts.languages).toEqual(["en", "it"]);
    expect(st.tts.picks.it).toBe("it_it-paola-medium");
    await api.setConfig("device", "voice.tts.engine", "system");
    const off = (await api.voice()).tts;
    expect(off).toMatchObject({ engine: "system", neural: false, voices: [] });
    await api.setConfig("device", "voice.tts.engine", "auto");
  });

  it("speaks a WAV and refuses like the engine does", async () => {
    const api = new MockTransport();
    const out = await api.speak({ text: "Ciao a tutti." });
    expect(out.mime).toBe("audio/wav");
    const bytes = Uint8Array.from(atob(out.audio), (c) => c.charCodeAt(0));
    expect(String.fromCharCode(...bytes.subarray(0, 4))).toBe("RIFF");
    await expect(api.speak({ text: "   " })).rejects.toMatchObject({ status: 400 });
    await expect(api.speak({ text: "a".repeat(4001) })).rejects.toMatchObject({ status: 400 });
    await api.setConfig("device", "voice.tts.engine", "system");
    await expect(api.speak({ text: "Ciao" })).rejects.toMatchObject({ status: 422 });
    await api.setConfig("device", "voice.tts.engine", "auto");
  });
});

describe("MCP approval and isolation (demo)", () => {
  it("lists an unapproved stdio server as approval_required and approves it with its hash", async () => {
    const api = new MockTransport();
    const saved = await api.saveMcpServer({
      name: "novo",
      transport: "stdio",
      command: "node",
      args: ["s.js"],
      enabled: true,
    });
    expect(saved.approval_required).toBe(true);
    expect(saved.status).toBe("approval_required");
    expect(saved.command_line).toContain("node");
    const ok = await api.approveMcpServer(saved.id, saved.approval_hash ?? "");
    expect(ok.approval_required).toBeFalsy();
  });
  it("refuses isolation where the demo system cannot isolate", async () => {
    const api = new MockTransport();
    await expect(
      api.saveMcpServer({
        name: "iso",
        transport: "stdio",
        command: "node",
        sandbox: "workspace-write",
        enabled: true,
      }),
    ).rejects.toBeDefined();
  });
});

describe("MockTransport.setModelLoadConfig", () => {
  it("normalizes numeric bounds and drops unsupported cache_type strings", async () => {
    const api = new MockTransport();
    const list = await api.models();
    const localModel = list.find((m) => m.origin !== "system" && m.format !== "system")!;
    try {
      const clamped = await api.setModelLoadConfig(localModel.id, {
        ctx_size: 2_000_000.9,
        gpu_layers: -50.8,
        threads: 512.7,
        cache_type: "invalid_quant",
      });
      expect(clamped).toEqual({
        ctx_size: 1_048_576,
        gpu_layers: -1,
        threads: 256,
      });

      const truncated = await api.setModelLoadConfig(localModel.id, {
        ctx_size: 4096.9,
        gpu_layers: 24.9,
        threads: 8.9,
        cache_type: " q8_0 ",
      });
      expect(truncated).toEqual({
        ctx_size: 4096,
        gpu_layers: 24,
        threads: 8,
        cache_type: "q8_0",
      });

      const onlyInvalidCache = await api.setModelLoadConfig(localModel.id, {
        cache_type: "q2_k",
      });
      expect(onlyInvalidCache).toBeNull();
    } finally {
      await api.deleteModelLoadConfig(localModel.id);
    }
  });
});
