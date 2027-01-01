import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { MockTransport } from "../../../shared/api/mock";
import type {
  AgentProfile,
  InferenceProfile,
  RuntimeInfo,
  Session,
  SessionPatchInput,
} from "../../../shared/api/types";
import { setLanguageSetting, t } from "../../../shared/i18n";
import { renderIn } from "../../../test-utils/render";
import { MAX_SYSTEM_PROMPT_CHARS } from "../model/sessionOverrides";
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

const GRAMMAR_RUNTIME: RuntimeInfo = {
  id: "llama",
  name: "llama.cpp",
  kind: "embedded",
  description: "Embedded llama.cpp runtime",
  platforms: ["linux", "macos", "windows"],
  accelerators: ["cpu"],
  formats: ["gguf"],
  api: "none",
  capabilities: ["chat", "tools", "grammar"],
  status: "available",
  loaded_models: ["qwen3-8b"],
  settings_schema: { type: "object", properties: {} },
  settings: {},
};

const PLAIN_RUNTIME: RuntimeInfo = {
  id: "cloud",
  name: "Remote API",
  kind: "remote",
  description: "Remote API runtime",
  platforms: ["linux", "macos", "windows"],
  accelerators: ["cpu"],
  formats: ["remote"],
  api: "openai",
  capabilities: ["chat"],
  status: "available",
  loaded_models: ["gpt-4o"],
  settings_schema: { type: "object", properties: {} },
  settings: {},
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
    expect(screen.queryByTestId("conv-technical-active-badge")).not.toBeInTheDocument();
    expect(techDisclosure).toContainElement(screen.getByTestId("simple-structured-output"));
    await user.click(screen.getByText(t("chat.parametri_tecnici_campionamento")));
    expect(techDisclosure).toHaveAttribute("open");
    expect(screen.getByRole("spinbutton", { name: t("chat.top_p") })).toBeInTheDocument();
    expect(screen.getByRole("spinbutton", { name: t("chat.max_token") })).toBeInTheDocument();
    expect(screen.getByRole("spinbutton", { name: t("chat.lunghezza_contesto") })).toBeInTheDocument();
    expect(screen.getByText(t("chat.output_strutturato_simple_hint"))).toBeInTheDocument();
  });

  it("shows an Active badge and plain helper copy without grammar or fallback jargon in Simple mode (EN and IT)", async () => {
    for (const lang of ["en", "it"] as const) {
      setLanguageSetting(lang);
      const sessionWithSchema: Session = {
        ...BASE_SESSION,
        inference_overrides: {
          response_format: {
            type: "json_schema",
            json_schema: {
              name: "answer",
              strict: true,
              schema: { type: "object", properties: { answer: { type: "string" } } },
            },
          },
        },
      };

      const { unmount } = renderIn(
        <SessionOverridesFields
          session={sessionWithSchema}
          profile={PROFILE}
          agent={AGENT}
          runtime={GRAMMAR_RUNTIME}
          running={false}
          idPrefix="simple"
          mode="simple"
          defaultTechnicalOpen
          onPatch={vi.fn()}
        />,
        new MockTransport(),
      );

      const techDisclosure = screen.getByTestId("conv-technical-params");
      expect(techDisclosure).toHaveAttribute("open");
      expect(screen.getByTestId("conv-technical-active-badge")).toHaveTextContent(
        t("chat.output_strutturato_attivo_badge"),
      );
      const note = screen.getByTestId("simple-grammar-note");
      expect(note).toHaveTextContent(t("chat.output_strutturato_simple_note"));
      expect(note.textContent?.toLowerCase()).not.toContain("grammar");
      expect(note.textContent?.toLowerCase()).not.toContain("grammatica");
      expect(note.textContent?.toLowerCase()).not.toContain("fallback");
      unmount();
    }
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

describe("SessionOverridesFields structured output", () => {
  it("toggles between Off, JSON object, and JSON Schema and emits response_format patches", async () => {
    setLanguageSetting("en");
    const onPatch = vi.fn();
    const { user } = renderIn(
      <SessionOverridesFields
        session={BASE_SESSION}
        profile={PROFILE}
        agent={AGENT}
        runtime={GRAMMAR_RUNTIME}
        running={false}
        idPrefix="test"
        onPatch={onPatch}
      />,
      new MockTransport(),
    );

    await user.click(screen.getByRole("button", { name: t("chat.output_strutturato_json_object") }));
    expect(onPatch).toHaveBeenLastCalledWith({
      inference_overrides: { response_format: { type: "json_object" } },
    });

    await user.click(screen.getByRole("button", { name: t("chat.output_strutturato_json_schema") }));
    expect(onPatch).toHaveBeenLastCalledWith({
      inference_overrides: {
        response_format: {
          type: "json_schema",
          json_schema: {
            name: "answer",
            strict: true,
            schema: expect.objectContaining({ type: "object" }),
          },
        },
      },
    });
    expect(screen.getByTestId("test-schema-valid")).toHaveTextContent(t("chat.output_strutturato_schema_valido"));
    expect(screen.getByTestId("test-grammar-note")).toHaveTextContent(
      t("chat.output_strutturato_grammar_note", { runtime: "llama" }),
    );
  });

  it("clears response_format when switching back to Off", async () => {
    setLanguageSetting("en");
    const onPatch = vi.fn();
    const sessionWithJson: Session = {
      ...BASE_SESSION,
      inference_overrides: { response_format: { type: "json_object" } },
    };
    const { user } = renderIn(
      <SessionOverridesFields
        session={sessionWithJson}
        profile={PROFILE}
        agent={AGENT}
        runtime={GRAMMAR_RUNTIME}
        running={false}
        idPrefix="test"
        onPatch={onPatch}
      />,
      new MockTransport(),
    );

    await user.click(screen.getByRole("button", { name: t("chat.output_strutturato_off") }));
    expect(onPatch).toHaveBeenLastCalledWith({ inference_overrides: null });
  });

  it("validates JSON Schema inline and only patches when valid", () => {
    setLanguageSetting("en");
    const onPatch = vi.fn();
    const sessionWithSchema: Session = {
      ...BASE_SESSION,
      inference_overrides: {
        response_format: {
          type: "json_schema",
          json_schema: {
            name: "response",
            strict: true,
            schema: { type: "object", properties: { answer: { type: "string" } } },
          },
        },
      },
    };

    renderIn(
      <SessionOverridesFields
        session={sessionWithSchema}
        profile={PROFILE}
        agent={AGENT}
        runtime={GRAMMAR_RUNTIME}
        running={false}
        idPrefix="test"
        onPatch={onPatch}
      />,
      new MockTransport(),
    );

    const textarea = screen.getByLabelText(t("chat.output_strutturato_schema_label"));
    expect(screen.getByTestId("test-schema-valid")).toBeInTheDocument();

    fireEvent.change(textarea, { target: { value: "{invalid json" } });
    fireEvent.blur(textarea);
    expect(screen.getByRole("alert")).toBeInTheDocument();
    expect(onPatch).not.toHaveBeenCalled();

    fireEvent.change(textarea, {
      target: { value: JSON.stringify({ type: "object", properties: { status: { type: "string" } } }) },
    });
    expect(screen.getByTestId("test-schema-valid")).toBeInTheDocument();
    fireEvent.blur(textarea);
    expect(onPatch).toHaveBeenCalledWith({
      inference_overrides: {
        response_format: {
          type: "json_schema",
          json_schema: {
            name: "answer",
            strict: true,
            schema: { type: "object", properties: { status: { type: "string" } } },
          },
        },
      },
    });
  });

  it("shows fallback note when runtime lacks grammar capability and locks controls while running", () => {
    setLanguageSetting("en");
    const sessionWithJson: Session = {
      ...BASE_SESSION,
      inference_overrides: {
        response_format: { type: "json_object" },
      },
    };

    renderIn(
      <SessionOverridesFields
        session={sessionWithJson}
        profile={PROFILE}
        agent={AGENT}
        runtime={PLAIN_RUNTIME}
        running={true}
        idPrefix="test"
        onPatch={vi.fn()}
      />,
      new MockTransport(),
    );

    expect(screen.getByTestId("test-grammar-note")).toHaveTextContent(t("chat.output_strutturato_fallback_note"));
    expect(screen.getByRole("button", { name: t("chat.output_strutturato_off") })).toBeDisabled();
    expect(screen.getByRole("button", { name: t("chat.output_strutturato_json_object") })).toBeDisabled();
    expect(screen.getByRole("button", { name: t("chat.output_strutturato_json_schema") })).toBeDisabled();
  });
});

describe("SessionOverridesFields structured output with per-chat drafts", () => {
  const SCHEMA = { type: "object", properties: { status: { type: "string" } } };
  const fields = (session: Session, onPatch: (patch: SessionPatchInput) => void) => (
    <SessionOverridesFields
      session={session}
      profile={PROFILE}
      agent={AGENT}
      runtime={GRAMMAR_RUNTIME}
      running={false}
      idPrefix="test"
      onPatch={onPatch}
    />
  );

  it("sends a schema typed just before switching chat to the chat it was typed in", () => {
    setLanguageSetting("en");
    const first: Session = { ...BASE_SESSION, inference_overrides: { temperature: 0.4 } };
    const onPatchFirst = vi.fn();
    const onPatchSecond = vi.fn();
    const { rerender } = render(fields(first, onPatchFirst));

    fireEvent.click(screen.getByRole("button", { name: t("chat.output_strutturato_json_schema") }));
    onPatchFirst.mockClear();
    fireEvent.change(screen.getByLabelText(t("chat.output_strutturato_schema_label")), {
      target: { value: JSON.stringify(SCHEMA) },
    });
    rerender(fields({ ...BASE_SESSION, id: "ses_2" }, onPatchSecond));

    expect(onPatchFirst).toHaveBeenCalledExactlyOnceWith({
      inference_overrides: {
        temperature: 0.4,
        response_format: { type: "json_schema", json_schema: { name: "answer", strict: true, schema: SCHEMA } },
      },
    });
    expect(onPatchSecond).not.toHaveBeenCalled();
    expect(screen.queryByLabelText(t("chat.output_strutturato_schema_label"))).not.toBeInTheDocument();
  });

  it("sends nothing while the typed schema is not valid, not even an older valid one", () => {
    setLanguageSetting("en");
    const onPatch = vi.fn();
    const session: Session = {
      ...BASE_SESSION,
      inference_overrides: { response_format: { type: "json_object" } },
    };
    const { unmount } = render(fields(session, onPatch));

    fireEvent.click(screen.getByRole("button", { name: t("chat.output_strutturato_json_schema") }));
    onPatch.mockClear();
    const schema = screen.getByLabelText(t("chat.output_strutturato_schema_label"));
    fireEvent.change(schema, { target: { value: JSON.stringify(SCHEMA) } });
    fireEvent.change(schema, { target: { value: "{broken" } });
    fireEvent.change(screen.getByRole("spinbutton", { name: t("chat.temperatura") }), { target: { value: "0.3" } });
    unmount();

    expect(onPatch).not.toHaveBeenCalled();
  });

  it("links inline errors, helper hints, and slider aria-valuetext via Field primitives across all six controls", () => {
    setLanguageSetting("en");
    const { rerender } = render(
      <SessionOverridesFields
        session={BASE_SESSION}
        profile={PROFILE}
        agent={AGENT}
        runtime={GRAMMAR_RUNTIME}
        running={false}
        mode="simple"
        idPrefix="a11y"
        onPatch={vi.fn()}
      />,
    );

    // Simple mode renders helper hints linked to temperature slider, temperature input, and system prompt
    const tempSlider = screen.getByRole("slider", { name: t("chat.creativita") });
    const tempNumber = screen.getByRole("spinbutton", { name: t("chat.creativita") });
    const tempHint = screen.getByText(t("chat.creativita_hint"));
    expect(tempSlider).toHaveAttribute("aria-valuetext", "0.7");
    expect(tempSlider).toHaveAttribute("aria-describedby", tempHint.id);
    expect(tempNumber).toHaveAttribute("aria-describedby", tempHint.id);

    const promptInput = screen.getByRole("textbox", { name: t("chat.istruzioni_personalizzate") });
    const promptHint = screen.getByText(t("chat.istruzioni_personalizzate_hint"));
    expect(promptInput).toHaveAttribute("aria-describedby", promptHint.id);

    // Trigger invalid temperature and verify error precedes hint in aria-describedby and sets aria-invalid on both slider and input
    fireEvent.change(tempNumber, { target: { value: "9" } });
    const tempError = screen.getByRole("alert");
    expect(tempNumber).toHaveAttribute("aria-invalid", "true");
    expect(tempSlider).toHaveAttribute("aria-invalid", "true");
    expect(tempNumber).toHaveAttribute("aria-describedby", `${tempError.id} ${tempHint.id}`);
    expect(tempSlider).toHaveAttribute("aria-describedby", `${tempError.id} ${tempHint.id}`);

    // Switch to developer mode and trigger invalid values on top-p, max-tokens, context, system-prompt, and response-schema
    rerender(
      <SessionOverridesFields
        session={BASE_SESSION}
        profile={PROFILE}
        agent={AGENT}
        runtime={GRAMMAR_RUNTIME}
        running={false}
        mode="developer"
        idPrefix="a11y"
        onPatch={vi.fn()}
      />,
    );

    const topP = screen.getByLabelText(t("chat.top_p"));
    fireEvent.change(topP, { target: { value: "2" } });
    expect(topP).toHaveAttribute("aria-invalid", "true");
    expect(topP.getAttribute("aria-describedby")).toBeTruthy();
    expect(document.getElementById(topP.getAttribute("aria-describedby")!)).toHaveAttribute("role", "alert");

    const maxTokens = screen.getByLabelText(t("chat.max_token"));
    fireEvent.change(maxTokens, { target: { value: "0" } });
    expect(maxTokens).toHaveAttribute("aria-invalid", "true");
    expect(document.getElementById(maxTokens.getAttribute("aria-describedby")!)).toHaveAttribute("role", "alert");

    const context = screen.getByLabelText(t("chat.lunghezza_contesto"));
    fireEvent.change(context, { target: { value: "-5" } });
    expect(context).toHaveAttribute("aria-invalid", "true");
    expect(document.getElementById(context.getAttribute("aria-describedby")!)).toHaveAttribute("role", "alert");

    const devPrompt = screen.getByLabelText(t("chat.prompt_di_sistema"));
    fireEvent.change(devPrompt, { target: { value: "x".repeat(MAX_SYSTEM_PROMPT_CHARS + 1) } });
    expect(devPrompt).toHaveAttribute("aria-invalid", "true");
    expect(document.getElementById(devPrompt.getAttribute("aria-describedby")!)).toHaveAttribute("role", "alert");

    fireEvent.click(screen.getByRole("button", { name: t("chat.output_strutturato_json_schema") }));
    const schemaArea = screen.getByLabelText(t("chat.output_strutturato_schema_label"));
    fireEvent.change(schemaArea, { target: { value: "{bad" } });
    expect(schemaArea).toHaveAttribute("aria-invalid", "true");
    expect(document.getElementById(schemaArea.getAttribute("aria-describedby")!)).toHaveAttribute("role", "alert");
  });
});
