import { describe, expect, it } from "vitest";
import type { AgentProfile, InferenceProfile, RunState, Session } from "../../../shared/api/types";
import { computeContextUsage } from "./contextUsage";

const makeProfile = (context?: number): InferenceProfile => ({
  id: "prof-1",
  name: "Test Profile",
  runtime_id: "ollama",
  model: "llama3",
  params: { context },
});

const makeAgent = (context?: number): AgentProfile => ({
  id: "agent-1",
  name: "Test Agent",
  description: "Test agent description",
  inference_profile: "prof-1",
  system_prompt: "",
  tools: [],
  mode: "ask",
  sandbox: "workspace-write",
  max_turns: 8,
  inference_overrides: context !== undefined ? { context } : undefined,
});

const makeSession = (context?: number): Session => ({
  id: "sess-1",
  title: "Test Session",
  agent_id: "agent-1",
  created_at: "2026-01-01T00:00:00Z",
  updated_at: "2026-01-01T00:00:00Z",
  inference_overrides: context !== undefined ? { context } : undefined,
});

const makeUsage = (context_used: number, context_max?: number): NonNullable<RunState["usage"]> => ({
  prompt_tokens: 100,
  completion_tokens: 50,
  context_used,
  context_max,
});

describe("computeContextUsage", () => {
  it("returns zeroed usage and undefined tone when inputs are absent", () => {
    expect(computeContextUsage({})).toEqual({
      ctxUsed: 0,
      ctxMax: undefined,
      ctxPct: 0,
      tone: undefined,
    });
  });

  it("uses usage.context_max over session, agent, and profile overrides", () => {
    const result = computeContextUsage({
      usage: makeUsage(4000, 16000),
      session: makeSession(8192),
      agent: makeAgent(4096),
      profile: makeProfile(2048),
    });

    expect(result).toEqual({
      ctxUsed: 4000,
      ctxMax: 16000,
      ctxPct: 0.25,
      tone: undefined,
    });
  });

  it("falls back through session override, agent override, and profile context when provided", () => {
    const fromSession = computeContextUsage({
      usage: makeUsage(2048),
      session: makeSession(8192),
      agent: makeAgent(4096),
      profile: makeProfile(2048),
    });
    expect(fromSession.ctxMax).toBe(8192);
    expect(fromSession.ctxPct).toBe(0.25);

    const fromAgent = computeContextUsage({
      usage: makeUsage(2048),
      session: makeSession(undefined),
      agent: makeAgent(4096),
      profile: makeProfile(2048),
    });
    expect(fromAgent.ctxMax).toBe(4096);
    expect(fromAgent.ctxPct).toBe(0.5);

    const fromProfile = computeContextUsage({
      usage: makeUsage(1024),
      session: makeSession(undefined),
      agent: makeAgent(undefined),
      profile: makeProfile(2048),
    });
    expect(fromProfile.ctxMax).toBe(2048);
    expect(fromProfile.ctxPct).toBe(0.5);
  });

  it("uses only usage.context_max and profile context when session and agent are omitted", () => {
    const fromProfile = computeContextUsage({
      usage: makeUsage(1000),
      profile: makeProfile(4000),
    });
    expect(fromProfile).toEqual({
      ctxUsed: 1000,
      ctxMax: 4000,
      ctxPct: 0.25,
      tone: undefined,
    });

    const fromUsage = computeContextUsage({
      usage: makeUsage(1000, 8000),
      profile: makeProfile(4000),
    });
    expect(fromUsage).toEqual({
      ctxUsed: 1000,
      ctxMax: 8000,
      ctxPct: 0.125,
      tone: undefined,
    });
  });

  it("handles zero ctxMax without dividing by zero", () => {
    expect(
      computeContextUsage({
        usage: makeUsage(500, 0),
        profile: makeProfile(4096),
      }),
    ).toEqual({
      ctxUsed: 500,
      ctxMax: 0,
      ctxPct: 0,
      tone: undefined,
    });
  });

  it("applies normal, warn (> 0.7), and crit (> 0.85) meter tone thresholds", () => {
    expect(computeContextUsage({ usage: makeUsage(700, 1000) }).tone).toBeUndefined();
    expect(computeContextUsage({ usage: makeUsage(701, 1000) }).tone).toBe("warn");
    expect(computeContextUsage({ usage: makeUsage(850, 1000) }).tone).toBe("warn");
    expect(computeContextUsage({ usage: makeUsage(851, 1000) }).tone).toBe("crit");
  });
});
