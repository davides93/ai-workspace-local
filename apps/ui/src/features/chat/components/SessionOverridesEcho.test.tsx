import { act, fireEvent } from "@testing-library/react";
import { useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { MockTransport } from "../../../shared/api/mock";
import type {
  AgentProfile,
  InferenceProfile,
  ResponseFormat,
  Session,
  SessionPatchInput,
} from "../../../shared/api/types";
import { setLanguageSetting, t } from "../../../shared/i18n";
import { renderIn, screen } from "../../../test-utils/render";
import { usePatchSession } from "../api";
import { InspectorBody } from "./Inspector";
import { SessionOverridesFields } from "./SessionOverridesFields";

const SESSION: Session = {
  id: "ses_1",
  agent_id: "operator",
  title: "Echo test",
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

const SCHEMA_AGENT: AgentProfile = {
  ...AGENT,
  output_schema: { type: "object", properties: { answer: { type: "string" } } },
};

const SAVED_FORMAT: ResponseFormat = {
  type: "json_schema",
  json_schema: { name: "custom", strict: false, schema: { type: "object", properties: { a: { type: "string" } } } },
};

/** The engine keeps JSON objects with sorted keys: what comes back is not the text that was sent. */
function sorted<T>(value: T): T {
  if (Array.isArray(value)) return value.map(sorted) as T;
  if (value && typeof value === "object") {
    const entries = Object.entries(value as Record<string, unknown>).sort(([a], [b]) => (a < b ? -1 : 1));
    return Object.fromEntries(entries.map(([k, v]) => [k, sorted(v)])) as T;
  }
  return value;
}

/** What `PATCH /api/sessions/:id` answers: the two values are replaced as a whole. */
function stored(session: Session, patch: SessionPatchInput): Session {
  const next = { ...session };
  if (patch.inference_overrides !== undefined) {
    next.inference_overrides = patch.inference_overrides ? sorted(patch.inference_overrides) : undefined;
  }
  if (patch.system_prompt !== undefined) next.system_prompt = patch.system_prompt ?? undefined;
  return next;
}

interface Call {
  patch: SessionPatchInput;
  answer: () => Promise<void>;
}

type Update = (fn: (s: Session) => Session) => void;

/** The fields over a chat held in state, which the test changes through `bind`. */
function Fields(props: {
  initial: Session;
  agent: AgentProfile;
  onPatch: (patch: SessionPatchInput) => Promise<unknown>;
  bind: (update: Update) => void;
}) {
  const [session, setSession] = useState(props.initial);
  props.bind(setSession);
  return (
    <SessionOverridesFields
      session={session}
      profile={PROFILE}
      agent={props.agent}
      running={false}
      idPrefix="test"
      onPatch={props.onPatch}
    />
  );
}

/** The Developer mode panel over a chat with one saved override; a patch is stored at once. */
function Panel() {
  const [session, setSession] = useState<Session>({ ...SESSION, inference_overrides: { temperature: 0.5 } });
  return (
    <InspectorBody
      runState={{ todos: [], shared: {} }}
      agent={AGENT}
      profile={PROFILE}
      session={session}
      pending={[]}
      running={false}
      compactAt={0.8}
      onPatchSession={async (patch) => setSession((s) => stored(s, patch))}
      onRespond={vi.fn()}
    />
  );
}

/** Two writes asked for one right after the other. */
function Writer({ id }: { id: string }) {
  const patch = usePatchSession();
  return (
    <button
      type="button"
      onClick={() => {
        patch.mutate({ id, patch: { system_prompt: "first" } });
        patch.mutate({ id, patch: { system_prompt: "second" } });
      }}
    >
      write
    </button>
  );
}

/** A parent that keeps the chat as the server would, answering only when the test says so. */
function server(initial: Session = SESSION) {
  const calls: Call[] = [];
  let update: Update = () => {};
  const onPatch = (patch: SessionPatchInput) =>
    new Promise<void>((resolve) => {
      calls.push({
        patch,
        answer: async () => {
          await act(async () => {
            update((s) => stored(s, patch));
            resolve();
          });
        },
      });
    });
  const view = (agent: AgentProfile = AGENT) => (
    <Fields initial={initial} agent={agent} onPatch={onPatch} bind={(u) => (update = u)} />
  );
  return { calls, onPatch, view, change: (fn: (s: Session) => Session) => act(async () => update(fn)) };
}

const temperature = () => screen.getByRole("spinbutton", { name: t("chat.temperatura") }) as HTMLInputElement;
const maxTokens = () => screen.getByRole("spinbutton", { name: t("chat.max_token") }) as HTMLInputElement;
const prompt = () => screen.getByRole("textbox", { name: t("chat.prompt_di_sistema") }) as HTMLTextAreaElement;
const schemaBox = () => screen.getByLabelText(t("chat.output_strutturato_schema_label")) as HTMLTextAreaElement;
const format = (label: "off" | "json_object" | "json_schema") =>
  screen.getByRole("button", { name: t(`chat.output_strutturato_${label}`) });
const type = (el: Element, value: string) => fireEvent.change(el, { target: { value } });
const pause = () => act(async () => void (await vi.advanceTimersByTimeAsync(400)));

beforeEach(() => {
  setLanguageSetting("en");
  vi.useFakeTimers({ shouldAdvanceTime: true });
});

afterEach(() => {
  vi.useRealTimers();
  setLanguageSetting("it");
});

describe("a parameter edit leaves the answer format alone", () => {
  it("does not switch off the assistant's output schema", async () => {
    const { calls, view } = server();
    renderIn(view(SCHEMA_AGENT), new MockTransport());

    type(temperature(), "0.5");
    fireEvent.blur(temperature());

    expect(calls.map((c) => c.patch)).toEqual([{ inference_overrides: { temperature: 0.5 } }]);
  });

  it("keeps a saved format exactly as it was", async () => {
    const { calls, view } = server({ ...SESSION, inference_overrides: { response_format: SAVED_FORMAT } });
    renderIn(view(), new MockTransport());

    fireEvent.blur(schemaBox());
    expect(calls).toHaveLength(0);
    type(temperature(), "0.5");
    fireEvent.blur(temperature());

    expect(calls.map((c) => c.patch)).toEqual([
      { inference_overrides: { temperature: 0.5, response_format: SAVED_FORMAT } },
    ]);
  });

  it("keeps an explicit text format", async () => {
    const { calls, view } = server({ ...SESSION, inference_overrides: { response_format: { type: "text" } } });
    renderIn(view(SCHEMA_AGENT), new MockTransport());

    type(temperature(), "0.5");
    fireEvent.blur(temperature());

    expect(calls[0].patch).toEqual({ inference_overrides: { temperature: 0.5, response_format: { type: "text" } } });
  });

  it("sends the text format when the user turns the format off, and keeps it while the save is unanswered", async () => {
    const { calls, view } = server();
    renderIn(view(SCHEMA_AGENT), new MockTransport());

    fireEvent.click(format("json_object"));
    fireEvent.click(format("off"));
    type(temperature(), "0.5");
    fireEvent.blur(temperature());

    expect(calls.map((c) => c.patch.inference_overrides)).toEqual([
      { response_format: { type: "json_object" } },
      { response_format: { type: "text" } },
      { temperature: 0.5, response_format: { type: "text" } },
    ]);
  });
});

describe("autosave does not rewrite what is being typed", () => {
  it("leaves the schema text as typed when the saved value comes back", async () => {
    const { calls, view } = server({
      ...SESSION,
      inference_overrides: { response_format: { type: "json_object" } },
    });
    renderIn(view(), new MockTransport());
    fireEvent.click(format("json_schema"));
    await calls[0].answer();

    const typed = '{"type":"object","properties":{"b":{"type":"string"}}}';
    type(schemaBox(), typed);
    await pause();
    await calls[1].answer();

    expect(schemaBox().value).toBe(typed);
  });

  it("leaves a number written differently", async () => {
    const { calls, view } = server();
    renderIn(view(), new MockTransport());

    type(temperature(), "1.0");
    await pause();
    await calls[0].answer();

    expect(temperature().value).toBe("1.0");
  });

  it("keeps the digits typed while the previous save is unanswered", async () => {
    const { calls, view } = server();
    renderIn(view(), new MockTransport());

    type(maxTokens(), "40");
    await pause();
    type(maxTokens(), "409");
    await calls[0].answer();
    expect(maxTokens().value).toBe("409");

    await pause();
    await calls[1].answer();
    expect(maxTokens().value).toBe("409");
    expect(calls[1].patch).toEqual({ inference_overrides: { max_tokens: 409 } });
  });

  it("keeps a prompt not yet saved when a number comes back", async () => {
    const { calls, view } = server();
    renderIn(view(), new MockTransport());

    type(temperature(), "0.5");
    await pause();
    type(prompt(), "Answer briefly");
    await calls[0].answer();

    expect(prompt().value).toBe("Answer briefly");
    fireEvent.blur(prompt());
    expect(calls[1].patch).toEqual({ system_prompt: "Answer briefly" });
  });

  it("saves a value taken back before the first save was answered", async () => {
    const { calls, view } = server();
    renderIn(view(), new MockTransport());

    type(temperature(), "0.5");
    await pause();
    type(temperature(), "");
    await pause();

    expect(calls.map((c) => c.patch)).toEqual([
      { inference_overrides: { temperature: 0.5 } },
      { inference_overrides: null },
    ]);
    await calls[0].answer();
    await calls[1].answer();
    expect(temperature().value).toBe("");
  });

  it("still shows a change made elsewhere to a field with nothing unsaved", async () => {
    const { calls, view, change } = server();
    renderIn(view(), new MockTransport());

    type(temperature(), "0.5");
    await pause();
    await calls[0].answer();
    await change((s) => ({
      ...s,
      inference_overrides: { temperature: 1.5, response_format: { type: "json_object" } },
    }));

    expect(temperature().value).toBe("1.5");
    expect(format("json_object")).toHaveAttribute("aria-pressed", "true");
  });

  it("keeps the value and offers it again when a save fails", async () => {
    const onPatch = vi.fn().mockRejectedValue(new Error("disk full"));
    renderIn(
      <SessionOverridesFields
        session={SESSION}
        profile={PROFILE}
        agent={AGENT}
        running={false}
        idPrefix="test"
        onPatch={onPatch}
      />,
      new MockTransport(),
    );

    type(temperature(), "0.5");
    await pause();
    expect(screen.getByRole("alert")).toHaveTextContent("disk full");
    expect(temperature().value).toBe("0.5");
    await act(async () => void fireEvent.blur(temperature()));

    expect(onPatch).toHaveBeenCalledTimes(2);
  });

  it("does not carry an unsaved value to another chat", async () => {
    const { view, change } = server();
    renderIn(view(), new MockTransport());

    type(prompt(), "Only for this chat");
    await change(() => ({ ...SESSION, id: "ses_2" }));

    expect(prompt().value).toBe("");
  });

  it("starts from clean fields after Reset to defaults", async () => {
    renderIn(<Panel />, new MockTransport());

    type(maxTokens(), "-1");
    await act(async () => void fireEvent.click(screen.getByRole("button", { name: t("chat.ripristina_predefiniti") })));

    expect(temperature().value).toBe("");
    expect(maxTokens().value).toBe("");
  });
});

describe("session writes keep their order", () => {
  it("does not send a save before the previous one is answered", async () => {
    const api = new MockTransport();
    const id = (await api.sessions())[0].id;
    const sent: SessionPatchInput[] = [];
    let release: () => void = () => {};
    const write = api.patchSession.bind(api);
    api.patchSession = async (sessionId, patch) => {
      sent.push(patch);
      if (sent.length === 1) await new Promise<void>((resolve) => (release = resolve));
      return write(sessionId, patch);
    };
    renderIn(<Writer id={id} />, api);

    fireEvent.click(screen.getByRole("button", { name: "write" }));
    await pause();
    expect(sent).toHaveLength(1);
    await act(async () => release());
    await pause();
    expect((await api.getSession(id)).system_prompt).toBe("second");
  });
});
