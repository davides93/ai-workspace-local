import { afterEach, describe, expect, it, vi } from "vitest";
import { MockTransport } from "../../../shared/api/mock";
import type { AgentProfile, ChatExportFile, InferenceProfile, Session } from "../../../shared/api/types";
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

  it("supports full keyboard navigation in ExportChatMenu inside Sheet without closing Sheet on first Escape", async () => {
    setLanguageSetting("en");
    const onClose = vi.fn();
    const { user } = renderIn(
      <ConversationOptions session={SESSION} profile={PROFILE} agent={AGENT} onClose={onClose} />,
      new MockTransport(),
    );

    const exportBtn = screen.getByRole("button", { name: t("chat.esporta_chat") });
    expect(exportBtn).toHaveAttribute("aria-expanded", "false");
    expect(exportBtn).not.toHaveAttribute("aria-controls");

    // Enter opens the menu and focuses the first menuitem.
    exportBtn.focus();
    await user.keyboard("{Enter}");
    const menu = screen.getByRole("menu", { name: t("chat.esporta_la_sessione") });
    expect(exportBtn).toHaveAttribute("aria-expanded", "true");
    expect(exportBtn).toHaveAttribute("aria-controls", menu.id);

    const items = screen.getAllByRole("menuitem");
    expect(items).toHaveLength(4);
    for (const item of items) expect(item).toHaveAttribute("tabindex", "-1");
    expect(items[0]).toHaveFocus();

    // ArrowDown, ArrowUp, Home, End navigate with wrapping.
    await user.keyboard("{ArrowDown}");
    expect(items[1]).toHaveFocus();
    await user.keyboard("{End}");
    expect(items[3]).toHaveFocus();
    await user.keyboard("{ArrowDown}");
    expect(items[0]).toHaveFocus();
    await user.keyboard("{ArrowUp}");
    expect(items[3]).toHaveFocus();
    await user.keyboard("{Home}");
    expect(items[0]).toHaveFocus();

    // Tab closes the menu and restores focus to the trigger without closing the Sheet.
    await user.keyboard("{Tab}");
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
    expect(exportBtn).toHaveFocus();
    expect(onClose).not.toHaveBeenCalled();

    // Space opens and focuses the first item; ArrowUp on trigger opens and focuses the last item.
    await user.keyboard(" ");
    expect(screen.getAllByRole("menuitem")[0]).toHaveFocus();
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
    expect(exportBtn).toHaveFocus();
    expect(onClose).not.toHaveBeenCalled();

    await user.keyboard("{ArrowUp}");
    expect(screen.getAllByRole("menuitem")[3]).toHaveFocus();
    await user.keyboard("{Escape}");
    expect(exportBtn).toHaveFocus();
    expect(onClose).not.toHaveBeenCalled();

    await user.keyboard("{ArrowDown}");
    expect(screen.getAllByRole("menuitem")[0]).toHaveFocus();
    await user.keyboard("{Escape}");
    expect(exportBtn).toHaveFocus();
    expect(onClose).not.toHaveBeenCalled();

    // Second Escape closes the Sheet.
    await user.keyboard("{Escape}");
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("closes ExportChatMenu on external Sheet click without stealing focus and keeps trigger focusable during busy export", async () => {
    setLanguageSetting("en");
    let resolveExport!: (file: ChatExportFile) => void;
    const api = new MockTransport();
    api.exportSession = vi.fn(
      () =>
        new Promise<ChatExportFile>((resolve) => {
          resolveExport = resolve;
        }),
    );

    const { user } = renderIn(
      <ConversationOptions session={SESSION} profile={PROFILE} agent={AGENT} onClose={vi.fn()} />,
      api,
    );

    const exportBtn = screen.getByRole("button", { name: t("chat.esporta_chat") });
    const renameBtn = screen.getByRole("button", { name: t("chat.rinomina") });

    // Clicking an external focusable control in the Sheet closes the menu without pulling focus back.
    await user.click(exportBtn);
    expect(screen.getByRole("menu")).toBeInTheDocument();
    await user.click(renameBtn);
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
    expect(screen.getByRole("textbox", { name: t("chat.nuovo_titolo_della_sessione") })).toHaveFocus();
    await user.keyboard("{Escape}");

    // Starting an export keeps focus on the trigger with aria-disabled and aria-busy while blocking re-open.
    const exportBtnAfterRename = screen.getByRole("button", { name: t("chat.esporta_chat") });
    exportBtnAfterRename.focus();
    await user.keyboard("{Enter}");
    const jsonItem = screen.getByRole("menuitem", { name: t("chat.esporta_json") });
    expect(jsonItem).toHaveFocus();
    await user.keyboard("{Enter}");

    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
    await waitFor(() => expect(exportBtnAfterRename).toHaveAttribute("aria-busy", "true"));
    expect(exportBtnAfterRename).toHaveAttribute("aria-disabled", "true");
    expect(exportBtnAfterRename).not.toBeDisabled();
    expect(exportBtnAfterRename).toHaveFocus();

    // Trigger guards prevent opening while busy.
    await user.keyboard("{ArrowDown}");
    await user.click(exportBtnAfterRename);
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();

    resolveExport({
      format: "json",
      session_count: 1,
      file_name: "chat.json",
      content: "{}",
      mime_type: "application/json",
    });
    await waitFor(() => expect(exportBtnAfterRename).not.toHaveAttribute("aria-busy"));
    expect(exportBtnAfterRename).not.toHaveAttribute("aria-disabled");
  });

  it("saves customized session parameters as a new custom assistant", async () => {
    setLanguageSetting("en");
    const api = new MockTransport();
    const customizedSession: Session = {
      ...SESSION,
      system_prompt: "Always respond with bullet points.",
      inference_overrides: { temperature: 0.25 },
    };
    const { user } = renderIn(
      <ConversationOptions
        session={customizedSession}
        profile={PROFILE}
        agent={{ ...AGENT, inference_profile: "balanced" }}
        onPatchSession={vi.fn()}
        onClose={vi.fn()}
      />,
      api,
    );

    const details = screen.getByTestId("conv-advanced-params");
    await user.click(details.querySelector("summary")!);
    const saveBtn = await screen.findByRole("button", { name: t("chat.salva_come_assistente") });
    await user.click(saveBtn);

    const nameInput = await screen.findByLabelText(t("chat.salva_come_assistente_nome"));
    await user.type(nameInput, "Bullet Writer");
    await user.click(screen.getByRole("button", { name: t("chat.salva_come_assistente_conferma") }));

    await waitFor(async () => {
      const all = await api.agents();
      const created = all.find((a) => a.id === "bullet-writer");
      expect(created).toBeDefined();
      expect(created?.name).toBe("Bullet Writer");
      expect(created?.system_prompt).toBe("Always respond with bullet points.");
      expect(created?.inference_overrides).toEqual({ temperature: 0.25 });
    });
  });

  it("hides Save as assistant for paired DEVICE-only daemon clients", async () => {
    setLanguageSetting("en");
    const api = new MockTransport();
    const baseSystem = await api.system();
    api.system = vi.fn(async () => ({ ...baseSystem, mode: "daemon" as const, pairing_code: undefined }));
    const customizedSession: Session = {
      ...SESSION,
      inference_overrides: { temperature: 0.3 },
    };
    const { user } = renderIn(
      <ConversationOptions
        session={customizedSession}
        profile={PROFILE}
        agent={AGENT}
        onPatchSession={vi.fn()}
        onClose={vi.fn()}
      />,
      api,
    );

    const details = screen.getByTestId("conv-advanced-params");
    await user.click(details.querySelector("summary")!);
    await waitFor(() => expect(api.system).toHaveBeenCalled());
    await waitFor(() => expect(screen.queryByRole("button", { name: t("chat.salva_come_assistente") })).toBeNull());
    expect(screen.getByRole("button", { name: t("chat.ripristina_predefiniti") })).toBeInTheDocument();
  });

  it("shows accurate privacy notices for local_only and strict_privacy web search locks", () => {
    setLanguageSetting("en");
    const { rerender } = renderIn(
      <ConversationOptions
        session={SESSION}
        profile={PROFILE}
        agent={AGENT}
        webSearch={{ value: "auto", onChange: vi.fn(), privacyLocked: true, lockReason: "local_only" }}
        onClose={vi.fn()}
      />,
      new MockTransport(),
    );

    expect(screen.getByLabelText(t("chat.opz_ricerca_web"))).toBeDisabled();
    expect(screen.getByLabelText(t("chat.opz_ricerca_web"))).toHaveValue("off");
    expect(screen.getByTestId("conv-web-search-privacy-notice")).toHaveTextContent("Local only mode");

    rerender(
      <ConversationOptions
        session={SESSION}
        profile={PROFILE}
        agent={AGENT}
        webSearch={{ value: "auto", onChange: vi.fn(), privacyLocked: true, lockReason: "strict_privacy" }}
        onClose={vi.fn()}
      />,
    );

    expect(screen.getByLabelText(t("chat.opz_ricerca_web"))).toBeDisabled();
    expect(screen.getByLabelText(t("chat.opz_ricerca_web"))).toHaveValue("off");
    expect(screen.getByTestId("conv-web-search-privacy-notice")).toHaveTextContent("Strict privacy mode");
  });

  it("renders the Model section with unresolved status when profile is null", () => {
    setLanguageSetting("en");
    const autoAgent: AgentProfile = { ...AGENT, inference_profile: "auto:agent" };
    const statusText = "No suitable model is installed: download Qwen3 8B from Models.";
    const { unmount } = renderIn(
      <ConversationOptions
        session={SESSION}
        profile={null}
        profileId="auto:agent"
        modelStatus={statusText}
        agent={autoAgent}
        models={[]}
        onChooseProfile={vi.fn()}
        onClose={vi.fn()}
      />,
      new MockTransport(),
    );

    const modelSection = screen.getByTestId("conv-model-section");
    expect(modelSection).toHaveTextContent(t("chat.opz_nessun_modello_attivo"));
    expect(modelSection).toHaveTextContent(t("models.automatico_consigliato"));
    expect(screen.getByTestId("conv-model-unresolved")).toHaveTextContent(statusText);
    expect(document.getElementById("ws-opt-model")).toBeNull();

    unmount();

    // Falls back to the localized note when modelStatus is omitted.
    renderIn(
      <ConversationOptions session={SESSION} profile={null} agent={autoAgent} onClose={vi.fn()} />,
      new MockTransport(),
    );
    expect(screen.getByTestId("conv-model-unresolved")).toHaveTextContent(t("chat.opz_nessun_modello_nota"));
  });

  it("renders #ws-opt-model with auto:agent and one stored profile and allows switching and reverting to default", async () => {
    setLanguageSetting("en");
    const autoAgent: AgentProfile = { ...AGENT, inference_profile: "auto:agent" };
    const cloudProfile: InferenceProfile = {
      id: "cloud",
      name: "Cloud GPT",
      runtime_id: "openai",
      model: "gpt-4o",
      params: {},
    };
    const onChooseProfile = vi.fn();
    const api = new MockTransport();

    const { user, rerender } = renderIn(
      <ConversationOptions
        session={SESSION}
        profile={null}
        profileId="auto:agent"
        agent={autoAgent}
        models={[cloudProfile]}
        onChooseProfile={onChooseProfile}
        onClose={vi.fn()}
      />,
      api,
    );

    const select = screen.getByLabelText(t("chat.opz_modello_cambia"));
    expect(select).toHaveAttribute("id", "ws-opt-model");
    expect(select).toHaveValue("");

    await user.selectOptions(select, "cloud");
    expect(onChooseProfile).toHaveBeenCalledWith("cloud");

    // Once the single stored profile is chosen, keep the selector visible so the user can revert to auto:agent.
    rerender(
      <ConversationOptions
        session={SESSION}
        profile={cloudProfile}
        profileId="cloud"
        agent={autoAgent}
        models={[cloudProfile]}
        chosenProfile="cloud"
        onChooseProfile={onChooseProfile}
        onClose={vi.fn()}
      />,
    );

    const selectAfter = screen.getByLabelText(t("chat.opz_modello_cambia"));
    expect(selectAfter).toHaveValue("cloud");
    await user.selectOptions(selectAfter, "");
    expect(onChooseProfile).toHaveBeenCalledWith(null);
  });

  it("hides #ws-opt-model when the single stored profile is already the agent default and chosenProfile is unset", () => {
    setLanguageSetting("en");
    renderIn(
      <ConversationOptions
        session={SESSION}
        profile={PROFILE}
        profileId={PROFILE.id}
        agent={AGENT}
        models={[PROFILE]}
        onChooseProfile={vi.fn()}
        onClose={vi.fn()}
      />,
      new MockTransport(),
    );

    expect(screen.getByTestId("conv-model-section")).toBeInTheDocument();
    expect(document.getElementById("ws-opt-model")).toBeNull();
  });

  it("links all Select controls and the voice toggle button to their helper hints via aria-describedby", () => {
    setLanguageSetting("en");
    const secondProfile: InferenceProfile = {
      ...PROFILE,
      id: "fast",
      name: "Fast model",
    };

    renderIn(
      <ConversationOptions
        session={SESSION}
        profile={PROFILE}
        agent={AGENT}
        models={[PROFILE, secondProfile]}
        onChooseProfile={vi.fn()}
        onChooseMode={vi.fn()}
        routing={{
          workspaceDefault: "local_only",
          ceiling: null,
          onChange: vi.fn(),
        }}
        thinking={{ value: "auto", onChange: vi.fn() }}
        webSearch={{ value: "auto", onChange: vi.fn() }}
        voice={{
          status: undefined,
          supported: true,
          available: true,
          hasSession: true,
          canConvo: true,
          dictation: "off",
          convo: "off",
          level: 0,
          waitingApproval: false,
          toggleDictation: () => undefined,
          toggleConvo: vi.fn(),
          stopConvo: vi.fn(),
        }}
        onClose={vi.fn()}
      />,
      new MockTransport(),
    );

    const selectIds = [
      "ws-opt-model",
      "ws-opt-routing",
      "ws-opt-mode",
      "ws-opt-thinking",
      "ws-opt-web-search",
    ] as const;

    for (const id of selectIds) {
      const select = document.getElementById(id) as HTMLSelectElement;
      expect(select).not.toBeNull();
      const field = select.closest(".field");
      expect(field).not.toBeNull();
      const label = field?.querySelector(`label[for="${id}"]`);
      expect(label).toHaveClass("eyebrow");
      const hint = field?.querySelector(".hint");
      expect(hint?.id).toBeTruthy();
      expect(select).toHaveAttribute("aria-describedby", hint!.id);
    }

    const voiceBtn = screen.getByRole("button", { name: t("chat.opz_voce_avvia") });
    const voiceHint = screen.getByText(t("chat.opz_voce_hint"));
    expect(voiceHint.id).toBeTruthy();
    expect(voiceBtn).toHaveAttribute("aria-describedby", voiceHint.id);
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

  it("auto-expands Advanced parameters and Technical parameters when opened with initialSection='technical'", () => {
    setLanguageSetting("en");
    renderIn(
      <ConversationOptions
        session={{ ...SESSION, inference_overrides: { response_format: { type: "json_object" } } }}
        profile={PROFILE}
        agent={AGENT}
        initialSection="technical"
        onPatchSession={vi.fn()}
        onClose={vi.fn()}
      />,
      new MockTransport(),
    );

    expect(screen.getByTestId("conv-advanced-params")).toHaveAttribute("open");
    expect(screen.getByTestId("conv-technical-params")).toHaveAttribute("open");
    expect(screen.getByTestId("ws-opt-structured-output")).toBeInTheDocument();
    expect(screen.getByTestId("conv-technical-active-badge")).toHaveTextContent(
      t("chat.output_strutturato_attivo_badge"),
    );
  });

  it("scrolls to the structured reply when the sections around it are already open", () => {
    const original = Element.prototype.scrollIntoView;
    const calls: { target: string | null; closed: number }[] = [];
    Element.prototype.scrollIntoView = function (this: Element) {
      let closed = 0;
      for (let el = this.parentElement; el; el = el.parentElement)
        if (el instanceof HTMLDetailsElement && !el.open) closed++;
      calls.push({ target: this.getAttribute("data-testid"), closed });
    };
    try {
      renderIn(
        <ConversationOptions
          session={{ ...SESSION, inference_overrides: { response_format: { type: "json_object" } } }}
          profile={PROFILE}
          agent={AGENT}
          initialSection="technical"
          onPatchSession={vi.fn()}
          onClose={vi.fn()}
        />,
        new MockTransport(),
      );
      expect(calls).toEqual([{ target: "ws-opt-structured-output", closed: 0 }]);
    } finally {
      Element.prototype.scrollIntoView = original;
    }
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
