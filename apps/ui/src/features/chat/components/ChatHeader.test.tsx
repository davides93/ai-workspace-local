import { afterEach, describe, expect, it, vi } from "vitest";
import { MockTransport } from "../../../shared/api/mock";
import type { AgentProfile, InferenceProfile, Session } from "../../../shared/api/types";
import { setLanguageSetting, t } from "../../../shared/i18n";
import { renderIn, screen } from "../../../test-utils/render";
import { ChatHeader } from "./ChatHeader";

const SESSION: Session = {
  id: "ses_1",
  agent_id: "assistant",
  title: "Fresh chat",
  created_at: "2026-12-14T10:00:00.000Z",
  updated_at: "2026-12-14T12:00:00.000Z",
};

const AGENT: AgentProfile = {
  id: "assistant",
  name: "Assistant",
  description: "General assistant",
  inference_profile: "auto:agent",
  system_prompt: "",
  tools: [],
  mode: "ask",
  sandbox: "workspace-write",
  max_turns: 8,
};

const PROFILE: InferenceProfile = {
  id: "cloud",
  name: "Cloud profile",
  runtime_id: "openai",
  model: "gpt-4o",
  params: {},
};

afterEach(() => {
  setLanguageSetting("it");
});

describe("ChatHeader", () => {
  it("renders ws-model-btn with fallback label in Simple mode when profile is null under local_only routing", async () => {
    setLanguageSetting("en");
    const onOpenOptions = vi.fn();
    const { user } = renderIn(
      <ChatHeader
        session={SESSION}
        agent={AGENT}
        profile={null}
        routingMode={{ effective: "local_only", overridden: false }}
        running={false}
        simple
        onOpenOptions={onOpenOptions}
        inspectorOpen={false}
        onToggleInspector={vi.fn()}
        onOpenWorktree={vi.fn()}
      />,
      new MockTransport(),
    );

    const btn = screen.getByRole("button", { name: new RegExp(`^${t("chat.opzioni_conversazione")}`) });
    expect(btn).toHaveClass("ws-model-btn");
    expect(btn).toHaveTextContent(t("chat.opz_nessun_modello"));
    expect(screen.queryByTestId("chat-routing-pill")).toBeNull();

    await user.click(btn);
    expect(onOpenOptions).toHaveBeenCalledTimes(1);
  });

  it("renders the resolved role or profile name in ws-model-btn when profile is present in Simple mode", () => {
    setLanguageSetting("en");
    renderIn(
      <ChatHeader
        session={SESSION}
        agent={AGENT}
        profile={PROFILE}
        role="Smart"
        running={false}
        simple
        onOpenOptions={vi.fn()}
        inspectorOpen={false}
        onToggleInspector={vi.fn()}
        onOpenWorktree={vi.fn()}
      />,
      new MockTransport(),
    );

    const btn = screen.getByRole("button", { name: new RegExp(`^${t("chat.opzioni_conversazione")}`) });
    expect(btn).toHaveTextContent("Smart");
    expect(btn).not.toHaveTextContent(t("chat.opz_nessun_modello"));
  });

  it("does not render Simple-mode options pill in Developer mode when profile is null", () => {
    setLanguageSetting("en");
    renderIn(
      <ChatHeader
        session={SESSION}
        agent={AGENT}
        profile={null}
        running={false}
        simple={false}
        onOpenModelControls={vi.fn()}
        inspectorOpen={false}
        onToggleInspector={vi.fn()}
        onOpenWorktree={vi.fn()}
      />,
      new MockTransport(),
    );

    expect(document.querySelector(".ws-model-btn")).toBeNull();
  });
});
