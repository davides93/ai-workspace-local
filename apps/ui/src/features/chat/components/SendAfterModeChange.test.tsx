import { act, fireEvent } from "@testing-library/react";
import { useEffect } from "react";
import { afterEach, beforeEach, describe, expect, it, onTestFinished, vi } from "vitest";
import { ApiError } from "../../../shared/api/http";
import { MockTransport } from "../../../shared/api/mock";
import { configLayers } from "../../../shared/api/mock/fixtures";
import type {
  AgEvent,
  BranchSessionInput,
  RoutingMode,
  Session,
  SessionPatchInput,
  ThinkingMode,
} from "../../../shared/api/types";
import * as toastMod from "../../../shared/lib/toast";
import { setStoredUiMode } from "../../../shared/lib/uiMode";
import { renderApp, renderIn, screen, waitFor, within } from "../../../test-utils/render";
import {
  useBranchSession,
  usePatchSession,
  useSetSessionMode,
  useSetSessionProfile,
  useSetSessionRoutingMode,
} from "../api";
import * as drafts from "../model/drafts";
import { forgetThinkingChoice, setThinkingChoice } from "../model/thinkingChoice";
import { useConversation } from "../useConversation";

// The server reads the approval mode when a run starts: the fake one below writes down the mode each run starts with,
// while the test holds the writes of the session controls unanswered.

const A = "ses_pdf";
const B = "ses_cv";
const WIDE = "(min-width: 1320px)";

beforeEach(() => {
  // What waits for a chat is module state, as the demo data are: no test finds what an earlier one left there.
  const aside = drafts as { setAside?: (key: string, extras: { files: []; collections: [] }) => void };
  for (const key of [A, B, "__temp__"]) {
    drafts.setDraft(key, "");
    aside.setAside?.(key, { files: [], collections: [] });
  }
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

/** The demo workspace says nothing about cloud routing: «hybrid_auto» lets the chats go to the cloud. */
const workspace = () => configLayers.find((l) => l.name === "workspace")?.values as Record<string, unknown>;

afterEach(() => {
  vi.restoreAllMocks();
  delete workspace()["routing.mode"];
  forgetThinkingChoice(A);
});

const tick = (ms = 30) => act(() => new Promise<void>((r) => setTimeout(r, ms)));

interface Write {
  id: string;
  patch: SessionPatchInput;
  done: boolean;
  release: () => Promise<void>;
  fail: (message: string) => Promise<void>;
}

/** `[how it started, the chat, the approval mode the server had for it]`. */
type Start = [string, string, string | null];

function server() {
  const api = new MockTransport();
  const find = (id: string) => (api as unknown as { findSession: (i: string) => Session }).findSession(id);
  // The demo data are module state: every test starts from chats without overrides.
  for (const id of [A, B]) {
    delete find(id).inference_overrides;
    delete find(id).system_prompt;
    delete find(id).mode;
    delete find(id).profile;
    delete find(id).routing_mode;
  }
  const writes: Write[] = [];
  const patch = api.patchSession.bind(api);
  const setMode = api.setSessionMode.bind(api);
  const setRouting = api.setSessionRoutingMode.bind(api);
  const gate = (id: string, input: SessionPatchInput) =>
    new Promise<Session>((resolve, reject) => {
      const write: Write = {
        id,
        patch: input,
        done: false,
        release: async () => {
          write.done = true;
          await act(async () => {
            // The demo server saves the routing through the method this test holds: go to the real one.
            const { routing_mode, ...rest } = input;
            if (input.mode !== undefined) await setMode(id, input.mode);
            if (routing_mode !== undefined) await setRouting(id, routing_mode);
            await patch(id, rest).then(resolve, reject);
          });
          await tick();
        },
        fail: async (message) => {
          write.done = true;
          await act(async () => reject(new ApiError(500, message)));
          await tick();
        },
      };
      writes.push(write);
    });
  api.patchSession = gate;
  api.setSessionMode = (id, mode) => gate(id, { mode });
  api.setSessionRoutingMode = (id, routing_mode) => gate(id, { routing_mode });

  const starts: Start[] = [];
  /** `[how it started, the chat, its model profile, its routing]`, as the server had them. */
  const ran: [string, string, string | null, RoutingMode | null][] = [];
  /** The reasoning asked for with every message sent. */
  const thinking: (ThinkingMode | undefined)[] = [];
  const running = new Map<string, string>();
  const listeners = new Map<string, (e: AgEvent) => void>();
  let runs = 0;
  const start = (how: string, id: string) => {
    starts.push([how, id, find(id).mode ?? null]);
    ran.push([how, id, find(id).profile ?? null, find(id).routing_mode ?? null]);
    const run_id = `run_test_${++runs}`;
    running.set(id, run_id);
    return { run_id };
  };
  api.startRun = async (id: string, _input?: string, _kind?: string, reasoning?: ThinkingMode) => {
    thinking.push(reasoning);
    return start("send", id);
  };
  api.editMessage = async (id: string) => start("edit", id);
  api.regenerateMessage = async (id: string) => start("regenerate", id);
  api.retryRun = async (id: string) => start("retry", id);
  api.activeRun = async (id?: string) => running.get(id ?? "") ?? null;
  api.subscribeRun = (runId: string, onEvent: (e: AgEvent) => void) => {
    listeners.set(runId, onEvent);
    return () => {};
  };

  const branches: string[] = [];
  const branch = api.branchSession.bind(api);
  const held: (() => void)[] = [];
  let holdBranches = false;
  api.branchSession = async (id: string, input?: BranchSessionInput) => {
    const child = await branch(id, input);
    branches.push(child.id);
    if (holdBranches) await new Promise<void>((r) => held.push(r));
    return child;
  };

  /** Answers everything, including the writes that were waiting behind an earlier one. */
  const releaseAll = async () => {
    for (let i = 0; i < writes.length; i++) if (!writes[i].done) await writes[i].release();
    await tick();
  };
  return {
    api,
    find,
    writes,
    starts,
    ran,
    thinking,
    branches,
    releaseAll,
    /** A run started elsewhere (another device, a channel): the chat finds it when it is opened. */
    startElsewhere: (id: string) => running.set(id, `run_other_${++runs}`),
    finish: async (id: string) => {
      const runId = running.get(id) as string;
      running.delete(id);
      await act(async () => {
        listeners.get(runId)?.({ type: "RUN_FINISHED", threadId: id, runId } as AgEvent);
      });
      await tick();
    },
    holdBranches: () => {
      holdBranches = true;
    },
    releaseBranches: async () => {
      await act(async () => {
        for (const r of held.splice(0)) r();
      });
      await tick(80);
    },
  };
}

type Server = ReturnType<typeof server>;

const composer = () => screen.getByRole("textbox", { name: "Messaggio" }) as HTMLTextAreaElement;
const modeSelect = () => screen.getByRole("combobox", { name: "Approvazione" }) as HTMLSelectElement;
const temperature = () => screen.getByRole("spinbutton", { name: "Temperatura" }) as HTMLInputElement;
const click = async (el: HTMLElement) => {
  await act(async () => {
    fireEvent.click(el);
  });
  await tick();
};
const set = async (el: HTMLElement, value: string) => {
  await act(async () => {
    fireEvent.change(el, { target: { value } });
  });
  await tick();
};
const go = async (id: string) => {
  await act(async () => {
    location.hash = `#/chat/${id}`;
    window.dispatchEvent(new HashChangeEvent("hashchange"));
  });
  await tick(80);
};
const send = async (text = "via") => {
  await set(composer(), text);
  await click(screen.getByRole("button", { name: "Invia" }));
};
const attach = async (name: string) => {
  const input = document.querySelector('input[type="file"]') as HTMLInputElement;
  await act(async () => {
    fireEvent.change(input, { target: { files: [new File(["x"], name, { type: "text/plain" })] } });
  });
  await tick();
};
const leavePage = async () => {
  await act(async () => {
    location.hash = "#/settings";
    window.dispatchEvent(new HashChangeEvent("hashchange"));
  });
  await tick(80);
};
const togglePanel = () => click(screen.getByRole("button", { name: "Pannello del run" }));
/** A parameter whose save stays unanswered. */
const slowParameter = async () => {
  await set(temperature(), "1");
  await act(async () => {
    temperature().focus();
    temperature().blur();
  });
  await tick();
};

async function developer(s: Server, mode?: Session["mode"]) {
  s.find(A).mode = mode;
  const view = await renderApp({ route: `/chat/${A}`, mode: "developer", api: s.api });
  await screen.findByLabelText("Top P", {}, { timeout: 5000 });
  return view;
}

describe("a message never starts with a looser approval mode than the last choice: developer panel", () => {
  it("«Piano» while a parameter is still being saved: the message waits and starts in plan", async () => {
    const s = server();
    await developer(s, "yolo");
    await slowParameter();
    await set(modeSelect(), "plan");
    await send();
    expect(s.starts).toEqual([]);
    expect(composer().value).toBe("via");
    expect(composer()).toBeDisabled();

    await s.releaseAll();
    await waitFor(() => expect(s.starts).toEqual([["send", A, "plan"]]));
    expect(composer().value).toBe("");
  });

  it("a reset still in queue does not undo the «Piano» chosen after it", async () => {
    const s = server();
    s.find(A).system_prompt = "breve";
    await developer(s, "yolo");
    await click(screen.getByRole("button", { name: "Ripristina predefiniti" }));
    // Reopening the panel frees its selector, with the reset still unanswered.
    await togglePanel();
    await togglePanel();
    await set(modeSelect(), "plan");
    await send();
    expect(s.starts).toEqual([]);
    expect(s.writes.map((w) => w.patch.mode)).toEqual([null]);

    await s.writes[0].release();
    expect(s.starts).toEqual([]);
    await s.releaseAll();
    await waitFor(() => expect(s.starts).toEqual([["send", A, "plan"]]));
    expect(s.find(A).mode).toBe("plan");
  });

  it("saving the mode fails: nothing starts, text and file stay, the error is shown", async () => {
    const toast = vi.spyOn(toastMod, "toast");
    const s = server();
    await developer(s, "yolo");
    await set(modeSelect(), "plan");
    await attach("note.txt");
    await send();
    await s.writes[0].fail("boom");

    expect(s.starts).toEqual([]);
    await waitFor(() => expect(toast).toHaveBeenCalledWith("Impossibile avviare il run: boom", "crit"));
    expect(composer().value).toBe("via");
    expect(composer()).toBeEnabled();
    expect(screen.getByText("note.txt")).toBeInTheDocument();
    // The selector is back on what the server has: the next send uses what is shown.
    expect(modeSelect().value).toBe("yolo");
  });

  it("another chat's slow save holds back neither the choice nor the message of this one", async () => {
    const s = server();
    await developer(s, "yolo");
    await set(modeSelect(), "ask");
    await go(B);
    await set(modeSelect(), "plan");
    await send();
    expect(s.writes.map((w) => [w.id, w.patch.mode])).toEqual([
      [A, "ask"],
      [B, "plan"],
    ]);
    await s.writes[1].release();
    await waitFor(() => expect(s.starts).toEqual([["send", B, "plan"]]));
    expect(s.writes[0].done).toBe(false);
  });

  it("a message left waiting in one chat does not block the composer of another", async () => {
    const s = server();
    await developer(s, "yolo");
    await set(modeSelect(), "plan");
    await send("per A");
    await go(B);
    expect(composer()).toBeEnabled();
    await send("per B");
    await waitFor(() => expect(s.starts).toEqual([["send", B, null]]));

    await s.releaseAll();
    expect(s.starts).toEqual([["send", B, null]]);
    await go(A);
    expect(composer().value).toBe("per A");
  });

  it("leaving and reopening the chat while waiting: not sent, the text stays", async () => {
    const s = server();
    await developer(s, "yolo");
    await set(modeSelect(), "plan");
    await send();
    await go(B);
    await go(A);
    await s.releaseAll();
    expect(s.starts).toEqual([]);
    expect(composer().value).toBe("via");
  });

  it("leaving the chat page while waiting: not sent", async () => {
    const s = server();
    await developer(s, "yolo");
    await set(modeSelect(), "plan");
    await send();
    await act(async () => {
      location.hash = "#/settings";
      window.dispatchEvent(new HashChangeEvent("hashchange"));
    });
    await tick(80);
    await s.releaseAll();
    expect(s.starts).toEqual([]);
  });

  it("asking twice while waiting starts one run", async () => {
    const s = server();
    await developer(s, "yolo");
    await set(modeSelect(), "plan");
    await send();
    expect(s.starts).toEqual([]);
    await click(screen.getByRole("button", { name: "Invia" }));
    await act(async () => {
      fireEvent.keyDown(composer(), { key: "Enter" });
    });
    await s.releaseAll();
    await waitFor(() => expect(s.starts).toEqual([["send", A, "plan"]]));
  });

  /** Reset unanswered, then a prompt written and left, then a message: both wait behind the reset. */
  async function editAndSendAfterReset(s: Server) {
    s.find(A).system_prompt = "breve";
    await developer(s, "yolo");
    await click(screen.getByRole("button", { name: "Ripristina predefiniti" }));
    const prompt = screen.getByLabelText("Prompt di sistema") as HTMLTextAreaElement;
    await set(prompt, "written after");
    await act(async () => {
      prompt.focus();
      prompt.blur();
    });
    await tick();
    await send();
    expect(s.starts).toEqual([]);
  }
  const saves = (s: Server) => s.writes.filter((w) => w.patch.system_prompt === "written after");

  it("an edit and a message after a reset: one run once the reset answers, the edit saved once", async () => {
    const s = server();
    await editAndSendAfterReset(s);
    await s.releaseAll();
    await waitFor(() => expect(s.starts).toEqual([["send", A, null]]));
    await s.finish(A);
    await tick(1300); // longer than one check of a held edit for the end of the reply
    await s.releaseAll();
    expect(s.starts).toHaveLength(1);
    expect(saves(s)).toHaveLength(1);
    expect(s.find(A).system_prompt).toBe("written after");
  });

  it("an edit and a message after a reset that fails: no run, the text stays, the edit is saved", async () => {
    const s = server();
    await editAndSendAfterReset(s);
    await s.writes[0].fail("boom");
    expect(s.starts).toEqual([]);
    await s.releaseAll();
    expect(s.starts).toEqual([]);
    expect(composer().value).toBe("via");
    expect(saves(s)).toHaveLength(1);
    expect(s.find(A).system_prompt).toBe("written after");
  });

  it("guard: a slow save that does not touch the mode does not delay the message", async () => {
    const s = server();
    await developer(s, "yolo");
    await slowParameter();
    await send();
    expect(s.starts).toEqual([["send", A, "yolo"]]);
    await s.releaseAll();
  });
});

describe("send in a new branch", () => {
  /** «Piano» still unanswered, and a run of the chat started elsewhere: the composer offers the new branch. */
  async function branchWhileSaving(s: Server) {
    await developer(s, "yolo");
    await set(modeSelect(), "plan");
    s.startElsewhere(A);
    await go(B);
    await go(A);
    await set(composer(), "via");
    await click(await screen.findByRole("button", { name: "Chiedi in un nuovo branch" }));
  }

  it("waits for the mode, then copies the chat and starts in plan", async () => {
    const s = server();
    await branchWhileSaving(s);
    expect(s.branches).toEqual([]);
    expect(s.starts).toEqual([]);
    expect(composer().value).toBe("via");

    await s.releaseAll();
    await waitFor(() => expect(s.starts).toHaveLength(1));
    expect(s.starts).toEqual([["send", s.branches[0], "plan"]]);
  });

  it("saving the mode fails: no branch, no run, the text stays", async () => {
    const toast = vi.spyOn(toastMod, "toast");
    const s = server();
    await branchWhileSaving(s);
    await s.writes[0].fail("boom");
    expect(s.branches).toEqual([]);
    expect(s.starts).toEqual([]);
    await waitFor(() => expect(toast).toHaveBeenCalledWith("Impossibile avviare il run: boom", "crit"));
    expect(composer().value).toBe("via");
  });

  it("the mode cannot be changed while the branch is being made, even if the run of the parent ends", async () => {
    const s = server();
    s.holdBranches();
    await developer(s, "yolo");
    s.startElsewhere(A);
    await go(B);
    await go(A);
    await set(composer(), "via");
    await click(await screen.findByRole("button", { name: "Chiedi in un nuovo branch" }));
    await s.finish(A);
    expect(modeSelect()).toBeDisabled();
    await s.releaseBranches();
    await waitFor(() => expect(s.starts).toEqual([["send", s.branches[0], "yolo"]]));
  });
});

async function simple(s: Server) {
  s.find(A).mode = "yolo";
  await renderApp({ route: `/chat/${A}`, mode: "simple", api: s.api });
  await screen.findByRole("textbox", { name: "Messaggio" }, { timeout: 5000 });
  await waitFor(() => expect(composer()).toBeEnabled());
}
/** Switch the interface while the chat stays open: only the Developer one offers a new branch from the composer. */
const switchTo = async (mode: "simple" | "developer") => {
  onTestFinished(() => setStoredUiMode("simple")); // back to what the configuration says
  await act(async () => setStoredUiMode(mode));
  await tick();
};
const openOptions = async () => {
  await click(await screen.findByRole("button", { name: /Opzioni della conversazione/ }));
  await screen.findByRole("combobox", { name: "Approvazione" });
};
const closeOptions = async () => {
  await act(async () => {
    fireEvent.keyDown(screen.getByRole("dialog"), { key: "Escape" });
  });
  await tick();
  expect(screen.queryByRole("dialog")).toBeNull();
};

describe("a message never starts with a looser approval mode than the last choice: simple mode", () => {
  it("«Piano» from the options, sent at once: the message waits and starts in plan", async () => {
    const s = server();
    await simple(s);
    await openOptions();
    await set(modeSelect(), "plan");
    await closeOptions();
    await send();
    expect(s.starts).toEqual([]);
    expect(composer().value).toBe("via");

    await s.releaseAll();
    await waitFor(() => expect(s.starts).toEqual([["send", A, "plan"]]));
  });

  it("saving the mode fails with the options closed: nothing starts, the error is shown", async () => {
    const toast = vi.spyOn(toastMod, "toast");
    const s = server();
    await simple(s);
    await openOptions();
    await set(modeSelect(), "plan");
    await closeOptions();
    await send();
    await s.writes[0].fail("boom");
    expect(s.starts).toEqual([]);
    await waitFor(() => expect(toast).toHaveBeenCalledWith("Impossibile avviare il run: boom", "crit"));
    expect(composer().value).toBe("via");
  });
});

type Hooks = {
  conv: ReturnType<typeof useConversation>;
  mode: ReturnType<typeof useSetSessionMode>;
  branch: ReturnType<typeof useBranchSession>;
  profile: ReturnType<typeof useSetSessionProfile>;
  routing: ReturnType<typeof useSetSessionRoutingMode>;
  patch: ReturnType<typeof usePatchSession>;
};

/** The hooks the views use, without a view: `seen` holds their latest values. */
function Probe({ id, seen }: { id: string; seen: Hooks }) {
  const conv = useConversation(id);
  const mode = useSetSessionMode();
  const branch = useBranchSession();
  const profile = useSetSessionProfile();
  const routing = useSetSessionRoutingMode();
  const patch = usePatchSession();
  useEffect(() => {
    Object.assign(seen, { conv, mode, branch, profile, routing, patch });
  });
  return <output>{conv.history.status}</output>;
}

/** The other ways of starting a run. */
describe("every other way of starting a run", () => {
  async function hooks(s: Server) {
    s.find(A).mode = "yolo";
    s.find(B).mode = "yolo";
    const seen = {} as Hooks;
    const view = renderIn(<Probe id={A} seen={seen} />, s.api);
    await screen.findByText("ready");
    const choosePlan = async () => {
      await act(async () => {
        seen.mode.mutate({ id: A, mode: "plan" });
      });
      await tick();
    };
    const open = async (id: string) => {
      view.rerender(<Probe id={id} seen={seen} />);
      await tick(80);
    };
    return { seen, choosePlan, open };
  }

  const WAYS = [
    ["send (composer, voice, Insegna)", "send", (h: Hooks) => h.conv.send("via")],
    [
      "answer of an interactive block",
      "send",
      (h: Hooks) =>
        h.conv.sendAction({ name: "ok", context: {}, surfaceId: "s", sourceComponentId: "c", timestamp: "" }),
    ],
    ["edit", "edit", (h: Hooks) => h.conv.editMessage("m1", "via")],
    ["regenerate", "regenerate", (h: Hooks) => h.conv.regenerateMessage("m2")],
    ["retry", "retry", (h: Hooks) => h.conv.retryRun()],
  ] as const;

  for (const [name, how, run] of WAYS) {
    it(`${name}: waits and starts in plan`, async () => {
      const s = server();
      const h = await hooks(s);
      await h.choosePlan();
      await act(async () => {
        void run(h.seen);
      });
      await tick();
      expect(s.starts).toEqual([]);
      await s.releaseAll();
      await waitFor(() => expect(s.starts).toEqual([[how, A, "plan"]]));
    });

    it(`${name}: saving the mode fails, nothing starts and the error is shown`, async () => {
      const toast = vi.spyOn(toastMod, "toast");
      const s = server();
      const h = await hooks(s);
      await h.choosePlan();
      await act(async () => {
        void run(h.seen);
      });
      await s.writes[0].fail("boom");
      expect(s.starts).toEqual([]);
      await waitFor(() => expect(toast).toHaveBeenCalledWith(expect.stringContaining("boom"), "crit"));
    });

    it(`${name}: the chat changes while waiting, nothing starts`, async () => {
      const s = server();
      const h = await hooks(s);
      await h.choosePlan();
      await act(async () => {
        void run(h.seen);
      });
      await h.open(B);
      await s.releaseAll();
      expect(s.starts).toEqual([]);
    });
  }

  it("a message with a refused start gives the text back", async () => {
    vi.spyOn(toastMod, "toast");
    const s = server();
    const h = await hooks(s);
    const back = vi.fn();
    await h.choosePlan();
    await act(async () => {
      void h.seen.conv.send("via", back);
    });
    await s.writes[0].fail("boom");
    expect(s.starts).toEqual([]);
    expect(back).toHaveBeenCalledTimes(1);
  });

  it("a branch made from a message copies the mode once it is saved", async () => {
    const s = server();
    const h = await hooks(s);
    await h.choosePlan();
    let child: Session | undefined;
    await act(async () => {
      void h.seen.branch.mutateAsync({ id: A }).then((c) => {
        child = c;
      });
    });
    await tick();
    expect(s.branches).toEqual([]);
    await s.releaseAll();
    await waitFor(() => expect(child?.mode).toBe("plan"));
  });
});

// ---- who answers and where: model (and its runtime) and cloud routing --------------------------------------------

const modelSelect = () => screen.getByRole("combobox", { name: "Profilo modello" }) as HTMLSelectElement;
const optionsModel = () => screen.getByRole("combobox", { name: "Cambia modello" }) as HTMLSelectElement;
const routingSelect = () => screen.getByRole("combobox", { name: "Routing modelli cloud" }) as HTMLSelectElement;
const resetButton = () => screen.getByRole("button", { name: "Ripristina predefiniti" });
/** The toasts that carry the error of the failed save. */
const errorsShown = (toast: { mock: { calls: unknown[][] } }) =>
  toast.mock.calls.map(([text]) => String(text)).filter((text) => text.includes("boom"));
/** «Mac remoto (MLX)» answers on another computer, «Veloce» on this one. */
const REMOTE = "mac-mlx";
const LOCAL = "fast-local";

/** Reading the attached files stays unanswered until the returned function is called. */
function slowUpload() {
  let done = () => {};
  const held = new Promise<void>((r) => {
    done = r;
  });
  const read = Blob.prototype.arrayBuffer;
  vi.spyOn(Blob.prototype, "arrayBuffer").mockImplementation(async function (this: Blob) {
    await held;
    return read.call(this);
  });
  return async () => {
    await act(async () => done());
    await tick(80);
  };
}

/** A run of the chat started elsewhere: the composer offers to ask in a new branch. */
async function offerBranch(s: Server) {
  s.startElsewhere(A);
  await go(B);
  await go(A);
  await set(composer(), "via");
}
const askInBranch = async () => click(await screen.findByRole("button", { name: "Chiedi in un nuovo branch" }));

describe("a message never starts before the model just chosen is saved", () => {
  async function onRemote(s: Server) {
    s.find(A).profile = REMOTE;
    await developer(s, "yolo");
  }

  it("from the remote model to a local one with a parameter still being saved, sent at once", async () => {
    const s = server();
    await onRemote(s);
    await slowParameter();
    await set(modelSelect(), LOCAL);
    await send();
    expect(s.ran).toEqual([]);
    expect(composer().value).toBe("via");

    await s.releaseAll();
    await waitFor(() => expect(s.ran).toEqual([["send", A, LOCAL, null]]));
  });

  it("chosen from the options of the simple mode, sent at once", async () => {
    const s = server();
    s.find(A).profile = REMOTE;
    await simple(s);
    await openOptions();
    await set(optionsModel(), LOCAL);
    await closeOptions();
    await send();
    expect(s.ran).toEqual([]);
    await s.releaseAll();
    await waitFor(() => expect(s.ran).toEqual([["send", A, LOCAL, null]]));
  });

  it("a reset that changes the model: the message waits for it", async () => {
    const s = server();
    await onRemote(s);
    await click(resetButton());
    await send();
    expect(s.ran).toEqual([]);
    await s.releaseAll();
    await waitFor(() => expect(s.ran).toEqual([["send", A, null, null]]));
  });

  it("saving the model fails: nothing starts, text and file stay, one error", async () => {
    const toast = vi.spyOn(toastMod, "toast");
    const s = server();
    await onRemote(s);
    await set(modelSelect(), LOCAL);
    await attach("note.txt");
    await send();
    await s.writes[0].fail("boom");

    expect(s.ran).toEqual([]);
    expect(composer().value).toBe("via");
    expect(screen.getByText("note.txt")).toBeInTheDocument();
    expect(modelSelect().value).toBe(REMOTE);
    await tick(80);
    expect(errorsShown(toast)).toEqual(["Impossibile avviare il run: boom"]);
  });

  it("saving the model fails with the options closed: one error", async () => {
    const toast = vi.spyOn(toastMod, "toast");
    const s = server();
    s.find(A).profile = REMOTE;
    await simple(s);
    await openOptions();
    await set(optionsModel(), LOCAL);
    await closeOptions();
    await send();
    await s.writes[0].fail("boom");
    expect(s.ran).toEqual([]);
    expect(composer().value).toBe("via");
    await tick(80);
    expect(errorsShown(toast)).toEqual(["Impossibile avviare il run: boom"]);
  });

  it("a failed save with nothing waiting is still reported, once", async () => {
    const toast = vi.spyOn(toastMod, "toast");
    const s = server();
    s.find(A).profile = REMOTE;
    await simple(s);
    await openOptions();
    await set(optionsModel(), LOCAL);
    await closeOptions();
    await s.writes[0].fail("boom");
    await tick(80);
    expect(errorsShown(toast)).toEqual(["boom"]);
  });

  it("another chat is not held back by the model being saved here", async () => {
    const s = server();
    await onRemote(s);
    await set(modelSelect(), LOCAL);
    await go(B);
    await send("per B");
    await waitFor(() => expect(s.ran).toEqual([["send", B, null, null]]));
    expect(s.writes[0].done).toBe(false);
  });

  it("a new branch waits for the model, then copies the chat and runs on it", async () => {
    const s = server();
    await onRemote(s);
    await set(modelSelect(), LOCAL);
    await offerBranch(s);
    await askInBranch();
    expect(s.branches).toEqual([]);
    expect(composer().value).toBe("via");
    await s.releaseAll();
    await waitFor(() => expect(s.ran).toEqual([["send", s.branches[0], LOCAL, null]]));
  });

  it("a new branch with a model that cannot be saved: no branch, no run, the text stays, one error", async () => {
    const toast = vi.spyOn(toastMod, "toast");
    const s = server();
    await onRemote(s);
    await set(modelSelect(), LOCAL);
    await offerBranch(s);
    await askInBranch();
    await s.writes[0].fail("boom");
    expect(s.branches).toEqual([]);
    expect(s.ran).toEqual([]);
    expect(composer().value).toBe("via");
    await tick(80);
    expect(errorsShown(toast)).toEqual(["Impossibile avviare il run: boom"]);
  });

  for (const [name, leave] of [
    ["the chat changes", () => go(B)],
    ["the chat page is left", () => leavePage()],
  ] as const) {
    it(`${name} while waiting, then the save fails: nothing starts, one error`, async () => {
      const toast = vi.spyOn(toastMod, "toast");
      const s = server();
      await onRemote(s);
      await set(modelSelect(), LOCAL);
      await send();
      await leave();
      await s.writes[0].fail("boom");
      await tick(80);
      expect(s.ran).toEqual([]);
      expect(errorsShown(toast)).toEqual(["Impossibile avviare il run: boom"]);
    });
  }

  it("the reasoning asked for is the one of the model that answers", async () => {
    setThinkingChoice(A, "deep");
    const s = server();
    s.find(A).profile = "balanced"; // its model reasons, the one of «Veloce» does not
    await developer(s, "yolo");
    await set(modelSelect(), LOCAL);
    await send();
    expect(s.ran).toEqual([]);
    await s.releaseAll();
    await waitFor(() => expect(s.ran).toEqual([["send", A, LOCAL, null]]));
    expect(s.thinking).toEqual([undefined]);
  });
});

describe("a message never starts before the routing just chosen is saved", () => {
  async function restrict(s: Server) {
    workspace()["routing.mode"] = "hybrid_auto";
    await simple(s);
    await openOptions();
    await set(routingSelect(), "local_only");
    await closeOptions();
  }

  it("from cloud allowed to local only with a slow save, sent at once", async () => {
    const s = server();
    await restrict(s);
    await send();
    expect(s.ran).toEqual([]);
    expect(composer().value).toBe("via");
    await s.releaseAll();
    await waitFor(() => expect(s.ran).toEqual([["send", A, null, "local_only"]]));
  });

  it("saving the routing fails: nothing starts, text and file stay, one error", async () => {
    const toast = vi.spyOn(toastMod, "toast");
    const s = server();
    await restrict(s);
    await attach("note.txt");
    await send();
    await s.writes[0].fail("boom");
    expect(s.ran).toEqual([]);
    expect(composer().value).toBe("via");
    expect(screen.getByText("note.txt")).toBeInTheDocument();
    await tick(80);
    expect(errorsShown(toast)).toEqual(["Impossibile avviare il run: boom"]);
  });

  it("another chat is not held back", async () => {
    const s = server();
    await restrict(s);
    await go(B);
    await send("per B");
    await waitFor(() => expect(s.ran).toEqual([["send", B, null, null]]));
    expect(s.writes[0].done).toBe(false);
  });

  /** A message with a file whose routing is restricted while the file is still being read. */
  async function restrictWhileReading(s: Server, start: () => Promise<void>, meanwhile?: () => Promise<void>) {
    await attach("note.txt");
    const finishUpload = slowUpload();
    await start();
    expect(composer().value).toBe("");
    await openOptions();
    await set(routingSelect(), "local_only");
    await closeOptions();
    await meanwhile?.();
    await finishUpload();
    expect(s.branches).toEqual([]);
    expect(s.ran).toEqual([]);
  }

  async function cloudAllowed(s: Server) {
    workspace()["routing.mode"] = "hybrid_auto";
    await simple(s);
  }

  it("routing restricted while the file of a message is still being read: the message waits", async () => {
    const s = server();
    await cloudAllowed(s);
    await set(composer(), "via");
    await restrictWhileReading(s, () => click(screen.getByRole("button", { name: "Invia" })));
    await s.releaseAll();
    await waitFor(() => expect(s.ran).toEqual([["send", A, null, "local_only"]]));
  });

  const WITH_FILE = [
    ["message", () => set(composer(), "via"), () => click(screen.getByRole("button", { name: "Invia" }))],
    ["new branch", offerBranch, askInBranch],
  ] as const;

  const givenBack = () => {
    expect(composer().value).toBe("via");
    expect(screen.getByText("note.txt")).toBeInTheDocument();
  };

  const sendIt = () => click(screen.getByRole("button", { name: "Invia" }));

  it("message: the routing chosen while the file is being read fails: nothing starts, text and file stay, one error", async () => {
    const toast = vi.spyOn(toastMod, "toast");
    const s = server();
    await cloudAllowed(s);
    await set(composer(), "via");
    await restrictWhileReading(s, sendIt);
    await s.writes[0].fail("boom");
    await tick(80);
    expect(s.ran).toEqual([]);
    givenBack();
    expect(errorsShown(toast)).toEqual(["Impossibile avviare il run: boom"]);
  });

  it("message: the save fails before the file has been read: nothing starts, text and file stay, one error", async () => {
    const toast = vi.spyOn(toastMod, "toast");
    const s = server();
    await cloudAllowed(s);
    await set(composer(), "via");
    await restrictWhileReading(s, sendIt, () => s.writes[0].fail("boom"));
    givenBack();
    expect(errorsShown(toast)).toEqual(["boom"]);
  });

  for (const [what, prepare, start] of WITH_FILE) {
    it(`guard: ${what} with a file, a save that had failed earlier does not hold it back`, async () => {
      const s = server();
      await cloudAllowed(s);
      await openOptions();
      await set(routingSelect(), "local_only");
      await closeOptions();
      await s.writes[0].fail("boom");
      if (what === "new branch") await switchTo("developer");
      await prepare(s);
      await attach("note.txt");
      await start();
      await waitFor(() => expect(s.ran).toHaveLength(1));
    });
  }

  it("while a new branch is being made from the options, model, approval and routing stay as they are", async () => {
    workspace()["routing.mode"] = "hybrid_auto";
    const s = server();
    s.holdBranches();
    await simple(s);
    await offerBranch(s);
    await openOptions();
    // The answer already running can still be restricted.
    expect(routingSelect()).toBeEnabled();
    await closeOptions();
    await attach("note.txt");
    const finishUpload = slowUpload();
    await switchTo("developer");
    await askInBranch();
    await switchTo("simple");
    await openOptions();
    const locked = () => {
      for (const select of [optionsModel(), modeSelect(), routingSelect()]) expect(select).toBeDisabled();
    };
    locked(); // the file is being read
    await finishUpload();
    await s.finish(A);
    locked(); // the chat is being copied, and the run of the parent has ended
    await s.releaseBranches();
    await waitFor(() => expect(s.ran).toEqual([["send", s.branches[0], null, null]]));
  });
});

/** Every other way of starting a run, against every choice that must be saved first. */
describe("no way of starting a run goes before the choice is saved", () => {
  async function hooks(s: Server) {
    s.find(A).mode = "yolo";
    s.find(A).profile = REMOTE;
    const seen = {} as Hooks;
    renderIn(<Probe id={A} seen={seen} />, s.api);
    await screen.findByText("ready");
    return seen;
  }

  const CHOICES = [
    ["model", (h: Hooks) => h.profile.mutate({ id: A, profile: LOCAL }), [LOCAL, null]],
    ["routing", (h: Hooks) => h.routing.mutate({ id: A, routingMode: "local_only" }), [REMOTE, "local_only"]],
  ] as const;
  const RUNS = [
    ["send", "send", (h: Hooks) => h.conv.send("via")],
    [
      "answer of an interactive block",
      "send",
      (h: Hooks) =>
        h.conv.sendAction({ name: "ok", context: {}, surfaceId: "s", sourceComponentId: "c", timestamp: "" }),
    ],
    ["edit", "edit", (h: Hooks) => h.conv.editMessage("m1", "via")],
    ["regenerate", "regenerate", (h: Hooks) => h.conv.regenerateMessage("m2")],
    ["retry", "retry", (h: Hooks) => h.conv.retryRun()],
  ] as const;

  for (const [choice, choose, saved] of CHOICES) {
    for (const [name, how, run] of RUNS) {
      it(`${name} after a change of ${choice}: waits for it`, async () => {
        const s = server();
        const seen = await hooks(s);
        await act(async () => choose(seen));
        await tick();
        await act(async () => {
          void run(seen);
        });
        await tick();
        expect(s.ran).toEqual([]);
        await s.releaseAll();
        await waitFor(() => expect(s.ran).toEqual([[how, A, ...saved]]));
      });

      it(`${name} after a change of ${choice} that fails: nothing starts, one error`, async () => {
        const toast = vi.spyOn(toastMod, "toast");
        const s = server();
        const seen = await hooks(s);
        await act(async () => choose(seen));
        await tick();
        await act(async () => {
          void run(seen);
        });
        await s.writes[0].fail("boom");
        await tick(80);
        expect(s.ran).toEqual([]);
        expect(errorsShown(toast)).toHaveLength(1);
      });
    }

    it(`a branch made from a message copies the ${choice} once it is saved`, async () => {
      const s = server();
      const seen = await hooks(s);
      await act(async () => choose(seen));
      await tick();
      let child: Session | undefined;
      await act(async () => {
        void seen.branch.mutateAsync({ id: A }).then((c) => {
          child = c;
        });
      });
      await tick();
      expect(s.branches).toEqual([]);
      await s.releaseAll();
      await waitFor(() => expect([child?.profile ?? null, child?.routing_mode ?? null]).toEqual(saved));
    });
  }

  it("a branch from a message and a choice that fails: no copy, one error", async () => {
    const toast = vi.spyOn(toastMod, "toast");
    const s = server();
    const seen = await hooks(s);
    await act(async () => seen.profile.mutate({ id: A, profile: LOCAL }));
    await tick();
    await act(async () => seen.branch.mutate({ id: A }));
    await s.writes[0].fail("boom");
    await tick(80);
    expect(s.branches).toEqual([]);
    expect(errorsShown(toast)).toHaveLength(1);
  });

  it("two choices that fail for different reasons: the first stops the run, the second is reported too", async () => {
    const toast = vi.spyOn(toastMod, "toast");
    const s = server();
    const seen = await hooks(s);
    await act(async () => seen.profile.mutate({ id: A, profile: LOCAL }));
    await act(async () => seen.routing.mutate({ id: A, routingMode: "local_only" }));
    await tick();
    await act(async () => {
      void seen.conv.send("via");
    });
    await s.writes[0].fail("boom model");
    await s.writes[1].fail("boom routing");
    await tick(80);
    expect(s.ran).toEqual([]);
    expect(errorsShown(toast)).toHaveLength(2);
  });

  it("guard: parameters, prompt and title still being saved do not delay the message", async () => {
    const s = server();
    const seen = await hooks(s);
    await act(async () => seen.patch.mutate({ id: A, patch: { inference_overrides: { temperature: 1 } } }));
    await act(async () => seen.patch.mutate({ id: A, patch: { system_prompt: "breve" } }));
    await act(async () => seen.patch.mutate({ id: A, patch: { title: "altro" } }));
    await act(async () => {
      void seen.conv.send("via");
    });
    await tick();
    expect(s.ran).toEqual([["send", A, REMOTE, null]]);
    await s.releaseAll();
  });

  it("guard: a parameter saved ahead of a choice holds the message with it", async () => {
    const s = server();
    const seen = await hooks(s);
    await act(async () => seen.patch.mutate({ id: A, patch: { inference_overrides: { temperature: 1 } } }));
    await act(async () => seen.profile.mutate({ id: A, profile: LOCAL }));
    await act(async () => {
      void seen.conv.send("via");
    });
    await tick();
    expect(s.ran).toEqual([]);
    await s.releaseAll();
    await waitFor(() => expect(s.ran).toEqual([["send", A, LOCAL, null]]));
  });

  it("guard: a routing restriction does not queue behind a parameter still being saved", async () => {
    const s = server();
    const seen = await hooks(s);
    await act(async () => seen.patch.mutate({ id: A, patch: { inference_overrides: { temperature: 1 } } }));
    await act(async () => seen.routing.mutate({ id: A, routingMode: "local_only" }));
    await tick();
    // The answer already running reads the routing as it goes: the restriction reaches the server at once.
    expect(s.writes.map((w) => w.patch.routing_mode)).toEqual([undefined, "local_only"]);
    await s.releaseAll();
  });
});

/** Text and files of a message belong to the chat they were written in, whatever is on screen when it comes back. */
describe("a message that does not start stays in the chat it was written in", () => {
  const sendIt = () => click(screen.getByRole("button", { name: "Invia" }));
  const chip = (name: string) => screen.queryByText(name);
  /** The box of chat A as it has to be found again. */
  const foundInA = async (text = "via di A") => {
    await go(A);
    expect(composer().value).toBe(text);
    expect(chip("note.txt")).toBeInTheDocument();
    expect(chip("b.txt")).toBeNull();
  };
  /** Chat B, with something of its own: it has to stay exactly as it is. */
  const writeInB = async () => {
    await go(B);
    await set(composer(), "bozza di B");
    await attach("b.txt");
  };
  const untouchedB = () => {
    expect(composer().value).toBe("bozza di B");
    expect(chip("b.txt")).toBeInTheDocument();
    expect(chip("note.txt")).toBeNull();
  };
  const writeInA = async () => {
    await set(composer(), "via di A");
    await attach("note.txt");
  };
  /** Every start stays unanswered until refused. */
  const heldStarts = (s: Server) => {
    const refuse: (() => Promise<void>)[] = [];
    const start = s.api.startRun.bind(s.api);
    s.api.startRun = async (id: string, ...rest) => {
      if (id !== A) return start(id, ...rest);
      return new Promise((_, reject) => {
        refuse.push(async () => {
          await act(async () => reject(new ApiError(500, "boom")));
          await tick(80);
        });
      });
    };
    return async () => {
      await waitFor(() => expect(refuse.length).toBeGreaterThan(0));
      await refuse.shift()?.();
    };
  };

  it("approval changed while the file is read, then another chat: nothing lands there, A keeps text and file", async () => {
    const s = server();
    await developer(s, "yolo");
    await writeInA();
    const read = slowUpload();
    await sendIt();
    await set(modeSelect(), "plan");
    await read();
    await writeInB();
    await s.releaseAll();
    await tick(80);
    expect(s.starts).toEqual([]);
    untouchedB();
    await foundInA();
    expect(s.starts).toEqual([]);
  });

  it("another chat while the file is read: nothing lands there, A keeps text and file", async () => {
    const s = server();
    await developer(s, "yolo");
    await writeInA();
    const read = slowUpload();
    await sendIt();
    await writeInB();
    await read();
    expect(s.starts).toEqual([]);
    untouchedB();
    await sendIt();
    expect(s.starts.map(([, id]) => id)).toEqual([B]);
    await foundInA();
  });

  it("refused by the server once another chat is open: A keeps text and file", async () => {
    const s = server();
    const refuse = heldStarts(s);
    await developer(s, "yolo");
    await writeInA();
    await sendIt();
    await writeInB();
    await refuse();
    untouchedB();
    await foundInA();
  });

  it("refused after the chat page was left: A keeps text and file", async () => {
    const s = server();
    const refuse = heldStarts(s);
    await developer(s, "yolo");
    await writeInA();
    await sendIt();
    await leavePage();
    await refuse();
    await foundInA();
  });

  it("refused after a message was sent in another chat: A keeps text and file", async () => {
    const s = server();
    const refuse = heldStarts(s);
    await developer(s, "yolo");
    await writeInA();
    await sendIt();
    await go(B);
    await set(composer(), "via di B");
    await sendIt();
    await refuse();
    expect(composer().value).toBe("");
    expect(chip("note.txt")).toBeNull();
    await foundInA();
  });

  it("what was typed in A after the send is kept below the message that did not start", async () => {
    const s = server();
    const refuse = heldStarts(s);
    await developer(s, "yolo");
    await writeInA();
    await sendIt();
    await set(composer(), "dopo");
    await go(B);
    await refuse();
    await foundInA("via di A\n\ndopo");
  });

  it("back in A with something new typed when the refusal arrives: both stay", async () => {
    const s = server();
    const refuse = heldStarts(s);
    await developer(s, "yolo");
    await writeInA();
    await sendIt();
    await leavePage();
    await go(A);
    await set(composer(), "nuovo");
    await refuse();
    expect(composer().value).toBe("via di A\n\nnuovo");
    expect(chip("note.txt")).toBeInTheDocument();
  });

  it("back in A before the save fails: nothing starts, text and file stay", async () => {
    const s = server();
    await developer(s, "yolo");
    await writeInA();
    const read = slowUpload();
    await sendIt();
    await set(modeSelect(), "plan");
    await read();
    await go(B);
    await go(A);
    await s.writes[0].fail("boom");
    await tick(80);
    expect(s.starts).toEqual([]);
    expect(composer().value).toBe("via di A");
    expect(chip("note.txt")).toBeInTheDocument();
  });

  it("left the page and came back before the save ends: what comes back shows up in A", async () => {
    const s = server();
    await developer(s, "yolo");
    await writeInA();
    const read = slowUpload();
    await sendIt();
    await set(modeSelect(), "plan");
    await read();
    await leavePage();
    await go(A);
    await s.releaseAll();
    await tick(80);
    expect(s.starts).toEqual([]);
    expect(composer().value).toBe("via di A");
    expect(chip("note.txt")).toBeInTheDocument();
  });

  it("new branch refused once another chat is open: A keeps text and file", async () => {
    const s = server();
    let refuse = () => {};
    s.api.branchSession = () => new Promise((_, reject) => (refuse = () => reject(new ApiError(500, "boom"))));
    await developer(s, "yolo");
    await offerBranch(s);
    await set(composer(), "via di A");
    await attach("note.txt");
    await askInBranch();
    await writeInB();
    await act(async () => refuse());
    await tick(80);
    untouchedB();
    await foundInA();
  });

  it("first message of a temporary chat refused once another chat is open: nothing lands there", async () => {
    const s = server();
    let refuse = () => {};
    s.api.createSession = () => new Promise((_, reject) => (refuse = () => reject(new ApiError(500, "boom"))));
    await developer(s, "yolo");
    await set(composer(), "/temporary");
    await sendIt();
    await writeInA();
    await sendIt();
    await writeInB();
    await act(async () => refuse());
    await tick(80);
    untouchedB();
  });

  const waitingInA = async (s: Server) => {
    await developer(s, "yolo");
    await set(modeSelect(), "plan");
    await writeInA();
    await sendIt();
    expect(s.starts).toEqual([]);
  };

  it("waiting message with a file, another chat and back: the file is still there and nothing was sent", async () => {
    const s = server();
    await waitingInA(s);
    await go(B);
    expect(chip("note.txt")).toBeNull();
    await foundInA();
    await s.releaseAll();
    expect(s.starts).toEqual([]);
    await sendIt();
    expect(s.starts).toEqual([["send", A, "plan"]]);
    await go(B);
    await go(A);
    expect(chip("note.txt")).toBeNull();
  });

  it("the save ends while another chat is open: not sent, the file waits for the return, also after more switches", async () => {
    const s = server();
    await waitingInA(s);
    await writeInB();
    await s.releaseAll();
    expect(s.starts).toEqual([]);
    untouchedB();
    await foundInA();
    await go(B);
    expect(chip("note.txt")).toBeNull();
    await foundInA();
  });

  it("waiting message, the chat page left and reopened: the file is still there", async () => {
    const s = server();
    await waitingInA(s);
    await leavePage();
    await s.releaseAll();
    expect(s.starts).toEqual([]);
    await foundInA();
  });

  it("new branch waiting, another chat and back: the file is still there", async () => {
    const s = server();
    await developer(s, "yolo");
    await set(modeSelect(), "plan");
    await offerBranch(s);
    await set(composer(), "via di A");
    await attach("note.txt");
    await askInBranch();
    await go(B);
    await foundInA();
    await s.releaseAll();
    expect(s.branches).toEqual([]);
  });

  it("a file removed while the message waits does not come back", async () => {
    const s = server();
    await waitingInA(s);
    await click(screen.getByRole("button", { name: /Rimuovi.*note\.txt/ }));
    await go(B);
    await go(A);
    expect(chip("note.txt")).toBeNull();
  });

  for (const [where, away, stillThere] of [
    [
      "another chat",
      () => go(B),
      () => expect(screen.queryByRole("list", { name: "Raccolte selezionate" })).toBeNull(),
    ],
    ["another page", leavePage, () => {}],
  ] as const) {
    it(`the chosen collections of a message refused on ${where} wait in A too`, async () => {
      const s = server();
      const refuse = heldStarts(s);
      await developer(s, "yolo");
      const chosen = () => screen.queryByRole("list", { name: "Raccolte selezionate" });
      await click(screen.getByRole("button", { name: "Allega documenti" }));
      const picker = await screen.findByRole("dialog", { name: "Scegli una raccolta" });
      await click(within(picker).getAllByRole("option")[0]);
      const name = chosen()?.textContent;
      expect(name).toBeTruthy();
      await set(composer(), "via di A");
      await sendIt();
      await away();
      await refuse();
      stillThere();
      await go(A);
      expect(chosen()?.textContent).toBe(name);
    });
  }

  it("guard: a file attached and not sent is dropped on leaving the chat, as before", async () => {
    const s = server();
    await developer(s, "yolo");
    await attach("note.txt");
    await go(B);
    await go(A);
    expect(chip("note.txt")).toBeNull();
  });
});
