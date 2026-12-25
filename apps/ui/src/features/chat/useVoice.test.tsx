import { act, renderHook } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { useVoice, type VoiceInput } from "./useVoice";
import type { Recording } from "./voice/capture";

const mocks = vi.hoisted(() => ({
  voiceStatus: {
    data: { available: true, backend: "whisper", language: "auto" } as Record<string, unknown> | undefined,
  },
  transcribeMutateAsync: vi.fn(),
  record: vi.fn(),
  micSupported: vi.fn(() => true),
  toast: vi.fn(),
  read: vi.fn(),
}));

vi.mock("./api", () => ({
  useVoiceStatus: () => mocks.voiceStatus,
  useTranscribe: () => ({ mutateAsync: mocks.transcribeMutateAsync }),
}));

vi.mock("./useReader", () => ({
  useReader: () => ({ read: mocks.read }),
}));

vi.mock("./voice/capture", () => ({
  micSupported: () => mocks.micSupported(),
  record: (...args: unknown[]) => mocks.record(...args),
  voiceError: (e: unknown) => String(e),
}));

vi.mock("../../shared/lib/toast", () => ({
  toast: (...args: unknown[]) => mocks.toast(...args),
}));

vi.mock("../../shared/lib/useHotkey", () => ({
  useHotkey: () => {},
}));

function makeInput(overrides: Partial<VoiceInput> = {}): VoiceInput {
  return {
    sessionId: "ses_a",
    ready: true,
    running: false,
    items: [],
    pending: [],
    send: vi.fn(),
    insertText: vi.fn(),
    ...overrides,
  };
}

function deferred<T>() {
  let resolve!: (v: T) => void;
  let reject!: (e: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

describe("useVoice", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    mocks.voiceStatus.data = { available: true, backend: "whisper", language: "auto" };
    mocks.micSupported.mockReturnValue(true);
  });

  it("computes canConvo only when sessionId, ready, !running, and available are all true", () => {
    const { result, rerender } = renderHook((props: VoiceInput) => useVoice(props), {
      initialProps: makeInput({ sessionId: null, ready: true, running: false }),
    });
    expect(result.current.canConvo).toBe(false);
    expect(result.current.hasSession).toBe(false);

    rerender(makeInput({ sessionId: "ses_a", ready: false, running: false }));
    expect(result.current.canConvo).toBe(false);
    expect(result.current.hasSession).toBe(true);

    rerender(makeInput({ sessionId: "ses_a", ready: true, running: true }));
    expect(result.current.canConvo).toBe(false);

    rerender(makeInput({ sessionId: "ses_a", ready: true, running: false }));
    expect(result.current.canConvo).toBe(true);

    mocks.voiceStatus.data = { available: false, detail: "missing model" };
    rerender(makeInput({ sessionId: "ses_a", ready: true, running: false }));
    expect(result.current.canConvo).toBe(false);
  });

  it("discards in-flight transcription and resets dictation to off when switching sessions", async () => {
    const insertA = vi.fn();
    const insertB = vi.fn();
    const recResult = deferred<Blob | null>();
    const transcribeResult = deferred<{ text: string }>();

    const rec: Recording = {
      result: recResult.promise,
      stop: vi.fn(),
      cancel: vi.fn(),
    };
    mocks.record.mockResolvedValueOnce(rec);
    mocks.transcribeMutateAsync.mockReturnValueOnce(transcribeResult.promise);

    const { result, rerender } = renderHook((props: VoiceInput) => useVoice(props), {
      initialProps: makeInput({ sessionId: "ses_a", insertText: insertA }),
    });

    await act(async () => {
      result.current.toggleDictation();
      await Promise.resolve();
    });
    expect(result.current.dictation).toBe("rec");

    await act(async () => {
      recResult.resolve(new Blob(["wav"]));
      await Promise.resolve();
    });
    expect(result.current.dictation).toBe("busy");

    // Switch to Session B while transcription is still in flight.
    rerender(makeInput({ sessionId: "ses_b", insertText: insertB }));
    expect(result.current.dictation).toBe("off");

    // Stale transcription resolves after session switch: must be discarded.
    await act(async () => {
      transcribeResult.resolve({ text: "Transcript from Session A" });
      await Promise.resolve();
    });

    expect(insertA).not.toHaveBeenCalled();
    expect(insertB).not.toHaveBeenCalled();
    expect(result.current.dictation).toBe("off");
  });

  it("cancels active recording and resets dictation when switching sessions before transcription", async () => {
    const insertB = vi.fn();
    const recResult = deferred<Blob | null>();
    const cancel = vi.fn(() => recResult.resolve(null));
    mocks.record.mockResolvedValueOnce({
      result: recResult.promise,
      stop: vi.fn(),
      cancel,
    } satisfies Recording);

    const { result, rerender } = renderHook((props: VoiceInput) => useVoice(props), {
      initialProps: makeInput({ sessionId: "ses_a" }),
    });

    await act(async () => {
      result.current.toggleDictation();
      await Promise.resolve();
    });
    expect(result.current.dictation).toBe("rec");

    rerender(makeInput({ sessionId: "ses_b", insertText: insertB }));
    expect(cancel).toHaveBeenCalledTimes(1);
    expect(result.current.dictation).toBe("off");

    await act(async () => {
      await Promise.resolve();
    });
    expect(mocks.transcribeMutateAsync).not.toHaveBeenCalled();
    expect(mocks.toast).not.toHaveBeenCalled();
    expect(insertB).not.toHaveBeenCalled();
  });

  it("does not clobber a new dictation in Session B when Session A's stale transcription resolves", async () => {
    const insertB = vi.fn();
    const recA = deferred<Blob | null>();
    const transcribeA = deferred<{ text: string }>();
    const recB = deferred<Blob | null>();

    mocks.record
      .mockResolvedValueOnce({ result: recA.promise, stop: vi.fn(), cancel: vi.fn() } satisfies Recording)
      .mockResolvedValueOnce({ result: recB.promise, stop: vi.fn(), cancel: vi.fn() } satisfies Recording);
    mocks.transcribeMutateAsync.mockReturnValueOnce(transcribeA.promise);

    const { result, rerender } = renderHook((props: VoiceInput) => useVoice(props), {
      initialProps: makeInput({ sessionId: "ses_a" }),
    });

    await act(async () => {
      result.current.toggleDictation();
      await Promise.resolve();
    });
    await act(async () => {
      recA.resolve(new Blob(["wav-a"]));
      await Promise.resolve();
    });
    expect(result.current.dictation).toBe("busy");

    // Switch to Session B and start a new recording before Session A's transcription finishes.
    rerender(makeInput({ sessionId: "ses_b", insertText: insertB }));
    await act(async () => {
      result.current.toggleDictation();
      await Promise.resolve();
    });
    expect(result.current.dictation).toBe("rec");

    // Now Session A's transcription resolves: Session B must remain recording and untouched.
    await act(async () => {
      transcribeA.resolve({ text: "Stale A" });
      await Promise.resolve();
    });
    expect(insertB).not.toHaveBeenCalled();
    expect(result.current.dictation).toBe("rec");
  });
});
