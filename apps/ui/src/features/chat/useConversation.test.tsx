import { act, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { MockTransport } from "../../shared/api/mock";
import type { AgEvent } from "../../shared/api/types";
import { renderIn } from "../../test-utils/render";
import { useConversation } from "./useConversation";

type ConvValue = ReturnType<typeof useConversation>;

function Harness({
  sessionId,
  onEvent,
  onCommit,
}: {
  sessionId: string | null;
  onEvent?: (e: AgEvent) => void;
  onCommit: (value: ConvValue) => void;
}) {
  const value = useConversation(sessionId, onEvent ? { onEvent } : undefined);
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

  it("merges runtime and model from aiw.runtime and aiw.escalation and preserves resolved runtime against stale auto snapshots", async () => {
    const { api, emit } = createControllableTransport();
    let latest!: ConvValue;

    renderIn(
      <Harness
        sessionId="ses_1"
        onCommit={(v) => {
          latest = v;
        }}
      />,
      api,
    );
    await waitFor(() => expect(latest.running).toBe(true));

    act(() => {
      emit({ type: "STATE_SNAPSHOT", snapshot: { runtime: "auto", model: "qwen" } });
      emit({
        type: "CUSTOM",
        name: "aiw.runtime",
        value: { runtime: "remote-openai", name: "OpenAI", model: "gpt-4o", escalated: true, reason: "overflow" },
      });
    });
    expect(latest.runState.runtime).toBe("remote-openai");
    expect(latest.runState.model).toBe("gpt-4o");
    expect(latest.items.some((i) => i.kind === "cloud_notice")).toBe(true);

    // A later usage snapshot carrying the initial "auto" runtime must not clobber the resolved cloud runtime.
    act(() => {
      emit({
        type: "STATE_SNAPSHOT",
        snapshot: { runtime: "auto", usage: { prompt_tokens: 100, completion_tokens: 50 } },
      });
    });
    expect(latest.runState.runtime).toBe("remote-openai");
    expect(latest.runState.model).toBe("gpt-4o");
    expect(latest.runState.usage).toEqual({ prompt_tokens: 100, completion_tokens: 50 });

    // Pre-turn aiw.escalation also updates runState and appends a cloud_notice item.
    act(() => {
      emit({
        type: "CUSTOM",
        name: "aiw.escalation",
        value: { runtime: "remote-openai", model: "gpt-4o-vision", reason: "vision" },
      });
    });
    expect(latest.runState.runtime).toBe("remote-openai");
    expect(latest.runState.model).toBe("gpt-4o-vision");
    expect(latest.items.filter((i) => i.kind === "cloud_notice")).toHaveLength(2);
  });
});
