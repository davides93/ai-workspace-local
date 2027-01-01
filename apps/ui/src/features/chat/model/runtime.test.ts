import { describe, expect, it } from "vitest";
import type { Item } from "./items";
import { reduce } from "./reduce";

const applyRuntime = (items: Item[], value: unknown): Item[] =>
  reduce(items, { type: "CUSTOM", name: "aiw.runtime", value });

const first = {
  requested: "auto",
  runtime: "llama-server",
  name: "llama.cpp server",
  model: "qwen",
  context: 8192,
  reason: "tutto il modello su CUDA; già in esecuzione; contesto 8192",
  alternatives: [{ runtime: "ollama", name: "Ollama", reason: "sulla CPU (alternativa)" }],
  excluded: [{ runtime: "vllm", name: "vLLM", reason: "non installato" }],
  fallback: null,
};

describe("aiw.runtime", () => {
  it("the choice is a row for Developer mode, with the reasons and the alternatives", () => {
    const items = applyRuntime([], first);
    expect(items).toHaveLength(1);
    const row = items[0] as Extract<Item, { kind: "route" }>;
    expect(row.kind).toBe("route");
    expect(row.label).toBe("Runtime automatico: llama.cpp server");
    expect(row.lines).toEqual([
      "Perché: tutto il modello su CUDA; già in esecuzione; contesto 8192",
      "Modello: qwen · contesto 8192",
      "Alternativa · Ollama: sulla CPU (alternativa)",
      "Escluso · vLLM: non installato",
    ]);
  });

  it("a fallback is a note for everybody, with the plain sentence", () => {
    const items = applyRuntime(applyRuntime([], first), {
      ...first,
      runtime: "llama-embedded",
      name: "motore interno",
      fallback: { from: "llama-server", note: "llama-server non è partito: uso motore interno" },
    });
    expect(items.map((i) => i.kind)).toEqual(["route", "note", "route"]);
    expect((items[1] as Extract<Item, { kind: "note" }>).text).toBe("llama-server non è partito: uso motore interno.");
    expect((items[2] as Extract<Item, { kind: "route" }>).label).toBe("Runtime: motore interno");
  });

  it("an event without details still gives a row", () => {
    expect(applyRuntime([], {})).toHaveLength(1);
  });

  it("a direct cloud escalation emits a Simple-visible cloud_notice plus the Developer route row", () => {
    const items = applyRuntime([], {
      requested: "auto",
      runtime: "remote-openai",
      name: "OpenAI Remote",
      model: "gpt-4o",
      remote: true,
      escalated: true,
      escalation_reason: "Local model does not support vision",
      fallback: null,
    });
    expect(items.map((i) => i.kind)).toEqual(["cloud_notice", "route"]);
    expect(items[0]).toMatchObject({
      kind: "cloud_notice",
      provider: "OpenAI Remote",
      model: "gpt-4o",
      reason: "Local model does not support vision",
    });
  });

  it("a fallback cloud escalation emits a cloud_notice with escalation_reason and does not duplicate a plain note", () => {
    const items = applyRuntime(applyRuntime([], first), {
      requested: "auto",
      runtime: "remote-openai",
      name: "OpenAI Remote",
      model: "gpt-4o-agent",
      remote: true,
      escalated: true,
      escalation_reason: "Context length exceeded on local model",
      fallback: { from: "llama-server", note: "llama-server overflow" },
    });
    expect(items.map((i) => i.kind)).toEqual(["route", "cloud_notice", "route"]);
    expect(items[1]).toMatchObject({
      kind: "cloud_notice",
      provider: "OpenAI Remote",
      model: "gpt-4o-agent",
      reason: "Context length exceeded on local model",
    });
  });

  it("aiw.escalation appends a cloud_notice row for pre-turn hybrid vision or long_context escalation", () => {
    const items = reduce([], {
      type: "CUSTOM",
      name: "aiw.escalation",
      value: {
        reason: "long_context",
        runtime: "remote-openai",
        model: "gpt-4o",
      },
    });
    expect(items).toEqual([
      {
        kind: "cloud_notice",
        id: "cn-0",
        provider: "remote-openai",
        model: "gpt-4o",
        reason: "long_context",
      },
    ]);
  });

  it("aiw.cloud_budget appends a localized inline note and deduplicates adjacent repeats", () => {
    const payload = {
      used: 1200,
      limit: 1000,
      role: "vision",
      fallback: "local",
      message: "fallback message",
    };
    const once = reduce([], { type: "CUSTOM", name: "aiw.cloud_budget", value: payload });
    expect(once).toEqual([
      {
        kind: "note",
        id: "cb-0",
        text: "Budget cloud esaurito (1200/1000 token): il turno vision resta sul modello locale.",
      },
    ]);
    // Repeated fallback event for the same role must not append a duplicate adjacent note.
    const twice = reduce(once, { type: "CUSTOM", name: "aiw.cloud_budget", value: payload });
    expect(twice).toBe(once);
  });

  it("aiw.cloud_budget falls back to payload message when used or limit is missing and ignores empty payloads", () => {
    const fallback = reduce([], {
      type: "CUSTOM",
      name: "aiw.cloud_budget",
      value: { role: "plan", fallback: "local", message: "Cloud budget exhausted locally." },
    });
    expect(fallback).toEqual([{ kind: "note", id: "cb-0", text: "Cloud budget exhausted locally." }]);

    const ignored = reduce([], { type: "CUSTOM", name: "aiw.cloud_budget", value: { role: "plan" } });
    expect(ignored).toEqual([]);
  });
});
