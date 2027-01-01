import { QueryClientProvider } from "@tanstack/react-query";
import { act, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "../../app/App";
import { Providers } from "../../app/providers";
import { useAudit } from "../../features/activity/api";
import { useQuestions, useSecretRequests } from "../../features/ask/api";
import { useContexts } from "../../features/channels/api";
import { DraftsStrip } from "../../features/chat/components/DraftsStrip";
import { useMesh } from "../../features/devices/api";
import { useKbStatus } from "../../features/documents/api";
import { useMemories } from "../../features/teach/api";
import { useTrainJobs } from "../../features/training/api";
import { ApiProvider } from "../api/context";
import { ApiError, HttpTransport } from "../api/http";
import { MockTransport } from "../api/mock";
import { applyMockUiMode } from "../api/mock/scenario";
import type { Transport } from "../api/transport";
import type { KbStatus, TrainJob, WorkspaceEvent, WorkspaceTopic } from "../api/types";
import { createQueryClient } from "./client";
import { qk } from "./keys";
import { LIVE_POLL_MS, useWorkspaceEvents, WORKSPACE_TOPIC_KEYS } from "./workspaceEvents";

class FakeEventSource {
  static instances: FakeEventSource[] = [];
  onopen: (() => void) | null = null;
  onmessage: ((m: { data: string }) => void) | null = null;
  onerror: (() => void) | null = null;
  closed = false;
  constructor(public url: string) {
    FakeEventSource.instances.push(this);
  }
  close() {
    this.closed = true;
  }
  open() {
    this.onopen?.();
  }
  emit(ev: WorkspaceEvent) {
    this.onmessage?.({ data: JSON.stringify(ev) });
  }
  fail() {
    this.onerror?.();
  }
}

describe("HttpTransport.subscribeWorkspaceEvents", () => {
  beforeEach(() => {
    FakeEventSource.instances = [];
    vi.stubGlobal("EventSource", FakeEventSource);
    vi.useFakeTimers();
  });

  afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
  });

  it("opens one EventSource with query token, delivers events, and reconnects with exponential backoff on transient error", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => new Response(null, { status: 503 })),
    );
    const t = new HttpTransport("http://127.0.0.1:7777", "tok-123");
    const events: WorkspaceEvent[] = [];
    const statuses: boolean[] = [];

    const unsub = t.subscribeWorkspaceEvents(
      (ev) => events.push(ev),
      (c) => statuses.push(c),
    );

    expect(FakeEventSource.instances).toHaveLength(1);
    expect(FakeEventSource.instances[0].url).toBe("http://127.0.0.1:7777/api/events?token=tok-123");

    FakeEventSource.instances[0].open();
    expect(statuses).toEqual([true]);

    FakeEventSource.instances[0].emit({ topic: "approvals", ts: 100 });
    expect(events).toEqual([{ topic: "approvals", ts: 100 }]);

    // Transient disconnect after open -> backoff 1s
    FakeEventSource.instances[0].fail();
    expect(statuses).toEqual([true, false]);
    expect(FakeEventSource.instances[0].closed).toBe(true);

    await vi.advanceTimersByTimeAsync(999);
    expect(FakeEventSource.instances).toHaveLength(1);
    await vi.advanceTimersByTimeAsync(1);
    expect(FakeEventSource.instances).toHaveLength(2);

    // Fail again before open (HEAD returns 503 -> transient) -> backoff 2s
    FakeEventSource.instances[1].fail();
    await Promise.resolve();
    await vi.advanceTimersByTimeAsync(1999);
    expect(FakeEventSource.instances).toHaveLength(2);
    await vi.advanceTimersByTimeAsync(1);
    expect(FakeEventSource.instances).toHaveLength(3);

    unsub();
    expect(FakeEventSource.instances[2].closed).toBe(true);
  });

  it("stops permanently without reconnecting when HEAD probe returns 404", async () => {
    const fetchMock = vi.fn(async () => new Response(null, { status: 404 }));
    vi.stubGlobal("fetch", fetchMock);
    const t = new HttpTransport("http://127.0.0.1:7777", "tok-123");
    const statuses: boolean[] = [];

    const unsub = t.subscribeWorkspaceEvents(
      () => {},
      (c) => statuses.push(c),
    );

    expect(FakeEventSource.instances).toHaveLength(1);
    FakeEventSource.instances[0].fail();
    await Promise.resolve();
    await Promise.resolve();

    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect(statuses.length).toBeGreaterThanOrEqual(1);
    expect(statuses.every((s) => s === false)).toBe(true);

    await vi.advanceTimersByTimeAsync(60_000);
    expect(FakeEventSource.instances).toHaveLength(1);

    unsub();
  });
});

describe("useWorkspaceEvents", () => {
  it("invalidates mapped query keys on topic events, wildcard recovery, and reconnect", () => {
    const qc = createQueryClient();
    const invalidateSpy = vi.spyOn(qc, "invalidateQueries");
    let emit: ((ev: WorkspaceEvent) => void) | null = null;
    let setStatus: ((connected: boolean) => void) | null = null;

    const api = new MockTransport();
    api.subscribeWorkspaceEvents = (onEvent, onStatus) => {
      emit = onEvent;
      setStatus = onStatus ?? null;
      setStatus?.(true);
      return () => {};
    };

    const { unmount } = render(
      <QueryClientProvider client={qc}>
        <ApiProvider api={api}>
          <WorkspaceEventsHarness />
        </ApiProvider>
      </QueryClientProvider>,
    );

    // Every topic maps to its expected query key(s)
    for (const [topic, expectedKeys] of Object.entries(WORKSPACE_TOPIC_KEYS)) {
      invalidateSpy.mockClear();
      act(() => {
        emit?.({ topic: topic as WorkspaceTopic, ts: Date.now() });
      });
      const calledKeys = invalidateSpy.mock.calls.map((c) => c[0]?.queryKey);
      expect(calledKeys).toEqual(expectedKeys);
    }

    // Wildcard lagged recovery invalidates all workspace keys
    invalidateSpy.mockClear();
    act(() => {
      emit?.({ topic: "*", ts: Date.now() });
    });
    const allExpected = Object.values(WORKSPACE_TOPIC_KEYS).flat();
    expect(invalidateSpy.mock.calls.map((c) => c[0]?.queryKey)).toEqual(allExpected);

    // Disconnect then reconnect triggers a single full resync invalidation
    invalidateSpy.mockClear();
    act(() => {
      setStatus?.(false);
    });
    expect(invalidateSpy).not.toHaveBeenCalled();

    act(() => {
      setStatus?.(true);
    });
    expect(invalidateSpy.mock.calls.map((c) => c[0]?.queryKey)).toEqual(allExpected);

    unmount();
  });
});

describe("first connection of useWorkspaceEvents", () => {
  function setup() {
    const qc = createQueryClient();
    let setStatus: ((connected: boolean) => void) | undefined;
    const api = new MockTransport();
    api.subscribeWorkspaceEvents = (_onEvent, onStatus) => {
      setStatus = onStatus;
      return () => {};
    };
    const view = render(
      <QueryClientProvider client={qc}>
        <ApiProvider api={api}>
          <WorkspaceEventsHarness />
        </ApiProvider>
      </QueryClientProvider>,
    );
    const stale = (key: readonly unknown[]) => qc.getQueryState(key)?.isInvalidated;
    return { qc, stale, status: (c: boolean) => act(() => setStatus?.(c)), unmount: view.unmount };
  }

  it("asks again for what was read before the stream opened, and only once", () => {
    const { qc, stale, status, unmount } = setup();
    qc.setQueryData(qk.approvals(), []);
    status(true);
    expect(stale(qk.approvals())).toBe(true);

    qc.setQueryData(qk.approvals(), []);
    status(true);
    expect(stale(qk.approvals())).toBe(false);
    unmount();
  });

  it("does not ask twice for what is still being read", () => {
    const { qc, stale, status, unmount } = setup();
    void qc.fetchQuery({ queryKey: qk.approvals(), queryFn: () => new Promise<never>(() => {}) });
    status(true);
    expect(stale(qk.approvals())).toBe(false);
    unmount();
  });

  it("asks for everything again when it opens after a failed attempt", () => {
    const { qc, stale, status, unmount } = setup();
    status(false);
    qc.setQueryData(qk.approvals(), []);
    status(true);
    expect(stale(qk.approvals())).toBe(true);
    unmount();
  });
});

function WorkspaceEventsHarness() {
  useWorkspaceEvents(true);
  return null;
}

function SentinelProbe() {
  const q = useQuestions();
  const s = useSecretRequests();
  return <div data-testid="state">{`${String(q.data)}:${String(s.data)}`}</div>;
}

describe("404 sentinel and DraftsStrip channel gating", () => {
  afterEach(() => {
    vi.useRealTimers();
  });

  it("caches null sentinel on 404 in useQuestions and useSecretRequests and stops fallback polling", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const qc = createQueryClient();
    const api = new MockTransport();
    const questionsSpy = vi.spyOn(api, "questions").mockRejectedValue(new ApiError(404, "not found"));
    const secretsSpy = vi.spyOn(api, "secretRequests").mockRejectedValue(new ApiError(404, "not found"));

    const { unmount } = render(
      <QueryClientProvider client={qc}>
        <ApiProvider api={api}>
          <SentinelProbe />
        </ApiProvider>
      </QueryClientProvider>,
    );

    await waitFor(() => expect(screen.getByTestId("state").textContent).toBe("null:null"));
    expect(questionsSpy).toHaveBeenCalledTimes(1);
    expect(secretsSpy).toHaveBeenCalledTimes(1);

    // Advance well past the 2000ms fallback interval while disconnected — must NOT poll again.
    await act(async () => {
      await vi.advanceTimersByTimeAsync(10_000);
    });
    expect(questionsSpy).toHaveBeenCalledTimes(1);
    expect(secretsSpy).toHaveBeenCalledTimes(1);

    unmount();
  });

  it("DraftsStrip does not fetch channels when there are no owner-pending drafts", async () => {
    const qc = createQueryClient();
    const api = new MockTransport();
    const emailDraftsSpy = vi.spyOn(api, "emailDrafts").mockResolvedValue([]);
    const channelsSpy = vi.spyOn(api, "channels");

    const { unmount } = render(
      <QueryClientProvider client={qc}>
        <ApiProvider api={api}>
          <DraftsStrip />
        </ApiProvider>
      </QueryClientProvider>,
    );

    await waitFor(() => expect(emailDraftsSpy).toHaveBeenCalled());
    expect(channelsSpy).not.toHaveBeenCalled();

    unmount();
  });
});

describe("Idle ChatView zero-polling regression", () => {
  afterEach(() => {
    vi.useRealTimers();
  });

  for (const mode of ["simple", "developer"] as const) {
    it(`makes 0 periodic REST requests over 65s while idle on ChatView (${mode} mode) and refreshes on SSE event`, async () => {
      vi.useFakeTimers({ shouldAdvanceTime: true });
      applyMockUiMode(mode);
      location.hash = "/chat";

      const raw = new MockTransport();
      const calls: string[] = [];
      const tracked = new Proxy(raw, {
        get(target, prop) {
          const val = Reflect.get(target, prop, target);
          if (
            typeof val !== "function" ||
            prop === "subscribeRun" ||
            prop === "subscribeWorkspaceEvents" ||
            prop === "emitWorkspaceEvent" ||
            // Live RAM/VRAM telemetry polls intentionally every 3s while the tab is visible.
            prop === "telemetry"
          ) {
            return typeof val === "function" ? val.bind(target) : val;
          }
          return (...args: unknown[]) => {
            calls.push(String(prop));
            return (val as (...a: unknown[]) => unknown).apply(target, args);
          };
        },
      }) as Transport;

      const { unmount } = render(
        <Providers api={tracked}>
          <App />
        </Providers>,
      );

      await screen.findByRole("main");
      await waitFor(() => expect(screen.queryByLabelText("Caricamento")).toBeNull(), { timeout: 5000 });
      await screen.findByRole("textbox", { name: "Messaggio" });

      // Let initial queries settle.
      await act(async () => {
        await vi.advanceTimersByTimeAsync(500);
      });
      calls.length = 0;

      // Advance 65 seconds while completely idle — 0 periodic REST calls should occur.
      await act(async () => {
        await vi.advanceTimersByTimeAsync(65_000);
      });
      expect(calls).toEqual([]);

      // Emitting a workspace event immediately triggers refetch of that topic only.
      act(() => {
        raw.emitWorkspaceEvent("approvals");
      });
      await waitFor(() => expect(calls).toContain("approvals"));

      unmount();
    });
  }
});

function SixHooksProbe() {
  useWorkspaceEvents(true);
  useAudit();
  useContexts();
  useMesh();
  useMemories();
  useKbStatus();
  useTrainJobs();
  return null;
}

function ActiveKbProbe() {
  useWorkspaceEvents(true);
  useKbStatus();
  return null;
}

function ActiveTrainProbe() {
  useWorkspaceEvents(true);
  useTrainJobs();
  return null;
}

describe("Six SSE-gated hooks (idle zero-polling, fallback, and active jobs)", () => {
  afterEach(() => {
    vi.useRealTimers();
  });

  it("maps the six new topics to their expected query keys", () => {
    expect(WORKSPACE_TOPIC_KEYS.audit).toEqual([qk.audit()]);
    expect(WORKSPACE_TOPIC_KEYS.contexts).toEqual([qk.contexts.all()]);
    expect(WORKSPACE_TOPIC_KEYS.mesh).toEqual([qk.mesh()]);
    expect(WORKSPACE_TOPIC_KEYS.memories).toEqual([qk.memories.all()]);
    expect(WORKSPACE_TOPIC_KEYS.kb).toEqual([qk.kb.all()]);
    expect(WORKSPACE_TOPIC_KEYS.train).toEqual([qk.training.jobs()]);
  });

  it("stops idle polling when SSE is live (mesh and documents keep a slow one), refreshes on SSE events, and restores fallback polling when disconnected", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const qc = createQueryClient();
    const api = new MockTransport();

    let emit: ((ev: WorkspaceEvent) => void) | null = null;
    let setStatus: ((connected: boolean) => void) | null = null;
    api.subscribeWorkspaceEvents = (onEvent, onStatus) => {
      emit = onEvent;
      setStatus = onStatus ?? null;
      setStatus?.(true);
      return () => {};
    };

    const auditSpy = vi.spyOn(api, "audit").mockResolvedValue([]);
    const contextsSpy = vi.spyOn(api, "contexts").mockResolvedValue([]);
    const meshSpy = vi.spyOn(api, "mesh").mockResolvedValue({
      discovery: false,
      address: null,
      discovered: [],
      peers: [],
    });
    const memoriesSpy = vi.spyOn(api, "memories").mockResolvedValue([]);
    const kbStatusSpy = vi.spyOn(api, "kbStatus").mockResolvedValue({
      embedding_model: undefined,
      jobs: [],
      local: true,
    });
    const trainJobsSpy = vi.spyOn(api, "trainJobs").mockResolvedValue([]);

    const { unmount } = render(
      <QueryClientProvider client={qc}>
        <ApiProvider api={api}>
          <SixHooksProbe />
        </ApiProvider>
      </QueryClientProvider>,
    );

    await waitFor(() => {
      expect(auditSpy).toHaveBeenCalledTimes(1);
      expect(contextsSpy).toHaveBeenCalledTimes(1);
      expect(meshSpy).toHaveBeenCalledTimes(1);
      expect(memoriesSpy).toHaveBeenCalledTimes(1);
      expect(kbStatusSpy).toHaveBeenCalledTimes(1);
      expect(trainJobsSpy).toHaveBeenCalledTimes(1);
    });

    // While SSE is live, 65 seconds bring no request, save one for what no event announces.
    await act(async () => {
      await vi.advanceTimersByTimeAsync(65_000);
    });
    expect(auditSpy).toHaveBeenCalledTimes(1);
    expect(contextsSpy).toHaveBeenCalledTimes(1);
    expect(meshSpy).toHaveBeenCalledTimes(2);
    expect(memoriesSpy).toHaveBeenCalledTimes(1);
    expect(kbStatusSpy).toHaveBeenCalledTimes(2);
    expect(trainJobsSpy).toHaveBeenCalledTimes(1);

    // Each SSE topic event invalidates and refetches its corresponding hook immediately.
    const topicChecks: [WorkspaceTopic, ReturnType<typeof vi.spyOn>][] = [
      ["audit", auditSpy],
      ["contexts", contextsSpy],
      ["mesh", meshSpy],
      ["memories", memoriesSpy],
      ["kb", kbStatusSpy],
      ["train", trainJobsSpy],
    ];
    for (const [topic, spy] of topicChecks) {
      const before = spy.mock.calls.length;
      act(() => {
        emit?.({ topic, ts: Date.now() });
      });
      await waitFor(() => expect(spy.mock.calls.length).toBeGreaterThan(before));
    }

    // Disconnect SSE -> all six hooks restore their fallback polling intervals (5s..20s).
    const countsBeforeDisconnect = {
      audit: auditSpy.mock.calls.length,
      contexts: contextsSpy.mock.calls.length,
      mesh: meshSpy.mock.calls.length,
      memories: memoriesSpy.mock.calls.length,
      kb: kbStatusSpy.mock.calls.length,
      train: trainJobsSpy.mock.calls.length,
    };

    act(() => {
      setStatus?.(false);
    });

    await act(async () => {
      await vi.advanceTimersByTimeAsync(21_000);
    });

    expect(auditSpy.mock.calls.length).toBeGreaterThan(countsBeforeDisconnect.audit);
    expect(contextsSpy.mock.calls.length).toBeGreaterThan(countsBeforeDisconnect.contexts);
    expect(meshSpy.mock.calls.length).toBeGreaterThan(countsBeforeDisconnect.mesh);
    expect(memoriesSpy.mock.calls.length).toBeGreaterThan(countsBeforeDisconnect.memories);
    expect(kbStatusSpy.mock.calls.length).toBeGreaterThan(countsBeforeDisconnect.kb);
    expect(trainJobsSpy.mock.calls.length).toBeGreaterThan(countsBeforeDisconnect.train);

    unmount();
  });

  it("keeps 1,000 ms polling in useKbStatus while jobs are running even when SSE is live, then slows down when idle", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const qc = createQueryClient();
    const api = new MockTransport();
    api.subscribeWorkspaceEvents = (_onEvent, onStatus) => {
      onStatus?.(true);
      return () => {};
    };

    let running = true;
    const kbStatusSpy = vi.spyOn(api, "kbStatus").mockImplementation(
      async (): Promise<KbStatus> => ({
        embedding_model: undefined,
        local: true,
        jobs: [
          {
            id: "kbj_1",
            collection_id: "kbk_1",
            state: running ? "running" : "done",
            total: 10,
            done: running ? 4 : 10,
            added: running ? 4 : 10,
            unchanged: 0,
            replaced: 0,
            failed: 0,
            skipped: [],
            skipped_total: 0,
          },
        ],
      }),
    );

    const { unmount } = render(
      <QueryClientProvider client={qc}>
        <ApiProvider api={api}>
          <ActiveKbProbe />
        </ApiProvider>
      </QueryClientProvider>,
    );

    await waitFor(() => expect(kbStatusSpy).toHaveBeenCalledTimes(1));

    // Active job polls every 1,000 ms even with SSE live.
    await act(async () => {
      await vi.advanceTimersByTimeAsync(3_100);
    });
    expect(kbStatusSpy.mock.calls.length).toBeGreaterThanOrEqual(4);

    // Finish job -> next poll sees "done", after which polling slows down.
    running = false;
    await act(async () => {
      await vi.advanceTimersByTimeAsync(1_100);
    });
    const settledCount = kbStatusSpy.mock.calls.length;

    await act(async () => {
      await vi.advanceTimersByTimeAsync(LIVE_POLL_MS + 5_000);
    });
    expect(kbStatusSpy.mock.calls.length).toBe(settledCount + 1);

    unmount();
  });

  it("keeps 2,000 ms polling in useTrainJobs while jobs are active even when SSE is live, then stops when idle", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const qc = createQueryClient();
    const api = new MockTransport();
    api.subscribeWorkspaceEvents = (_onEvent, onStatus) => {
      onStatus?.(true);
      return () => {};
    };

    let active = true;
    const trainJobsSpy = vi.spyOn(api, "trainJobs").mockImplementation(
      async (): Promise<TrainJob[]> => [
        {
          id: "trn_1",
          method: "sft",
          trainer: "trl",
          base_model: "qwen3-1.7b",
          dataset_id: "ds_1",
          params: {},
          status: active ? "running" : "succeeded",
          created_at: "2026-01-01T00:00:00Z",
          log_path: "",
        },
      ],
    );

    const { unmount } = render(
      <QueryClientProvider client={qc}>
        <ApiProvider api={api}>
          <ActiveTrainProbe />
        </ApiProvider>
      </QueryClientProvider>,
    );

    await waitFor(() => expect(trainJobsSpy).toHaveBeenCalledTimes(1));

    // Active training job polls every 2,000 ms even with SSE live.
    await act(async () => {
      await vi.advanceTimersByTimeAsync(6_100);
    });
    expect(trainJobsSpy.mock.calls.length).toBeGreaterThanOrEqual(4);

    // Finish job -> next poll sees "succeeded", after which idle polling stops completely.
    active = false;
    await act(async () => {
      await vi.advanceTimersByTimeAsync(2_100);
    });
    const settledCount = trainJobsSpy.mock.calls.length;

    await act(async () => {
      await vi.advanceTimersByTimeAsync(65_000);
    });
    expect(trainJobsSpy.mock.calls.length).toBe(settledCount);

    unmount();
  });
});
