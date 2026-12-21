import { act, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { MockTransport } from "../../shared/api/mock";
import type { AgEvent, WebSearchMode } from "../../shared/api/types";
import { renderIn } from "../../test-utils/render";
import { useConversation } from "./useConversation";

type ConvValue = ReturnType<typeof useConversation>;

function Harness({
  sessionId,
  onEvent,
  webSearch,
  onCommit,
}: {
  sessionId: string | null;
  onEvent?: (e: AgEvent) => void;
  webSearch?: WebSearchMode;
  onCommit: (value: ConvValue) => void;
}) {
  const value = useConversation(sessionId, { onEvent, webSearch });
  onCommit(value);
  return null;
}

function createControllableTransport() {
  const api = new MockTransport();
  let listener: ((e: AgEvent) => void) | null = null;
  let activeRunId: string | null = "run_stream_1";

  api.messages = vi.fn(async () => []);
  api.sessionImages = vi.fn(async () => []);
  api.activeRun = vi.fn(async (sid: string) => (sid === "ses_1" ? activeRunId : null));
  api.subscribeRun = vi.fn((_runId: string, onEvent: (e: AgEvent) => void) => {
    listener = onEvent;
    return () => {
      if (listener === onEvent) listener = null;
      return true;
    };
  });

  return {
    api,
    emit: (e: AgEvent) => {
      listener?.(e);
    },
    setActiveRun: (id: string | null) => {
      activeRunId = id;
    },
  };
}

describe("useConversation RAF delta batching", () => {
  let rafQueue: Array<{ id: number; cb: FrameRequestCallback }> = [];
  let nextRafId = 1;
  let origRaf: typeof globalThis.requestAnimationFrame;
  let origCancelRaf: typeof globalThis.cancelAnimationFrame;

  beforeEach(() => {
    rafQueue = [];
    nextRafId = 1;
    origRaf = globalThis.requestAnimationFrame;
    origCancelRaf = globalThis.cancelAnimationFrame;
    globalThis.requestAnimationFrame = vi.fn((cb: FrameRequestCallback) => {
      const id = nextRafId++;
      rafQueue.push({ id, cb });
      return id;
    });
    globalThis.cancelAnimationFrame = vi.fn((id: number) => {
      rafQueue = rafQueue.filter((entry) => entry.id !== id);
    });
  });

  afterEach(() => {
    globalThis.requestAnimationFrame = origRaf;
    globalThis.cancelAnimationFrame = origCancelRaf;
  });

  const flushRaf = () => {
    const pending = rafQueue.splice(0, rafQueue.length);
    for (const entry of pending) entry.cb(performance.now());
  };

  it("batches 50 synchronous TEXT_MESSAGE_CONTENT events into a single commit and flushes before RUN_FINISHED", async () => {
    const { api, emit } = createControllableTransport();
    const seenEvents: AgEvent[] = [];
    let latest!: ConvValue;
    let commits = 0;

    renderIn(
      <Harness
        sessionId="ses_1"
        onEvent={(e) => seenEvents.push(e)}
        onCommit={(v) => {
          latest = v;
          commits++;
        }}
      />,
      api,
    );
    await waitFor(() => expect(latest.running).toBe(true));

    act(() => {
      emit({ type: "TEXT_MESSAGE_START", messageId: "m1", role: "assistant" });
    });

    const commitsAfterStart = commits;
    const pendingRefBefore = latest.pending;

    act(() => {
      for (let i = 0; i < 50; i++) {
        emit({ type: "TEXT_MESSAGE_CONTENT", messageId: "m1", delta: `w${i} ` });
      }
    });

    // No commit yet before the animation frame fires, but onEvent already saw all 50 deltas.
    expect(commits).toBe(commitsAfterStart);
    expect(seenEvents.filter((e) => e.type === "TEXT_MESSAGE_CONTENT")).toHaveLength(50);
    expect(rafQueue).toHaveLength(1);

    act(() => {
      flushRaf();
    });

    // Exactly one state commit for all 50 deltas, and `pending` kept its reference.
    expect(commits).toBe(commitsAfterStart + 1);
    expect(latest.pending).toBe(pendingRefBefore);
    expect(latest.items).toEqual([
      { kind: "text", id: "m1", text: Array.from({ length: 50 }, (_, i) => `w${i} `).join(""), streaming: true },
    ]);

    // Queue more deltas and immediately terminate with RUN_FINISHED (without firing RAF).
    act(() => {
      emit({ type: "TEXT_MESSAGE_CONTENT", messageId: "m1", delta: "tail-1 " });
      emit({ type: "TEXT_MESSAGE_CONTENT", messageId: "m1", delta: "tail-2" });
      emit({ type: "RUN_FINISHED", threadId: "t1", runId: "run_stream_1" });
    });

    expect(rafQueue).toHaveLength(0);
    expect(latest.running).toBe(false);
    expect(latest.items[0]).toMatchObject({
      kind: "text",
      id: "m1",
      text: `${Array.from({ length: 50 }, (_, i) => `w${i} `).join("")}tail-1 tail-2`,
      streaming: false,
    });
  });

  it("cancels pending animation frames and discards queued deltas when switching sessions or unmounting", async () => {
    const { api, emit, setActiveRun } = createControllableTransport();
    let latest!: ConvValue;

    const onCommit = (v: ConvValue) => {
      latest = v;
    };

    const { rerender, unmount } = renderIn(<Harness sessionId="ses_1" onCommit={onCommit} />, api);
    await waitFor(() => expect(latest.running).toBe(true));

    act(() => {
      emit({ type: "TEXT_MESSAGE_START", messageId: "m1", role: "assistant" });
      emit({ type: "TEXT_MESSAGE_CONTENT", messageId: "m1", delta: "stale delta" });
    });
    expect(rafQueue).toHaveLength(1);

    // Switch session before RAF fires: pending RAF must be cancelled and discarded.
    setActiveRun(null);
    rerender(<Harness sessionId="ses_2" onCommit={onCommit} />);
    await waitFor(() => expect(latest.readySessionId).toBe("ses_2"));
    expect(rafQueue).toHaveLength(0);
    expect(latest.items).toEqual([]);

    // Re-open ses_1 with an active run, queue a delta, and unmount before RAF fires.
    setActiveRun("run_stream_1");
    rerender(<Harness sessionId="ses_1" onCommit={onCommit} />);
    await waitFor(() => expect(latest.running).toBe(true));

    act(() => {
      emit({ type: "TEXT_MESSAGE_START", messageId: "m2", role: "assistant" });
      emit({ type: "TEXT_MESSAGE_CONTENT", messageId: "m2", delta: "unmount delta" });
    });
    expect(rafQueue).toHaveLength(1);

    unmount();
    expect(rafQueue).toHaveLength(0);
  });
});

describe("useConversation webSearch forwarding on re-runs", () => {
  it("forwards the active webSearch choice to editMessage, regenerateMessage, and retryRun", async () => {
    const api = new MockTransport();
    const editSpy = vi.fn(async () => ({ run_id: "r_edit" }));
    const regenSpy = vi.fn(async () => ({ run_id: "r_regen" }));
    const retrySpy = vi.fn(async () => ({ run_id: "r_retry" }));
    api.messages = vi.fn(async () => [
      { id: "m_u1", role: "user" as const, content: "ciao", created_at: "2026-12-20T10:00:00Z" },
      { id: "m_a1", role: "assistant" as const, content: "risposta", created_at: "2026-12-20T10:00:01Z" },
    ]);
    api.sessionImages = vi.fn(async () => []);
    api.activeRun = vi.fn(async () => null);
    api.subscribeRun = vi.fn(() => () => true);
    api.editMessage = editSpy;
    api.regenerateMessage = regenSpy;
    api.retryRun = retrySpy;

    let latest!: ConvValue;
    renderIn(
      <Harness
        sessionId="ses_pdf"
        webSearch="off"
        onCommit={(v) => {
          latest = v;
        }}
      />,
      api,
    );
    await waitFor(() => expect(latest.readySessionId).toBe("ses_pdf"));

    await act(async () => {
      await latest.editMessage("m_u1", "ciao modificato");
    });
    expect(editSpy).toHaveBeenCalledWith("ses_pdf", "m_u1", "ciao modificato", undefined, "off");

    // Reset active run by switching to a clean harness state for regenerate and retry.
    const api2 = new MockTransport();
    api2.messages = api.messages;
    api2.sessionImages = api.sessionImages;
    api2.activeRun = api.activeRun;
    api2.subscribeRun = api.subscribeRun;
    api2.regenerateMessage = regenSpy;
    let latest2!: ConvValue;
    renderIn(
      <Harness
        sessionId="ses_pdf"
        webSearch="off"
        onCommit={(v) => {
          latest2 = v;
        }}
      />,
      api2,
    );
    await waitFor(() => expect(latest2.readySessionId).toBe("ses_pdf"));
    await act(async () => {
      await latest2.regenerateMessage("m_a1");
    });
    expect(regenSpy).toHaveBeenCalledWith("ses_pdf", "m_a1", undefined, "off");

    const api3 = new MockTransport();
    api3.messages = api.messages;
    api3.sessionImages = api.sessionImages;
    api3.activeRun = api.activeRun;
    api3.subscribeRun = api.subscribeRun;
    api3.retryRun = retrySpy;
    let latest3!: ConvValue;
    renderIn(
      <Harness
        sessionId="ses_pdf"
        webSearch="off"
        onCommit={(v) => {
          latest3 = v;
        }}
      />,
      api3,
    );
    await waitFor(() => expect(latest3.readySessionId).toBe("ses_pdf"));
    await act(async () => {
      await latest3.retryRun();
    });
    expect(retrySpy).toHaveBeenCalledWith("ses_pdf", undefined, "off");
  });
});
