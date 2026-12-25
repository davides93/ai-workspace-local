import { afterEach, describe, expect, it, vi } from "vitest";
import { MockTransport } from "../../../shared/api/mock";
import type { AgentProfile, Session } from "../../../shared/api/types";
import { setLanguageSetting, t } from "../../../shared/i18n";
import { renderIn, screen, waitFor } from "../../../test-utils/render";
import { SaveAsAssistantDialog } from "./SaveAsAssistantDialog";

const SESSION: Session = {
  id: "ses_1",
  agent_id: "operator",
  title: "Harness chat",
  created_at: "2026-12-20T10:00:00.000Z",
  updated_at: "2026-12-20T10:00:00.000Z",
  inference_overrides: { temperature: 0.2 },
};

const OWN = { mode: "own", harness_id: "hrn_demo" } as const;

/** The seeded `operator` with a prompt of its own, bound to `hrn_demo` (active version 0). */
async function boundAgent(api: MockTransport, over: Partial<AgentProfile> = {}): Promise<AgentProfile> {
  const operator = (await api.agents()).find((a) => a.id === "operator")!;
  return api.saveAgent({ ...operator, system_prompt: "Profile prompt.", mode: "ask", harness: OWN, ...over });
}

// The mock keeps its agents at module level, so each test saves under its own name.
async function save(api: MockTransport, agent: AgentProfile, session: Session, name: string) {
  setLanguageSetting("en");
  const view = renderIn(<SaveAsAssistantDialog agent={agent} session={session} onClose={vi.fn()} />, api);
  await view.user.type(screen.getByLabelText(t("chat.salva_come_assistente_nome")), name);
  await view.user.click(screen.getByRole("button", { name: t("chat.salva_come_assistente_conferma") }));
  return view;
}

async function created(api: MockTransport, id: string) {
  await waitFor(async () => expect((await api.agents()).some((a) => a.id === id)).toBe(true));
  return (await api.agents()).find((a) => a.id === id)!;
}

afterEach(() => {
  setLanguageSetting("it");
});

describe("SaveAsAssistantDialog", () => {
  it("drops an own harness and saves the prompt of its active version", async () => {
    const api = new MockTransport();
    const agent = await boundAgent(api);
    await api.activateHarness("hrn_demo", 1, 0);
    await save(api, agent, SESSION, "Versioned");
    const copy = await created(api, "versioned");
    expect(copy.harness).toBeUndefined();
    expect(copy.system_prompt).toBe((await api.harnessVersion("hrn_demo", 1)).files["prompt.md"]);
  });

  it("drops an own harness and saves the chat's prompt when the chat has one", async () => {
    const api = new MockTransport();
    const agent = await boundAgent(api);
    await save(api, agent, { ...SESSION, system_prompt: "Chat prompt." }, "Chat copy");
    const copy = await created(api, "chat-copy");
    expect(copy.harness).toBeUndefined();
    expect(copy.system_prompt).toBe("Chat prompt.");
  });

  it("keeps the agent's prompt when the own harness has no usable prompt", async () => {
    const api = new MockTransport();
    const agent = await boundAgent(api);
    api.harnessVersion = vi.fn(async () => ({ n: 1, files: { "prompt.md": "  \n" } }));
    await save(api, agent, SESSION, "Blank");
    expect((await created(api, "blank")).system_prompt).toBe("Profile prompt.");
  });

  it("saves nothing when the harness prompt cannot be read", async () => {
    const api = new MockTransport();
    const agent = await boundAgent(api);
    api.harnessVersion = vi.fn(async () => {
      throw new Error("harness unreadable");
    });
    await save(api, agent, SESSION, "Unreadable");
    expect(await screen.findByRole("alert")).toHaveTextContent("harness unreadable");
    expect((await api.agents()).some((a) => a.id === "unreadable")).toBe(false);
  });

  it("does not make a more permissive chat mode the default, and says which mode is saved", async () => {
    const api = new MockTransport();
    const operator = (await api.agents()).find((a) => a.id === "operator")!;
    const agent = { ...operator, mode: "ask" as const };
    setLanguageSetting("en");
    const { user } = renderIn(
      <SaveAsAssistantDialog agent={agent} session={{ ...SESSION, mode: "yolo" }} onClose={vi.fn()} />,
      api,
    );
    const note = screen.getByTestId("save-assistant-mode");
    expect(note).toHaveTextContent(t("chat.chiedi"));
    expect(note).toHaveTextContent(t("chat.senza_freni"));
    await user.type(screen.getByLabelText(t("chat.salva_come_assistente_nome")), "Strict");
    await user.click(screen.getByRole("button", { name: t("chat.salva_come_assistente_conferma") }));
    expect((await created(api, "strict")).mode).toBe("ask");
  });
});
