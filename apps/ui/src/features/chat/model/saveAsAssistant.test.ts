import { describe, expect, it } from "vitest";
import type { AgentProfile, Session, SystemInfo } from "../../../shared/api/types";
import { buildAssistantFromSession, canSaveAssistants } from "./saveAsAssistant";

const BASE_AGENT: AgentProfile = {
  id: "assistant",
  name: "Assistente",
  description: "General assistant",
  inference_profile: "balanced",
  system_prompt: "Base prompt",
  tools: ["read_file", "grep"],
  mode: "ask",
  sandbox: "workspace-write",
  max_turns: 30,
  inference_overrides: { top_p: 0.9 },
};

const BASE_SESSION: Session = {
  id: "ses_1",
  agent_id: "assistant",
  title: "Test",
  created_at: "2026-12-20T00:00:00Z",
  updated_at: "2026-12-20T00:00:00Z",
  profile: "fast",
  mode: "auto-edit",
  system_prompt: "Be concise and review Rust code.",
  inference_overrides: { temperature: 0.2, max_tokens: 2048 },
};

describe("buildAssistantFromSession", () => {
  it("clones the active agent, applies session overrides, and assigns a unique slug id", () => {
    const existing: AgentProfile[] = [BASE_AGENT, { ...BASE_AGENT, id: "code-reviewer", name: "Code Reviewer" }];
    const built = buildAssistantFromSession(BASE_AGENT, BASE_SESSION, "  Code Reviewer  ", existing);

    expect(built.id).toBe("code-reviewer-2");
    expect(built.name).toBe("Code Reviewer");
    expect(built.inference_profile).toBe("fast");
    // The chat mode is more permissive than the agent's: it does not become the default.
    expect(built.mode).toBe("ask");
    expect(built.system_prompt).toBe("Be concise and review Rust code.");
    expect(built.inference_overrides).toEqual({
      temperature: 0.2,
      top_p: 0.9,
      max_tokens: 2048,
    });
    expect(built.tools).toEqual(["read_file", "grep"]);
    // Mutating the built agent does not affect the base agent.
    built.tools.push("shell");
    expect(BASE_AGENT.tools).toEqual(["read_file", "grep"]);
  });

  it("falls back to the base agent profile, mode, and prompt when the session does not override them", () => {
    const plainSession: Session = {
      id: "ses_2",
      agent_id: "assistant",
      title: "Plain",
      created_at: "2026-12-20T00:00:00Z",
      updated_at: "2026-12-20T00:00:00Z",
      inference_overrides: { temperature: 0.4 },
    };
    const built = buildAssistantFromSession(BASE_AGENT, plainSession, "Calm Helper", [BASE_AGENT]);
    expect(built.id).toBe("calm-helper");
    expect(built.inference_profile).toBe("balanced");
    expect(built.mode).toBe("ask");
    expect(built.system_prompt).toBe("Base prompt");
    expect(built.inference_overrides).toEqual({ temperature: 0.4, top_p: 0.9 });
  });
});

describe("buildAssistantFromSession: approval mode and harness", () => {
  const build = (base: Partial<AgentProfile>, session: Partial<Session>, harnessPrompt?: string) =>
    buildAssistantFromSession(
      { ...BASE_AGENT, ...base },
      { ...BASE_SESSION, system_prompt: undefined, ...session },
      "Copy",
      [BASE_AGENT],
      harnessPrompt,
    );

  it("keeps the more restrictive of the chat mode and the agent mode", () => {
    expect(build({ mode: "ask" }, { mode: "yolo" }).mode).toBe("ask");
    expect(build({ mode: "auto" }, { mode: "plan" }).mode).toBe("plan");
    expect(build({ mode: "yolo" }, { mode: "auto-edit" }).mode).toBe("auto-edit");
    expect(build({ mode: "auto" }, { mode: undefined }).mode).toBe("auto");
  });

  it("drops an own harness, which the new id cannot use, and keeps the effective prompt", () => {
    const own = { harness: { mode: "own", harness_id: "hrn_demo" } } as const;
    const built = build(own, {}, "Harness prompt.");
    expect(built).not.toHaveProperty("harness");
    expect(built.system_prompt).toBe("Harness prompt.");
    expect(build(own, { system_prompt: "Chat prompt." }, "Harness prompt.").system_prompt).toBe("Chat prompt.");
    expect(build(own, {}, "  ").system_prompt).toBe("Base prompt");
  });

  it("keeps an inherited harness, which any agent can use", () => {
    const harness = { mode: "inherit", harness_id: "hrn_domain" } as const;
    expect(build({ harness }, {}).harness).toEqual(harness);
  });
});

describe("canSaveAssistants", () => {
  const sys = (over: Partial<SystemInfo>): SystemInfo =>
    ({
      version: "0.5.0",
      mode: "daemon",
      data_dir: "/tmp/data",
      workspace_root: "/tmp/ws",
      uptime_s: 10,
      ...over,
    }) as SystemInfo;

  it("allows embedded, demo, and local daemon owners, and hides for paired DEVICE-only daemon clients", () => {
    expect(canSaveAssistants(undefined)).toBe(true);
    expect(canSaveAssistants(sys({ mode: "embedded" }))).toBe(true);
    expect(canSaveAssistants(sys({ mode: "demo" }))).toBe(true);
    expect(canSaveAssistants(sys({ mode: "daemon", pairing_code: "123456" }))).toBe(true);
    expect(canSaveAssistants(sys({ mode: "daemon", pairing_code: undefined }))).toBe(false);
  });
});
