import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { type forwardRef, type memo, Profiler, type ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";
import { App } from "../../app/App";
import { Providers } from "../../app/providers";
import { MockTransport } from "../../shared/api/mock";
import { applyMockUiMode } from "../../shared/api/mock/scenario";
import type { Session } from "../../shared/api/types";
import { setDraft } from "./model/drafts";

const { counts, instrumentComponent } = vi.hoisted(() => {
  const counts = {
    chatView: 0,
    conversationLog: 0,
    itemView: 0,
    sessionList: 0,
    sessionItem: 0,
  };
  const REACT_MEMO_TYPE = Symbol.for("react.memo");
  const REACT_FORWARD_REF_TYPE = Symbol.for("react.forward_ref");

  function instrumentComponent<T>(
    comp: T,
    react: { memo: typeof memo; forwardRef: typeof forwardRef },
    onRender: () => void,
  ): T {
    const anyComp = comp as unknown as {
      $$typeof?: symbol;
      type?: unknown;
      render?: (props: Record<string, unknown>, ref: unknown) => ReactNode;
      compare?: ((prev: unknown, next: unknown) => boolean) | null;
    };
    if (anyComp && anyComp.$$typeof === REACT_MEMO_TYPE) {
      const inner = instrumentComponent(anyComp.type, react, onRender);
      return react.memo(
        inner as React.ComponentType<Record<string, unknown>>,
        anyComp.compare ?? undefined,
      ) as unknown as T;
    }
    if (anyComp && anyComp.$$typeof === REACT_FORWARD_REF_TYPE && typeof anyComp.render === "function") {
      const origRender = anyComp.render;
      return react.forwardRef((props: Record<string, unknown>, ref: unknown): ReactNode => {
        onRender();
        return origRender(props, ref);
      }) as unknown as T;
    }
    if (typeof comp === "function") {
      const Orig = comp as unknown as React.FC<Record<string, unknown>>;
      return ((props: Record<string, unknown>) => {
        onRender();
        return Orig(props);
      }) as unknown as T;
    }
    return comp;
  }

  return { counts, instrumentComponent };
});

vi.mock("./ChatView", async (importOriginal) => {
  const React = await import("react");
  const mod = await importOriginal<typeof import("./ChatView")>();
  return {
    ...mod,
    ChatView: instrumentComponent(mod.ChatView, React, () => {
      counts.chatView += 1;
    }),
  };
});

vi.mock("./components/ConversationLog", async (importOriginal) => {
  const React = await import("react");
  const mod = await importOriginal<typeof import("./components/ConversationLog")>();
  return {
    ...mod,
    ConversationLog: instrumentComponent(mod.ConversationLog, React, () => {
      counts.conversationLog += 1;
    }),
  };
});

vi.mock("./components/ItemView", async (importOriginal) => {
  const React = await import("react");
  const mod = await importOriginal<typeof import("./components/ItemView")>();
  return {
    ...mod,
    ItemView: instrumentComponent(mod.ItemView, React, () => {
      counts.itemView += 1;
    }),
  };
});

vi.mock("./components/SessionList", async (importOriginal) => {
  const React = await import("react");
  const mod = await importOriginal<typeof import("./components/SessionList")>();
  return {
    ...mod,
    SessionList: instrumentComponent(mod.SessionList, React, () => {
      counts.sessionList += 1;
    }),
  };
});

vi.mock("./components/SessionItem", async (importOriginal) => {
  const React = await import("react");
  const mod = await importOriginal<typeof import("./components/SessionItem")>();
  return {
    ...mod,
    SessionItem: instrumentComponent(mod.SessionItem, React, () => {
      counts.sessionItem += 1;
    }),
  };
});

type HistoryMessage = Awaited<ReturnType<MockTransport["messages"]>>[number];

class HeavyWorkspaceMock extends MockTransport {
  private readonly heavySessions: Session[];
  private readonly heavyMessages: HistoryMessage[];
  public failNextStartRun = false;
  public startedRuns: Array<{ sessionId: string; text: string }> = [];
  public stoppedRuns: string[] = [];

  constructor(sessionCount = 500, itemCount = 200) {
    super();
    const now = Date.now();
    this.heavySessions = Array.from({ length: sessionCount }, (_, i) => {
      // Mix recent and >60-day-old sessions to exercise formatDate in relTime
      const ageDays = i < 20 ? i : 65 + (i % 120);
      const iso = new Date(now - ageDays * 86_400_000).toISOString();
      return {
        id: `ses_${i}`,
        title: `Session ${i}`,
        agent_id: "operator",
        created_at: iso,
        updated_at: iso,
        last_status: "succeeded" as const,
      };
    });
    this.heavyMessages = Array.from({ length: itemCount }, (_, i) => ({
      id: `msg_${i}`,
      role: i % 2 === 0 ? ("user" as const) : ("assistant" as const),
      content: `Message number ${i} with enough text to represent a realistic chat turn.`,
      created_at: new Date(now - (itemCount - i) * 60_000).toISOString(),
    }));
  }

  override async sessions() {
    return this.heavySessions;
  }

  override async messages(sessionId: string) {
    return sessionId === "ses_0" ? this.heavyMessages : [];
  }

  override async startRun(sessionId: string, prompt: string) {
    if (this.failNextStartRun) {
      this.failNextStartRun = false;
      throw new Error("Simulated run failure");
    }
    this.startedRuns.push({ sessionId, text: prompt });
    return { run_id: `run_${this.startedRuns.length}` };
  }

  override async cancelRun(runId: string) {
    this.stoppedRuns.push(runId);
  }
}

function resetCounts() {
  counts.chatView = 0;
  counts.conversationLog = 0;
  counts.itemView = 0;
  counts.sessionList = 0;
  counts.sessionItem = 0;
}

describe("ChatView draft isolation and memoization", () => {
  it("triggers 0 re-renders of ChatView, ConversationLog, ItemView, SessionList, and SessionItem while typing 20 chars in a 200-item, 500-session workspace", async () => {
    setDraft("ses_0", "");
    applyMockUiMode("developer");
    location.hash = "#/chat/ses_0";
    const api = new HeavyWorkspaceMock(500, 200);

    let profilerCommits = 0;
    let totalActualDuration = 0;
    let measuring = false;

    const { unmount } = render(
      <Providers api={api}>
        <Profiler
          id="ChatView"
          onRender={(_id, _phase, actualDuration) => {
            if (measuring) {
              profilerCommits += 1;
              totalActualDuration += actualDuration;
            }
          }}
        >
          <App />
        </Profiler>
      </Providers>,
    );

    await waitFor(
      () => {
        expect(
          screen.getByText("Message number 199 with enough text to represent a realistic chat turn."),
        ).toBeInTheDocument();
        expect(screen.getByText("Session 499")).toBeInTheDocument();
      },
      { timeout: 15_000 },
    );

    const composer = screen.getByRole("textbox", { name: "Messaggio" }) as HTMLTextAreaElement;
    expect(composer).toBeEnabled();

    resetCounts();
    profilerCommits = 0;
    totalActualDuration = 0;
    measuring = true;

    const text = "Hello benchmark test";
    let acc = "";
    for (const ch of text) {
      acc += ch;
      fireEvent.change(composer, { target: { value: acc, selectionStart: acc.length } });
    }
    measuring = false;

    const meanMs = profilerCommits > 0 ? totalActualDuration / profilerCommits : 0;
    console.log(
      `[BENCHMARK] chars=${text.length} profilerCommits=${profilerCommits} totalMs=${totalActualDuration.toFixed(2)} meanMs=${meanMs.toFixed(2)} chatView=${counts.chatView} conversationLog=${counts.conversationLog} itemView=${counts.itemView} sessionList=${counts.sessionList} sessionItem=${counts.sessionItem}`,
    );

    expect(composer.value).toBe(text);
    expect(counts.chatView).toBe(0);
    expect(counts.conversationLog).toBe(0);
    expect(counts.itemView).toBe(0);
    expect(counts.sessionList).toBe(0);
    expect(counts.sessionItem).toBe(0);

    // Toggling the inspector re-renders ChatView, but must not re-render ConversationLog, ItemView, SessionList, or SessionItem.
    resetCounts();
    const inspectorBtn = screen.getByRole("button", { name: /Pannello del run/i });
    fireEvent.click(inspectorBtn);
    expect(counts.chatView).toBeGreaterThan(0);
    expect(counts.conversationLog).toBe(0);
    expect(counts.itemView).toBe(0);
    expect(counts.sessionList).toBe(0);
    expect(counts.sessionItem).toBe(0);

    // Entering rename mode on a single session re-renders SessionList and only that 1 SessionItem (not all 500).
    resetCounts();
    const renameButtons = screen.getAllByRole("button", { name: "Rinomina la sessione" });
    fireEvent.click(renameButtons[0]);
    expect(counts.sessionList).toBe(1);
    expect(counts.sessionItem).toBe(1);

    unmount();
    setDraft("ses_0", "");
  }, 30_000);

  it("preserves drafts across session switches, restores failed sends, updates SecretWarning live, supports starter prompts, and keeps keyboard shortcuts", async () => {
    setDraft("ses_0", "");
    setDraft("ses_1", "");
    applyMockUiMode("simple");
    location.hash = "#/chat/ses_0";
    const api = new HeavyWorkspaceMock(3, 2);

    const { unmount } = render(
      <Providers api={api}>
        <App />
      </Providers>,
    );

    await waitFor(() => {
      expect(
        screen.getByText("Message number 1 with enough text to represent a realistic chat turn."),
      ).toBeInTheDocument();
    });

    const composer = screen.getByRole("textbox", { name: "Messaggio" }) as HTMLTextAreaElement;
    expect(composer).toBeEnabled();

    // 1. Live SecretWarning updates without re-rendering ChatView or ItemView
    resetCounts();
    const fakeKey = ["sk", "TEST_ONLY_not_a_real_key_0000"].join("-");
    fireEvent.change(composer, { target: { value: `Usa ${fakeKey}`, selectionStart: 35 } });
    expect(screen.getByText(/Sembra una chiave o un token/)).toBeInTheDocument();
    expect(counts.chatView).toBe(0);
    expect(counts.itemView).toBe(0);

    // 2. Draft persistence across session switches
    fireEvent.change(composer, { target: { value: "Unsent draft for ses_0", selectionStart: 22 } });
    expect(screen.queryByText(/Sembra una chiave o un token/)).toBeNull();

    // Switch to ses_1 (empty conversation -> shows starter prompts)
    fireEvent.click(screen.getByRole("button", { name: /Session 1/ }));
    await waitFor(() => expect(location.hash).toBe("#/chat/ses_1"));
    await waitFor(() => expect(composer).toBeEnabled());
    expect(composer.value).toBe("");

    // 3. Starter prompt click populates the composer draft for ses_1
    const starterBtn = await screen.findByRole("button", { name: /Riordina/i });
    fireEvent.click(starterBtn);
    expect(composer.value.length).toBeGreaterThan(0);
    const starterText = composer.value;

    // Switch back to ses_0 -> its draft is still intact
    fireEvent.click(screen.getByRole("button", { name: /Session 0/ }));
    await waitFor(() => expect(location.hash).toBe("#/chat/ses_0"));
    await waitFor(() => expect(composer).toBeEnabled());
    expect(composer.value).toBe("Unsent draft for ses_0");

    // 4. Shift+Enter does NOT send; Enter sends and failed send restores draft
    fireEvent.keyDown(composer, { key: "Enter", shiftKey: true });
    expect(api.startedRuns).toHaveLength(0);

    api.failNextStartRun = true;
    fireEvent.keyDown(composer, { key: "Enter" });
    await waitFor(() => expect(composer.value).toBe("Unsent draft for ses_0"));

    // Switch back to ses_1 -> starter prompt draft persisted
    fireEvent.click(screen.getByRole("button", { name: /Session 1/ }));
    await waitFor(() => expect(location.hash).toBe("#/chat/ses_1"));
    await waitFor(() => expect(composer).toBeEnabled());
    expect(composer.value).toBe(starterText);

    // Successful Enter send clears draft and starts run; Escape cancels the active run
    fireEvent.keyDown(composer, { key: "Enter" });
    await waitFor(() => expect(api.startedRuns).toHaveLength(1));
    expect(api.startedRuns[0]).toEqual({ sessionId: "ses_1", text: starterText });
    expect(composer.value).toBe("");

    fireEvent.keyDown(composer, { key: "Escape" });
    await waitFor(() => expect(api.stoppedRuns).toEqual(["run_1"]));

    unmount();
    await act(async () => {
      setDraft("ses_0", "");
      setDraft("ses_1", "");
    });
  }, 20_000);
});
