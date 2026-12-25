import { act, fireEvent } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiError } from "../../../shared/api/http";
import { MockTransport } from "../../../shared/api/mock";
import type { AgEvent, Session, SessionPatchInput } from "../../../shared/api/types";
import * as toastMod from "../../../shared/lib/toast";
import { renderApp, screen, waitFor } from "../../../test-utils/render";

// Edits made while a reply is running, on the real chat view: the writes are held by the test, and so is the reply.

const A = "ses_pdf";
const B = "ses_cv";
/** A wide desktop: the run panel is the column next to the conversation. */
const WIDE = "(min-width: 1320px)";

beforeEach(() => {
  window.matchMedia = (query: string) =>
    ({
      matches: query === WIDE,
      media: query,
      onchange: null,
      addEventListener: () => {},
      removeEventListener: () => {},
      addListener: () => {},
      removeListener: () => {},
      dispatchEvent: () => false,
    }) as MediaQueryList;
});

afterEach(() => {
  vi.restoreAllMocks();
});

const tick = (ms = 30) => act(() => new Promise<void>((r) => setTimeout(r, ms)));
/** Longer than one check of a waiting edit for the end of the reply. */
const aCheck = () => tick(1300);

interface Call {
  id: string;
  patch: SessionPatchInput;
  done: boolean;
  release: () => Promise<void>;
  fail: (message: string) => Promise<void>;
}

function gated() {
  const api = new MockTransport();
  const find = (id: string) => (api as unknown as { findSession: (i: string) => Session }).findSession(id);
  // The demo data are module state: every test starts from chats without overrides.
  for (const id of [A, B]) {
    delete find(id).inference_overrides;
    delete find(id).system_prompt;
    delete find(id).mode;
  }
  const calls: Call[] = [];
  const write = api.patchSession.bind(api);
  const setMode = api.setSessionMode.bind(api);
  const gate = (id: string, patch: SessionPatchInput) =>
    new Promise<Session>((resolve, reject) => {
      const call: Call = {
        id,
        patch,
        done: false,
        release: async () => {
          call.done = true;
          await act(async () => {
            if (patch.mode !== undefined) await setMode(id, patch.mode);
            await write(id, patch).then(resolve, reject);
          });
          await tick();
        },
        fail: async (message) => {
          call.done = true;
          await act(async () => reject(new ApiError(500, message)));
          await tick();
        },
      };
      calls.push(call);
    });
  api.patchSession = gate;
  api.setSessionMode = (id, mode) => gate(id, { mode });

  // The reply: running from `startRun` until the test ends it, as `active-run` of the real engine says.
  const running = new Map<string, string>();
  const listeners = new Map<string, (e: AgEvent) => void>();
  let runs = 0;
  let holdReply = false;
  let answer = () => {};
  api.startRun = async (id: string) => {
    if (holdReply)
      await new Promise<void>((r) => {
        answer = r;
      });
    const runId = `run_test_${++runs}`;
    running.set(id, runId);
    return { run_id: runId };
  };
  const activeRun = vi.fn(async (id?: string) => running.get(id ?? "") ?? null);
  api.activeRun = activeRun;
  api.subscribeRun = (runId: string, onEvent: (e: AgEvent) => void) => {
    listeners.set(runId, onEvent);
    return () => {};
  };
  const finish = async (id = A) => {
    const runId = running.get(id) as string;
    running.delete(id);
    await act(async () => {
      listeners.get(runId)?.({ type: "RUN_FINISHED", threadId: id, runId } as AgEvent);
    });
    await tick();
  };
  const releaseAll = async () => {
    for (let i = 0; i < calls.length; i++) if (!calls[i].done) await calls[i].release();
  };
  const sent = (from = 0) => calls.slice(from).map((c) => [c.id, c.patch]);
  /** From now on a message stays unanswered until `startReply`. */
  const holdReplies = () => {
    holdReply = true;
  };
  const startReply = async () => {
    await act(async () => answer());
    await waitFor(() => expect(topP()).toBeDisabled());
  };
  return { api, calls, sent, finish, releaseAll, activeRun, find, holdReplies, startReply };
}

type Gated = ReturnType<typeof gated>;

const temperature = () => screen.getByRole("spinbutton", { name: "Temperatura" }) as HTMLInputElement;
const topP = () => screen.getByLabelText("Top P") as HTMLInputElement;
const promptBox = () => screen.getByLabelText("Prompt di sistema") as HTMLTextAreaElement;
const composer = () => screen.getByRole("textbox", { name: "Messaggio" });
const sendButton = () => screen.getByRole("button", { name: "Invia" });
const resetButton = () => screen.getByRole("button", { name: "Ripristina predefiniti" });
const togglePanel = async () => {
  await act(async () => {
    fireEvent.click(screen.getByRole("button", { name: "Pannello del run" }));
  });
  await tick();
};
const go = async (path: string) => {
  await act(async () => {
    location.hash = path;
    window.dispatchEvent(new HashChangeEvent("hashchange"));
  });
  await tick(80);
};
const set = async (el: HTMLElement, value: string) => {
  await act(async () => {
    fireEvent.change(el, { target: { value } });
  });
};
const blur = async (el: HTMLElement) => {
  await act(async () => {
    el.focus();
    el.blur();
  });
  await tick();
};

async function open(g: Gated) {
  const view = await renderApp({ route: `/chat/${A}`, mode: "developer", api: g.api });
  await screen.findByLabelText("Top P", {}, { timeout: 5000 });
  return view;
}

/** Sends a message, leaving the focus where it is. */
async function sendMessage() {
  await set(composer(), "via");
  await act(async () => {
    fireEvent.click(sendButton());
  });
  await waitFor(() => expect(topP()).toBeDisabled());
}

/**
 * Saved values, a message whose reply has not started yet, then "Reset to defaults" still unanswered. In this order:
 * a message sent while the reset is unanswered waits for it, so a reply running during a reset was asked for before.
 */
async function startReset(g: Gated) {
  await set(temperature(), "1");
  await set(topP(), "0.9");
  await blur(topP());
  await g.releaseAll();
  g.holdReplies();
  await set(composer(), "via");
  await act(async () => {
    fireEvent.click(sendButton());
  });
  await tick();
  await act(async () => {
    fireEvent.click(resetButton());
  });
  await tick();
}

const EDITS = {
  prompt: { box: promptBox, text: "written after", patch: { system_prompt: "written after" } },
  number: { box: topP, text: "0.5", patch: { inference_overrides: { top_p: 0.5 } } },
} as const;

/** Restore, edit before it answers, the reply starts, the reset answers while it runs. */
async function editAfterReset(g: Gated, field: keyof typeof EDITS) {
  await startReset(g);
  await set(EDITS[field].box(), EDITS[field].text);
  await blur(EDITS[field].box());
  await g.startReply();
  const before = g.calls.length;
  await g.releaseAll();
  return before;
}

describe("edits made while a reply is running", () => {
  for (const field of ["prompt", "number"] as const) {
    for (const how of ["stay", "close", "switch"] as const) {
      it(`${field} edited after a reset, reply running, ${how}: saved to its chat when the reply ends`, async () => {
        const g = gated();
        await open(g);
        const before = await editAfterReset(g, field);
        expect(screen.queryByText("Salvato")).toBeNull();
        if (how === "close") await togglePanel();
        if (how === "switch") await go(`#/chat/${B}`);
        await aCheck();
        expect(g.sent(before)).toEqual([]);

        await g.finish();
        await waitFor(() => expect(g.calls.length).toBeGreaterThan(before), { timeout: 3000 });
        expect(g.sent(before)).toEqual([[A, EDITS[field].patch]]);
        await g.releaseAll();
        expect(g.find(A)).toMatchObject(EDITS[field].patch);
        expect(g.find(B).system_prompt).toBeUndefined();
        expect(g.find(B).inference_overrides).toBeUndefined();

        if (how === "close") await togglePanel();
        if (how === "switch") await go(`#/chat/${A}`);
        expect(EDITS[field].box().value).toBe(EDITS[field].text);
      });
    }
  }

  for (const how of ["panel", "chat"] as const) {
    it(`reopened during the reply (${how}): the waiting text is shown and saved once`, async () => {
      const g = gated();
      await open(g);
      const before = await editAfterReset(g, "prompt");
      const away = () => (how === "panel" ? togglePanel() : go(`#/chat/${B}`));
      const back = () => (how === "panel" ? togglePanel() : go(`#/chat/${A}`));
      await away();
      await back();
      await away();
      await back();
      await aCheck();
      expect(promptBox().value).toBe("written after");
      expect(screen.queryByText("Salvato")).toBeNull();
      expect(g.sent(before)).toEqual([]);

      await g.finish();
      await waitFor(() => expect(g.calls.length).toBeGreaterThan(before), { timeout: 3000 });
      await g.releaseAll();
      await aCheck();
      expect(g.sent(before)).toEqual([[A, { system_prompt: "written after" }]]);
    });
  }

  it("the chat left behind does not hold back the writes of the other one", async () => {
    const g = gated();
    await open(g);
    const before = await editAfterReset(g, "prompt");
    await go(`#/chat/${B}`);
    await set(topP(), "0.4");
    await blur(topP());
    expect(g.sent(before)).toEqual([[B, { inference_overrides: { top_p: 0.4 } }]]);
    await g.releaseAll();
    expect(g.find(B).inference_overrides).toEqual({ top_p: 0.4 });
    expect(screen.getByText("Salvato")).toBeInTheDocument();
  });

  it("leaving the chat page keeps the edit until the reply ends", async () => {
    const g = gated();
    await open(g);
    const before = await editAfterReset(g, "number");
    await go("#/settings");
    await aCheck();
    expect(g.sent(before)).toEqual([]);
    await g.finish();
    await waitFor(() => expect(g.sent(before)).toEqual([[A, EDITS.number.patch]]), { timeout: 3000 });
  });

  it("a held edit that fails after the panel is closed: one toast, and it is not sent again", async () => {
    const toast = vi.spyOn(toastMod, "toast");
    const g = gated();
    await open(g);
    const before = await editAfterReset(g, "prompt");
    await togglePanel();
    await g.finish();
    await waitFor(() => expect(g.calls.length).toBeGreaterThan(before), { timeout: 3000 });
    await g.calls[before].fail("disk full");
    await aCheck();
    expect(g.calls).toHaveLength(before + 1);
    expect(toast.mock.calls.map((c) => c[0])).toEqual(["disk full"]);
  });

  it("a held edit that fails with the panel open: the error in the panel, never Saved", async () => {
    const g = gated();
    await open(g);
    const before = await editAfterReset(g, "number");
    await g.finish();
    await waitFor(() => expect(g.calls.length).toBeGreaterThan(before), { timeout: 3000 });
    await g.calls[before].fail("disk full");
    // The toast store outlives a test: look for the message under the field.
    expect(screen.getByText("disk full", { selector: ".field-error" })).toBeInTheDocument();
    expect(screen.queryByText("Salvato")).toBeNull();
    expect(topP().value).toBe("0.5");
  });

  it("a reset that fails after the panel is closed keeps the other saved numbers", async () => {
    const g = gated();
    await open(g);
    await startReset(g);
    await set(topP(), "0.3");
    await blur(topP());
    await g.startReply();
    await togglePanel();
    const before = g.calls.length;
    await g.calls[before - 1].fail("reset refused");
    await aCheck();
    expect(g.calls).toHaveLength(before);
    await g.finish();
    await waitFor(() => expect(g.calls.length).toBeGreaterThan(before), { timeout: 3000 });
    expect(g.sent(before)).toEqual([[A, { inference_overrides: { temperature: 1, top_p: 0.3 } }]]);
  });

  it("a reply that ends before the reset answers: the edit waits for the reset", async () => {
    const g = gated();
    await open(g);
    await startReset(g);
    await set(topP(), "0.3");
    await blur(topP());
    await g.startReply();
    await togglePanel();
    const before = g.calls.length;
    await g.finish();
    await aCheck();
    expect(g.calls).toHaveLength(before);
    await g.calls[before - 1].release();
    await waitFor(() => expect(g.calls.length).toBeGreaterThan(before), { timeout: 3000 });
    expect(g.sent(before)).toEqual([[A, { inference_overrides: { top_p: 0.3 } }]]);
  });

  it("a check that fails is not taken as the end of the reply", async () => {
    const g = gated();
    await open(g);
    const before = await editAfterReset(g, "prompt");
    await togglePanel();
    g.activeRun.mockRejectedValueOnce(new ApiError(503, "offline"));
    g.activeRun.mockRejectedValueOnce(new ApiError(503, "offline"));
    await aCheck();
    await aCheck();
    expect(g.sent(before)).toEqual([]);
    await g.finish();
    await waitFor(() => expect(g.sent(before)).toEqual([[A, EDITS.prompt.patch]]), { timeout: 3000 });
  });

  for (const how of ["stay", "close"] as const) {
    it(`a chat no longer found when the reply ends (${how}): the failed save is said once, and checks stop`, async () => {
      const toast = vi.spyOn(toastMod, "toast");
      const g = gated();
      await open(g);
      const before = await editAfterReset(g, "prompt");
      if (how === "close") await togglePanel();
      g.activeRun.mockRejectedValue(new ApiError(404, "not found"));
      await g.finish();
      await waitFor(() => expect(g.calls.length).toBeGreaterThan(before), { timeout: 3000 });
      await g.calls[before].fail("chat gone");
      const checks = g.activeRun.mock.calls.length;
      await aCheck();
      expect(g.activeRun.mock.calls).toHaveLength(checks);
      expect(g.sent(before)).toEqual([[A, EDITS.prompt.patch]]);
      expect(screen.queryByText("Salvataggio…")).toBeNull();
      if (how === "close") expect(toast.mock.calls.map((c) => c[0])).toEqual(["chat gone"]);
      else expect(screen.getByText("chat gone", { selector: ".field-error" })).toBeInTheDocument();
    });
  }

  for (const how of ["stay", "switch"] as const) {
    it(`a reply that starts with the focus still in the field (${how}) saves what was typed`, async () => {
      const g = gated();
      await open(g);
      await act(async () => {
        promptBox().focus();
      });
      await set(promptBox(), "not left yet");
      await sendMessage();
      if (how === "switch") await go(`#/chat/${B}`);
      await aCheck();
      expect(g.calls).toHaveLength(0);
      await g.finish();
      await waitFor(() => expect(g.sent()).toEqual([[A, { system_prompt: "not left yet" }]]), { timeout: 3000 });
      await g.releaseAll();
      if (how === "stay") expect(screen.getByText("Salvato")).toBeInTheDocument();
    });
  }

  it("a value put back before the run, while an older save is unanswered, is still saved last", async () => {
    const g = gated();
    await open(g);
    await set(topP(), "0.9");
    await blur(topP());
    await g.releaseAll();
    await set(topP(), "0.5");
    await blur(topP());
    await set(topP(), "0.9"); // not committed: still inside the debounce
    await sendMessage();
    await togglePanel();
    await g.releaseAll();
    await g.finish();
    await waitFor(() => expect(g.calls).toHaveLength(3), { timeout: 3000 });
    await g.releaseAll();
    expect(g.find(A).inference_overrides).toEqual({ top_p: 0.9 });
  });

  it("does not say Saved while the prompt is still being written after the numbers failed", async () => {
    const g = gated();
    await open(g);
    await set(temperature(), "1.3");
    await blur(temperature());
    await act(async () => {
      fireEvent.change(document.querySelector("#ws-insp-approval-mode") as HTMLSelectElement, {
        target: { value: "plan" },
      });
    });
    await set(promptBox(), "new prompt");
    await blur(promptBox());
    await g.calls[0].fail("numbers refused");
    await g.calls[1].release();
    expect(g.calls[2].done).toBe(false);
    expect(screen.queryByText("Salvato")).toBeNull();
    await g.releaseAll();
    expect(g.find(A).system_prompt).toBe("new prompt");
  });
});
