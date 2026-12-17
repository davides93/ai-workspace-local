import { Profiler, forwardRef, memo, type ForwardRefExoticComponent, type MemoExoticComponent, type ReactNode } from "react";
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { Providers } from "../../app/providers";
import { RouteProvider } from "../../app/router";
import { MockTransport } from "../../shared/api/mock";
import { applyMockUiMode } from "../../shared/api/mock/scenario";
import type { ChatMessage, Session } from "../../shared/api/types";
import { renderApp } from "../../test-utils/render";
import { setDraft } from "./model/drafts";

const counts = {
  conversationLog: 0,
  itemView: 0,
  sessionList: 0,
  sessionItem: 0,
};

function resetCounts() {
  counts.conversationLog = 0;
  counts.itemView = 0;
  counts.sessionList = 0;
  counts.sessionItem = 0;
}

vi.mock("./components/ItemView", async (importOriginal) => {
  const actual = await importOriginal<typeof import("./components/ItemView")>();
  const Orig = actual.ItemView as unknown as { type: (props: Record<string, unknown>) => ReactNode };
  const inner = Orig.type;
  return {
    ...actual,
    ItemView: memo((props: Record<string, unknown>) => {
      counts.itemView++;
      return inner(props);
    }) as unknown as typeof actual.ItemView,
  };
});

vi.mock("./components/SessionItem", async (importOriginal) => {
  const actual = await importOriginal<typeof import("./components/SessionItem")>();
  const Orig = actual.SessionItem as unknown as { type: (props: Record<string, unknown>) => ReactNode };
  const inner = Orig.type;
  return {
    ...actual,
    SessionItem: memo((props: Record<string, unknown>) => {
      counts.sessionItem++;
      return inner(props);
    }) as unknown as typeof actual.SessionItem,
  };
});

vi.mock("./components/SessionList", async (importOriginal) => {
  const actual = await importOriginal<typeof import("./components/SessionList")>();
  const Orig = actual.SessionList as unknown as { type: (props: Record<string, unknown>) => ReactNode };
  const inner = Orig.type;
  return {
    ...actual,
    SessionList: memo((props: Record<string, unknown>) => {
      counts.sessionList++;
      return inner(props);
    }) as unknown as typeof actual.SessionList,
  };
});

vi.mock("./components/ConversationLog", async (importOriginal) => {
  const actual = await importOriginal<typeof import("./components/ConversationLog")>();
  const MemoComp = actual.ConversationLog as unknown as MemoExoticComponent<ForwardRefExoticComponent<Record<string, unknown>>>;
  const ForwardComp = (MemoComp as unknown as { type: { render: (props: Record<string, unknown>, ref: unknown) => ReactNode } }).type;
  const renderFn = ForwardComp.render;
  return {
    ...actual,
    ConversationLog: memo(
      forwardRef((props: Record<string, unknown>, ref: unknown) => {
        counts.conversationLog++;
        return renderFn(props, ref);
      }),
    ) as unknown as typeof actual.ConversationLog,
  };
});

import { ChatView } from "./ChatView";

function buildLargeFixture() {
  const now = Date.now();
  const sessions: Session[] = [];
  for (let i = 0; i < 500; i++) {
    // Include sessions older than 60 days so formatDate is exercised.
    const ageDays = i < 20 ? 0 : i < 100 ? (i % 50) + 1 : 65 + (i % 200);
    const iso = new Date(now - ageDays * 86_400_000 - i * 1000).toISOString();
    sessions.push({
      id: `ses_bench_${i}`,
      title: `Sessione ${i}`,
      agent_id: "operator",
      created_at: iso,
      updated_at: iso,
      last_status: "succeeded",
    });
  }
  const messages: ChatMessage[] = [];
  for (let i = 0; i < 200; i++) {
    messages.push({
      id: `msg_${i}`,
      role: i % 2 === 0 ? "user" : "assistant",
      content: i % 2 === 0 ? `Domanda numero ${i}` : `Risposta numero ${i} con testo di esempio.`,
      created_at: new Date(now - (200 - i) * 60_000).toISOString(),
    });
  }
  return { sessions, messages };
}

class LargeWorkspaceTransport extends MockTransport {
  private readonly benchSessions: Session[];
  private readonly benchMessages: ChatMessage[];
  constructor() {
    super();
    const { sessions, messages } = buildLargeFixture();
    this.benchSessions = sessions;
    this.benchMessages = messages;
  }
  override async sessions() {
    return this.benchSessions;
  }
  override async messages(sessionId: string) {
    return sessionId === "ses_bench_0" ? this.benchMessages : [];
  }
  override async sessionFeedback() {
    return [];
  }
  override async sessionImages() {
    return [];
  }
  override async activeRun() {
    return null;
  }
}

afterEach(() => {
  cleanup();
  setDraft("ses_bench_0", "");
  setDraft("ses_pdf", "");
  setDraft("ses_ui", "");
  setDraft("__new__", "");
});

describe("Composer draft isolation and memoization boundaries", () => {
  it("triggers 0 re-renders of ConversationLog, ItemView, SessionList, and SessionItem across 20 keystrokes and unrelated ChatView updates in a 200-item, 500-session workspace", async () => {
    applyMockUiMode("developer");
    const api = new LargeWorkspaceTransport();
    const user = userEvent.setup({ delay: null });
    const commitDurations: number[] = [];
    let recording = false;

    render(
      <Providers api={api}>
        <RouteProvider value={{ params: { sessionId: "ses_bench_0" }, query: {} }}>
          <Profiler
            id="ChatView"
            onRender={(_id, phase, actualDuration) => {
              if (recording && phase === "update") commitDurations.push(actualDuration);
            }}
          >
            <ChatView />
          </Profiler>
        </RouteProvider>
      </Providers>,
    );

    const box = await screen.findByRole("textbox", { name: "Messaggio" });
    await waitFor(() => expect(box).toBeEnabled(), { timeout: 10_000 });
    await waitFor(() => expect(screen.getByText("Risposta numero 199 con testo di esempio.")).toBeInTheDocument(), { timeout: 10_000 });

    resetCounts();
    commitDurations.length = 0;
    recording = true;

    await user.type(box, "abcdefghijklmnopqrst");

    recording = false;
    expect(box).toHaveValue("abcdefghijklmnopqrst");
    expect(counts.conversationLog).toBe(0);
    expect(counts.itemView).toBe(0);
    expect(counts.sessionList).toBe(0);
    expect(counts.sessionItem).toBe(0);
    expect(commitDurations.length).toBe(20);

    // Unrelated ChatView update (toggling the inspector panel) must commit ChatView without re-rendering unchanged rows.
    resetCounts();
    commitDurations.length = 0;
    recording = true;
    const inspectorBtn = screen.getByRole("button", { name: /Pannello del run/i });
    await user.click(inspectorBtn);
    recording = false;
    expect(commitDurations.length).toBeGreaterThan(0);
    expect(counts.conversationLog).toBe(0);
    expect(counts.itemView).toBe(0);
    expect(counts.sessionList).toBe(0);
    expect(counts.sessionItem).toBe(0);
  }, 60_000);

  it("preserves drafts across session switches, restores draft on failed send, updates SecretWarning live, and supports starter prompts and keyboard shortcuts", async () => {
    let failNextStart = true;
    const cancelSpy = vi.fn();
    class DraftTestTransport extends MockTransport {
      override async startRun(...args: Parameters<MockTransport["startRun"]>) {
        if (failNextStart) {
          failNextStart = false;
          throw new Error("Errore simulato di avvio");
        }
        return super.startRun(...args);
      }
      override async cancelRun(runId: string) {
        cancelSpy(runId);
        return super.cancelRun(runId);
      }
    }

    const { user } = await renderApp({ route: "/chat/ses_pdf", mode: "simple", api: new DraftTestTransport() });
    const box = () => screen.getByRole("textbox", { name: "Messaggio" });
    await waitFor(() => expect(box()).toBeEnabled());

    // 1. Draft persistence across session switches + Shift+Enter newline without sending.
    await user.type(box(), "Prima riga{Shift>}{Enter}{/Shift}Seconda riga");
    expect(box()).toHaveValue("Prima riga\nSeconda riga");

    // Switch to another session and type a different draft.
    const nav = screen.getByRole("navigation", { name: "Elenco delle sessioni" });
    const otherSessionBtn = [...nav.querySelectorAll<HTMLButtonElement>("button.ws-session-main")].find(
      (b) => b.getAttribute("aria-current") !== "true",
    )!;
    await user.click(otherSessionBtn);
    await waitFor(() => expect(location.hash).not.toBe("#/chat/ses_pdf"));
    await waitFor(() => expect(box()).toHaveValue(""));
    await user.type(box(), "Bozza altra sessione");
    expect(box()).toHaveValue("Bozza altra sessione");

    // Switch back to ses_pdf and verify its draft was preserved.
    await user.click(within(nav).getByRole("button", { name: /Riordino PDF in Downloads/i }));
    await waitFor(() => expect(location.hash).toBe("#/chat/ses_pdf"));
    await waitFor(() => expect(box()).toHaveValue("Prima riga\nSeconda riga"));

    // 2. Live SecretWarning updates in simple mode without re-rendering ChatView/rows.
    const fakeKey = ["sk", "TEST_ONLY_not_a_real_key_0000"].join("-");
    await user.clear(box());
    resetCounts();
    await user.type(box(), `Usa ${fakeKey}`);
    expect(screen.getByText(/Sembra una chiave o un token/)).toBeInTheDocument();
    expect(counts.conversationLog).toBe(0);
    expect(counts.itemView).toBe(0);
    expect(counts.sessionList).toBe(0);
    expect(counts.sessionItem).toBe(0);

    // 3. Failed send restores draft text via setDraft.
    await user.clear(box());
    await user.type(box(), "Messaggio che fallisce{Enter}");
    await waitFor(() => expect(box()).toHaveValue("Messaggio che fallisce"));

    // 4. Enter sends and Escape stops an active run.
    await user.clear(box());
    await user.type(box(), "Ordina i PDF in Downloads{Enter}");
    await screen.findByRole("button", { name: "Ferma" }, { timeout: 15_000 });
    box().focus();
    await user.keyboard("{Escape}");
    await waitFor(() => expect(cancelSpy).toHaveBeenCalledTimes(1));

    // 5. Starter prompt click populates the composer in a new chat.
    await user.click(screen.getByRole("button", { name: "Nuova" }));
    const ideas = await screen.findByRole("list", { name: "Idee per iniziare" });
    await user.click(within(ideas).getByRole("button", { name: /Prepara la mia giornata/ }));
    expect(box()).toHaveValue("Guarda il mio calendario di oggi e preparami un piano della giornata.");
  }, 60_000);
});
