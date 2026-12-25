import { act, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { ApiError, HttpTransport } from "../../shared/api/http";
import { MockTransport } from "../../shared/api/mock";
import type { RunSubscriptionCallbacks } from "../../shared/api/transport";
import type { AgEvent } from "../../shared/api/types";
import { renderApp } from "../../test-utils/render";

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

import { TauriTransport } from "../../shared/api/tauri";

const box = () => screen.getByRole("textbox", { name: "Messaggio" });

describe("stream reconnect and active-run recovery", () => {
  it("settles streaming rows, refreshes history, and unlocks Composer when activeRun returns null after disconnect", async () => {
    const api = new MockTransport();
    let capturedCallbacks: RunSubscriptionCallbacks | undefined;
    let capturedOnEvent: ((e: AgEvent) => void) | undefined;
    const unsubSpy = vi.fn();
    let activeRunId: string | null = "run_restart";

    vi.spyOn(api, "activeRun").mockImplementation(async (sid) => (sid === "ses_pdf" ? activeRunId : null));
    const messagesSpy = vi.spyOn(api, "messages");
    vi.spyOn(api, "subscribeRun").mockImplementation((_runId, onEvent, callbacks) => {
      capturedOnEvent = onEvent;
      capturedCallbacks = callbacks;
      callbacks?.onStatus?.("connected");
      onEvent({ type: "RUN_STARTED", threadId: "ses_pdf", runId: "run_restart" });
      onEvent({ type: "TEXT_MESSAGE_START", messageId: "m_partial", role: "assistant" });
      onEvent({ type: "TEXT_MESSAGE_CONTENT", messageId: "m_partial", delta: "Risposta parziale prima del riavvio" });
      return unsubSpy;
    });

    await renderApp({ api, route: "/chat/ses_pdf", mode: "simple" });
    expect(await screen.findByText("Risposta parziale prima del riavvio")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Ferma" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Invia" })).toBeNull();

    // Simulate server restart: activeRun is now null and the SSE stream disconnects.
    const callsBefore = messagesSpy.mock.calls.length;
    activeRunId = null;
    expect(capturedOnEvent).toBeDefined();
    act(() => {
      capturedCallbacks?.onStatus?.("disconnected", { attempt: 3, maxAttempts: 5 });
    });

    await waitFor(() => expect(screen.queryByRole("button", { name: "Ferma" })).toBeNull());
    expect(screen.getByRole("button", { name: "Invia" })).toBeInTheDocument();
    expect(unsubSpy).toHaveBeenCalled();
    await waitFor(() => expect(messagesSpy.mock.calls.length).toBeGreaterThan(callsBefore));
  });

  it("keeps runId and shows the reconnecting banner during a brief blip while activeRun still reports the same run", async () => {
    const api = new MockTransport();
    let capturedCallbacks: RunSubscriptionCallbacks | undefined;

    vi.spyOn(api, "activeRun").mockImplementation(async (sid) => (sid === "ses_pdf" ? "run_live" : null));
    vi.spyOn(api, "subscribeRun").mockImplementation((_runId, onEvent, callbacks) => {
      capturedCallbacks = callbacks;
      callbacks?.onStatus?.("connected");
      onEvent({ type: "RUN_STARTED", threadId: "ses_pdf", runId: "run_live" });
      return () => {};
    });

    await renderApp({ api, route: "/chat/ses_pdf", mode: "simple" });
    await screen.findByRole("button", { name: "Ferma" });

    act(() => {
      capturedCallbacks?.onStatus?.("reconnecting", { attempt: 1, maxAttempts: 5 });
    });
    const banner = await screen.findByText("Connessione interrotta. Riconnessione in corso…", {
      selector: ".ws-stream-bar-text",
    });
    expect(banner).toBeInTheDocument();
    expect(
      screen
        .getAllByRole("status")
        .some((el) => el.textContent?.includes("Connessione interrotta. Riconnessione in corso…")),
    ).toBe(true);
    expect(screen.getByRole("button", { name: "Riprova" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Ricarica conversazione" })).toBeInTheDocument();
    // Run stays active while activeRun still reports the same live run ID.
    expect(screen.getByRole("button", { name: "Ferma" })).toBeInTheDocument();

    // Stream recovers: banner disappears.
    act(() => {
      capturedCallbacks?.onStatus?.("connected");
    });
    await waitFor(() =>
      expect(
        screen.queryByText("Connessione interrotta. Riconnessione in corso…", { selector: ".ws-stream-bar-text" }),
      ).toBeNull(),
    );
  });

  it("reconciles on HTTP 404 from cancelRun, clears runId, and unlocks ChatView", async () => {
    const api = new MockTransport();
    let activeRunId: string | null = "run_dead";

    vi.spyOn(api, "activeRun").mockImplementation(async (sid) => (sid === "ses_pdf" ? activeRunId : null));
    vi.spyOn(api, "subscribeRun").mockImplementation((_runId, onEvent, callbacks) => {
      callbacks?.onStatus?.("connected");
      onEvent({ type: "RUN_STARTED", threadId: "ses_pdf", runId: "run_dead" });
      onEvent({ type: "TEXT_MESSAGE_START", messageId: "m_dead", role: "assistant" });
      onEvent({ type: "TEXT_MESSAGE_CONTENT", messageId: "m_dead", delta: "In corso…" });
      return () => {};
    });
    vi.spyOn(api, "cancelRun").mockImplementation(async () => {
      activeRunId = null;
      throw new ApiError(404, "Run not found");
    });

    const { user } = await renderApp({ api, route: "/chat/ses_pdf", mode: "simple" });
    const stopBtn = await screen.findByRole("button", { name: "Ferma" });
    await user.click(stopBtn);

    await waitFor(() => expect(screen.queryByRole("button", { name: "Ferma" })).toBeNull());
    expect(screen.getByRole("button", { name: "Invia" })).toBeInTheDocument();
    await user.type(box(), "Nuovo messaggio");
    expect(screen.getByRole("button", { name: "Invia" })).toBeEnabled();
  });

  it("shows disconnected banner when backend is unreachable and unlocks TeachChat on 404 cancel", async () => {
    const api = new MockTransport();
    let capturedCallbacks: RunSubscriptionCallbacks | undefined;
    let activeMode: "active" | "unreachable" | "gone" = "active";

    vi.spyOn(api, "activeRun").mockImplementation(async () => {
      if (activeMode === "unreachable") throw new TypeError("Failed to fetch");
      if (activeMode === "gone") return null;
      return "run_teach";
    });
    vi.spyOn(api, "subscribeRun").mockImplementation((_runId, onEvent, callbacks) => {
      capturedCallbacks = callbacks;
      callbacks?.onStatus?.("connected");
      onEvent({ type: "RUN_STARTED", threadId: "teach", runId: "run_teach" });
      return () => {};
    });
    vi.spyOn(api, "cancelRun").mockImplementation(async () => {
      activeMode = "gone";
      throw new ApiError(404, "Run not found");
    });

    const { user } = await renderApp({ api, route: "/teach", mode: "developer" });
    const stopBtn = await screen.findByRole("button", { name: "Ferma" });

    // Backend becomes unreachable and retries exhaust: disconnected banner with Retry and Reload appears.
    activeMode = "unreachable";
    act(() => {
      capturedCallbacks?.onStatus?.("disconnected", { attempt: 5, maxAttempts: 5 });
    });
    const bannerText = await screen.findByText("Connessione persa. Impossibile ricevere aggiornamenti.", {
      selector: ".ws-stream-bar-text",
    });
    const banner = bannerText.closest(".ws-stream-bar") as HTMLElement;
    expect(banner).not.toBeNull();
    expect(banner).not.toHaveAttribute("role");
    expect(within(banner).getByRole("button", { name: "Riprova" })).toBeInTheDocument();
    expect(within(banner).getByRole("button", { name: "Ricarica conversazione" })).toBeInTheDocument();
    const alert = screen
      .getAllByRole("alert")
      .find((el) => el.textContent?.includes("Connessione persa. Impossibile ricevere aggiornamenti."));
    expect(alert).toBeDefined();
    expect(within(alert!).queryByRole("button")).toBeNull();

    // Clicking Stop when cancelRun returns 404 reconciles and unlocks TeachChat.
    await user.click(stopBtn);
    await waitFor(() => expect(screen.queryByRole("button", { name: "Ferma" })).toBeNull());
    expect(screen.getByRole("button", { name: "Invia" })).toBeInTheDocument();
  });

  it("attaches to a different active run ID when reconciliation discovers one", async () => {
    const api = new MockTransport();
    let capturedCallbacks: RunSubscriptionCallbacks | undefined;
    let activeRunId: string | null = "run_old";
    const subscribedIds: string[] = [];

    vi.spyOn(api, "activeRun").mockImplementation(async (sid) => (sid === "ses_pdf" ? activeRunId : null));
    vi.spyOn(api, "subscribeRun").mockImplementation((runId, onEvent, callbacks) => {
      subscribedIds.push(runId);
      if (runId === "run_old") capturedCallbacks = callbacks;
      callbacks?.onStatus?.("connected");
      onEvent({ type: "RUN_STARTED", threadId: "ses_pdf", runId });
      return () => {};
    });

    await renderApp({ api, route: "/chat/ses_pdf", mode: "simple" });
    await screen.findByRole("button", { name: "Ferma" });

    activeRunId = "run_new";
    act(() => {
      capturedCallbacks?.onStatus?.("disconnected", { attempt: 3, maxAttempts: 5 });
    });

    await waitFor(() => expect(subscribedIds).toEqual(["run_old", "run_new"]));
    expect(screen.getByRole("button", { name: "Ferma" })).toBeInTheDocument();
  });

  it("triggers reconciliation on transport error callbacks (e.g. Tauri replay failure)", async () => {
    const api = new MockTransport();
    let capturedCallbacks: RunSubscriptionCallbacks | undefined;
    let activeRunId: string | null = "run_tauri";

    vi.spyOn(api, "activeRun").mockImplementation(async (sid) => (sid === "ses_pdf" ? activeRunId : null));
    vi.spyOn(api, "subscribeRun").mockImplementation((_runId, _onEvent, callbacks) => {
      capturedCallbacks = callbacks;
      return () => {};
    });

    await renderApp({ api, route: "/chat/ses_pdf", mode: "simple" });
    await screen.findByRole("button", { name: "Ferma" });

    activeRunId = null;
    act(() => {
      capturedCallbacks?.onError?.(new Error("aiw_run_events failed"));
      capturedCallbacks?.onStatus?.("error", { error: new Error("aiw_run_events failed") });
    });

    await waitFor(() => expect(screen.queryByRole("button", { name: "Ferma" })).toBeNull());
    expect(screen.getByRole("button", { name: "Invia" })).toBeInTheDocument();
  });

  it("ignores stale reconciliation responses when the user switches sessions", async () => {
    const api = new MockTransport();
    let capturedCallbacks: RunSubscriptionCallbacks | undefined;
    let resolveStale!: (v: string | null) => void;
    let firstCall = true;

    vi.spyOn(api, "activeRun").mockImplementation((sid) => {
      if (sid === "ses_pdf") {
        if (firstCall) {
          firstCall = false;
          return Promise.resolve("run_a");
        }
        return new Promise<string | null>((res) => {
          resolveStale = res;
        });
      }
      return Promise.resolve("run_b");
    });
    vi.spyOn(api, "subscribeRun").mockImplementation((runId, onEvent, callbacks) => {
      if (runId === "run_a") capturedCallbacks = callbacks;
      callbacks?.onStatus?.("connected");
      onEvent({ type: "RUN_STARTED", threadId: runId === "run_a" ? "ses_pdf" : "other", runId });
      return () => {};
    });

    const { user } = await renderApp({ api, route: "/chat/ses_pdf", mode: "simple" });
    await screen.findByRole("button", { name: "Ferma" });

    // Start reconciliation on ses_pdf (in-flight).
    act(() => {
      capturedCallbacks?.onStatus?.("disconnected", { attempt: 3, maxAttempts: 5 });
    });
    await waitFor(() => expect(resolveStale).toBeDefined());

    // Switch to another session in the sidebar which has its own active run (run_b).
    const sidebar = screen.getByRole("navigation", { name: "Elenco delle sessioni" });
    const otherSessionBtn = Array.from(sidebar.querySelectorAll<HTMLButtonElement>("button.ws-session-main")).find(
      (b) => b.getAttribute("aria-current") !== "page",
    );
    expect(otherSessionBtn).toBeDefined();
    await user.click(otherSessionBtn!);
    await waitFor(() => expect(location.hash).not.toBe("#/chat/ses_pdf"));

    // Resolve stale reconciliation from ses_pdf with null: must NOT clear the active run of the new session.
    await act(async () => {
      resolveStale(null);
      await new Promise((r) => setTimeout(r, 30));
    });
    expect(screen.getByRole("button", { name: "Ferma" })).toBeInTheDocument();
  });

  it("manual retryStream reconnects with ?after=<lastSeq> on HttpTransport and resets the cursor on a new run", async () => {
    class StubEventSource {
      static instances: StubEventSource[] = [];
      onopen: (() => void) | null = null;
      onmessage: ((e: { data: string; lastEventId: string }) => void) | null = null;
      onerror: (() => void) | null = null;
      closed = false;
      constructor(public url: string) {
        StubEventSource.instances.push(this);
      }
      emit(seq: number, ev: AgEvent) {
        this.onmessage?.({ data: JSON.stringify(ev), lastEventId: String(seq) });
      }
      close() {
        this.closed = true;
      }
    }

    vi.stubGlobal("EventSource", StubEventSource);
    try {
      const api = new MockTransport();
      const http = new HttpTransport("", null);
      let activeRunId: string | null = "run_retry_http";

      vi.spyOn(api, "activeRun").mockImplementation(async (sid) => (sid === "ses_pdf" ? activeRunId : null));
      vi.spyOn(api, "subscribeRun").mockImplementation((runId, onEvent, callbacks) =>
        http.subscribeRun(runId, onEvent, callbacks),
      );

      const { user } = await renderApp({ api, route: "/chat/ses_pdf", mode: "simple" });
      await waitFor(() => expect(StubEventSource.instances).toHaveLength(1));
      const firstEs = StubEventSource.instances[0];
      expect(firstEs.url).toBe("/api/runs/run_retry_http/events");

      act(() => {
        firstEs.onopen?.();
        firstEs.emit(0, { type: "RUN_STARTED", threadId: "ses_pdf", runId: "run_retry_http" });
        firstEs.emit(1, { type: "TEXT_MESSAGE_START", messageId: "m1", role: "assistant" });
        firstEs.emit(2, { type: "TEXT_MESSAGE_CONTENT", messageId: "m1", delta: "Prima parte " });
      });
      expect(await screen.findByText("Prima parte")).toBeInTheDocument();

      // Drop the stream so the reconnecting banner with the manual Retry ("Riprova") button appears.
      act(() => {
        firstEs.onerror?.();
      });
      const retryBtn = await screen.findByRole("button", { name: "Riprova" });
      await user.click(retryBtn);

      await waitFor(() => expect(StubEventSource.instances.length).toBeGreaterThanOrEqual(2));
      const retryEs = StubEventSource.instances[StubEventSource.instances.length - 1];
      expect(retryEs.url).toBe("/api/runs/run_retry_http/events?after=2");

      // Deliver remaining events including RUN_FINISHED.
      act(() => {
        retryEs.onopen?.();
        retryEs.emit(3, { type: "TEXT_MESSAGE_CONTENT", messageId: "m1", delta: "seconda parte" });
        retryEs.emit(4, { type: "RUN_FINISHED", threadId: "ses_pdf", runId: "run_retry_http" });
      });
      expect(await screen.findByText("Prima parte seconda parte")).toBeInTheDocument();
      await waitFor(() => expect(screen.queryByRole("button", { name: "Ferma" })).toBeNull());

      // Starting a new run must reset the cursor and omit ?after=.
      activeRunId = "run_next_http";
      vi.spyOn(api, "startRun").mockResolvedValue({ run_id: "run_next_http" });
      await user.type(box(), "Nuovo turno");
      await user.click(screen.getByRole("button", { name: "Invia" }));

      await waitFor(() =>
        expect(StubEventSource.instances.some((es) => es.url === "/api/runs/run_next_http/events")).toBe(true),
      );
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("manual retryStream invokes aiw_run_events with { runId, after: lastSeq } on TauriTransport", async () => {
    invokeMock.mockReset();
    listenMock.mockReset();
    listenMock.mockResolvedValue(vi.fn());

    const api = new MockTransport();
    const tauri = new TauriTransport();
    let capturedCallbacks: RunSubscriptionCallbacks | undefined;

    invokeMock
      .mockResolvedValueOnce([
        { seq: 0, event: { type: "RUN_STARTED", threadId: "ses_pdf", runId: "run_retry_tauri" } },
        { seq: 1, event: { type: "TEXT_MESSAGE_START", messageId: "mt", role: "assistant" } },
        { seq: 2, event: { type: "TEXT_MESSAGE_CONTENT", messageId: "mt", delta: "Tauri parte 1" } },
      ])
      .mockResolvedValueOnce([
        { seq: 3, event: { type: "TEXT_MESSAGE_CONTENT", messageId: "mt", delta: " + parte 2" } },
        { seq: 4, event: { type: "RUN_FINISHED", threadId: "ses_pdf", runId: "run_retry_tauri" } },
      ]);

    vi.spyOn(api, "activeRun").mockImplementation(async (sid) => (sid === "ses_pdf" ? "run_retry_tauri" : null));
    vi.spyOn(api, "subscribeRun").mockImplementation((runId, onEvent, callbacks) => {
      capturedCallbacks = callbacks;
      return tauri.subscribeRun(runId, onEvent, callbacks);
    });

    const { user } = await renderApp({ api, route: "/chat/ses_pdf", mode: "simple" });
    expect(await screen.findByText("Tauri parte 1")).toBeInTheDocument();
    expect(invokeMock).toHaveBeenNthCalledWith(1, "aiw_run_events", { runId: "run_retry_tauri" });

    // Simulate a transport disconnect and click manual Retry ("Riprova").
    act(() => {
      capturedCallbacks?.onStatus?.("disconnected", { attempt: 1, maxAttempts: 1 });
    });
    const retryBtn = await screen.findByRole("button", { name: "Riprova" });
    await user.click(retryBtn);

    await waitFor(() =>
      expect(invokeMock).toHaveBeenNthCalledWith(2, "aiw_run_events", { runId: "run_retry_tauri", after: 2 }),
    );
    expect(await screen.findByText("Tauri parte 1 + parte 2")).toBeInTheDocument();
  });
});
