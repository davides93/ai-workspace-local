import { describe, expect, it, vi } from "vitest";
import type { AgEvent, ChatMessage } from "../../../shared/api/types";
import { getPath, setPath } from "../a2ui/protocol";
import { historyToItems } from "./history";
import type { Item, ToolItem } from "./items";
import { parseImageEvent, reduce, reduceBatch, settle } from "./reduce";
import { lastRunNotice } from "./runNotice";
import { traceItems } from "./trace";

const fold = (events: AgEvent[], from: Item[] = []): Item[] =>
  events.reduce<Item[]>((items, e) => reduce(items, e), from);

describe("reduce", () => {
  it("streams text into one item and closes it", () => {
    const items = fold([
      { type: "TEXT_MESSAGE_START", messageId: "m1", role: "assistant" },
      { type: "TEXT_MESSAGE_CONTENT", messageId: "m1", delta: "Ciao " },
      { type: "TEXT_MESSAGE_CONTENT", messageId: "m1", delta: "mondo" },
      { type: "TEXT_MESSAGE_END", messageId: "m1" },
    ]);
    expect(items).toEqual([{ kind: "text", id: "m1", text: "Ciao mondo", streaming: false }]);
  });
  it("does not mutate the previous array or its rows", () => {
    const a = reduce([], { type: "TEXT_MESSAGE_START", messageId: "m", role: "assistant" });
    const b = reduce(a, { type: "TEXT_MESSAGE_CONTENT", messageId: "m", delta: "x" });
    expect(a).not.toBe(b);
    expect((a[0] as Extract<Item, { kind: "text" }>).text).toBe("");
  });
  it("keeps the rows that did not change (same references)", () => {
    const a = fold([
      { type: "TEXT_MESSAGE_START", messageId: "m1", role: "assistant" },
      { type: "TEXT_MESSAGE_END", messageId: "m1" },
      { type: "TEXT_MESSAGE_START", messageId: "m2", role: "assistant" },
    ]);
    const b = reduce(a, { type: "TEXT_MESSAGE_CONTENT", messageId: "m2", delta: "x" });
    expect(b[0]).toBe(a[0]);
    expect(b[1]).not.toBe(a[1]);
  });
  it("ignores events it does not show and unknown ids", () => {
    const a = fold([{ type: "TEXT_MESSAGE_START", messageId: "m1", role: "assistant" }]);
    expect(reduce(a, { type: "STEP_STARTED", stepName: "x" })).toBe(a);
    expect(reduce(a, { type: "TOOL_CALL_ARGS", toolCallId: "nope", delta: "{}" })).toBe(a);
    expect(reduce(a, { type: "CUSTOM", name: "aiw.compacted", value: {} })).toBe(a);
  });
  it("builds a tool card from start, args and result, with its timing", () => {
    const items = fold([
      { type: "TOOL_CALL_START", toolCallId: "c1", toolCallName: "shell", timestamp: 1000 },
      { type: "TOOL_CALL_ARGS", toolCallId: "c1", delta: '{"command":' },
      { type: "TOOL_CALL_ARGS", toolCallId: "c1", delta: '"ls"}' },
      { type: "TOOL_CALL_RESULT", messageId: "x", toolCallId: "c1", content: "a.txt", timestamp: 3500 },
    ]);
    expect(items[0]).toMatchObject({
      kind: "tool",
      name: "shell",
      args: '{"command":"ls"}',
      status: "done",
      startedAt: 1000,
      endedAt: 3500,
    });
  });
  it("tells a denied call from a failed one", () => {
    const run = (content: string) =>
      (
        fold([
          { type: "TOOL_CALL_START", toolCallId: "c1", toolCallName: "shell" },
          { type: "TOOL_CALL_RESULT", messageId: "x", toolCallId: "c1", content },
        ])[0] as ToolItem
      ).status;
    expect(run("Negato dall'utente.")).toBe("denied");
    expect(run("ERRORE: comando non trovato")).toBe("failed");
    expect(run("ERRORE: strumento non eseguito, il run è stato interrotto prima.")).toBe("interrupted");
    expect(run("ok")).toBe("done");
  });
  it("tracks approvals and deduplicates repeated approval_request ids", () => {
    const req = { id: "a1", run_id: "r", tool: "shell", args: {}, reason: "x", risk: "medium" as const };
    const items = fold([
      { type: "CUSTOM", name: "aiw.approval_request", value: req },
      { type: "CUSTOM", name: "aiw.approval_request", value: req },
      { type: "CUSTOM", name: "aiw.approval_resolved", value: { id: "a1", allowed: true } },
    ]);
    expect(items).toHaveLength(1);
    expect(items[0]).toMatchObject({ kind: "approval", resolved: true });
  });
  it("reduces aiw.cloud_notice and aiw.cloud_budget custom events", () => {
    const items = fold([
      {
        type: "CUSTOM",
        name: "aiw.cloud_notice",
        value: { provider: "OpenAI", model: "gpt-4o", reason: "compare" },
      },
      {
        type: "CUSTOM",
        name: "aiw.cloud_budget",
        value: { message: "Budget cloud quasi esaurito (85%)" },
      },
      {
        type: "CUSTOM",
        name: "aiw.cloud_budget",
        value: { used: 800, limit: 1000 },
      },
      {
        type: "CUSTOM",
        name: "aiw.cloud_budget",
        value: {},
      },
    ]);
    expect(items).toEqual([
      { kind: "cloud_notice", id: "cn-0", provider: "OpenAI", model: "gpt-4o", reason: "compare" },
      { kind: "note", id: "cb-1", text: "Budget cloud quasi esaurito (85%)" },
      { kind: "note", id: "cb-2", text: expect.stringContaining("800/1000 tok") },
    ]);
  });
});

describe("reduceBatch", () => {
  it("produces identical output to sequential reduce across mixed text, reasoning, tool, and custom events while cloning items at most once", () => {
    const initial: Item[] = [
      { kind: "user", id: "u1", text: "Ciao" },
      { kind: "text", id: "m0", text: "Precedente", streaming: false },
    ];
    const req = {
      id: "ap1",
      run_id: "r1",
      tool: "shell",
      args: { cmd: "ls" },
      reason: "test",
      risk: "medium" as const,
    };
    const events: AgEvent[] = [
      { type: "REASONING_START", messageId: "r1", timestamp: 10 },
      { type: "REASONING_MESSAGE_CONTENT", messageId: "r1", delta: "Penso " },
      { type: "REASONING_MESSAGE_CONTENT", messageId: "r1", delta: "bene." },
      { type: "REASONING_END", messageId: "r1", timestamp: 20 },
      { type: "CUSTOM", name: "aiw.model", value: { role: "smart", model: "qwen", runtime: "ollama" } },
      { type: "CUSTOM", name: "aiw.model", value: { role: "smart", model: "qwen", runtime: "ollama" } },
      { type: "TOOL_CALL_START", toolCallId: "t1", toolCallName: "shell", timestamp: 30 },
      { type: "TOOL_CALL_ARGS", toolCallId: "t1", delta: '{"cmd":' },
      { type: "TOOL_CALL_ARGS", toolCallId: "t1", delta: '"ls"}' },
      { type: "CUSTOM", name: "aiw.approval_request", value: req },
      { type: "CUSTOM", name: "aiw.approval_resolved", value: { id: "ap1", allowed: true } },
      { type: "TOOL_CALL_RESULT", messageId: "tr1", toolCallId: "t1", content: "ok", timestamp: 40 },
      { type: "TEXT_MESSAGE_START", messageId: "m1", role: "assistant" },
      { type: "TEXT_MESSAGE_CONTENT", messageId: "m1", delta: "Risposta " },
      { type: "TEXT_MESSAGE_CONTENT", messageId: "m1", delta: "finale." },
      { type: "TEXT_MESSAGE_END", messageId: "m1" },
      { type: "RUN_FINISHED", threadId: "th1", runId: "r1" },
    ];

    const expected = fold(events, initial);
    const sliceSpy = vi.spyOn(Array.prototype, "slice");
    try {
      const actual = reduceBatch(initial, events);
      expect(actual).toEqual(expected);
      expect(actual).not.toBe(initial);
      expect(actual[0]).toBe(initial[0]);
      expect(actual[1]).toBe(initial[1]);
      expect(sliceSpy).toHaveBeenCalledTimes(1);
    } finally {
      sliceSpy.mockRestore();
    }
  });

  it("returns the same array reference for empty or no-op batches without cloning", () => {
    const initial: Item[] = [{ kind: "text", id: "m1", text: "ok", streaming: false }];
    const sliceSpy = vi.spyOn(Array.prototype, "slice");
    try {
      expect(reduceBatch(initial, [])).toBe(initial);
      expect(
        reduceBatch(initial, [
          { type: "STEP_STARTED", stepName: "s1" },
          { type: "CUSTOM", name: "aiw.compacted", value: {} },
        ]),
      ).toBe(initial);
      expect(sliceSpy).not.toHaveBeenCalled();
    } finally {
      sliceSpy.mockRestore();
    }
  });
});

describe("run end", () => {
  const running = (): Item[] =>
    fold([
      { type: "TEXT_MESSAGE_START", messageId: "m1", role: "assistant" },
      { type: "TEXT_MESSAGE_CONTENT", messageId: "m1", delta: "Sto" },
      { type: "REASONING_START", messageId: "r1" },
      { type: "TOOL_CALL_START", toolCallId: "c1", toolCallName: "shell" },
      { type: "SUBAGENT_STARTED", subagentId: "s1", name: "Lettore" },
      {
        type: "CUSTOM",
        name: "aiw.approval_request",
        value: { id: "a1", run_id: "r", tool: "shell", args: {}, reason: "x", risk: "high" },
      },
    ]);

  it("keeps the error code and message of RUN_ERROR", () => {
    const items = reduce([], { type: "RUN_ERROR", message: "Run annullato", code: "cancelled" });
    expect(items).toEqual([{ kind: "error", id: "err-0", message: "Run annullato", code: "cancelled" }]);
    expect(reduce([], { type: "RUN_ERROR", message: "boom" })[0]).toMatchObject({
      kind: "error",
      message: "boom",
      code: undefined,
    });
  });
  it("settles whatever was in flight when the run fails or is stopped", () => {
    const items = reduce(running(), { type: "RUN_ERROR", message: "Run annullato", code: "cancelled" });
    expect(items.find((i) => i.kind === "text")).toMatchObject({ streaming: false, text: "Sto" });
    expect(items.find((i) => i.kind === "reasoning")).toMatchObject({ streaming: false });
    expect(items.find((i) => i.kind === "tool")).toMatchObject({ status: "interrupted" });
    expect(items.find((i) => i.kind === "subagent")).toMatchObject({ interrupted: true });
    expect(items.find((i) => i.kind === "approval")).toMatchObject({ resolved: false });
    expect(items[items.length - 1]).toMatchObject({ kind: "error", code: "cancelled" });
  });
  it("settles on RUN_FINISHED too, and returns the same array when there is nothing to settle", () => {
    const done = reduce(running(), { type: "RUN_FINISHED", threadId: "t", runId: "r" });
    expect(done.find((i) => i.kind === "tool")).toMatchObject({ status: "interrupted" });
    expect(settle(done)).toBe(done);
  });
});

describe("structured answers", () => {
  it("shows the format check, live and from the stored history, as a note", () => {
    const live = fold([
      { type: "CUSTOM", name: "aiw.format_check", value: { errors: ["$.totale: manca il campo obbligatorio"] } },
    ]);
    expect(live[0]).toMatchObject({
      kind: "note",
      text: expect.stringContaining("$.totale: manca il campo obbligatorio"),
    });
    const stored = historyToItems([
      {
        id: "1",
        role: "user",
        name: "aiw.format_check",
        content:
          "[Controllo del formato] La risposta non rispetta lo schema richiesto:\n- $.totale: manca il campo obbligatorio\nRispondi di nuovo.",
        created_at: "2026-11-02T10:00:00Z",
      },
    ]);
    expect(stored).toEqual([{ kind: "note", id: "1", text: live[0].kind === "note" ? live[0].text : "" }]);
    expect(fold([{ type: "CUSTOM", name: "aiw.format_error", value: { errors: ["x"] } }])[0]).toMatchObject({
      kind: "note",
    });
  });
});

describe("aiw.budget_exceeded", () => {
  it("becomes a note that names the reason", () => {
    const items = fold([
      { type: "CUSTOM", name: "aiw.budget_exceeded", value: { reason: "2 turni del modello usati" } },
    ]);
    expect(items[0]).toMatchObject({ kind: "note", text: expect.stringContaining("2 turni del modello usati") });
  });
});

describe("sub-agent traces", () => {
  it("keeps the id of the sub-agent's run on its row", () => {
    const items = fold([
      { type: "SUBAGENT_STARTED", subagentId: "s1", name: "Lettore", runId: "run_x" },
      { type: "SUBAGENT_STARTED", subagentId: "s2", name: "Vecchio" },
    ]);
    expect(items[0]).toMatchObject({ kind: "subagent", runId: "run_x" });
    expect(items[1]).not.toHaveProperty("runId");
  });
  it("rebuilds the rows of a child run, without confirmations or its own error", () => {
    const rows = traceItems([
      { type: "RUN_STARTED", threadId: "t", runId: "run_x" },
      { type: "TEXT_MESSAGE_START", messageId: "m", role: "assistant" },
      { type: "TEXT_MESSAGE_CONTENT", messageId: "m", delta: "Leggo il file" },
      { type: "TEXT_MESSAGE_END", messageId: "m" },
      { type: "TOOL_CALL_START", toolCallId: "c", toolCallName: "read_file" },
      { type: "TOOL_CALL_ARGS", toolCallId: "c", delta: '{"path":"a"}' },
      { type: "TOOL_CALL_RESULT", messageId: "r", toolCallId: "c", content: "contenuto" },
      {
        type: "CUSTOM",
        name: "aiw.approval_request",
        value: { id: "a1", run_id: "run_x", tool: "shell", args: {}, reason: "x", risk: "high" },
      },
      { type: "RUN_ERROR", message: "Run annullato", code: "cancelled" },
    ]);
    expect(rows.map((r) => r.kind)).toEqual(["text", "tool"]);
    expect(rows[1]).toMatchObject({ name: "read_file", result: "contenuto", status: "done" });
  });
});

describe("aiw.handoff", () => {
  it("becomes a note live, and the stored messages of the handoff become notes too", () => {
    const live = fold([
      { type: "CUSTOM", name: "aiw.handoff", value: { from: "a", to: "b", to_name: "Revisore", summary: "Controlla" } },
    ]);
    expect(live[0]).toMatchObject({ kind: "note", text: expect.stringContaining("Revisore") });
    const at = "2026-11-02T10:00:00Z";
    const stored = historyToItems([
      {
        id: "1",
        role: "user",
        name: "aiw.handoff",
        content: "[Passaggio da Pianificatore] Controlla il lavoro",
        created_at: at,
      },
      {
        id: "2",
        role: "system",
        name: "aiw.handoff",
        content: "Limite di 3 passaggi tra agenti raggiunto: la conversazione si ferma qui.",
        created_at: at,
      },
    ]);
    expect(stored).toEqual([
      { kind: "note", id: "1", text: "Passaggio di conversazione da Pianificatore: Controlla il lavoro" },
      { kind: "note", id: "2", text: "Limite di 3 passaggi tra agenti raggiunto: la conversazione si ferma qui." },
    ]);
  });
});

describe("aiw.image", () => {
  const png = { toolCallId: "c1", mime: "image/png", data: "iVBORw0KGgo=" };
  const tool = (): Item[] => fold([{ type: "TOOL_CALL_START", toolCallId: "c1", toolCallName: "computer_screenshot" }]);

  it("attaches the screenshot (base64 without prefix) to the card of its tool call", () => {
    const items = fold([{ type: "CUSTOM", name: "aiw.image", value: png }], tool());
    expect(items[0]).toMatchObject({ kind: "tool", images: [{ mime: "image/png", data: "iVBORw0KGgo=" }] });
  });
  it("keeps several screenshots of one call and skips an identical one", () => {
    const items = fold(
      [
        { type: "CUSTOM", name: "aiw.image", value: png },
        { type: "CUSTOM", name: "aiw.image", value: png },
        { type: "CUSTOM", name: "aiw.image", value: { ...png, mime: "image/jpeg", data: "/9j/4AAQ" } },
      ],
      tool(),
    );
    expect((items[0] as ToolItem).images).toHaveLength(2);
  });
  it("tolerates a data URL and drops malformed payloads", () => {
    expect(parseImageEvent({ ...png, data: `data:image/png;base64,${png.data}` })?.image.data).toBe(png.data);
    expect(parseImageEvent({ ...png, mime: "text/html" })).toBeNull();
    expect(parseImageEvent({ ...png, mime: "image/png;x" })).toBeNull();
    expect(parseImageEvent({ ...png, data: "" })).toBeNull();
    expect(parseImageEvent({ ...png, data: "<svg onload=alert(1)>" })).toBeNull();
    expect(parseImageEvent({ toolCallId: "c1", mime: "image/png" })).toBeNull();
    expect(parseImageEvent(null)).toBeNull();
    const a = tool();
    expect(reduce(a, { type: "CUSTOM", name: "aiw.image", value: { ...png, data: "" } })).toBe(a);
  });
  it("ignores an image for an unknown tool call", () => {
    const a = tool();
    expect(reduce(a, { type: "CUSTOM", name: "aiw.image", value: { ...png, toolCallId: "zz" } })).toBe(a);
  });
});

describe("aiw.attachments", () => {
  it("becomes a small warning row", () => {
    const items = fold([
      {
        type: "CUSTOM",
        name: "aiw.attachments",
        value: { warning: "Questo modello non vede le immagini: scegline uno con visione in Modelli" },
      },
    ]);
    expect(items).toEqual([
      { kind: "warning", id: "aw-0", text: "Questo modello non vede le immagini: scegline uno con visione in Modelli" },
    ]);
  });
  it("ignores a warning without text", () => {
    expect(
      fold([
        { type: "CUSTOM", name: "aiw.attachments", value: {} },
        { type: "CUSTOM", name: "aiw.attachments", value: null },
      ]),
    ).toEqual([]);
  });
});

describe("aiw.privacy", () => {
  it("becomes a count-only privacy notice row when any redaction/masking/image count is positive", () => {
    const items = fold([
      {
        type: "CUSTOM",
        name: "aiw.privacy",
        value: {
          mode: "mask",
          image_policy: "strip",
          redacted_secrets: 1,
          masked_pii: 2,
          stripped_images: 1,
          sent_images: 0,
          runtime: "remote-openai",
          model: "gpt-4o",
        },
      },
    ]);
    expect(items).toEqual([
      {
        kind: "privacy",
        id: "pv-0",
        notice: {
          mode: "mask",
          image_policy: "strip",
          redacted_secrets: 1,
          masked_pii: 2,
          stripped_images: 1,
          sent_images: 0,
          runtime: "remote-openai",
          model: "gpt-4o",
        },
      },
    ]);
  });

  it("ignores events with all zero counts or invalid payloads", () => {
    expect(
      fold([
        {
          type: "CUSTOM",
          name: "aiw.privacy",
          value: { mode: "mask", redacted_secrets: 0, masked_pii: 0, stripped_images: 0, sent_images: 0 },
        },
        { type: "CUSTOM", name: "aiw.privacy", value: null },
      ]),
    ).toEqual([]);
  });
});

describe("historyToItems", () => {
  const at = "2026-11-02T10:00:00Z";
  it("keeps the attachments of a user message, and leaves the key out without any", () => {
    const att = { id: "att_1", name: "foto.png", mime: "image/png", size: 10, kind: "image" as const };
    const msgs: ChatMessage[] = [
      { id: "1", role: "user", content: "", attachments: [att], created_at: at },
      { id: "2", role: "user", content: "ciao", created_at: at },
    ];
    const items = historyToItems(msgs);
    expect(items[0]).toEqual({ kind: "user", id: "1", text: "", attachments: [att] });
    expect(items[1]).toEqual({ kind: "user", id: "2", text: "ciao" });
  });
  it("pairs tool calls with their results", () => {
    const msgs: ChatMessage[] = [
      { id: "1", role: "user", content: "ciao", created_at: at },
      {
        id: "2",
        role: "assistant",
        content: "",
        tool_calls: [{ id: "c", name: "list_dir", arguments: "{}" }],
        created_at: at,
      },
      { id: "3", role: "tool", tool_call_id: "c", content: "7 file", created_at: at },
      { id: "4", role: "assistant", content: "fatto", created_at: at },
    ];
    expect(historyToItems(msgs).map((i) => i.kind)).toEqual(["user", "tool", "text"]);
    expect(historyToItems(msgs)[1]).toMatchObject({ kind: "tool", status: "done", result: "7 file" });
  });
  it("reconstructs persisted cloud_notice and privacy audit rows in turn order and skips malformed system messages", () => {
    const msgs: ChatMessage[] = [
      { id: "u1", role: "user", content: "Analizza questo log lungo", created_at: at },
      {
        id: "cn1",
        role: "system",
        name: "aiw.cloud_notice",
        content: JSON.stringify({
          provider: "OpenAI",
          runtime: "remote-openai",
          model: "gpt-4o",
          reason: "long_context",
        }),
        created_at: at,
      },
      {
        id: "pv1",
        role: "system",
        name: "aiw.privacy",
        content: JSON.stringify({
          mode: "mask",
          image_policy: "ask",
          redacted_secrets: 1,
          masked_pii: 2,
          stripped_images: 0,
          sent_images: 0,
          runtime: "remote-openai",
          model: "gpt-4o",
        }),
        created_at: at,
      },
      { id: "bad1", role: "system", name: "aiw.cloud_notice", content: "{not-json", created_at: at },
      {
        id: "bad2",
        role: "system",
        name: "aiw.privacy",
        content: JSON.stringify({ redacted_secrets: 0 }),
        created_at: at,
      },
      { id: "legacy", role: "system", name: "legacy.note", content: "ignored", created_at: at },
      { id: "a1", role: "assistant", content: "Ecco l'analisi.", created_at: at },
    ];
    const items = historyToItems(msgs);
    expect(items.map((i) => i.kind)).toEqual(["user", "cloud_notice", "privacy", "text"]);
    expect(items[1]).toEqual({
      kind: "cloud_notice",
      id: "cn1",
      provider: "OpenAI",
      model: "gpt-4o",
      reason: "long_context",
    });
    expect(items[2]).toEqual({
      kind: "privacy",
      id: "pv1",
      notice: {
        mode: "mask",
        image_policy: "ask",
        redacted_secrets: 1,
        masked_pii: 2,
        stripped_images: 0,
        sent_images: 0,
        runtime: "remote-openai",
        model: "gpt-4o",
      },
    });
  });
  it("reconstructs persisted cloud_budget notices in turn order, deduplicates repeats, and skips malformed payloads", () => {
    const valid = JSON.stringify({
      used: 1200,
      limit: 1000,
      role: "vision",
      fallback: "local",
      message: "fallback message",
    });
    const msgs: ChatMessage[] = [
      { id: "u1", role: "user", content: "Analizza questa immagine", created_at: at },
      { id: "cb1", role: "system", name: "aiw.cloud_budget", content: valid, created_at: at },
      { id: "cb2", role: "system", name: "aiw.cloud_budget", content: valid, created_at: at },
      {
        id: "cb3",
        role: "system",
        name: "aiw.cloud_budget",
        content: JSON.stringify({ role: "plan", message: "Fallback to local model." }),
        created_at: at,
      },
      { id: "bad1", role: "system", name: "aiw.cloud_budget", content: "{not-json", created_at: at },
      {
        id: "bad2",
        role: "system",
        name: "aiw.cloud_budget",
        content: JSON.stringify({ role: "vision" }),
        created_at: at,
      },
      { id: "a1", role: "assistant", content: "Risposta locale.", created_at: at },
    ];
    const items = historyToItems(msgs);
    expect(items).toEqual([
      { kind: "user", id: "u1", text: "Analizza questa immagine" },
      {
        kind: "note",
        id: "cb1",
        text: "Budget cloud esaurito (1200/1000 token): il turno vision resta sul modello locale.",
      },
      { kind: "note", id: "cb3", text: "Fallback to local model." },
      { kind: "text", id: "a1", text: "Risposta locale.", streaming: false },
    ]);
  });
  it("shows a denied or failed call as such, and a call without answer as interrupted", () => {
    const msgs: ChatMessage[] = [
      {
        id: "2",
        role: "assistant",
        content: "provo",
        tool_calls: [
          { id: "a", name: "write_file", arguments: "{}" },
          { id: "b", name: "shell", arguments: "{}" },
          { id: "c", name: "grep", arguments: "{}" },
        ],
        created_at: at,
      },
      { id: "3", role: "tool", tool_call_id: "a", content: "Negato dall'utente.", created_at: at },
      { id: "4", role: "tool", tool_call_id: "b", content: "ERRORE: exit 1", created_at: at },
    ];
    expect((historyToItems(msgs).filter((i) => i.kind === "tool") as ToolItem[]).map((t) => t.status)).toEqual([
      "denied",
      "failed",
      "interrupted",
    ]);
  });
  it("keeps the partial messages of a run that was stopped (text, then a denied tool)", () => {
    const msgs: ChatMessage[] = [
      { id: "1", role: "user", content: "Crea una nota", created_at: at },
      {
        id: "2",
        role: "assistant",
        content: "Scrivo la nota.",
        tool_calls: [{ id: "c1", name: "write_file", arguments: '{"path":"nota.md"}' }],
        created_at: at,
      },
      { id: "3", role: "tool", tool_call_id: "c1", content: "Negato dall'utente.", created_at: at },
    ];
    expect(historyToItems(msgs).map((i) => i.kind)).toEqual(["user", "text", "tool"]);
  });
  it("puts the screenshots seen live back on their cards", () => {
    const msgs: ChatMessage[] = [
      {
        id: "2",
        role: "assistant",
        content: "",
        tool_calls: [{ id: "c", name: "browser_screenshot", arguments: "{}" }],
        created_at: at,
      },
      { id: "3", role: "tool", tool_call_id: "c", content: "Screenshot allegato.", created_at: at },
    ];
    const items = historyToItems(msgs, {
      images: (id) => (id === "c" ? [{ mime: "image/png", data: "AAAA" }] : undefined),
    });
    expect(items[0]).toMatchObject({ kind: "tool", images: [{ mime: "image/png", data: "AAAA" }] });
  });
  it("turns a render_ui call into a surface", () => {
    const args = JSON.stringify({ surfaceId: "s1", components: [{ id: "root", component: "Text", text: "ciao" }] });
    const items = historyToItems([
      {
        id: "2",
        role: "assistant",
        content: "",
        tool_calls: [{ id: "c", name: "render_ui", arguments: args }],
        created_at: at,
      },
      { id: "3", role: "tool", tool_call_id: "c", content: "ok", created_at: at },
    ]);
    expect(items).toHaveLength(1);
    expect(items[0]).toMatchObject({ kind: "surface", id: "s1" });
  });
  describe("run errors (system message aiw.run_error)", () => {
    const run = (extra: ChatMessage[]): ChatMessage[] => [
      { id: "1", role: "user", content: "ciao", created_at: at },
      ...extra,
    ];
    const err = (content: string, id = "e1"): ChatMessage => ({
      id,
      role: "system",
      name: "aiw.run_error",
      content,
      created_at: at,
    });
    it("shows the stored error as the same error row the live RUN_ERROR makes, with the code read back from the wording", () => {
      const cases: [string, string | undefined][] = [
        ["Errore del runtime: il runtime si è chiuso", "runtime"],
        ["Runtime non disponibile: connessione rifiutata", "runtime"],
        ["Prompt bloccato da un hook: parola vietata", "hook_blocked"],
        ["Run annullato", "cancelled"],
        ["qualcosa di nuovo", undefined],
      ];
      for (const [content, code] of cases) {
        expect(historyToItems(run([err(content)])).at(-1), content).toMatchObject({
          kind: "error",
          id: "e1",
          message: content,
          code,
          stored: true,
        });
      }
    });
    it("keeps the error where it happened, after what the run had produced", () => {
      const items = historyToItems(
        run([{ id: "2", role: "assistant", content: "provo", created_at: at }, err("Errore del runtime: boom")]),
      );
      expect(items.map((i) => i.kind)).toEqual(["user", "text", "error"]);
    });
    it("skips a system message that is not a run error", () => {
      expect(
        historyToItems(run([{ id: "s", role: "system", content: "Sei un assistente", created_at: at }])).map(
          (i) => i.kind,
        ),
      ).toEqual(["user"]);
      expect(
        historyToItems(run([{ id: "s", role: "system", name: "altro", content: "x", created_at: at }])).map(
          (i) => i.kind,
        ),
      ).toEqual(["user"]);
    });
    it("leaves the note of the last run out, so the same error is not told twice", () => {
      const items = historyToItems(run([err("Errore del runtime: boom")]));
      expect(lastRunNotice("failed", items, false)).toBeNull();
      // Without the stored error (an older backend) the note still explains how the run ended.
      expect(lastRunNotice("failed", historyToItems(run([])), false)).not.toBeNull();
    });
  });
  it("keeps the card of a render_ui call that failed", () => {
    const items = historyToItems([
      {
        id: "2",
        role: "assistant",
        content: "",
        tool_calls: [{ id: "c", name: "render_ui", arguments: "{}" }],
        created_at: at,
      },
      { id: "3", role: "tool", tool_call_id: "c", content: "ERRORE: componenti mancanti", created_at: at },
    ]);
    expect(items[0]).toMatchObject({ kind: "tool", status: "failed" });
  });
});

describe("aiw.message_stats", () => {
  it("attaches per-message stats to the matching text item without touching earlier items", () => {
    const before = fold([
      { type: "TEXT_MESSAGE_START", messageId: "m1", role: "assistant" },
      { type: "TEXT_MESSAGE_CONTENT", messageId: "m1", delta: "Prima" },
      { type: "TEXT_MESSAGE_END", messageId: "m1" },
      { type: "TEXT_MESSAGE_START", messageId: "m2", role: "assistant" },
      { type: "TEXT_MESSAGE_CONTENT", messageId: "m2", delta: "Seconda" },
      { type: "TEXT_MESSAGE_END", messageId: "m2" },
    ]);
    const after = reduce(before, {
      type: "CUSTOM",
      name: "aiw.message_stats",
      value: {
        message_id: "m2",
        prompt_tokens: 120,
        completion_tokens: 45,
        tokens_per_s: 62.5,
        ttft_ms: 240,
        finish_reason: "stop",
      },
    });
    expect(after[0]).toBe(before[0]);
    expect(after[1]).toMatchObject({
      kind: "text",
      id: "m2",
      stats: {
        prompt_tokens: 120,
        completion_tokens: 45,
        tokens_per_s: 62.5,
        ttft_ms: 240,
        finish_reason: "stop",
      },
    });
  });

  it("keeps partial stats and ignores malformed or unknown-id payloads", () => {
    const base = fold([
      { type: "TEXT_MESSAGE_START", messageId: "m1", role: "assistant" },
      { type: "TEXT_MESSAGE_CONTENT", messageId: "m1", delta: "Ciao" },
      { type: "TEXT_MESSAGE_END", messageId: "m1" },
    ]);
    expect(
      reduce(base, { type: "CUSTOM", name: "aiw.message_stats", value: { message_id: "missing", ttft_ms: 100 } }),
    ).toBe(base);
    expect(reduce(base, { type: "CUSTOM", name: "aiw.message_stats", value: { message_id: "m1" } })).toBe(base);
    expect(reduce(base, { type: "CUSTOM", name: "aiw.message_stats", value: null })).toBe(base);

    const partial = reduce(base, {
      type: "CUSTOM",
      name: "aiw.message_stats",
      value: { message_id: "m1", ttft_ms: 180, finish_reason: "length" },
    });
    expect(partial[0]).toMatchObject({
      kind: "text",
      id: "m1",
      stats: { ttft_ms: 180, finish_reason: "length" },
    });
  });
});

describe("A2UI JSON Pointer", () => {
  it("reads and writes nested paths immutably", () => {
    const data = { a: { b: [1, 2] } };
    expect(getPath(data, "/a/b/1")).toBe(2);
    const next = setPath(data, "/a/b/1", 9);
    expect(getPath(next, "/a/b/1")).toBe(9);
    expect(getPath(data, "/a/b/1")).toBe(2);
    expect(getPath(setPath({}, "/x/y", "z"), "/x/y")).toBe("z");
  });
});
