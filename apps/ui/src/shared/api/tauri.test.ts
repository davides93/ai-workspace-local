import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { RunStreamStatus } from "./transport";
import type { AgEvent } from "./types";

const { invokeMock, listenMock } = vi.hoisted(() => ({
  invokeMock: vi.fn(),
  listenMock: vi.fn(),
}));

vi.mock("@tauri-apps/api/core", () => ({
  invoke: invokeMock,
}));

vi.mock("@tauri-apps/api/event", () => ({
  listen: listenMock,
}));

import { forceLocale } from "../i18n";
import { ApiError } from "./http";
import { TauriTransport } from "./tauri";

const flush = () => new Promise<void>((r) => setTimeout(r, 0));

describe("TauriTransport.subscribeRun", () => {
  let liveHandler: ((msg: { payload: { run_id: string; seq: number; event: AgEvent } }) => void) | null = null;
  let unlistenSpy: ReturnType<typeof vi.fn>;

  beforeEach(() => {
    liveHandler = null;
    unlistenSpy = vi.fn();
    invokeMock.mockReset();
    listenMock.mockReset();
    listenMock.mockImplementation((_event: string, cb: typeof liveHandler) => {
      liveHandler = cb;
      return Promise.resolve(unlistenSpy);
    });
  });

  afterEach(() => {
    vi.clearAllMocks();
  });

  it("replays events, deduplicates live overlap, and reports connected status", async () => {
    const start: AgEvent = { type: "RUN_STARTED", threadId: "t1", runId: "r1" };
    const delta: AgEvent = { type: "TEXT_MESSAGE_CONTENT", messageId: "m1", delta: "hi" };
    invokeMock.mockResolvedValue([{ seq: 0, event: start }]);

    const events: AgEvent[] = [];
    const statuses: RunStreamStatus[] = [];
    const stop = new TauriTransport().subscribeRun("r1", (e) => events.push(e), {
      onStatus: (s) => statuses.push(s),
    });

    // Live event arriving before replay finishes is buffered and deduplicated.
    liveHandler?.({ payload: { run_id: "r1", seq: 0, event: start } });
    liveHandler?.({ payload: { run_id: "r1", seq: 1, event: delta } });
    liveHandler?.({ payload: { run_id: "other", seq: 2, event: delta } });

    await flush();
    expect(statuses).toEqual(["connected"]);
    expect(events).toEqual([start, delta]);

    stop();
    expect(unlistenSpy).toHaveBeenCalledTimes(1);
  });

  it("reports aiw_run_events replay failures via onError and onStatus instead of swallowing them", async () => {
    const boom = new Error("ipc replay failed");
    invokeMock.mockRejectedValue(boom);

    const events: AgEvent[] = [];
    const statuses: RunStreamStatus[] = [];
    const errors: unknown[] = [];
    new TauriTransport().subscribeRun("r1", (e) => events.push(e), {
      onStatus: (s) => statuses.push(s),
      onError: (err) => errors.push(err),
    });

    await flush();
    expect(events).toEqual([]);
    expect(errors).toEqual([boom]);
    expect(statuses).toEqual(["error"]);
  });

  it("does not emit callbacks or deliver events after unsubscribe", async () => {
    let rejectReplay!: (err: unknown) => void;
    invokeMock.mockReturnValue(
      new Promise((_res, rej) => {
        rejectReplay = rej;
      }),
    );

    const onEvent = vi.fn();
    const onError = vi.fn();
    const onStatus = vi.fn();
    const stop = new TauriTransport().subscribeRun("r1", onEvent, { onError, onStatus });
    stop();

    rejectReplay(new Error("late failure"));
    await flush();

    expect(onEvent).not.toHaveBeenCalled();
    expect(onError).not.toHaveBeenCalled();
    expect(onStatus).not.toHaveBeenCalled();
  });
});

describe("TauriTransport.req error parsing", () => {
  beforeEach(() => {
    invokeMock.mockReset();
  });

  afterEach(() => {
    forceLocale("it");
    vi.clearAllMocks();
  });

  async function callExpectingError(status: number, body: unknown): Promise<ApiError> {
    invokeMock.mockResolvedValue({ status, body });
    try {
      await new TauriTransport().system();
      expect.unreachable("should reject with ApiError");
    } catch (err) {
      expect(err).toBeInstanceOf(ApiError);
      return err as ApiError;
    }
  }

  it("translates known error_code/error_params and code/params payloads in the active locale", async () => {
    forceLocale("en");
    const rateLimited = await callExpectingError(429, {
      error: "troppi tentativi di pairing falliti: riprova tra 45 secondi",
      error_code: "pair.rate_limited",
      error_params: { retry_after_s: 45 },
    });
    expect(rateLimited.status).toBe(429);
    expect(rateLimited.code).toBe("pair.rate_limited");
    expect(rateLimited.params).toEqual({ retry_after_s: 45 });
    expect(rateLimited.message).toBe("Too many failed pairing attempts: try again in 45 seconds.");

    const egress = await callExpectingError(403, {
      error: "server fallback",
      code: "cloud_egress_blocked",
      params: { runtime_id: "remote-openai" },
    });
    expect(egress.status).toBe(403);
    expect(egress.code).toBe("cloud_egress_blocked");
    expect(egress.params).toEqual({ runtime_id: "remote-openai" });
    expect(egress.message).toBe(
      "Remote cloud models are blocked (Settings → Privacy → Local only): choose a local model or allow remote models to use remote-openai.",
    );

    forceLocale("it");
    const rateLimitedIt = await callExpectingError(429, {
      error: "server fallback",
      error_code: "pair.rate_limited",
      error_params: { retry_after_s: 45 },
    });
    expect(rateLimitedIt.message).toBe("Troppi tentativi di pairing falliti: riprova tra 45 secondi.");
  });

  it("preserves the server error message for unknown error codes and ignores array params", async () => {
    const unknown = await callExpectingError(400, {
      error: "Custom server detail",
      error_code: "future.unknown_code",
      error_params: { detail: "extra" },
    });
    expect(unknown.status).toBe(400);
    expect(unknown.code).toBe("future.unknown_code");
    expect(unknown.params).toEqual({ detail: "extra" });
    expect(unknown.message).toBe("Custom server detail");

    const arrayParams = await callExpectingError(400, {
      error: "Bad payload",
      code: "future.unknown_code",
      params: ["not", "an", "object"],
    });
    expect(arrayParams.params).toBeUndefined();
    expect(arrayParams.message).toBe("Bad payload");
  });

  it("falls back to HTTP status text for non-object, null, or empty error bodies", async () => {
    for (const body of [null, undefined, "raw string", 42, ["unexpected"], {}, { error: "" }]) {
      const err = await callExpectingError(502, body);
      expect(err.status).toBe(502);
      expect(err.code).toBeUndefined();
      expect(err.params).toBeUndefined();
      expect(err.message).toBe("HTTP 502");
    }
  });
});
