import { act, fireEvent } from "@testing-library/react";
import { useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { MockTransport } from "../../../shared/api/mock";
import type { AgentProfile, InferenceProfile, RunState, Session, SessionPatchInput } from "../../../shared/api/types";
import { setLanguageSetting, t } from "../../../shared/i18n";
import * as toastMod from "../../../shared/lib/toast";
import { renderIn, screen, waitFor } from "../../../test-utils/render";
import { usePatchSession, useSessions, useSetSessionMode, useSetSessionProfile } from "../api";
import { ConversationOptions } from "./ConversationOptions";
import { InspectorBody } from "./Inspector";

const PROFILE: InferenceProfile = {
  id: "local",
  name: "Local model",
  runtime_id: "llama",
  model: "qwen3-8b",
  params: { temperature: 0.7, top_p: 0.95, max_tokens: 2048, context: 32768 },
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

const RUN_STATE: RunState = { todos: [], shared: {} };

/** A transport whose PATCH writes only when the test releases it, so a slow answer can be forced. */
function gatedApi() {
  const api = new MockTransport();
  const calls: { patch: SessionPatchInput; release: () => Promise<void>; fail: (message: string) => Promise<void> }[] =
    [];
  const write = api.patchSession.bind(api);
  api.patchSession = (id: string, patch: SessionPatchInput) =>
    new Promise<Session>((resolve, reject) => {
      const settle = async () => {
        await act(async () => {
          await new Promise((r) => setTimeout(r, 20));
        });
      };
      calls.push({
        patch,
        release: async () => {
          await write(id, patch).then(resolve, reject);
          await settle();
        },
        fail: async (message) => {
          reject(new Error(message));
          await settle();
        },
      });
    });
  return { api, calls, write };
}

/** Releases every queued PATCH in the order the transport receives it, including the ones queued meanwhile. */
async function drain(calls: ReturnType<typeof gatedApi>["calls"], from = 0) {
  let i = from;
  for (let idle = 0; idle < 2; ) {
    if (i < calls.length) {
      await calls[i++].release();
      idle = 0;
    } else {
      idle++;
      await act(async () => {
        await new Promise((r) => setTimeout(r, 400));
      });
    }
  }
}

/** The slowest network: whatever is waiting is answered newest first, so an older write lands last. */
async function answerNewestFirst(calls: ReturnType<typeof gatedApi>["calls"]) {
  const done = new Set<number>();
  for (let idle = 0; idle < 2; ) {
    let next = calls.length - 1;
    while (next >= 0 && done.has(next)) next--;
    if (next >= 0) {
      done.add(next);
      await calls[next].release();
      idle = 0;
    } else {
      idle++;
      await act(async () => {
        await new Promise((r) => setTimeout(r, 400));
      });
    }
  }
}

const pause = (ms = 450) =>
  act(async () => {
    await new Promise((r) => setTimeout(r, ms));
  });

let ids: string[] = [];

/** As `ChatView`: the mutations live above the panel, which can be closed or moved to another chat. */
function Panel({ sessionId, simple }: { sessionId: string; simple?: boolean }) {
  const sessions = useSessions();
  const patch = usePatchSession();
  const setMode = useSetSessionMode();
  const setProfile = useSetSessionProfile();
  const [open, setOpen] = useState(true);
  const [chat, setChat] = useState(sessionId);
  const session = sessions.data?.find((s) => s.id === chat) ?? null;
  const onPatch = session ? (p: SessionPatchInput) => patch.mutateAsync({ id: session.id, patch: p }) : undefined;
  return (
    <>
      <button type="button" onClick={() => setOpen((o) => !o)}>
        toggle-panel
      </button>
      <button type="button" onClick={() => setChat((c) => (c === ids[0] ? ids[1] : ids[0]))}>
        switch-chat
      </button>
      {open && session && !simple && (
        <InspectorBody
          runState={RUN_STATE}
          agent={AGENT}
          profile={PROFILE}
          profiles={[PROFILE]}
          session={session}
          pending={[]}
          running={false}
          compactAt={0.8}
          onPatchSession={onPatch}
          onRespond={vi.fn()}
        />
      )}
      {open && session && simple && (
        <ConversationOptions
          session={session}
          profile={PROFILE}
          agent={AGENT}
          compactAt={0.8}
          models={[PROFILE]}
          chosenProfile={session.profile}
          onChooseProfile={(id) => setProfile.mutateAsync({ id: session.id, profile: id })}
          chosenMode={session.mode}
          onChooseMode={(mode) => setMode.mutateAsync({ id: session.id, mode })}
          running={false}
          onPatchSession={onPatch}
          onDeleted={vi.fn()}
          onClose={() => setOpen(false)}
        />
      )}
    </>
  );
}

async function mount(initial?: SessionPatchInput, simple?: boolean) {
  const { api, calls, write } = gatedApi();
  if (initial) await write(ids[0], initial);
  const view = renderIn(<Panel sessionId={ids[0]} simple={simple} />, api);
  await screen.findByRole("textbox", { name: t(simple ? "chat.istruzioni_personalizzate" : "chat.prompt_di_sistema") });
  return { ...view, api, calls, stored: () => api.getSession(ids[0]) };
}

const field = (name: string) => screen.getByRole("spinbutton", { name }) as HTMLInputElement;
const maxTokens = () => field(t("chat.max_token"));
const temperature = () => field(t("chat.temperatura"));
const topP = () => field(t("chat.top_p"));
const promptBox = () => screen.getByRole("textbox", { name: t("chat.prompt_di_sistema") }) as HTMLTextAreaElement;
const toggle = () => fireEvent.click(screen.getByRole("button", { name: "toggle-panel" }));
const switchChat = () => fireEvent.click(screen.getByRole("button", { name: "switch-chat" }));
const resetButton = () => screen.getByRole("button", { name: t("chat.ripristina_predefiniti") });
const change = (el: Element, value: string) => fireEvent.change(el, { target: { value } });

beforeEach(async () => {
  setLanguageSetting("en");
  const api = new MockTransport();
  ids = (await api.sessions())
    .filter((s) => !s.agent_id.startsWith("team:"))
    .slice(0, 2)
    .map((s) => s.id);
  for (const id of ids) {
    await api.patchSession(id, { inference_overrides: null, system_prompt: null, profile: null, mode: null });
  }
});

afterEach(() => {
  setLanguageSetting("it");
  vi.restoreAllMocks();
});

describe("typing while a session control is being saved", () => {
  it("keeps focus and takes the next keys of a number typed with a short pause", async () => {
    const { user, calls, stored } = await mount();

    await user.type(maxTokens(), "40");
    await waitFor(() => expect(calls).toHaveLength(1));
    expect(maxTokens()).toBeEnabled();
    expect(maxTokens()).toHaveFocus();
    await user.keyboard("96");
    expect(maxTokens().value).toBe("4096");
    await pause();

    await drain(calls);
    expect((await stored()).inference_overrides).toEqual({ max_tokens: 4096 });
    expect(maxTokens().value).toBe("4096");
  });

  it("keeps the temperature slider usable while its value is being saved", async () => {
    const { calls, stored } = await mount();
    const slider = screen.getByRole("slider", { name: t("chat.temperatura") });

    change(slider, "0.4");
    await waitFor(() => expect(calls).toHaveLength(1));
    expect(slider).toBeEnabled();
    change(slider, "1.3");
    await pause();

    await drain(calls);
    expect((await stored()).inference_overrides).toEqual({ temperature: 1.3 });
  });

  it("keeps the system prompt writable while it is being saved", async () => {
    const { user, calls, stored } = await mount();

    await user.type(promptBox(), "First");
    await user.tab();
    await waitFor(() => expect(calls).toHaveLength(1));
    expect(promptBox()).toBeEnabled();
    await user.type(promptBox(), " second");
    await user.tab();

    await drain(calls);
    expect((await stored()).system_prompt).toBe("First second");
    expect(promptBox()).toHaveValue("First second");
  });

  it("lets a saved prompt ending in a newline follow later changes", async () => {
    const { user, calls, client, api, stored } = await mount();

    await user.type(promptBox(), "Hello{Enter}");
    await user.tab();
    await waitFor(() => expect(calls).toHaveLength(1));
    await drain(calls);
    expect((await stored()).system_prompt).toBe("Hello\n");

    // Changed elsewhere (another window, the phone).
    const write = api.patchSession(ids[0], { system_prompt: "Changed elsewhere" });
    await waitFor(() => expect(calls).toHaveLength(2));
    await calls[1].release();
    await write;
    await act(() => client.invalidateQueries());

    await waitFor(() => expect(promptBox()).toHaveValue("Changed elsewhere"));
  });

  it("does not rewrite the text under the cursor when the saved number is written differently", async () => {
    const { user, calls } = await mount();

    await user.type(temperature(), "1.0");
    await waitFor(() => expect(calls).toHaveLength(1));
    await drain(calls);
    expect(temperature().value).toBe("1.0");
  });
});

describe("saves of the same chat do not overlap", () => {
  it("sends the next save only after the previous answer, so an old one cannot win", async () => {
    const { calls, stored } = await mount();

    change(maxTokens(), "40");
    await waitFor(() => expect(calls).toHaveLength(1));
    change(maxTokens(), "4096");
    await pause();
    expect(calls).toHaveLength(1);

    await calls[0].release();
    await waitFor(() => expect(calls).toHaveLength(2));
    await drain(calls, 1);
    expect((await stored()).inference_overrides).toEqual({ max_tokens: 4096 });
  });

  it("queues a system prompt save behind a numeric one", async () => {
    const { user, calls } = await mount();

    change(maxTokens(), "512");
    await waitFor(() => expect(calls).toHaveLength(1));
    await user.type(promptBox(), "Short answers");
    await user.tab();
    await pause(50);
    expect(calls).toHaveLength(1);
    await drain(calls);
    expect(calls).toHaveLength(2);
  });

  it("saves the original value typed back while another value is in flight", async () => {
    const { calls, stored } = await mount({ inference_overrides: { max_tokens: 1024 } });

    change(maxTokens(), "4096");
    await waitFor(() => expect(calls).toHaveLength(1));
    change(maxTokens(), "1024");
    await pause();

    await drain(calls);
    expect((await stored()).inference_overrides).toEqual({ max_tokens: 1024 });
    expect(maxTokens().value).toBe("1024");
  });

  it("flushes the original value typed back when the panel closes while another value is in flight", async () => {
    const { calls, stored } = await mount({ inference_overrides: { max_tokens: 1024 } });

    change(maxTokens(), "4096");
    await waitFor(() => expect(calls).toHaveLength(1));
    change(maxTokens(), "1024");
    toggle();

    await drain(calls);
    expect((await stored()).inference_overrides).toEqual({ max_tokens: 1024 });
  });

  it("keeps the newest of three values when the first answer arrives late", async () => {
    const { calls, stored } = await mount();

    change(maxTokens(), "4096");
    await waitFor(() => expect(calls).toHaveLength(1));
    change(maxTokens(), "8192");
    await pause();
    change(maxTokens(), "4096");
    await pause();

    await calls[0].release();
    expect(maxTokens().value).toBe("4096");
    await waitFor(() => expect(calls.length).toBeGreaterThan(1));
    await calls[1].release();
    expect(maxTokens().value).toBe("4096");
    await drain(calls, 2);
    expect((await stored()).inference_overrides).toEqual({ max_tokens: 4096 });
    expect(maxTokens().value).toBe("4096");
  });

  it("does not show Saved while a newer save is still waiting", async () => {
    const { calls } = await mount();

    change(maxTokens(), "40");
    await waitFor(() => expect(calls).toHaveLength(1));
    change(maxTokens(), "4096");
    await pause();
    await calls[0].release();
    expect(screen.getByTestId("inspector-save-status")).toHaveTextContent(t("chat.salvataggio_in_corso"));
    await drain(calls, 1);
  });
});

describe("Reset to defaults wins over older edits", () => {
  const INITIAL: SessionPatchInput = { inference_overrides: { temperature: 0.4 } };

  for (const simple of [false, true]) {
    it(`restores the defaults after blur has saved the draft (${simple ? "simple" : "developer"} mode)`, async () => {
      const { user, calls, stored } = await mount(INITIAL, simple);
      if (simple) await user.click(screen.getByText(t("chat.parametri_avanzati")));
      if (simple) await user.click(screen.getByText(t("chat.parametri_tecnici_campionamento")));

      await user.type(topP(), "0.5");
      await user.click(resetButton());

      await answerNewestFirst(calls);
      expect((await stored()).inference_overrides).toBeUndefined();
      expect(topP().value).toBe("");
    });
  }

  it("restores the defaults when the pending timer was never blurred", async () => {
    const { calls, stored } = await mount(INITIAL);

    change(maxTokens(), "512");
    fireEvent.click(resetButton());

    await drain(calls);
    expect((await stored()).inference_overrides).toBeUndefined();
    expect(maxTokens().value).toBe("");
    expect(temperature().value).toBe("");
  });

  it("restores the defaults when the panel closes right after the click", async () => {
    const { user, calls, stored } = await mount(INITIAL);

    await user.type(topP(), "0.5");
    await user.click(resetButton());
    toggle();

    await drain(calls);
    expect((await stored()).inference_overrides).toBeUndefined();
  });

  it("keeps an edit made after the click, without bringing back the values just reset", async () => {
    const { user, calls, stored } = await mount({ inference_overrides: { temperature: 0.4 }, system_prompt: "Old" });

    await user.click(resetButton());
    await user.type(maxTokens(), "512");
    await pause();

    await drain(calls);
    expect((await stored()).inference_overrides).toEqual({ max_tokens: 512 });
    expect((await stored()).system_prompt).toBeUndefined();
    expect(maxTokens().value).toBe("512");
    expect(temperature().value).toBe("");
    expect(promptBox()).toHaveValue("");
  });

  it("keeps an edit made after the click when the panel closes before the answer", async () => {
    const { user, calls, stored } = await mount(INITIAL);

    await user.click(resetButton());
    change(maxTokens(), "512");
    toggle();

    await drain(calls);
    expect((await stored()).inference_overrides).toEqual({ max_tokens: 512 });
  });

  it("shows the stored values again when the reset fails", async () => {
    const { user, calls } = await mount(INITIAL);

    await user.click(resetButton());
    await waitFor(() => expect(calls).toHaveLength(1));
    await calls[0].fail("Reset refused");

    expect(screen.getByRole("alert")).toHaveTextContent("Reset refused");
    await waitFor(() => expect(temperature().value).toBe("0.4"));
  });

  it("does not wipe the drafts of the chat opened while the reset was in flight", async () => {
    const { user, calls } = await mount(INITIAL);

    await user.click(resetButton());
    await waitFor(() => expect(calls).toHaveLength(1));
    switchChat();
    await user.type(promptBox(), "Draft of the other chat");
    await calls[0].release();

    expect(promptBox()).toHaveValue("Draft of the other chat");
  });
});

describe("the Saved badge waits for every save of the chat", () => {
  const badge = () => screen.getByTestId("inspector-save-status");
  const chooseMode = () => screen.getByRole("combobox", { name: t("chat.approvazione") });

  it("keeps saying Saving while the mode change queued after a field is unanswered", async () => {
    const { user, calls } = await mount();

    change(maxTokens(), "512");
    await waitFor(() => expect(calls).toHaveLength(1));
    await user.selectOptions(chooseMode(), "auto");
    await calls[0].release();

    expect(badge()).toHaveTextContent(t("chat.salvataggio_in_corso"));
    await drain(calls, 1);
    expect(badge()).toHaveTextContent(t("chat.salvato"));
  });

  it("keeps saying Saving while a field saved after the mode change is unanswered", async () => {
    const { user, calls } = await mount();

    await user.selectOptions(chooseMode(), "auto");
    await waitFor(() => expect(calls).toHaveLength(1));
    change(maxTokens(), "512");
    await pause();
    await calls[0].release();

    expect(badge()).toHaveTextContent(t("chat.salvataggio_in_corso"));
    await drain(calls, 1);
    expect(badge()).toHaveTextContent(t("chat.salvato"));
  });

  it("does not stay on Saving when a reset replaces a field save", async () => {
    const { user, calls } = await mount({ inference_overrides: { temperature: 0.4 } });

    change(maxTokens(), "512");
    await waitFor(() => expect(calls).toHaveLength(1));
    await user.click(resetButton());
    await drain(calls);

    expect(badge()).toHaveTextContent(t("chat.salvato"));
  });
});

describe("a failed save is announced exactly once", () => {
  const MESSAGE = "Disk full";

  async function setup() {
    const view = await mount();
    const toast = vi.spyOn(toastMod, "toast");
    const inline = () => screen.queryAllByRole("alert").filter((el) => el.textContent?.includes(MESSAGE));
    const announced = () => toast.mock.calls.filter(([text]) => text === MESSAGE);
    return { ...view, toast, inline, announced };
  }

  it("inline only while the panel is open", async () => {
    const { calls, inline, announced } = await setup();

    change(maxTokens(), "512");
    await waitFor(() => expect(calls).toHaveLength(1));
    await calls[0].fail(MESSAGE);

    expect(inline()).toHaveLength(1);
    expect(announced()).toHaveLength(0);
  });

  for (const [name, leave] of [
    ["the panel is closed", toggle],
    ["the chat changes", switchChat],
  ] as const) {
    it(`as one general notice when ${name} before the answer`, async () => {
      const { calls, inline, announced } = await setup();

      change(maxTokens(), "512");
      await waitFor(() => expect(calls).toHaveLength(1));
      leave();
      await calls[0].fail(MESSAGE);

      expect(inline()).toHaveLength(0);
      expect(announced()).toHaveLength(1);
    });

    it(`as one general notice when the flush fails because ${name}`, async () => {
      const { calls, inline, announced } = await setup();

      change(maxTokens(), "512");
      leave();
      await waitFor(() => expect(calls).toHaveLength(1));
      await calls[0].fail(MESSAGE);

      expect(inline()).toHaveLength(0);
      expect(announced()).toHaveLength(1);
    });

    it(`as one general notice for the mode selector when ${name} before the answer`, async () => {
      const { user, calls, inline, announced } = await setup();

      await user.selectOptions(screen.getByRole("combobox", { name: t("chat.approvazione") }), "auto");
      await waitFor(() => expect(calls).toHaveLength(1));
      leave();
      await calls[0].fail(MESSAGE);

      expect(inline()).toHaveLength(0);
      expect(announced()).toHaveLength(1);
    });
  }

  for (const [name, retry] of [
    ["the closing click itself retries it", async () => {}],
    [
      "Enter retried it before closing",
      async (user: { keyboard: (keys: string) => Promise<void> }) => {
        await user.keyboard("{Enter}");
      },
    ],
  ] as const) {
    it(`as one general notice when a failed value is in flight again because ${name}`, async () => {
      const { user, calls, inline, announced } = await setup();

      await user.type(maxTokens(), "512");
      await waitFor(() => expect(calls).toHaveLength(1));
      await calls[0].fail(MESSAGE);
      expect(inline()).toHaveLength(1);
      await retry(user);
      // A real click also blurs the field, just before the panel goes.
      await user.click(screen.getByRole("button", { name: "toggle-panel" }));
      await drain(calls.slice(0, 1));
      for (let i = 1; i < calls.length; i++) await calls[i].fail(MESSAGE);

      expect(calls.length).toBeGreaterThan(1);
      expect(inline()).toHaveLength(0);
      expect(announced()).toHaveLength(1);
    });
  }

  it("not again when closing the panel leaves a failed value untouched", async () => {
    const { calls, inline, announced } = await setup();

    change(maxTokens(), "512");
    await waitFor(() => expect(calls).toHaveLength(1));
    await calls[0].fail(MESSAGE);
    toggle();
    await pause();

    expect(inline()).toHaveLength(0);
    expect(calls).toHaveLength(1);
    expect(announced()).toHaveLength(0);
  });

  it("once when both the save in flight and the closing flush fail", async () => {
    const { calls, announced } = await setup();

    change(maxTokens(), "512");
    await waitFor(() => expect(calls).toHaveLength(1));
    change(maxTokens(), "4096");
    toggle();
    await calls[0].fail(MESSAGE);
    await waitFor(() => expect(calls).toHaveLength(2));
    await calls[1].fail(MESSAGE);

    expect(announced()).toHaveLength(1);
  });

  it("not at all when a newer save of the same value group succeeds after the panel closed", async () => {
    const { calls, announced, stored } = await setup();

    change(maxTokens(), "512");
    await waitFor(() => expect(calls).toHaveLength(1));
    change(maxTokens(), "4096");
    toggle();
    await calls[0].fail(MESSAGE);
    await drain(calls, 1);

    expect((await stored()).inference_overrides).toEqual({ max_tokens: 4096 });
    expect(announced()).toHaveLength(0);
  });
});
