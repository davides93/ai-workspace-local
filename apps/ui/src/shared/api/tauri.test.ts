import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { forceLocale } from "../i18n";
import { ApiError } from "./http";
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

  it("passes after to aiw_run_events when afterSeq is provided, skips older events, and notifies onSeq", async () => {
    const ev4: AgEvent = { type: "TEXT_MESSAGE_CONTENT", messageId: "m1", delta: "old" };
    const ev5: AgEvent = { type: "TEXT_MESSAGE_CONTENT", messageId: "m1", delta: "new" };
    const ev6: AgEvent = { type: "TEXT_MESSAGE_CONTENT", messageId: "m1", delta: "live" };
    invokeMock.mockResolvedValue([
      { seq: 4, event: ev4 },
      { seq: 5, event: ev5 },
    ]);

    const events: AgEvent[] = [];
    const seqs: number[] = [];
    const stop = new TauriTransport().subscribeRun("r1", (e) => events.push(e), {
      afterSeq: 4,
      onSeq: (seq) => seqs.push(seq),
    });

    expect(invokeMock).toHaveBeenCalledWith("aiw_run_events", { runId: "r1", after: 4 });
    liveHandler?.({ payload: { run_id: "r1", seq: 6, event: ev6 } });

    await flush();
    expect(seqs).toEqual([5, 6]);
    expect(events).toEqual([ev5, ev6]);
    stop();
  });
});

describe("TauriTransport.req", () => {
  beforeEach(() => {
    invokeMock.mockReset();
  });

  afterEach(() => {
    forceLocale("it");
    vi.clearAllMocks();
  });

  async function expectApiError(status: number, body: unknown): Promise<ApiError> {
    invokeMock.mockResolvedValue({ status, body });
    try {
      await new TauriTransport().system();
      expect.unreachable("expected ApiError");
    } catch (err) {
      expect(err).toBeInstanceOf(ApiError);
      return err as ApiError;
    }
  }

  it("parses and translates known error_code/error_params and code/params payloads in the active locale", async () => {
    forceLocale("en");

    const rateLimited = await expectApiError(429, {
      error: "troppi tentativi di pairing falliti: riprova tra 45 secondi",
      error_code: "pair.rate_limited",
      error_params: { retry_after_s: 45 },
    });
    expect(rateLimited.status).toBe(429);
    expect(rateLimited.code).toBe("pair.rate_limited");
    expect(rateLimited.params).toEqual({ retry_after_s: 45 });
    expect(rateLimited.message).toBe("Too many failed pairing attempts: try again in 45 seconds.");

    const egress = await expectApiError(403, {
      error: "Remote cloud models are blocked",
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
    const rateLimitedIt = await expectApiError(429, {
      error: "fallback",
      error_code: "pair.rate_limited",
      error_params: { retry_after_s: 45 },
    });
    expect(rateLimitedIt.message).toBe("Troppi tentativi di pairing falliti: riprova tra 45 secondi.");
  });

  it("preserves code, params, and raw error message for unknown error codes", async () => {
    const unknown = await expectApiError(400, {
      error: "Messaggio personalizzato",
      error_code: "future.unknown_code",
      error_params: { field: "name" },
    });
    expect(unknown.status).toBe(400);
    expect(unknown.code).toBe("future.unknown_code");
    expect(unknown.params).toEqual({ field: "name" });
    expect(unknown.message).toBe("Messaggio personalizzato");
  });

  it("falls back to HTTP status for non-object bodies and ignores non-object or array params", async () => {
    const nullBody = await expectApiError(502, null);
    expect(nullBody.status).toBe(502);
    expect(nullBody.code).toBeUndefined();
    expect(nullBody.params).toBeUndefined();
    expect(nullBody.message).toBe("HTTP 502");

    const stringBody = await expectApiError(500, "plain text failure");
    expect(stringBody.status).toBe(500);
    expect(stringBody.code).toBeUndefined();
    expect(stringBody.params).toBeUndefined();
    expect(stringBody.message).toBe("HTTP 500");

    const arrayBody = await expectApiError(503, ["unavailable"]);
    expect(arrayBody.status).toBe(503);
    expect(arrayBody.code).toBeUndefined();
    expect(arrayBody.params).toBeUndefined();
    expect(arrayBody.message).toBe("HTTP 503");

    const arrayParams = await expectApiError(400, {
      error: "Bad input",
      code: "custom.code",
      params: ["not-a-record"],
    });
    expect(arrayParams.status).toBe(400);
    expect(arrayParams.code).toBe("custom.code");
    expect(arrayParams.params).toBeUndefined();
    expect(arrayParams.message).toBe("Bad input");
  });
});
