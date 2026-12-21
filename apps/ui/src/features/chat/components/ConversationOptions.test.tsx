import { afterEach, describe, expect, it, vi } from "vitest";
import { MockTransport } from "../../../shared/api/mock";
import type { AgentProfile, InferenceProfile, Session } from "../../../shared/api/types";
import { setLanguageSetting, t } from "../../../shared/i18n";
import { renderIn, screen, waitFor } from "../../../test-utils/render";
import { ConversationOptions } from "./ConversationOptions";

const SESSION: Session = {
  id: "ses_1",
  agent_id: "operator",
  title: "Original title",
  created_at: "2026-12-14T10:00:00.000Z",
  updated_at: "2026-12-14T12:00:00.000Z",
};

const PROFILE: InferenceProfile = {
  id: "local",
  name: "Local model",
  runtime_id: "llama",
  model: "qwen3-8b",
  params: {},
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

describe("ConversationOptions", () => {
  it("cancels inline rename on Escape without closing the sheet, restores focus, and closes the sheet on a second Escape", async () => {
    setLanguageSetting("en");
    const onClose = vi.fn();
    const { user } = renderIn(
      <ConversationOptions session={SESSION} profile={PROFILE} agent={AGENT} onClose={onClose} />,
      new MockTransport(),
    );

    const renameBtn = screen.getByRole("button", { name: t("chat.rinomina") });
    await user.click(renameBtn);

    const input = screen.getByRole("textbox", { name: t("chat.nuovo_titolo_della_sessione") });
    expect(input).toHaveFocus();
    expect(input.closest("form")).toHaveAttribute("data-own-keys", "");

    // First Escape cancels rename without closing the Sheet and restores focus to the Rename trigger.
    await user.keyboard("{Escape}");

    expect(onClose).not.toHaveBeenCalled();
    expect(screen.queryByRole("textbox", { name: t("chat.nuovo_titolo_della_sessione") })).not.toBeInTheDocument();
    expect(document.querySelector("[data-own-keys]")).toBeNull();

    const restoredRenameBtn = screen.getByRole("button", { name: t("chat.rinomina") });
    expect(restoredRenameBtn).toHaveFocus();

    // Second Escape closes the Sheet as expected.
    await user.keyboard("{Escape}");
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("ignores Escape cancel while a rename mutation is pending and lets it complete", async () => {
    setLanguageSetting("en");
    const onClose = vi.fn();
    let resolveRename!: (session: Session) => void;
    const api = new MockTransport();
    api.renameSession = vi.fn(
      () =>
        new Promise<Session>((resolve) => {
          resolveRename = resolve;
        }),
    );

    const { user } = renderIn(
      <ConversationOptions session={SESSION} profile={PROFILE} agent={AGENT} onClose={onClose} />,
      api,
    );

    await user.click(screen.getByRole("button", { name: t("chat.rinomina") }));
    const input = screen.getByRole("textbox", { name: t("chat.nuovo_titolo_della_sessione") });
    await user.clear(input);
    await user.type(input, "Updated title");
    await user.click(screen.getByRole("button", { name: t("chat.salva_il_titolo") }));

    await waitFor(() => expect(input).toBeDisabled());

    // Move focus to the cancel button inside the form and press Escape while pending.
    const cancelBtn = screen.getByRole("button", { name: t("chat.annulla_la_modifica") });
    cancelBtn.focus();
    await user.keyboard("{Escape}");

    expect(onClose).not.toHaveBeenCalled();
    expect(screen.getByRole("textbox", { name: t("chat.nuovo_titolo_della_sessione") })).toBeInTheDocument();

    resolveRename({ ...SESSION, title: "Updated title" });
    await waitFor(() =>
      expect(screen.queryByRole("textbox", { name: t("chat.nuovo_titolo_della_sessione") })).not.toBeInTheDocument(),
    );
    expect(onClose).not.toHaveBeenCalled();
    expect(screen.getByRole("button", { name: t("chat.rinomina") })).toHaveFocus();
  });

  it("links rename validation errors to the input via aria-describedby and clears them on edit or Escape", async () => {
    setLanguageSetting("en");
    const onClose = vi.fn();
    const { user } = renderIn(
      <ConversationOptions session={SESSION} profile={PROFILE} agent={AGENT} onClose={onClose} />,
      new MockTransport(),
    );

    await user.click(screen.getByRole("button", { name: t("chat.rinomina") }));
    const input = screen.getByRole("textbox", { name: t("chat.nuovo_titolo_della_sessione") });
    expect(input).not.toHaveAttribute("aria-describedby");
    expect(input).not.toHaveAttribute("aria-invalid");

    await user.clear(input);
    await user.click(screen.getByRole("button", { name: t("chat.salva_il_titolo") }));

    const alert = screen.getByRole("alert");
    expect(alert.id).toBeTruthy();
    expect(input).toHaveAttribute("aria-invalid", "true");
    expect(input).toHaveAttribute("aria-describedby", alert.id);

    // Editing clears the error and removes aria-describedby / aria-invalid.
    await user.type(input, "New");
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    expect(input).not.toHaveAttribute("aria-describedby");
    expect(input).not.toHaveAttribute("aria-invalid");

    // Trigger error again and verify Escape clears it and cancels rename.
    await user.clear(input);
    await user.click(screen.getByRole("button", { name: t("chat.salva_il_titolo") }));
    expect(screen.getByRole("alert")).toBeInTheDocument();

    input.focus();
    await user.keyboard("{Escape}");
    expect(onClose).not.toHaveBeenCalled();
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("renders <label htmlFor='ws-opt-mode'> only when onChooseMode is provided", () => {
    setLanguageSetting("en");
    const api = new MockTransport();

    const { unmount } = renderIn(
      <ConversationOptions session={SESSION} profile={PROFILE} agent={AGENT} onClose={vi.fn()} />,
      api,
    );

    expect(document.querySelector('label[for="ws-opt-mode"]')).toBeNull();
    expect(document.getElementById("ws-opt-mode")).toBeNull();
    const eyebrow = screen.getByText(t("chat.approvazione"));
    expect(eyebrow.tagName).toBe("SPAN");
    expect(eyebrow).toHaveClass("eyebrow");

    unmount();

    renderIn(
      <ConversationOptions
        session={SESSION}
        profile={PROFILE}
        agent={AGENT}
        onChooseMode={vi.fn()}
        onClose={vi.fn()}
      />,
      api,
    );

    const label = document.querySelector('label[for="ws-opt-mode"]');
    expect(label).not.toBeNull();
    expect(label?.textContent).toBe(t("chat.approvazione"));
    const select = screen.getByLabelText(t("chat.approvazione"));
    expect(select.tagName).toBe("SELECT");
    expect(select).toHaveAttribute("id", "ws-opt-mode");
  });

  it("renders the Auto/On/Off web search selector and updates the chosen mode", async () => {
    setLanguageSetting("en");
    const onChange = vi.fn();
    const { user } = renderIn(
      <ConversationOptions
        session={SESSION}
        profile={PROFILE}
        agent={AGENT}
        webSearch={{ value: "auto", onChange }}
        onClose={vi.fn()}
      />,
      new MockTransport(),
    );

    const select = screen.getByLabelText(t("chat.opz_ricerca_web"));
    expect(select).toBeEnabled();
    expect(select).toHaveValue("auto");
    await user.selectOptions(select, "on");
    expect(onChange).toHaveBeenCalledWith("on");
    await user.selectOptions(select, "off");
    expect(onChange).toHaveBeenCalledWith("off");
    expect(screen.queryByTestId("conv-web-search-privacy-notice")).toBeNull();
  });

  it("disables web search and shows a privacy notice with a link when search.provider is off", async () => {
    setLanguageSetting("en");
    const onClose = vi.fn();
    const { user } = renderIn(
      <ConversationOptions
        session={SESSION}
        profile={PROFILE}
        agent={AGENT}
        webSearch={{ value: "on", onChange: vi.fn(), privacyLocked: true }}
        onClose={onClose}
      />,
      new MockTransport(),
    );

    const select = screen.getByLabelText(t("chat.opz_ricerca_web"));
    expect(select).toBeDisabled();
    expect(select).toHaveValue("off");
    const notice = screen.getByTestId("conv-web-search-privacy-notice");
    expect(notice).toBeInTheDocument();
    const link = screen.getByRole("button", { name: t("chat.opz_ricerca_web_privacy_link") });
    await user.click(link);
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("omits raw tok/s from the context header and shows plain-language override guidance in Simple mode", async () => {
    setLanguageSetting("en");
    const { user } = renderIn(
      <ConversationOptions
        session={SESSION}
        profile={PROFILE}
        agent={AGENT}
        usage={{
          prompt_tokens: 1000,
          completion_tokens: 200,
          tokens_per_s: 52.4,
          context_used: 4200,
          context_max: 32768,
        }}
        onPatchSession={vi.fn()}
        onClose={vi.fn()}
      />,
      new MockTransport(),
    );

    const ctxSection = screen.getByTestId("conv-context-section");
    expect(ctxSection).toHaveTextContent("4200 / 32768");
    expect(ctxSection).not.toHaveTextContent("tok/s");

    const advanced = screen.getByTestId("conv-advanced-params");
    await user.click(screen.getByText(t("chat.parametri_avanzati")));
    expect(advanced).toHaveAttribute("open");
    expect(screen.getByText(t("chat.creativita_hint"))).toBeInTheDocument();
    expect(screen.getByText(t("chat.istruzioni_personalizzate_hint"))).toBeInTheDocument();
    expect(screen.getByTestId("conv-technical-params")).not.toHaveAttribute("open");
  });

  it("tracks saving, saved, and inline error states for model, approval mode, and reset", async () => {
    setLanguageSetting("en");
    const models: InferenceProfile[] = [
      PROFILE,
      { id: "fast", name: "Fast model", runtime_id: "llama", model: "qwen3-4b", params: {} },
    ];
    let resolveModel!: () => void;
    const onChooseProfile = vi.fn(
      () =>
        new Promise<void>((resolve) => {
          resolveModel = resolve;
        }),
    );
    const onChooseMode = vi.fn(() => Promise.reject(new Error("Mode update failed")));
    const onPatchSession = vi.fn(() => Promise.resolve());

    const { user } = renderIn(
      <ConversationOptions
        session={{ ...SESSION, inference_overrides: { temperature: 0.5 } }}
        profile={PROFILE}
        agent={AGENT}
        models={models}
        onChooseProfile={onChooseProfile}
        onChooseMode={onChooseMode}
        onPatchSession={onPatchSession}
        onClose={vi.fn()}
      />,
      new MockTransport(),
    );

    const modelSelect = screen.getByRole("combobox", { name: t("chat.opz_modello_cambia") });
    await user.selectOptions(modelSelect, "fast");
    expect(modelSelect).toBeDisabled();
    expect(screen.getByTestId("conv-save-status")).toHaveTextContent(t("chat.salvataggio_in_corso"));

    resolveModel();
    await waitFor(() => expect(modelSelect).toBeEnabled());
    expect(screen.getByTestId("conv-save-status")).toHaveTextContent(t("chat.salvato"));

    const modeSelect = screen.getByRole("combobox", { name: t("chat.approvazione") });
    await user.selectOptions(modeSelect, "auto");
    const alerts = await screen.findAllByRole("alert");
    expect(alerts).toHaveLength(1);
    expect(alerts[0]).toHaveTextContent("Mode update failed");
  });
});
