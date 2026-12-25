import { fireEvent } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { MockTransport } from "../../../shared/api/mock";
import type { AgentProfile, InferenceProfile, RuntimeInfo, Session } from "../../../shared/api/types";
import { setLanguageSetting, t } from "../../../shared/i18n";
import { renderIn, screen } from "../../../test-utils/render";
import { SessionOverridesFields } from "./SessionOverridesFields";

const BASE_SESSION: Session = {
  id: "ses_1",
  agent_id: "operator",
  title: "Structured test",
  created_at: "2026-12-14T10:00:00.000Z",
  updated_at: "2026-12-14T12:00:00.000Z",
};

const PROFILE: InferenceProfile = {
  id: "local",
  name: "Local model",
  runtime_id: "llama",
  model: "qwen3-8b",
  params: { temperature: 0.2 },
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
