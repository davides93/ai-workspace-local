import { QueryClient } from "@tanstack/react-query";
import { act, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiError } from "../../shared/api/http";
import { MockTransport } from "../../shared/api/mock";
import type {
  AgEvent,
  ChatMessage,
  QueuedMessage,
  SessionImage,
  TurnVersionsResponse,
  WebSearchMode,
} from "../../shared/api/types";
import { renderIn } from "../../test-utils/render";
import { TeachChat } from "../teach/components/TeachChat";
import { forgetSessionImages, rememberImage } from "./model/imageCache";
import { useConversation } from "./useConversation";

type ConvValue = ReturnType<typeof useConversation>;

function Harness({
  sessionId,
  onEvent,
  onGone,
  webSearch,
  onCommit,
}: {
  sessionId: string | null;
  onEvent?: (e: AgEvent) => void;
  onGone?: (sessionId: string) => void;
  webSearch?: WebSearchMode;
  onCommit: (value: ConvValue) => void;
}) {
  const value = useConversation(sessionId, {
    ...(onEvent ? { onEvent } : {}),
    ...(onGone ? { onGone } : {}),
    ...(webSearch ? { webSearch } : {}),
  });
  onCommit(value);
  return null;
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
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

function sampleToolHistory(): ChatMessage[] {
  return [
    { id: "m_u1", role: "user", content: "Open the page", created_at: "2026-01-01T00:00:00Z" },
    {
      id: "m_a1",
      role: "assistant",
      content: "",
      tool_calls: [{ id: "tc_1", name: "browser_open", arguments: '{"url":"https://example.com"}' }],
      created_at: "2026-01-01T00:00:01Z",
    },
    { id: "m_t1", role: "tool", tool_call_id: "tc_1", content: "ok", created_at: "2026-01-01T00:00:02Z" },
    { id: "m_a2", role: "assistant", content: "Page opened.", created_at: "2026-01-01T00:00:03Z" },
  ];
}

describe("useConversation parallel session open & progressive image hydration", () => {
  const touchedSessions = new Set<string>();
  const track = (sid: string) => {
    touchedSessions.add(sid);
    return sid;
  };

  afterEach(() => {
    for (const sid of touchedSessions) forgetSessionImages(sid);
    touchedSessions.clear();
  });

  it("dispatches all four session-open fetches concurrently and marks history ready while sessionImages is still pending", async () => {
    const sid = track("ses_parallel_slow_images");
    const api = new MockTransport();
    const msgsDef = deferred<ChatMessage[]>();
    const activeRunDef = deferred<string | null>();
    const versionsDef = deferred<Record<string, TurnVersionsResponse>>();
    const imagesDef = deferred<SessionImage[]>();

    api.messages = vi.fn(() => msgsDef.promise);
    api.activeRun = vi.fn(() => activeRunDef.promise);
    api.sessionVersions = vi.fn(() => versionsDef.promise);
    api.sessionImages = vi.fn(() => imagesDef.promise);

    let latest!: ConvValue;
    renderIn(
      <Harness
        sessionId={sid}
        onCommit={(v) => {
          latest = v;
        }}
      />,
      api,
    );

    // All four independent requests must start without waiting for messages to settle.
    await waitFor(() => {
      expect(api.messages).toHaveBeenCalledWith(sid);
      expect(api.activeRun).toHaveBeenCalledWith(sid);
      expect(api.sessionVersions).toHaveBeenCalledWith(sid);
      expect(api.sessionImages).toHaveBeenCalledWith(sid);
    });
    expect(latest.history.status).toBe("loading");

    // Resolving messages alone must unlock ready state and render transcript rows.
    await act(async () => {
      msgsDef.resolve(sampleToolHistory());
    });
    await waitFor(() => {
      expect(latest.history.status).toBe("ready");
      expect(latest.readySessionId).toBe(sid);
    });
    expect(latest.items.map((i) => i.kind)).toEqual(["user", "tool", "text"]);
    expect(latest.items[1]).toMatchObject({ kind: "tool", id: "tc_1" });
    expect((latest.items[1] as Extract<(typeof latest.items)[number], { kind: "tool" }>).images).toBeUndefined();

    // Versions resolve independently after ready.
    const versionsPayload: Record<string, TurnVersionsResponse> = {
      m_a2: { anchor_message_id: "m_u1", active_index: 1, total: 2, versions: [] },
    };
    await act(async () => {
      versionsDef.resolve(versionsPayload);
      activeRunDef.resolve(null);
    });
    await waitFor(() => expect(latest.versions).toEqual(versionsPayload));

    // When sessionImages finally resolves, tool card receives its screenshot in place.
    await act(async () => {
      imagesDef.resolve([{ run_id: "r1", toolCallId: "tc_1", mime: "image/png", data: "BASE64_SHOT_1" }]);
    });
    await waitFor(() => {
      expect(latest.items[1]).toMatchObject({
        kind: "tool",
        id: "tc_1",
        images: [{ mime: "image/png", data: "BASE64_SHOT_1" }],
      });
    });
  });

  it("hydrates screenshots in place without losing live events or duplicating already-cached images", async () => {
    const sid = track("ses_hydrate_with_live_events");
    rememberImage(sid, "tc_1", { mime: "image/png", data: "CACHED_SHOT" });

    const api = new MockTransport();
    const msgsDef = deferred<ChatMessage[]>();
    const activeRunDef = deferred<string | null>();
    const versionsDef = deferred<Record<string, TurnVersionsResponse>>();
    const imagesDef = deferred<SessionImage[]>();
    let listener: ((e: AgEvent) => void) | null = null;

    api.messages = vi.fn(() => msgsDef.promise);
    api.activeRun = vi.fn(() => activeRunDef.promise);
    api.sessionVersions = vi.fn(() => versionsDef.promise);
    api.sessionImages = vi.fn(() => imagesDef.promise);
    api.subscribeRun = vi.fn((_runId: string, onEvent: (e: AgEvent) => void) => {
      listener = onEvent;
      return () => {
        if (listener === onEvent) listener = null;
        return true;
      };
    });

    let latest!: ConvValue;
    renderIn(
      <Harness
        sessionId={sid}
        onCommit={(v) => {
          latest = v;
        }}
      />,
      api,
    );

    // Resolve activeRun BEFORE messages to verify attach does not race ahead of initial history seed.
    await act(async () => {
      activeRunDef.resolve("run_live_1");
      versionsDef.resolve({});
    });
    expect(api.subscribeRun).not.toHaveBeenCalled();

    // Now resolve messages: cached image appears immediately and active run attaches while sessionImages is still pending.
    await act(async () => {
      msgsDef.resolve(sampleToolHistory());
    });
    await waitFor(() => {
      expect(latest.history.status).toBe("ready");
      expect(latest.running).toBe(true);
      expect(latest.runId).toBe("run_live_1");
    });
    expect(latest.items[1]).toMatchObject({
      kind: "tool",
      id: "tc_1",
      images: [{ mime: "image/png", data: "CACHED_SHOT" }],
    });

    // Live stream appends a new assistant text row while sessionImages is still in flight.
    act(() => {
      listener?.({ type: "TEXT_MESSAGE_START", messageId: "m_live", role: "assistant" });
      listener?.({ type: "TEXT_MESSAGE_CONTENT", messageId: "m_live", delta: "Streaming reply" });
    });
    await waitFor(() => {
      expect(latest.items.some((i) => i.kind === "text" && i.id === "m_live" && i.text === "Streaming reply")).toBe(
        true,
      );
    });

    // Late sessionImages resolves with both the cached shot and a second shot: patches tool card in place,
    // deduplicates CACHED_SHOT, and preserves the live streaming row.
    await act(async () => {
      imagesDef.resolve([
        { run_id: "r1", toolCallId: "tc_1", mime: "image/png", data: "CACHED_SHOT" },
        { run_id: "r1", toolCallId: "tc_1", mime: "image/png", data: "LATE_SHOT" },
      ]);
    });
    await waitFor(() => {
      expect(latest.items[1]).toMatchObject({
        kind: "tool",
        id: "tc_1",
        images: [
          { mime: "image/png", data: "CACHED_SHOT" },
          { mime: "image/png", data: "LATE_SHOT" },
        ],
      });
    });
    expect(latest.items.some((i) => i.kind === "text" && i.id === "m_live" && i.text === "Streaming reply")).toBe(true);
  });

  it("ignores stale responses from a prior session during rapid session switches", async () => {
    const sidA = track("ses_rapid_a");
    const sidB = track("ses_rapid_b");
    const api = new MockTransport();

    const aMsgs = deferred<ChatMessage[]>();
    const aRun = deferred<string | null>();
    const aVersions = deferred<Record<string, TurnVersionsResponse>>();
    const aImages = deferred<SessionImage[]>();

    const bMsgs = deferred<ChatMessage[]>();
    const bRun = deferred<string | null>();
    const bVersions = deferred<Record<string, TurnVersionsResponse>>();
    const bImages = deferred<SessionImage[]>();

    api.messages = vi.fn((sid: string) => (sid === sidA ? aMsgs.promise : bMsgs.promise));
    api.activeRun = vi.fn((sid: string) => (sid === sidA ? aRun.promise : bRun.promise));
    api.sessionVersions = vi.fn((sid: string) => (sid === sidA ? aVersions.promise : bVersions.promise));
    api.sessionImages = vi.fn((sid: string) => (sid === sidA ? aImages.promise : bImages.promise));
    api.subscribeRun = vi.fn(() => () => true);

    let latest!: ConvValue;
    const onCommit = (v: ConvValue) => {
      latest = v;
    };

    const { rerender } = renderIn(<Harness sessionId={sidA} onCommit={onCommit} />, api);
    await waitFor(() => expect(api.messages).toHaveBeenCalledWith(sidA));

    // Rapidly switch to sidB before any of sidA's requests resolve.
    rerender(<Harness sessionId={sidB} onCommit={onCommit} />);
    await waitFor(() => expect(api.messages).toHaveBeenCalledWith(sidB));

    // Resolve sidB first.
    await act(async () => {
      bMsgs.resolve([{ id: "b_u1", role: "user", content: "Session B message", created_at: "2026-01-01T00:00:00Z" }]);
      bRun.resolve(null);
      bVersions.resolve({ b_u1: { anchor_message_id: "b_u1", active_index: 0, total: 1, versions: [] } });
      bImages.resolve([]);
    });
    await waitFor(() => {
      expect(latest.history.status).toBe("ready");
      expect(latest.readySessionId).toBe(sidB);
      expect(latest.items).toEqual([{ kind: "user", id: "b_u1", text: "Session B message" }]);
    });

    // Now resolve all stale sidA promises: none may overwrite sidB's state.
    await act(async () => {
      aMsgs.resolve(sampleToolHistory());
      aRun.resolve("run_stale_a");
      aVersions.resolve({ m_a2: { anchor_message_id: "m_u1", active_index: 1, total: 3, versions: [] } });
      aImages.resolve([{ run_id: "r_a", toolCallId: "tc_1", mime: "image/png", data: "STALE_IMG" }]);
    });

    expect(latest.readySessionId).toBe(sidB);
    expect(latest.items).toEqual([{ kind: "user", id: "b_u1", text: "Session B message" }]);
    expect(latest.versions).toEqual({
      b_u1: { anchor_message_id: "b_u1", active_index: 0, total: 1, versions: [] },
    });
    expect(latest.runId).toBeNull();
    expect(api.subscribeRun).not.toHaveBeenCalled();
  });

  it("handles 404 and non-404 errors on messages without attaching an active run", async () => {
    const sidGone = track("ses_404");
    const sidErr = track("ses_500");
    const api = new MockTransport();
    const onGone = vi.fn();

    const activeRunDef = deferred<string | null>();
    api.messages = vi.fn(async (sid: string) => {
      if (sid === sidGone) throw new ApiError(404, "not found");
      throw new ApiError(500, "internal error");
    });
    api.activeRun = vi.fn(() => activeRunDef.promise);
    api.sessionVersions = vi.fn(async () => ({}));
    api.sessionImages = vi.fn(async () => []);
    api.subscribeRun = vi.fn(() => () => true);

    let latest!: ConvValue;
    const onCommit = (v: ConvValue) => {
      latest = v;
    };

    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const { rerender } = renderIn(<Harness sessionId={sidGone} onGone={onGone} onCommit={onCommit} />, api, client);
    await waitFor(() => expect(onGone).toHaveBeenCalledWith(sidGone));

    await act(async () => {
      activeRunDef.resolve("run_should_not_attach");
    });
    expect(api.subscribeRun).not.toHaveBeenCalled();

    rerender(<Harness sessionId={sidErr} onGone={onGone} onCommit={onCommit} />);
    await waitFor(() => expect(latest.history.status).toBe("error"));
    expect(api.subscribeRun).not.toHaveBeenCalled();
  });

  it("keeps conversation open working when secondary fetches fail", async () => {
    const sid = track("ses_secondary_failures");
    const api = new MockTransport();

    api.messages = vi.fn(
      async (): Promise<ChatMessage[]> => [
        { id: "u1", role: "user", content: "Still opens", created_at: "2026-01-01T00:00:00Z" },
      ],
    );
    api.activeRun = vi.fn(async () => {
      throw new Error("activeRun boom");
    });
    api.sessionVersions = vi.fn(async () => {
      throw new Error("versions boom");
    });
    api.sessionImages = vi.fn(async () => {
      throw new Error("images boom");
    });

    let latest!: ConvValue;
    renderIn(
      <Harness
        sessionId={sid}
        onCommit={(v) => {
          latest = v;
        }}
      />,
      api,
    );

    await waitFor(() => {
      expect(latest.history.status).toBe("ready");
      expect(latest.readySessionId).toBe(sid);
    });
    expect(latest.items).toEqual([{ kind: "user", id: "u1", text: "Still opens" }]);
    expect(latest.versions).toEqual({});
    expect(latest.runId).toBeNull();
  });

  it("unlocks TeachChat composer and suggestion buttons as soon as messages resolves while sessionImages is pending", async () => {
    const sid = track("ses_teach_ready");
    const api = new MockTransport();
    const msgsDef = deferred<ChatMessage[]>();
    const imagesDef = deferred<SessionImage[]>();

    api.messages = vi.fn(() => msgsDef.promise);
    api.activeRun = vi.fn(async () => null);
    api.sessionVersions = vi.fn(async () => ({}));
    api.sessionImages = vi.fn(() => imagesDef.promise);

    renderIn(<TeachChat sessionId={sid} />, api);

    const textbox = screen.getByRole("textbox") as HTMLTextAreaElement;
    expect(textbox.disabled).toBe(true);

    await act(async () => {
      msgsDef.resolve([]);
    });

    await waitFor(() => {
      expect(textbox.disabled).toBe(false);
    });
    const suggestionButtons = screen.getAllByRole("button").filter((b) => b.closest(".ws-suggestions"));
    expect(suggestionButtons.length).toBeGreaterThan(0);
    for (const btn of suggestionButtons) {
      expect((btn as HTMLButtonElement).disabled).toBe(false);
    }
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

describe("useConversation compare approvals and privacy events", () => {
  it("forwards compare approval, privacy, cloud_notice, escalation, and cloud_budget events and settles pending approvals on run error", async () => {
    const api = new MockTransport();
    const listeners = new Map<string, (e: AgEvent) => void>();

    api.messages = vi.fn(async () => []);
    api.sessionImages = vi.fn(async () => []);
    api.activeRun = vi.fn(async () => null);
    api.sessionVersions = vi.fn(async () => ({}));
    api.startCompare = vi.fn(async () => ({
      id: "cg_1",
      session_id: "ses_cmp",
      anchor_message_id: "m_u1",
      status: "running",
      created_at: "2026-12-31T00:00:00Z",
      candidates: [
        {
          id: "cand_0",
          group_id: "cg_1",
          slot_index: 0,
          profile_id: "p_local",
          profile_name: "Local",
          model: "qwen",
          runtime_id: "llama-embedded",
          routing: "local",
          run_id: "run_cmp_0",
          status: "running",
          content: "",
          created_at: "2026-12-31T00:00:00Z",
        },
        {
          id: "cand_1",
          group_id: "cg_1",
          slot_index: 1,
          profile_id: "p_cloud",
          profile_name: "OpenAI",
          model: "gpt-4o",
          runtime_id: "remote-openai",
          routing: "cloud_masked",
          run_id: "run_cmp_1",
          status: "running",
          content: "",
          created_at: "2026-12-31T00:00:00Z",
        },
      ],
    }));
    api.subscribeRun = vi.fn((runId: string, onEvent: (e: AgEvent) => void) => {
      listeners.set(runId, onEvent);
      return () => {
        if (listeners.get(runId) === onEvent) listeners.delete(runId);
        return true;
      };
    });

    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const invalidateSpy = vi.spyOn(client, "invalidateQueries");

    let latest!: ConvValue;
    renderIn(
      <Harness
        sessionId="ses_cmp"
        onCommit={(v) => {
          latest = v;
        }}
      />,
      api,
      client,
    );
    await waitFor(() => expect(latest.readySessionId).toBe("ses_cmp"));

    await act(async () => {
      await latest.sendCompare("Confronta i due modelli", ["p_local", "p_cloud"]);
    });

    const emitCloud = (e: AgEvent) => listeners.get("run_cmp_1")?.(e);
    act(() => {
      emitCloud({
        type: "CUSTOM",
        name: "aiw.approval_request",
        value: {
          id: "ap_cmp_1",
          run_id: "run_cmp_1",
          tool: "cloud_escalation",
          args: { runtime: "remote-openai", model: "gpt-4o" },
          reason: "Confirm cloud escalation",
          risk: "medium",
        },
      });
      emitCloud({
        type: "CUSTOM",
        name: "aiw.privacy",
        value: {
          mode: "mask",
          image_policy: "ask",
          redacted_secrets: 1,
          masked_pii: 1,
          stripped_images: 0,
          sent_images: 0,
          runtime: "remote-openai",
          model: "gpt-4o",
        },
      });
      emitCloud({
        type: "CUSTOM",
        name: "aiw.cloud_notice",
        value: { provider: "OpenAI", model: "gpt-4o", reason: "compare" },
      });
      emitCloud({
        type: "CUSTOM",
        name: "aiw.cloud_budget",
        value: { message: "Cloud budget at 80%" },
      });
    });

    expect(latest.items.some((i) => i.kind === "approval" && i.req.id === "ap_cmp_1" && i.resolved === undefined)).toBe(
      true,
    );
    expect(latest.items.some((i) => i.kind === "privacy" && i.notice.redacted_secrets === 1)).toBe(true);
    expect(latest.items.some((i) => i.kind === "cloud_notice" && i.provider === "OpenAI")).toBe(true);
    expect(latest.items.some((i) => i.kind === "note" && i.text === "Cloud budget at 80%")).toBe(true);
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: ["approvals"] });

    // If the candidate run is cancelled/errors without an explicit approval_resolved event,
    // its pending approval card settles so no orphan interactive card remains.
    act(() => {
      emitCloud({ type: "RUN_ERROR", message: "Run annullato", code: "cancelled" });
    });
    expect(latest.items.find((i) => i.kind === "approval" && i.req.id === "ap_cmp_1")).toMatchObject({
      kind: "approval",
      resolved: false,
    });
  });

  it("invalidates approvals while mergeCompareResponses is in flight and when it settles", async () => {
    const api = new MockTransport();
    const mergeDef = deferred<{ message: ChatMessage; group: unknown }>();
    api.messages = vi.fn(async () => []);
    api.sessionImages = vi.fn(async () => []);
    api.activeRun = vi.fn(async () => null);
    api.sessionVersions = vi.fn(async () => ({}));
    api.mergeCompareResponses = vi.fn(() => mergeDef.promise as ReturnType<MockTransport["mergeCompareResponses"]>);

    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const invalidateSpy = vi.spyOn(client, "invalidateQueries");

    let latest!: ConvValue;
    renderIn(
      <Harness
        sessionId="ses_merge"
        onCommit={(v) => {
          latest = v;
        }}
      />,
      api,
      client,
    );
    await waitFor(() => expect(latest.readySessionId).toBe("ses_merge"));
    invalidateSpy.mockClear();

    let mergePromise!: Promise<boolean>;
    act(() => {
      mergePromise = latest.mergeCompareResponses("cg_merge");
    });
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: ["approvals"] });
    const callsWhileInFlight = invalidateSpy.mock.calls.filter(
      (c) => JSON.stringify(c[0]) === JSON.stringify({ queryKey: ["approvals"] }),
    ).length;

    await act(async () => {
      mergeDef.resolve({
        message: { id: "m_merged", role: "assistant", content: "Merged", created_at: "2026-12-31T00:00:01Z" },
        group: {
          id: "cg_merge",
          session_id: "ses_merge",
          anchor_message_id: "m_u1",
          status: "resolved",
          created_at: "2026-12-31T00:00:00Z",
          candidates: [],
        },
      });
      await mergePromise;
    });

    const callsAfterSettle = invalidateSpy.mock.calls.filter(
      (c) => JSON.stringify(c[0]) === JSON.stringify({ queryKey: ["approvals"] }),
    ).length;
    expect(callsAfterSettle).toBeGreaterThan(callsWhileInFlight);
  });
});

describe("useConversation queue after the run has ended", () => {
  const queued = (id: string): QueuedMessage => ({
    id,
    session_id: "ses_1",
    seq: 1,
    input: id,
    created_at: "2027-01-01T00:00:00Z",
    updated_at: "2027-01-01T00:00:00Z",
  });

  /** A server that looked at the queue before the message got there: it starts nothing on its own. */
  function setup() {
    const ctl = createControllableTransport();
    let queue: QueuedMessage[] = [];
    ctl.api.sessionQueue = vi.fn(async () => queue);
    ctl.api.enqueueMessage = vi.fn(async (_sid, body) => {
      const item = queued(body.input);
      queue = [...queue, item];
      return item;
    });
    const sendNow = vi.fn(async (_sid: string, itemId: string) => {
      queue = queue.filter((q) => q.id !== itemId);
      ctl.setActiveRun("run_2");
      return { run_id: "run_2" };
    });
    ctl.api.sendQueuedMessageNow = sendNow;
    const view: { latest: ConvValue } = { latest: undefined as unknown as ConvValue };
    renderIn(
      <Harness
        sessionId="ses_1"
        onCommit={(v) => {
          view.latest = v;
        }}
      />,
      ctl.api,
    );
    return { ...ctl, sendNow, view, setQueue: (q: QueuedMessage[]) => (queue = q) };
  }

  it("starts a message that reached the queue just after a run ended, once", async () => {
    const { emit, setActiveRun, sendNow, view } = setup();
    await waitFor(() => expect(view.latest.running).toBe(true));
    act(() => {
      setActiveRun(null);
      emit({ type: "RUN_FINISHED", threadId: "t1", runId: "run_stream_1" });
    });
    await act(async () => {
      await Promise.all([view.latest.enqueue("primo"), view.latest.enqueue("secondo")]);
    });
    await waitFor(() => expect(view.latest.runId).toBe("run_2"), { timeout: 4000 });
    expect(sendNow).toHaveBeenCalledTimes(1);
    expect(sendNow).toHaveBeenCalledWith("ses_1", "primo");
    expect(view.latest.queuedMessages.map((q) => q.id)).toEqual(["secondo"]);
  });

  it("leaves the queue alone after a run that was stopped", async () => {
    const { emit, setActiveRun, sendNow, view } = setup();
    await waitFor(() => expect(view.latest.running).toBe(true));
    act(() => {
      setActiveRun(null);
      emit({ type: "RUN_ERROR", message: "Run annullato", code: "cancelled" });
    });
    await act(async () => {
      await view.latest.enqueue("primo");
      await new Promise((r) => setTimeout(r, 2000));
    });
    expect(sendNow).not.toHaveBeenCalled();
    expect(view.latest.queuedMessages.map((q) => q.id)).toEqual(["primo"]);
  });

  it("refreshes the queue when the message to delete is no longer there", async () => {
    const { api, setQueue, view } = setup();
    await waitFor(() => expect(view.latest.running).toBe(true));
    await act(async () => {
      await view.latest.enqueue("primo");
    });
    setQueue([]);
    api.deleteQueuedMessage = vi.fn(async () => {
      throw new ApiError(404, "non trovato");
    });
    await act(async () => {
      expect(await view.latest.deleteQueued("primo")).toBe(false);
    });
    expect(view.latest.queuedMessages).toEqual([]);
  });
});
