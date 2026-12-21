import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { AgentProfile, InferenceProfile, Session, SessionPatchInput } from "../../../shared/api/types";
import { setLanguageSetting, t } from "../../../shared/i18n";
import { SessionOverridesFields } from "./SessionOverridesFields";

const BASE_SESSION: Session = {
  id: "ses_1",
  agent_id: "operator",
  title: "Test session",
  created_at: "2026-12-14T10:00:00.000Z",
  updated_at: "2026-12-14T12:00:00.000Z",
};

const PROFILE: InferenceProfile = {
  id: "local",
  name: "Local model",
  runtime_id: "llama",
  model: "qwen3-8b",
  params: { temperature: 0.7, top_p: 0.95, max_tokens: 4096, context: 32768 },
};

const AGENT: AgentProfile = {
  id: "operator",
  name: "Operator",
  description: "General assistant",
  inference_profile: "local",
  system_prompt: "",
  tools: [],
  mode: "ask",
  sandbox: "workspace-write",
  max_turns: 8,
};

afterEach(() => {
  setLanguageSetting("it");
});

describe("SessionOverridesFields", () => {
  it("preserves an unsaved System prompt draft when a debounced Temperature patch resolves and updates server overrides", async () => {
    setLanguageSetting("en");
    const user = userEvent.setup();
    let resolvePatch!: () => void;
    const onPatch = vi.fn(
      (_patch: SessionPatchInput) =>
        new Promise<void>((resolve) => {
          resolvePatch = resolve;
        }),
    );

    const { rerender } = render(
      <SessionOverridesFields
        session={BASE_SESSION}
        profile={PROFILE}
        agent={AGENT}
        running={false}
        idPrefix="test"
        onPatch={onPatch}
      />,
    );

    const tempInput = screen.getByRole("spinbutton", { name: t("chat.temperatura") });
    const promptInput = screen.getByRole("textbox", { name: t("chat.prompt_di_sistema") });

    await user.type(tempInput, "0.4");
    // Wait for the 300ms debounce to dispatch the temperature patch.
    await waitFor(() => expect(onPatch).toHaveBeenCalledWith({ inference_overrides: { temperature: 0.4 } }), {
      timeout: 1500,
    });

    // While the temperature patch is in flight, draft a system prompt (without blurring).
    await user.type(promptInput, "Always explain trade-offs concisely.");
    expect(promptInput).toHaveValue("Always explain trade-offs concisely.");

    // Simulate server update arriving as the temperature patch resolves.
    await act(async () => {
      resolvePatch();
    });
    const updatedSession: Session = {
      ...BASE_SESSION,
      inference_overrides: { temperature: 0.4 },
    };
    rerender(
      <SessionOverridesFields
        session={updatedSession}
        profile={PROFILE}
        agent={AGENT}
        running={false}
        idPrefix="test"
        onPatch={onPatch}
      />,
    );

    // Clean temperature stays synced, and dirty system prompt draft is preserved intact.
    expect(tempInput).toHaveValue(0.4);
    expect(promptInput).toHaveValue("Always explain trade-offs concisely.");
  });

  it("flushes valid pending numeric and system prompt drafts on unmount within 300ms", async () => {
    setLanguageSetting("en");
    const user = userEvent.setup();
    const onPatch = vi.fn(() => Promise.resolve());

    const { unmount } = render(
      <SessionOverridesFields
        session={BASE_SESSION}
        profile={PROFILE}
        agent={AGENT}
        running={false}
        idPrefix="test"
        onPatch={onPatch}
      />,
    );

    const tempInput = screen.getByRole("spinbutton", { name: t("chat.temperatura") });
    const promptInput = screen.getByRole("textbox", { name: t("chat.prompt_di_sistema") });

    // Edit temperature via fireEvent so we stay well within the 300ms debounce window.
    fireEvent.change(tempInput, { target: { value: "0.9" } });
    await user.type(promptInput, "Answer in bullet points");
    expect(onPatch).not.toHaveBeenCalled();

    unmount();

    expect(onPatch).toHaveBeenCalledTimes(1);
    expect(onPatch).toHaveBeenCalledWith({
      inference_overrides: { temperature: 0.9 },
      system_prompt: "Answer in bullet points",
    });
  });

  it("flushes valid pending edits to the previous session on session.id switch before resetting state", async () => {
    setLanguageSetting("en");
    const onPatchA = vi.fn(() => Promise.resolve());
    const onPatchB = vi.fn(() => Promise.resolve());

    const sessionB: Session = {
      ...BASE_SESSION,
      id: "ses_2",
      title: "Second session",
      inference_overrides: { temperature: 1.2 },
      system_prompt: "Session B prompt",
    };

    const { rerender } = render(
      <SessionOverridesFields
        session={BASE_SESSION}
        profile={PROFILE}
        agent={AGENT}
        running={false}
        idPrefix="test"
        onPatch={onPatchA}
      />,
    );

    const tempInput = screen.getByRole("spinbutton", { name: t("chat.temperatura") });
    fireEvent.change(tempInput, { target: { value: "0.5" } });
    expect(onPatchA).not.toHaveBeenCalled();

    rerender(
      <SessionOverridesFields
        session={sessionB}
        profile={PROFILE}
        agent={AGENT}
        running={false}
        idPrefix="test"
        onPatch={onPatchB}
      />,
    );

    expect(onPatchA).toHaveBeenCalledTimes(1);
    expect(onPatchA).toHaveBeenCalledWith({ inference_overrides: { temperature: 0.5 } });
    expect(onPatchB).not.toHaveBeenCalled();

    expect(screen.getByRole("spinbutton", { name: t("chat.temperatura") })).toHaveValue(1.2);
    expect(screen.getByRole("textbox", { name: t("chat.prompt_di_sistema") })).toHaveValue("Session B prompt");
  });

  it("renders plain-language labels, helper text, and a collapsed technical toggle in Simple mode", async () => {
    setLanguageSetting("en");
    const user = userEvent.setup();

    render(
      <SessionOverridesFields
        session={BASE_SESSION}
        profile={PROFILE}
        agent={AGENT}
        running={false}
        idPrefix="simple"
        mode="simple"
        onPatch={vi.fn()}
      />,
    );

    expect(screen.getByRole("spinbutton", { name: t("chat.creativita") })).toBeInTheDocument();
    expect(screen.getByText(t("chat.creativita_hint"))).toBeInTheDocument();
    expect(screen.getByRole("textbox", { name: t("chat.istruzioni_personalizzate") })).toBeInTheDocument();
    expect(screen.getByText(t("chat.istruzioni_personalizzate_hint"))).toBeInTheDocument();

    const techDisclosure = screen.getByTestId("conv-technical-params");
    expect(techDisclosure).not.toHaveAttribute("open");
    await user.click(screen.getByText(t("chat.parametri_tecnici_campionamento")));
    expect(techDisclosure).toHaveAttribute("open");
    expect(screen.getByRole("spinbutton", { name: t("chat.top_p") })).toBeInTheDocument();
    expect(screen.getByRole("spinbutton", { name: t("chat.max_token") })).toBeInTheDocument();
    expect(screen.getByRole("spinbutton", { name: t("chat.lunghezza_contesto") })).toBeInTheDocument();
  });

  it("displays an inline error alert and keeps the user's draft when onPatch rejects", async () => {
    setLanguageSetting("en");
    const user = userEvent.setup();
    const onPatch = vi.fn(() => Promise.reject(new Error("Server rejected override")));

    render(
      <SessionOverridesFields
        session={BASE_SESSION}
        profile={PROFILE}
        agent={AGENT}
        running={false}
        idPrefix="test"
        onPatch={onPatch}
      />,
    );

    const promptInput = screen.getByRole("textbox", { name: t("chat.prompt_di_sistema") });
    await user.type(promptInput, "Keep this draft");
    await user.tab();

    const alerts = await screen.findAllByRole("alert");
    expect(alerts).toHaveLength(1);
    expect(alerts[0]).toHaveTextContent("Server rejected override");
    expect(promptInput).toHaveValue("Keep this draft");
  });
});
