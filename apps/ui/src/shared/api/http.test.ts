import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { forceLocale } from "../i18n";
import {
  ApiError,
  DEFAULT_TIMEOUT_MS,
  HttpTransport,
  LONG_TIMEOUT_MS,
  pullBody,
  queryString,
  RequestTimeoutError,
  RUN_STREAM_MAX_EMPTY_CLOSES,
  RUN_STREAM_MAX_RETRIES,
  RUN_STREAM_STABILITY_MS,
} from "./http";
import type { AgEvent } from "./types";

class FakeEventSource {
  static instances: FakeEventSource[] = [];
  onopen: (() => void) | null = null;
  onmessage: ((m: { data: string; lastEventId: string }) => void) | null = null;
  onerror: (() => void) | null = null;
  closed = false;
  constructor(public url: string) {
    FakeEventSource.instances.push(this);
  }
  addEventListener() {}
  close() {
    this.closed = true;
  }
  emit(seq: number | null, ev: AgEvent) {
    this.onmessage?.({ data: JSON.stringify(ev), lastEventId: seq === null ? "" : String(seq) });
  }
}

describe("queryString / pullBody", () => {
  it("skips empty values and encodes the rest", () => {
    expect(queryString({ provider: "hf", q: "a b", format: undefined, limit: 20, cursor: "" })).toBe(
      "?provider=hf&q=a+b&limit=20",
    );
    expect(queryString({})).toBe("");
  });
  it("sends a string as the catalog id", () => {
    expect(pullBody("qwen3.5-35b-a3b")).toEqual({ id: "qwen3.5-35b-a3b" });
    expect(pullBody({ url: "https://x/y.gguf" })).toEqual({ url: "https://x/y.gguf" });
  });
});

describe("HttpTransport", () => {
  it("is not a demo and supports pairing", () => {
    const t = new HttpTransport("", null);
    expect(t.capabilities).toEqual({ demo: false, native: false, pairing: true });
  });

  it("calls POST /kill and returns typed shutdown counts", async () => {
    const payload = {
      runs: 2,
      workflows: 1,
      approvals: 1,
      questions: 0,
      secret_requests: 0,
      training: 1,
      channels: 2,
      sidecars: 1,
      browser: true,
    };
    const calls: { method: string; url: string }[] = [];
    vi.stubGlobal("fetch", async (url: string, init: RequestInit) => {
      calls.push({ method: init.method ?? "GET", url });
      return new Response(JSON.stringify(payload), { status: 200 });
    });
    const t = new HttpTransport("http://h", "tok");
    const res = await t.kill();
    expect(calls).toEqual([{ method: "POST", url: "http://h/api/kill" }]);
    expect(res).toEqual(payload);
  });

  it("calls the MCP paths (reconnect, sign-in, prompts, questions)", async () => {
    const calls: { method: string; url: string; body?: string }[] = [];
    vi.stubGlobal("fetch", async (url: string, init: RequestInit) => {
      calls.push({ method: init.method ?? "GET", url, body: init.body as string | undefined });
      return new Response("{}", { status: 200 });
    });
    const t = new HttpTransport("http://h", "tok");
    await t.reconnectMcpServer("m 1");
    await t.mcpOAuthStart("m 1");
    await t.mcpOAuthSignout("m 1");
    await t.mcpPrompts();
    await t.mcpPromptGet("m1", "p", { a: "b" });
    await t.mcpElicitations();
    await t.respondMcpElicitation("e1", { action: "accept", content: { n: 1 } });
    expect(calls.map((c) => `${c.method} ${c.url.replace("http://h/api", "")}`)).toEqual([
      "POST /mcp/servers/m%201/reconnect",
      "POST /mcp/servers/m%201/oauth/start",
      "DELETE /mcp/servers/m%201/oauth",
      "GET /mcp/prompts",
      "POST /mcp/prompts/get",
      "GET /mcp/elicitations",
      "POST /mcp/elicitations/e1",
    ]);
    expect(JSON.parse(calls[4].body!)).toEqual({ server_id: "m1", name: "p", arguments: { a: "b" } });
    expect(JSON.parse(calls[6].body!)).toEqual({ action: "accept", content: { n: 1 } });
  });

  it("calls the KB watched folder endpoints with encoded ids and bodies", async () => {
    const calls: { method: string; url: string; body?: string }[] = [];
    vi.stubGlobal("fetch", async (url: string, init: RequestInit) => {
      calls.push({ method: init.method ?? "GET", url, body: init.body as string | undefined });
      return new Response("{}", { status: 200 });
    });
    const t = new HttpTransport("http://h", "tok");
    await t.kbWatchedFolders("col 1");
    await t.addKbWatchedFolder("col 1", { path: "/tmp/docs", auto_sync: true, interval_secs: 300 });
    await t.updateKbWatchedFolder("kbf 1", { auto_sync: false, interval_secs: 900 });
    await t.syncKbWatchedFolder("kbf 1");
    await t.deleteKbWatchedFolder("kbf 1");
    expect(calls.map((c) => `${c.method} ${c.url.replace("http://h/api", "")}`)).toEqual([
      "GET /kb/collections/col%201/folders",
      "POST /kb/collections/col%201/folders",
      "PATCH /kb/folders/kbf%201",
      "POST /kb/folders/kbf%201/sync",
      "DELETE /kb/folders/kbf%201",
    ]);
    expect(JSON.parse(calls[1].body!)).toEqual({ path: "/tmp/docs", auto_sync: true, interval_secs: 300 });
    expect(JSON.parse(calls[2].body!)).toEqual({ auto_sync: false, interval_secs: 900 });
  });

  it("calls setSessionMode with PATCH /sessions/:id", async () => {
    const calls: { method: string; url: string; body?: string }[] = [];
    vi.stubGlobal("fetch", async (url: string, init: RequestInit) => {
      calls.push({ method: init.method ?? "GET", url, body: init.body as string | undefined });
      return new Response("{}", { status: 200 });
    });
    const t = new HttpTransport("http://h", "tok");
    await t.setSessionMode("ses 1", "auto");
    await t.setSessionMode("ses 1", null);
    expect(calls.map((c) => `${c.method} ${c.url.replace("http://h/api", "")}`)).toEqual([
      "PATCH /sessions/ses%201",
      "PATCH /sessions/ses%201",
    ]);
    expect(JSON.parse(calls[0].body!)).toEqual({ mode: "auto" });
    expect(JSON.parse(calls[1].body!)).toEqual({ mode: "" });
  });

  it("calls addKbUrls and fetchKbUrl with expected paths and JSON payloads", async () => {
    const calls: { method: string; url: string; body?: string }[] = [];
    vi.stubGlobal("fetch", async (url: string, init: RequestInit) => {
      calls.push({ method: init.method ?? "GET", url, body: init.body as string | undefined });
      return new Response("{}", { status: 200 });
    });
    const t = new HttpTransport("http://h", "tok");
    await t.addKbUrls("col 1", ["https://docs.example.com/a"]);
    await t.fetchKbUrl("https://docs.example.com/b");
    expect(calls.map((c) => `${c.method} ${c.url.replace("http://h/api", "")}`)).toEqual([
      "POST /kb/collections/col%201/documents",
      "POST /kb/fetch-url",
    ]);
    expect(JSON.parse(calls[0].body!)).toEqual({ urls: ["https://docs.example.com/a"] });
    expect(JSON.parse(calls[1].body!)).toEqual({ url: "https://docs.example.com/b" });
  });

  it("sends inference_overrides and system_prompt in patchSession and startRun", async () => {
    const calls: { method: string; url: string; body?: string }[] = [];
    vi.stubGlobal("fetch", async (url: string, init: RequestInit) => {
      calls.push({ method: init.method ?? "GET", url, body: init.body as string | undefined });
      return new Response("{}", { status: 200 });
    });
    const t = new HttpTransport("http://h", "tok");
    await t.patchSession("ses 1", {
      inference_overrides: { temperature: 0.3, top_p: 0.9, max_tokens: 4096, context: 32768 },
      system_prompt: "Answer concisely.",
    });
    await t.patchSession("ses 1", { inference_overrides: null, system_prompt: null });
    await t.startRun("ses 1", "ciao", undefined, undefined, undefined, undefined, undefined, {
      inference_overrides: { temperature: 0.1 },
      system_prompt: "Per-run override",
    });
    expect(calls.map((c) => `${c.method} ${c.url.replace("http://h/api", "")}`)).toEqual([
      "PATCH /sessions/ses%201",
      "PATCH /sessions/ses%201",
      "POST /sessions/ses%201/runs",
    ]);
    expect(JSON.parse(calls[0].body!)).toEqual({
      inference_overrides: { temperature: 0.3, top_p: 0.9, max_tokens: 4096, context: 32768 },
      system_prompt: "Answer concisely.",
    });
    expect(JSON.parse(calls[1].body!)).toEqual({
      inference_overrides: null,
      system_prompt: "",
    });
    expect(JSON.parse(calls[2].body!)).toEqual({
      input: "ciao",
      inference_overrides: { temperature: 0.1 },
      system_prompt: "Per-run override",
    });
  });

  it("calls the question and secret-request paths with the bodies of the contract", async () => {
    const calls: { method: string; url: string; body?: string }[] = [];
    vi.stubGlobal("fetch", async (url: string, init: RequestInit) => {
      calls.push({ method: init.method ?? "GET", url, body: init.body as string | undefined });
      return new Response("{}", { status: 200 });
    });
    const t = new HttpTransport("http://h", "tok");
    await t.questions();
    await t.answerQuestion("ask 1", { action: "answer", selected: ["q4"], other: null, confirmed: null, values: null });
    await t.answerQuestion("ask 1", { action: "decline" });
    await t.secretRequests();
    await t.answerSecretRequest("sec 1", { action: "provide", value: "hf_TEST_ONLY_not_a_real_token" });
    await t.answerSecretRequest("sec 1", { action: "decline" });
    expect(calls.map((c) => `${c.method} ${c.url.replace("http://h/api", "")}`)).toEqual([
      "GET /questions",
      "POST /questions/ask%201",
      "POST /questions/ask%201",
      "GET /secret-requests",
      "POST /secret-requests/sec%201",
      "POST /secret-requests/sec%201",
    ]);
    expect(JSON.parse(calls[1].body!)).toEqual({
      action: "answer",
      selected: ["q4"],
      other: null,
      confirmed: null,
      values: null,
    });
    expect(JSON.parse(calls[2].body!)).toEqual({ action: "decline" });
    expect(JSON.parse(calls[4].body!)).toEqual({ action: "provide", value: "hf_TEST_ONLY_not_a_real_token" });
    expect(JSON.parse(calls[5].body!)).toEqual({ action: "decline" });
  });

  it("calls the paths of the live view of the browser with the bodies of the contract", async () => {
    const calls: { method: string; url: string; body?: string }[] = [];
    vi.stubGlobal("fetch", async (url: string, init: RequestInit) => {
      calls.push({ method: init.method ?? "GET", url, body: init.body as string | undefined });
      return new Response("{}", { status: 200 });
    });
    const t = new HttpTransport("http://h", "tok");
    await t.browserState();
    await t.browserFrame();
    await t.browserControl("take");
    await t.browserInput({ type: "click", x: 0.25, y: 0.5, button: "left", count: 1 });
    await t.browserInput({ type: "text", text: "123456" });
    await t.browserDialog({ action: "accept", text: "ok" });
    expect(calls.map((c) => `${c.method} ${c.url.replace("http://h/api", "")}`)).toEqual([
      "GET /browser",
      "GET /browser/frame",
      "POST /browser/control",
      "POST /browser/input",
      "POST /browser/input",
      "POST /browser/dialog",
    ]);
    expect(JSON.parse(calls[2].body!)).toEqual({ action: "take" });
    expect(JSON.parse(calls[3].body!)).toEqual({ type: "click", x: 0.25, y: 0.5, button: "left", count: 1 });
    expect(JSON.parse(calls[5].body!)).toEqual({ action: "accept", text: "ok" });
  });

  it("calls the paths of the contract", async () => {
    const calls: { method: string; url: string; body?: string }[] = [];
    vi.stubGlobal("fetch", async (url: string, init: RequestInit) => {
      calls.push({ method: init.method ?? "GET", url, body: init.body as string | undefined });
      return new Response("{}", { status: 200 });
    });
    const t = new HttpTransport("http://h", "tok");
    await t.refreshRuntimes();
    await t.modelProviders();
    await t.setProviderAuth("hf", "t0k", "https://mirror");
    await t.searchModels({ provider: "hf", q: "qwen", format: "gguf", limit: 10 });
    await t.remoteModel("hf", "Qwen/Qwen3-4B-GGUF", "main");
    await t.pullModel("some-id");
    await t.cancelDownload("dl_1");
    await t.clearDownload("dl_1");
    await t.deleteModel("ollama:qwen3:4b");
    await t.deleteAgent("a");
    await t.agentRouting("a/1");
    await t.resetAgentRouting("a/1");
    await t.deleteProfile("p");
    await t.teams();
    await t.saveTeam({
      id: "t 1",
      name: "T",
      description: "",
      strategy: "pipeline",
      members: [{ agent: "a", role: "" }],
    });
    await t.deleteTeam("t 1");
    await t.renameSession("s", "Titolo");
    await t.getSession("s");
    await t.setSessionProfile("s", "p 1");
    await t.setSessionProfile("s", null);
    await t.deleteWorkflow("w");
    await t.policy();
    await t.setPolicy([{ tool: "shell", action: "ask" }]);
    await t.hooks();
    await t.setHooks([]);
    await t.sessionFeedback("s");
    await t.setFeedback("s", "m/1", -1, "troppo lunga");
    await t.setFeedback("s", "m2", 1);
    await t.deleteFeedback("s", "m2");
    await t.evalSuites();
    await t.saveEvalSuite({ id: "s/1", name: "S", tasks: [] });
    await t.deleteEvalSuite("s/1");
    await t.startEval("s/1", { profile: "veloce", repeat: 3 });
    await t.evalReports();
    await t.evalReport("evr 1");
    await t.compareEvalReports("evr_a", "evr b");
    await t.remoteAgents();
    await t.saveRemoteAgent({ id: "r 1", name: "R", url: "http://h:1", token: "", description: "" });
    await t.deleteRemoteAgent("r 1");
    await t.trainDoctor();
    await t.installTrainer("trl");
    await t.trainerInstall("trl");
    await t.datasets();
    await t.buildDataset({ method: "sft", sources: ["feedback"] });
    await t.deleteDataset("ds 1");
    await t.trainJobs();
    await t.startTrainJob({ method: "sft", base_model: "m", dataset_id: "ds_1" });
    await t.cancelTrainJob("trn/1");
    await t.trainJobLog("trn_1", 50);
    await t.recommend();
    await t.adapters();
    await t.deleteAdapter("ad 1");
    await t.route("qwen 3", 4096, true);
    vi.unstubAllGlobals();
    expect(calls.map((c) => `${c.method} ${c.url.replace("http://h/api", "")}`)).toEqual([
      "POST /runtimes/refresh",
      "GET /models/providers",
      "PUT /models/providers/hf/auth",
      "GET /models/search?provider=hf&q=qwen&format=gguf&limit=10",
      "GET /models/remote?provider=hf&model=Qwen%2FQwen3-4B-GGUF&revision=main",
      "POST /models/pull",
      "POST /models/downloads/dl_1/cancel",
      "DELETE /models/downloads/dl_1",
      "DELETE /models/ollama%3Aqwen3%3A4b",
      "DELETE /agents/a",
      "GET /agents/a%2F1/routing",
      "DELETE /agents/a%2F1/routing",
      "DELETE /profiles/p",
      "GET /teams",
      "PUT /teams/t%201",
      "DELETE /teams/t%201",
      "PATCH /sessions/s",
      "GET /sessions/s",
      "PATCH /sessions/s",
      "PATCH /sessions/s",
      "DELETE /workflows/w",
      "GET /policy",
      "PUT /policy",
      "GET /hooks",
      "PUT /hooks",
      "GET /sessions/s/feedback",
      "PUT /sessions/s/messages/m%2F1/feedback",
      "PUT /sessions/s/messages/m2/feedback",
      "DELETE /sessions/s/messages/m2/feedback",
      "GET /evals",
      "PUT /evals/s%2F1",
      "DELETE /evals/s%2F1",
      "POST /evals/s%2F1/runs",
      "GET /eval-runs",
      "GET /eval-runs/evr%201",
      "GET /eval-runs/compare?a=evr_a&b=evr%20b",
      "GET /remote-agents",
      "PUT /remote-agents/r%201",
      "DELETE /remote-agents/r%201",
      "GET /train/doctor",
      "POST /trainers/trl/install",
      "GET /trainers/trl/install",
      "GET /datasets",
      "POST /datasets",
      "DELETE /datasets/ds%201",
      "GET /train/jobs",
      "POST /train/jobs",
      "POST /train/jobs/trn%2F1/cancel",
      "GET /train/jobs/trn_1/log?lines=50",
      "GET /recommend",
      "GET /adapters",
      "DELETE /adapters/ad%201",
      "GET /route?model=qwen%203&context=4096&remote=true",
    ]);
    expect(JSON.parse(calls[2].body!)).toEqual({ token: "t0k", endpoint: "https://mirror" });
    expect(JSON.parse(calls[5].body!)).toEqual({ id: "some-id" });
    expect(JSON.parse(calls[14].body!)).toMatchObject({ id: "t 1", strategy: "pipeline" });
    expect(JSON.parse(calls[16].body!)).toEqual({ title: "Titolo" });
    expect(JSON.parse(calls[22].body!)).toEqual({ rules: [{ tool: "shell", action: "ask" }] });
    expect(JSON.parse(calls[26].body!)).toEqual({ rating: -1, note: "troppo lunga" });
    expect(JSON.parse(calls[27].body!)).toEqual({ rating: 1 });
    expect(JSON.parse(calls[30].body!)).toMatchObject({ id: "s/1", name: "S" });
    expect(JSON.parse(calls[32].body!)).toEqual({ profile: "veloce", repeat: 3 });
    expect(JSON.parse(calls[43].body!)).toEqual({ method: "sft", sources: ["feedback"] });
    expect(JSON.parse(calls[46].body!)).toEqual({ method: "sft", base_model: "m", dataset_id: "ds_1" });
  });
});

describe("HttpTransport attachments", () => {
  afterEach(() => vi.unstubAllGlobals());

  it("sends the files with the run and reads one back", async () => {
    const calls: { method: string; url: string; body?: string }[] = [];
    vi.stubGlobal("fetch", async (url: string, init: RequestInit) => {
      calls.push({
        method: init.method ?? "GET",
        url: url.replace("http://h/api", ""),
        body: init.body as string | undefined,
      });
      return new Response(JSON.stringify({ run_id: "r", name: "a.txt", mime: "text/plain", data: "Y2lhbw==" }), {
        status: 200,
      });
    });
    const t = new HttpTransport("http://h", "tok");
    await t.startRun("s 1", "ciao");
    await t.startRun("s 1", "", undefined, "deep", [{ name: "a.txt", mime: "text/plain", data: "Y2lhbw==" }]);
    await t.startRun("s 1", "x", undefined, undefined, []);
    await t.startRun("s 1", "confronta", undefined, undefined, undefined, ["kbk_1", "kbk_2"]);
    await t.startRun("s 1", "vuoto", undefined, undefined, undefined, []);
    await t.startRun("s 1", "news", undefined, undefined, undefined, undefined, "on");
    expect(await t.getAttachment("s 1", "att/1")).toMatchObject({ name: "a.txt", data: "Y2lhbw==" });
    expect(calls.map((c) => `${c.method} ${c.url}`)).toEqual([
      "POST /sessions/s%201/runs",
      "POST /sessions/s%201/runs",
      "POST /sessions/s%201/runs",
      "POST /sessions/s%201/runs",
      "POST /sessions/s%201/runs",
      "POST /sessions/s%201/runs",
      "GET /sessions/s%201/attachments/att%2F1",
    ]);
    expect(JSON.parse(calls[0].body!)).toEqual({ input: "ciao" });
    expect(JSON.parse(calls[1].body!)).toEqual({
      input: "",
      thinking: "deep",
      attachments: [{ name: "a.txt", mime: "text/plain", data: "Y2lhbw==" }],
    });
    expect(JSON.parse(calls[2].body!)).toEqual({ input: "x" });
    expect(JSON.parse(calls[3].body!)).toEqual({ input: "confronta", knowledge_collections: ["kbk_1", "kbk_2"] });
    expect(JSON.parse(calls[4].body!)).toEqual({ input: "vuoto" });
    expect(JSON.parse(calls[5].body!)).toEqual({ input: "news", web_search: "on" });
  });
});

describe("HttpTransport turn edit, regenerate, retry and versions", () => {
  afterEach(() => vi.unstubAllGlobals());

  it("calls the turn versioning endpoints with encoded ids", async () => {
    const calls: { method: string; url: string; body?: string }[] = [];
    vi.stubGlobal("fetch", async (url: string, init: RequestInit) => {
      calls.push({
        method: init.method ?? "GET",
        url: url.replace("http://h/api", ""),
        body: init.body as string | undefined,
      });
      return new Response(
        JSON.stringify({ run_id: "r", anchor_message_id: "m 1", active_index: 1, total: 2, versions: [] }),
        { status: 200 },
      );
    });
    const t = new HttpTransport("http://h", "tok");
    await t.editMessage("s 1", "m/1", "nuovo testo", "deep", "off");
    await t.regenerateMessage("s 1", "m/2", "auto", "off");
    await t.retryRun("s 1", undefined, "off");
    await t.retryRun("s 1");
    await t.messageVersions("s 1", "m/2");
    await t.sessionVersions("s 1");
    await t.activateMessageVersion("s 1", "m/2", "ver/1");
    expect(calls.map((c) => `${c.method} ${c.url}`)).toEqual([
      "POST /sessions/s%201/messages/m%2F1/edit",
      "POST /sessions/s%201/messages/m%2F2/regenerate",
      "POST /sessions/s%201/runs/retry",
      "POST /sessions/s%201/runs/retry",
      "GET /sessions/s%201/messages/m%2F2/versions",
      "GET /sessions/s%201/versions",
      "POST /sessions/s%201/messages/m%2F2/versions/ver%2F1/activate",
    ]);
    expect(JSON.parse(calls[0].body!)).toEqual({ content: "nuovo testo", thinking: "deep", web_search: "off" });
    expect(JSON.parse(calls[1].body!)).toEqual({ thinking: "auto", web_search: "off" });
    expect(JSON.parse(calls[2].body!)).toEqual({ web_search: "off" });
    expect(JSON.parse(calls[3].body!)).toEqual({});
  });

  it("serializes optional web_search and knowledge_collections on edit, regenerate, and retry", async () => {
    const calls: { method: string; url: string; body?: string }[] = [];
    vi.stubGlobal("fetch", async (url: string, init: RequestInit) => {
      calls.push({
        method: init.method ?? "GET",
        url: url.replace("http://h/api", ""),
        body: init.body as string | undefined,
      });
      return new Response(JSON.stringify({ run_id: "r" }), { status: 200 });
    });
    const t = new HttpTransport("http://h", "tok");
    await t.editMessage("s 1", "m/1", "testo", "deep", "on", ["kb_1", "kb_2"]);
    await t.regenerateMessage("s 1", "m/2", undefined, "off", ["kb_1"]);
    await t.retryRun("s 1", "auto", "on", []);
    expect(JSON.parse(calls[0].body!)).toEqual({
      content: "testo",
      thinking: "deep",
      web_search: "on",
      knowledge_collections: ["kb_1", "kb_2"],
    });
    expect(JSON.parse(calls[1].body!)).toEqual({
      web_search: "off",
      knowledge_collections: ["kb_1"],
    });
    expect(JSON.parse(calls[2].body!)).toEqual({
      thinking: "auto",
      web_search: "on",
    });
  });
});

describe("HttpTransport memories", () => {
  afterEach(() => vi.unstubAllGlobals());

  it("calls the memory paths of the contract", async () => {
    const calls: { method: string; url: string; body?: string }[] = [];
    vi.stubGlobal("fetch", async (url: string, init: RequestInit) => {
      calls.push({
        method: init.method ?? "GET",
        url: url.replace("http://h/api", ""),
        body: init.body as string | undefined,
      });
      return new Response("{}", { status: 200 });
    });
    const t = new HttpTransport("http://h", "tok");
    await t.memories();
    await t.memories({ status: "proposed", kind: "preference", q: " caffè " });
    await t.memories({ q: "   " });
    await t.createMemory({ text: "Ho due gatti", kind: "about_you", pinned: true });
    await t.updateMemory("mem/1", { text: "Ho tre gatti" });
    await t.forgetMemory("mem/1");
    await t.restoreMemory("mem/1");
    await t.approveMemory("mem/1");
    await t.rejectMemory("mem/1");
    await t.deleteMemory("mem/1");
    await t.deleteAllMemories();
    expect(calls.map((c) => `${c.method} ${c.url}`)).toEqual([
      "GET /memories",
      "GET /memories?status=proposed&kind=preference&q=caff%C3%A8",
      "GET /memories",
      "POST /memories",
      "PATCH /memories/mem%2F1",
      "POST /memories/mem%2F1/forget",
      "POST /memories/mem%2F1/restore",
      "POST /memories/mem%2F1/approve",
      "POST /memories/mem%2F1/reject",
      "DELETE /memories/mem%2F1",
      "DELETE /memories?confirm=true",
    ]);
    expect(JSON.parse(calls[3].body!)).toEqual({ text: "Ho due gatti", kind: "about_you", pinned: true });
    expect(JSON.parse(calls[4].body!)).toEqual({ text: "Ho tre gatti" });
  });
});

describe("HttpTransport knowledge base", () => {
  afterEach(() => vi.unstubAllGlobals());

  it("calls the paths of the contract", async () => {
    const calls: { method: string; url: string; body?: string }[] = [];
    vi.stubGlobal("fetch", async (url: string, init: RequestInit) => {
      calls.push({
        method: init.method ?? "GET",
        url: url.replace("http://h/api", ""),
        body: init.body as string | undefined,
      });
      return new Response("{}", { status: 200 });
    });
    const t = new HttpTransport("http://h", "tok");
    await t.kbCollections();
    await t.createKbCollection({ name: "Casa" });
    await t.updateKbCollection("k/1", { description: "Bollette" });
    await t.kbDocuments("k/1");
    await t.addKbFiles("k/1", [{ name: "a.txt", mime: "text/plain", data: "Y2lhbw==" }]);
    await t.addKbPath("k/1", "/home/g/Documenti");
    await t.reindexKbCollection("k/1");
    await t.deleteKbDocument("d/1");
    await t.kbSearch({ query: "affitto", collection: "Casa" });
    await t.kbStatus();
    await t.cancelKbJob("j/1");
    await t.deleteKbCollection("k/1");
    expect(calls.map((c) => `${c.method} ${c.url}`)).toEqual([
      "GET /kb/collections",
      "POST /kb/collections",
      "PATCH /kb/collections/k%2F1",
      "GET /kb/collections/k%2F1/documents",
      "POST /kb/collections/k%2F1/documents",
      "POST /kb/collections/k%2F1/documents",
      "POST /kb/collections/k%2F1/reindex",
      "DELETE /kb/documents/d%2F1",
      "POST /kb/search",
      "GET /kb/status",
      "POST /kb/jobs/j%2F1/cancel",
      "DELETE /kb/collections/k%2F1",
    ]);
    expect(JSON.parse(calls[4].body!)).toEqual({ files: [{ name: "a.txt", mime: "text/plain", data: "Y2lhbw==" }] });
    expect(JSON.parse(calls[5].body!)).toEqual({ path: "/home/g/Documenti" });
    expect(JSON.parse(calls[8].body!)).toEqual({ query: "affitto", collection: "Casa" });
  });
});

describe("HttpTransport.subscribeGatewayLogs", () => {
  afterEach(() => vi.unstubAllGlobals());

  it("tells entries and skipped entries apart", () => {
    const sources: EventTarget[] = [];
    class NamedEventSource extends EventTarget {
      constructor() {
        super();
        sources.push(this);
      }
      close() {}
    }
    vi.stubGlobal("EventSource", NamedEventSource);
    const onEntry = vi.fn();
    const onLagged = vi.fn();
    const stop = new HttpTransport("", null).subscribeGatewayLogs(onEntry, undefined, onLagged);
    sources[0].dispatchEvent(new MessageEvent("gateway_log", { data: '{"id":"gw_1"}' }));
    expect(onEntry).toHaveBeenCalledWith({ id: "gw_1" });
    sources[0].dispatchEvent(new MessageEvent("lagged", { data: '{"skipped":3}' }));
    expect(onLagged).toHaveBeenCalledTimes(1);
    expect(onEntry).toHaveBeenCalledTimes(1);
    stop();
    sources[0].dispatchEvent(new MessageEvent("lagged", { data: '{"skipped":3}' }));
    expect(onLagged).toHaveBeenCalledTimes(1);
  });

  it("says that entries may be missing each time it connects again", () => {
    FakeEventSource.instances = [];
    vi.stubGlobal("EventSource", FakeEventSource);
    vi.useFakeTimers();
    const onLagged = vi.fn();
    const stop = new HttpTransport("", null).subscribeGatewayLogs(() => undefined, undefined, onLagged);
    FakeEventSource.instances[0].onopen?.();
    expect(onLagged).not.toHaveBeenCalled();
    FakeEventSource.instances[0].onerror?.();
    vi.advanceTimersByTime(1_000);
    FakeEventSource.instances[1].onopen?.();
    expect(onLagged).toHaveBeenCalledTimes(1);
    stop();
    vi.useRealTimers();
  });
});

describe("HttpTransport.subscribeRun", () => {
  beforeEach(() => {
    FakeEventSource.instances = [];
    vi.stubGlobal("EventSource", FakeEventSource);
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.useRealTimers();
  });

  const text = (id: string): AgEvent => ({ type: "TEXT_MESSAGE_START", messageId: id, role: "assistant" });

  it("drops events whose seq was already delivered", () => {
    const got: AgEvent[] = [];
    new HttpTransport("", null).subscribeRun("run_1", (e) => got.push(e));
    const es = FakeEventSource.instances[0];
    es.emit(0, { type: "RUN_STARTED", threadId: "t", runId: "run_1" });
    es.emit(1, text("m1"));
    es.emit(1, text("m1"));
    es.emit(0, { type: "RUN_STARTED", threadId: "t", runId: "run_1" });
    es.emit(2, text("m2"));
    expect(got.map((e) => e.type)).toEqual(["RUN_STARTED", "TEXT_MESSAGE_START", "TEXT_MESSAGE_START"]);
  });

  it("reconnects with ?after=<last seq> and skips the replayed history", () => {
    const got: AgEvent[] = [];
    new HttpTransport("", null).subscribeRun("run_1", (e) => got.push(e));
    const first = FakeEventSource.instances[0];
    expect(first.url).toBe("/api/runs/run_1/events");
    first.emit(0, { type: "RUN_STARTED", threadId: "t", runId: "run_1" });
    first.emit(1, text("m1"));
    first.onerror?.();
    expect(first.closed).toBe(true);
    vi.advanceTimersByTime(2000);
    const second = FakeEventSource.instances[1];
    expect(second.url).toBe("/api/runs/run_1/events?after=1");
    // The server may replay everything: only the new event gets through.
    second.emit(0, { type: "RUN_STARTED", threadId: "t", runId: "run_1" });
    second.emit(1, text("m1"));
    second.emit(2, text("m2"));
    expect(got).toHaveLength(3);
  });

  it("passes the token in the query and stops after RUN_FINISHED", () => {
    const got: AgEvent[] = [];
    new HttpTransport("", "tok en").subscribeRun("r", (e) => got.push(e));
    const es = FakeEventSource.instances[0];
    expect(es.url).toBe("/api/runs/r/events?token=tok+en");
    es.emit(0, { type: "RUN_FINISHED", threadId: "t", runId: "r" });
    expect(es.closed).toBe(true);
    es.onerror?.();
    vi.advanceTimersByTime(10_000);
    expect(FakeEventSource.instances).toHaveLength(1);
  });

  it("stops reconnecting when unsubscribed", () => {
    const stop = new HttpTransport("", null).subscribeRun("r", () => undefined);
    FakeEventSource.instances[0].onerror?.();
    stop();
    vi.advanceTimersByTime(10_000);
    expect(FakeEventSource.instances).toHaveLength(1);
  });

  it("stops retrying after consecutive empty HTTP 200 stream closes and notifies callbacks", () => {
    const statuses: string[] = [];
    const errors: unknown[] = [];
    new HttpTransport("", null).subscribeRun("r_empty", () => undefined, {
      onStatus: (s) => statuses.push(s),
      onError: (e) => errors.push(e),
    });

    for (let i = 0; i < RUN_STREAM_MAX_EMPTY_CLOSES; i++) {
      const es = FakeEventSource.instances[i];
      expect(es).toBeDefined();
      es.onopen?.();
      es.onerror?.();
      vi.advanceTimersByTime(10_000);
    }

    // No further reconnects scheduled after the empty-close limit.
    expect(FakeEventSource.instances).toHaveLength(RUN_STREAM_MAX_EMPTY_CLOSES);
    expect(statuses[0]).toBe("connected");
    expect(statuses.filter((s) => s === "reconnecting")).toHaveLength(RUN_STREAM_MAX_EMPTY_CLOSES - 1);
    expect(statuses.at(-1)).toBe("disconnected");
    expect(errors).toHaveLength(1);
  });

  it("bounds reconnect retries when the backend is unreachable", () => {
    const statuses: string[] = [];
    const errors: unknown[] = [];
    new HttpTransport("", null).subscribeRun("r_down", () => undefined, {
      onStatus: (s) => statuses.push(s),
      onError: (e) => errors.push(e),
    });

    for (let i = 0; i <= RUN_STREAM_MAX_RETRIES; i++) {
      const es = FakeEventSource.instances[i];
      expect(es).toBeDefined();
      es.onerror?.();
      vi.advanceTimersByTime(10_000);
    }

    expect(FakeEventSource.instances).toHaveLength(RUN_STREAM_MAX_RETRIES + 1);
    expect(statuses.filter((s) => s === "reconnecting")).toHaveLength(RUN_STREAM_MAX_RETRIES);
    expect(statuses.at(-1)).toBe("disconnected");
    expect(errors).toHaveLength(1);
  });

  it("resets retry counters only after an event arrives or the stability window elapses", () => {
    const statuses: string[] = [];
    new HttpTransport("", null).subscribeRun("r_stable", () => undefined, {
      onStatus: (s) => statuses.push(s),
    });

    // Two empty closes, then the third stays open past the stability window.
    for (let i = 0; i < RUN_STREAM_MAX_EMPTY_CLOSES - 1; i++) {
      const es = FakeEventSource.instances[i];
      es.onopen?.();
      es.onerror?.();
      vi.advanceTimersByTime(10_000);
    }
    const stableEs = FakeEventSource.instances[RUN_STREAM_MAX_EMPTY_CLOSES - 1];
    stableEs.onopen?.();
    vi.advanceTimersByTime(RUN_STREAM_STABILITY_MS);
    expect(statuses.at(-1)).toBe("connected");

    // Closing after the stability window starts fresh instead of disconnecting immediately.
    stableEs.onerror?.();
    expect(statuses.at(-1)).toBe("reconnecting");
    vi.advanceTimersByTime(10_000);
    expect(FakeEventSource.instances).toHaveLength(RUN_STREAM_MAX_EMPTY_CLOSES + 1);
  });

  it("opens immediately with ?after=<afterSeq>, filters older events, and reports delivered seqs via onSeq", () => {
    const got: AgEvent[] = [];
    const seqs: number[] = [];
    new HttpTransport("", null).subscribeRun("run_resume", (e) => got.push(e), {
      afterSeq: 4,
      onSeq: (seq) => seqs.push(seq),
    });
    const es = FakeEventSource.instances[0];
    expect(es.url).toBe("/api/runs/run_resume/events?after=4");
    es.emit(3, text("old1"));
    es.emit(4, text("old2"));
    es.emit(5, text("new1"));
    es.emit(6, text("new2"));
    expect(seqs).toEqual([5, 6]);
    expect(got).toHaveLength(2);
  });
});

describe("HttpTransport channels and mail accounts", () => {
  afterEach(() => vi.unstubAllGlobals());

  it("calls the paths of the contract", async () => {
    const calls: { method: string; url: string; body?: string }[] = [];
    vi.stubGlobal("fetch", async (url: string, init: RequestInit) => {
      calls.push({
        method: init.method ?? "GET",
        url: url.replace("http://h/api", ""),
        body: init.body as string | undefined,
      });
      return new Response("{}", { status: 200 });
    });
    const t = new HttpTransport("http://h", "tok");
    await t.channels();
    await t.createChannel({ kind: "telegram", name: "Casa", secrets: { bot_token: "1:x" } });
    await t.updateChannel("c/1", { enabled: true });
    await t.testChannel("c/1");
    await t.pairChannel("c/1");
    await t.channelStatus("c/1");
    await t.deleteChannel("c/1");
    await t.mailAccounts();
    const account = {
      id: "casa",
      host: "imap.example.com",
      port: 993,
      username: "mario",
      password: "pw",
      folders: ["INBOX"],
    };
    await t.setMailAccounts([account]);
    await t.testMailAccount(account);
    expect(calls.map((c) => `${c.method} ${c.url}`)).toEqual([
      "GET /channels",
      "POST /channels",
      "PATCH /channels/c%2F1",
      "POST /channels/c%2F1/test",
      "POST /channels/c%2F1/pair",
      "GET /channels/c%2F1/status",
      "DELETE /channels/c%2F1",
      "GET /connectors/mail/accounts",
      "PUT /connectors/mail/accounts",
      "POST /connectors/mail/test",
    ]);
    expect(JSON.parse(calls[1].body!)).toEqual({ kind: "telegram", name: "Casa", secrets: { bot_token: "1:x" } });
    expect(JSON.parse(calls[8].body!)).toEqual([account]);
  });

  it("calls the background task paths with the bodies of the contract", async () => {
    const calls: { method: string; url: string; body?: string }[] = [];
    vi.stubGlobal("fetch", async (url: string, init: RequestInit) => {
      calls.push({
        method: init.method ?? "GET",
        url: url.replace("http://h/api", ""),
        body: init.body as string | undefined,
      });
      return new Response("[]", { status: 200 });
    });
    const t = new HttpTransport("http://h", "tok");
    await t.tasks();
    await t.tasks({ status: "paused" });
    await t.createTask({ instruction: "Riordina", limits: { max_seconds: 600 } });
    await t.task("tsk/1");
    await t.pauseTask("tsk/1");
    await t.resumeTask("tsk/1");
    await t.resumeTask("tsk/1", { force: true });
    await t.resumeTask("tsk/1", { extend: { max_seconds: 600 } });
    await t.sendTaskInstruction("tsk/1", "Guarda anche Documenti");
    await t.sendTaskInstruction("tsk/1", "Detto a voce", "voice");
    await t.cancelTask("tsk/1");
    expect(calls.map((c) => `${c.method} ${c.url}`)).toEqual([
      "GET /tasks",
      "GET /tasks?status=paused",
      "POST /tasks",
      "GET /tasks/tsk%2F1",
      "POST /tasks/tsk%2F1/pause",
      "POST /tasks/tsk%2F1/resume",
      "POST /tasks/tsk%2F1/resume",
      "POST /tasks/tsk%2F1/resume",
      "POST /tasks/tsk%2F1/instructions",
      "POST /tasks/tsk%2F1/instructions",
      "POST /tasks/tsk%2F1/cancel",
    ]);
    expect(JSON.parse(calls[2].body!)).toEqual({ instruction: "Riordina", limits: { max_seconds: 600 } });
    expect(JSON.parse(calls[5].body!)).toEqual({});
    expect(JSON.parse(calls[6].body!)).toEqual({ force: true });
    expect(JSON.parse(calls[7].body!)).toEqual({ extend: { max_seconds: 600 } });
    expect(JSON.parse(calls[8].body!)).toEqual({ text: "Guarda anche Documenti", source: "user" });
    expect(JSON.parse(calls[9].body!)).toEqual({ text: "Detto a voce", source: "voice" });
  });

  it("speaks through POST /voice/speak with a JSON body", async () => {
    const calls: { method: string; url: string; body?: string }[] = [];
    vi.stubGlobal("fetch", async (url: string, init: RequestInit) => {
      calls.push({
        method: init.method ?? "GET",
        url: url.replace("http://h/api", ""),
        body: init.body as string | undefined,
      });
      return new Response(JSON.stringify({ mime: "audio/wav", audio: "AAAA", backend: "Piper", elapsed_ms: 5 }), {
        status: 200,
      });
    });
    const out = await new HttpTransport("http://h", "tok").speak({ text: "Ciao.", language: "it" });
    expect(out.mime).toBe("audio/wav");
    expect(`${calls[0].method} ${calls[0].url}`).toBe("POST /voice/speak");
    expect(JSON.parse(calls[0].body!)).toEqual({ text: "Ciao.", language: "it" });
  });

  it("patches pinned and archived flags via PATCH /sessions/{id}", async () => {
    const calls: { method: string; url: string; body?: string }[] = [];
    vi.stubGlobal("fetch", async (url: string, init: RequestInit) => {
      calls.push({
        method: init.method ?? "GET",
        url: url.replace("http://h/api", ""),
        body: init.body as string | undefined,
      });
      return new Response(JSON.stringify({ id: "s/1", pinned_at: "2026-12-14T10:00:00Z" }), { status: 200 });
    });
    const out = await new HttpTransport("http://h", "tok").patchSession("s/1", { pinned: true, archived: false });
    expect(out.pinned_at).toBe("2026-12-14T10:00:00Z");
    expect(`${calls[0].method} ${calls[0].url}`).toBe("PATCH /sessions/s%2F1");
    expect(JSON.parse(calls[0].body!)).toEqual({ pinned: true, archived: false });
  });

  it("translates structured error_code payloads in the active locale and falls back for unknown codes", async () => {
    const transport = new HttpTransport("http://h", "tok");
    const callWith = async (status: number, payload: Record<string, unknown>) => {
      vi.stubGlobal("fetch", async () => new Response(JSON.stringify(payload), { status }));
      try {
        await transport.system();
        throw new Error("expected ApiError");
      } catch (err) {
        return err as ApiError;
      }
    };

    try {
      forceLocale("en");
      const expired = await callWith(401, {
        error: "il token è scaduto: ne serve uno nuovo",
        error_code: "auth.token_expired",
      });
      expect(expired).toBeInstanceOf(ApiError);
      expect(expired.status).toBe(401);
      expect(expired.code).toBe("auth.token_expired");
      expect(expired.message).toBe("The token has expired: a new one is required.");

      const revoked = await callWith(401, { error: "il token è stato revocato", error_code: "auth.token_revoked" });
      expect(revoked.message).toBe("The token has been revoked: pair the device again or create a new token.");

      const missing = await callWith(401, {
        error: "serve il token di pairing",
        error_code: "auth.pairing_token_required",
      });
      expect(missing.message).toBe("A pairing token is required for network access.");

      const badPair = await callWith(403, { error: "codice di pairing non valido", error_code: "pair.invalid_code" });
      expect(badPair.message).toBe("Invalid pairing code.");

      const locked = await callWith(429, {
        error: "troppi tentativi di pairing falliti: riprova tra 45 secondi",
        error_code: "pair.rate_limited",
        error_params: { retry_after_s: 45 },
      });
      expect(locked.message).toBe("Too many failed pairing attempts: try again in 45 seconds.");

      const notFound = await callWith(404, { error: "percorso non trovato", error_code: "http.not_found" });
      expect(notFound.message).toBe("Route not found.");

      const badMethod = await callWith(405, { error: "metodo non consentito", error_code: "http.method_not_allowed" });
      expect(badMethod.message).toBe("Method not allowed for this route.");

      const badJson = await callWith(400, {
        error: "JSON non valido: testo JSON incompleto",
        error_code: "request.invalid_json",
        error_params: { detail: "EOF while parsing a value at line 1 column 1" },
      });
      expect(badJson.message).toBe("Invalid JSON: EOF while parsing a value at line 1 column 1");

      const unknown = await callWith(400, { error: "Messaggio grezzo", error_code: "future.unknown_code" });
      expect(unknown.message).toBe("Messaggio grezzo");
      expect(unknown.code).toBe("future.unknown_code");

      forceLocale("it");
      const lockedIt = await callWith(429, {
        error: "troppi tentativi di pairing falliti: riprova tra 45 secondi",
        error_code: "pair.rate_limited",
        error_params: { retry_after_s: 45 },
      });
      expect(lockedIt.message).toBe("Troppi tentativi di pairing falliti: riprova tra 45 secondi.");
    } finally {
      forceLocale("it");
    }
  });

  it("includes knowledge_collections in POST /sessions/{id}/runs only when non-empty", async () => {
    const calls: { method: string; url: string; body?: string }[] = [];
    vi.stubGlobal("fetch", async (url: string, init: RequestInit) => {
      calls.push({
        method: init.method ?? "GET",
        url: url.replace("http://h/api", ""),
        body: init.body as string | undefined,
      });
      return new Response(JSON.stringify({ run_id: "r1", session_id: "s1", status: "running" }), { status: 200 });
    });
    const t = new HttpTransport("http://h", "tok");
    await t.startRun("s1", "Domanda", undefined, undefined, undefined, ["col-1", "col-2"]);
    await t.startRun("s1", "Domanda libera", undefined, undefined, undefined, []);
    expect(JSON.parse(calls[0].body!)).toEqual({ input: "Domanda", knowledge_collections: ["col-1", "col-2"] });
    expect(JSON.parse(calls[1].body!)).toEqual({ input: "Domanda libera" });
  });

  it("sends Accept-Language from the active locale and parses structured ApiError code/params", async () => {
    const seenHeaders: Record<string, string>[] = [];
    vi.stubGlobal("fetch", async (_url: string, init: RequestInit) => {
      seenHeaders.push(init.headers as Record<string, string>);
      return new Response(
        JSON.stringify({
          error: "Remote cloud models are blocked",
          code: "cloud_egress_blocked",
          params: { runtime_id: "remote-openai" },
        }),
        { status: 403 },
      );
    });
    forceLocale("en");
    try {
      try {
        await new HttpTransport("http://h", "tok").config();
        expect.unreachable("should reject with ApiError");
      } catch (e) {
        expect(e).toBeInstanceOf(ApiError);
        expect((e as ApiError).status).toBe(403);
        expect((e as ApiError).code).toBe("cloud_egress_blocked");
        expect((e as ApiError).params).toEqual({ runtime_id: "remote-openai" });
        expect((e as ApiError).message).toBe(
          "Remote cloud models are blocked (Settings → Privacy → Local only): choose a local model or allow remote models to use remote-openai.",
        );
      }
      expect(seenHeaders[0]["Accept-Language"]).toBe("en");
    } finally {
      forceLocale("it");
    }
  });
});

describe("HttpTransport timeouts and cancellation", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.useRealTimers();
  });

  function hangFetch() {
    let capturedSignal: AbortSignal | undefined;
    vi.stubGlobal("fetch", (_url: string, init?: RequestInit) => {
      capturedSignal = init?.signal ?? undefined;
      return new Promise<Response>((_resolve, reject) => {
        capturedSignal?.addEventListener("abort", () => {
          reject(new DOMException("The operation was aborted.", "AbortError"));
        });
      });
    });
    return () => capturedSignal;
  }

  it("aborts standard req() calls after the default 30s timeout and throws a localized timeout error", async () => {
    const getSignal = hangFetch();
    const p = new HttpTransport("http://h", "tok").system();
    const handled = p.catch((e) => e);
    await vi.advanceTimersByTimeAsync(DEFAULT_TIMEOUT_MS - 1);
    expect(getSignal()?.aborted).toBe(false);
    await vi.advanceTimersByTimeAsync(1);
    expect(getSignal()?.aborted).toBe(true);
    const err = await handled;
    expect(err).toBeInstanceOf(RequestTimeoutError);
    expect((err as Error).message).toBe("La richiesta ha impiegato troppo tempo. Riprova.");
  });

  it("uses the 60s timeout for long-running endpoints like runWorkflow", async () => {
    const getSignal = hangFetch();
    const p = new HttpTransport("http://h", "tok").runWorkflow("wf_1");
    const handled = p.catch((e) => e);
    await vi.advanceTimersByTimeAsync(DEFAULT_TIMEOUT_MS);
    expect(getSignal()?.aborted).toBe(false);
    await vi.advanceTimersByTimeAsync(LONG_TIMEOUT_MS - DEFAULT_TIMEOUT_MS);
    expect(getSignal()?.aborted).toBe(true);
    const err = await handled;
    expect(err).toBeInstanceOf(RequestTimeoutError);
    expect((err as Error).message).toBe("La richiesta ha impiegato troppo tempo. Riprova.");
  });

  it("aborts transcribe() after the 60s timeout and throws a localized timeout error", async () => {
    const getSignal = hangFetch();
    const p = new HttpTransport("http://h", "tok").transcribe(new Blob(["wav"], { type: "audio/wav" }), "it");
    const handled = p.catch((e) => e);
    await vi.advanceTimersByTimeAsync(DEFAULT_TIMEOUT_MS);
    expect(getSignal()?.aborted).toBe(false);
    await vi.advanceTimersByTimeAsync(LONG_TIMEOUT_MS - DEFAULT_TIMEOUT_MS);
    expect(getSignal()?.aborted).toBe(true);
    const err = await handled;
    expect(err).toBeInstanceOf(RequestTimeoutError);
    expect((err as Error).message).toBe("La richiesta ha impiegato troppo tempo. Riprova.");
  });

  it("forwards the caller AbortSignal in speak() and aborts fetch immediately when the caller cancels", async () => {
    const getSignal = hangFetch();
    const caller = new AbortController();
    const p = new HttpTransport("http://h", "tok").speak({ text: "Ciao.", language: "it" }, caller.signal);
    const handled = p.catch((e) => e);
    expect(getSignal()?.aborted).toBe(false);
    caller.abort();
    expect(getSignal()?.aborted).toBe(true);
    const err = await handled;
    expect(err).not.toBeInstanceOf(RequestTimeoutError);
    expect((err as DOMException).name).toBe("AbortError");
  });
});
