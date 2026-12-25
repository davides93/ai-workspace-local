import { QueryClient, QueryClientProvider, useQuery } from "@tanstack/react-query";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiProvider } from "../api/context";
import { ApiError } from "../api/http";
import { MockTransport } from "../api/mock";
import type { KillResult } from "../api/types";
import { ToastHost } from "../ui";
import { qk } from "./keys";
import {
  formatKillSummary,
  SYSTEM_POLL_MS,
  TELEMETRY_POLL_MS,
  useConnection,
  useKill,
  useSystemTelemetry,
} from "./system";
import { useWorkspaceEvents } from "./workspaceEvents";

function makeClient() {
  return new QueryClient({
    defaultOptions: {
      queries: { retry: false, staleTime: 0 },
    },
  });
}

describe("useConnection", () => {
  afterEach(() => {
    vi.useRealTimers();
  });

  it("refetches qk.system() and all active errored queries when retry succeeds, and skips them while still offline", async () => {
    const qc = makeClient();
    const api = new MockTransport();
    const origSystem = api.system.bind(api);
    const origSessions = api.sessions.bind(api);
    let offline = true;

    const systemSpy = vi
      .spyOn(api, "system")
      .mockImplementation(() => (offline ? Promise.reject(new ApiError(503, "workspace offline")) : origSystem()));
    const sessionsSpy = vi
      .spyOn(api, "sessions")
      .mockImplementation(() => (offline ? Promise.reject(new ApiError(503, "workspace offline")) : origSessions()));

    // biome-ignore lint/correctness/noComponentHookFactories: test-local component declared inside the test body
    function Harness() {
      const conn = useConnection();
      const sessions = useQuery({ queryKey: ["test", "sessions"], queryFn: () => api.sessions() });
      return (
        <div>
          <span data-testid="lost">{String(conn.lost)}</span>
          <span data-testid="sessions">
            {sessions.isError ? "error" : sessions.data ? `ok:${sessions.data.length}` : "pending"}
          </span>
          <button type="button" onClick={conn.retry}>
            Retry
          </button>
        </div>
      );
    }

    render(
      <QueryClientProvider client={qc}>
        <ApiProvider api={api}>
          <Harness />
        </ApiProvider>
      </QueryClientProvider>,
    );

    await waitFor(() => expect(screen.getByTestId("lost").textContent).toBe("true"));
    await waitFor(() => expect(screen.getByTestId("sessions").textContent).toBe("error"));
    expect(systemSpy).toHaveBeenCalledTimes(1);
    expect(sessionsSpy).toHaveBeenCalledTimes(1);

    // Retry while still offline: refetches system only, does not refetch errored panel queries.
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    await waitFor(() => expect(systemSpy).toHaveBeenCalledTimes(2));
    expect(sessionsSpy).toHaveBeenCalledTimes(1);

    // Backend returns: clicking Retry refetches system and recovers all active errored queries.
    offline = false;
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    await waitFor(() => expect(screen.getByTestId("lost").textContent).toBe("false"));
    await waitFor(() => expect(screen.getByTestId("sessions").textContent).toMatch(/^ok:/));
    expect(systemSpy).toHaveBeenCalledTimes(3);
    expect(sessionsSpy).toHaveBeenCalledTimes(2);
  });

  it("automatically refetches active errored queries once when background polling recovers from lost state", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const qc = makeClient();
    const api = new MockTransport();
    const origSystem = api.system.bind(api);
    const origRuntimes = api.runtimes.bind(api);
    let offline = true;

    vi.spyOn(api, "system").mockImplementation(() =>
      offline ? Promise.reject(new ApiError(503, "workspace offline")) : origSystem(),
    );
    const runtimesSpy = vi
      .spyOn(api, "runtimes")
      .mockImplementation(() => (offline ? Promise.reject(new ApiError(503, "workspace offline")) : origRuntimes()));

    // Mount two consumers of useConnection to verify recovery is deduplicated per QueryClient.
    // biome-ignore lint/correctness/noComponentHookFactories: test-local component declared inside the test body
    function SecondaryConsumer() {
      const { lost } = useConnection();
      return <span data-testid="secondary-lost">{String(lost)}</span>;
    }

    // biome-ignore lint/correctness/noComponentHookFactories: test-local component declared inside the test body
    function Harness() {
      const { lost } = useConnection();
      const runtimes = useQuery({ queryKey: ["test", "runtimes"], queryFn: () => api.runtimes() });
      return (
        <div>
          <span data-testid="lost">{String(lost)}</span>
          <span data-testid="runtimes">
            {runtimes.isError ? "error" : runtimes.data ? `ok:${runtimes.data.length}` : "pending"}
          </span>
          <SecondaryConsumer />
        </div>
      );
    }

    render(
      <QueryClientProvider client={qc}>
        <ApiProvider api={api}>
          <Harness />
        </ApiProvider>
      </QueryClientProvider>,
    );

    await waitFor(() => expect(screen.getByTestId("lost").textContent).toBe("true"));
    await waitFor(() => expect(screen.getByTestId("runtimes").textContent).toBe("error"));
    expect(runtimesSpy).toHaveBeenCalledTimes(1);

    // Backend comes back; advance past SYSTEM_POLL_MS to trigger background poll recovery.
    offline = false;
    await act(async () => {
      await vi.advanceTimersByTimeAsync(SYSTEM_POLL_MS + 100);
    });

    await waitFor(() => expect(screen.getByTestId("lost").textContent).toBe("false"));
    await waitFor(() => expect(screen.getByTestId("runtimes").textContent).toMatch(/^ok:/));
    expect(runtimesSpy).toHaveBeenCalledTimes(2);
  });

  it("keeps 401 unauthorized as needsPairing instead of lost", async () => {
    const qc = makeClient();
    const api = new MockTransport();
    vi.spyOn(api, "system").mockRejectedValue(new ApiError(401, "pairing required"));

    // biome-ignore lint/correctness/noComponentHookFactories: test-local component declared inside the test body
    function Harness() {
      const conn = useConnection();
      return (
        <div>
          <span data-testid="lost">{String(conn.lost)}</span>
          <span data-testid="pairing">{String(conn.needsPairing)}</span>
        </div>
      );
    }

    render(
      <QueryClientProvider client={qc}>
        <ApiProvider api={api}>
          <Harness />
        </ApiProvider>
      </QueryClientProvider>,
    );

    await waitFor(() => expect(screen.getByTestId("pairing").textContent).toBe("true"));
    expect(screen.getByTestId("lost").textContent).toBe("false");
  });
});

function KillTrigger() {
  const kill = useKill();
  return (
    <button type="button" onClick={() => kill.mutate()}>
      Trigger
    </button>
  );
}

describe("formatKillSummary", () => {
  it("lists all non-zero stopped subsystems including channels and browser", () => {
    const result: KillResult = {
      runs: 2,
      workflows: 1,
      approvals: 3,
      questions: 1,
      secret_requests: 2,
      training: 1,
      channels: 2,
      sidecars: 1,
      browser: true,
    };
    const msg = formatKillSummary(result);
    expect(msg).toContain("2 run");
    expect(msg).toContain("1 workflow");
    expect(msg).toContain("3 conferme");
    expect(msg).toContain("1 domanda");
    expect(msg).toContain("2 richieste di segreti");
    expect(msg).toContain("1 addestramento");
    expect(msg).toContain("2 canali spenti");
    expect(msg).toContain("1 runtime gestito");
    expect(msg).toContain("browser chiuso");
    expect(msg).toContain("automazione proattiva fermata");
  });

  it("reports idle summary when all counts are zero", () => {
    const msg = formatKillSummary({
      runs: 0,
      workflows: 0,
      approvals: 0,
      questions: 0,
      secret_requests: 0,
      training: 0,
      channels: 0,
      sidecars: 0,
      browser: false,
    });
    expect(msg).toContain("nessuna attività in corso");
    expect(msg).toContain("automazione proattiva fermata");
  });

  it("falls back to workspace-wide copy when result is undefined", () => {
    expect(formatKillSummary(undefined)).toContain("canali collegati disattivati");
  });
});

describe("useKill", () => {
  it("displays dynamic shutdown counts in toast and invalidates channels, questions, secretRequests, and browser queries", async () => {
    const user = userEvent.setup();
    const api = new MockTransport();
    vi.spyOn(api, "kill").mockResolvedValue({
      runs: 1,
      workflows: 0,
      approvals: 2,
      questions: 0,
      secret_requests: 0,
      training: 0,
      channels: 1,
      sidecars: 0,
      browser: true,
    });
    const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const invalidateSpy = vi.spyOn(qc, "invalidateQueries");

    render(
      <QueryClientProvider client={qc}>
        <ApiProvider api={api}>
          <KillTrigger />
          <ToastHost />
        </ApiProvider>
      </QueryClientProvider>,
    );

    await user.click(screen.getByRole("button", { name: "Trigger" }));

    await waitFor(() => {
      expect(
        screen.getByText(/1 run, 2 conferme, 1 canale spento, browser chiuso/, { selector: ".toast-text" }),
      ).toBeInTheDocument();
    });

    const invalidatedKeys = invalidateSpy.mock.calls.map((c) => c[0]?.queryKey);
    expect(invalidatedKeys).toContainEqual(qk.channels.all());
    expect(invalidatedKeys).toContainEqual(qk.questions());
    expect(invalidatedKeys).toContainEqual(qk.secretRequests());
    expect(invalidatedKeys).toContainEqual(qk.browser());
    expect(invalidatedKeys).toContainEqual(qk.proactive());
    expect(invalidatedKeys).toContainEqual(qk.sessions.all());
    expect(invalidatedKeys).toContainEqual(qk.telemetry());
  });
});

describe("useSystemTelemetry", () => {
  afterEach(() => {
    vi.useRealTimers();
    Object.defineProperty(document, "visibilityState", {
      configurable: true,
      value: "visible",
    });
  });

  it("keeps polling every 3s while SSE is connected and pauses when the tab is hidden or disabled", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const qc = makeClient();
    const api = new MockTransport();
    let sample = 1;
    const telemetrySpy = vi.spyOn(api, "telemetry").mockImplementation(async () => ({
      memory_mb: 65536,
      available_memory_mb: 40000 - sample++ * 1024,
      accelerators: [
        {
          kind: "cuda",
          name: "NVIDIA GeForce RTX 4090",
          memory_mb: 24564,
          memory_used_mb: 10000 + sample * 1000,
          memory_free_mb: 14564 - sample * 1000,
        },
      ],
    }));

    // biome-ignore lint/correctness/noComponentHookFactories: test-local component declared inside the test body
    function Harness({ enabled }: { enabled: boolean }) {
      const sseLive = useWorkspaceEvents(true);
      const q = useSystemTelemetry({ enabled });
      return (
        <div>
          <span data-testid="sse">{String(sseLive)}</span>
          <span data-testid="avail">{q.data?.available_memory_mb ?? "pending"}</span>
        </div>
      );
    }

    const { rerender } = render(
      <QueryClientProvider client={qc}>
        <ApiProvider api={api}>
          <Harness enabled />
        </ApiProvider>
      </QueryClientProvider>,
    );

    await waitFor(() => expect(screen.getByTestId("sse").textContent).toBe("true"));
    await waitFor(() => expect(telemetrySpy).toHaveBeenCalledTimes(1));

    // Even with SSE connected (MockTransport reports connected), telemetry keeps polling every 3s.
    await act(async () => {
      await vi.advanceTimersByTimeAsync(TELEMETRY_POLL_MS + 100);
    });
    await waitFor(() => expect(telemetrySpy).toHaveBeenCalledTimes(2));

    // Hiding the tab pauses polling.
    Object.defineProperty(document, "visibilityState", {
      configurable: true,
      value: "hidden",
    });
    act(() => {
      document.dispatchEvent(new Event("visibilitychange"));
    });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(TELEMETRY_POLL_MS * 2 + 100);
    });
    expect(telemetrySpy).toHaveBeenCalledTimes(2);

    // Becoming visible again resumes polling.
    Object.defineProperty(document, "visibilityState", {
      configurable: true,
      value: "visible",
    });
    act(() => {
      document.dispatchEvent(new Event("visibilitychange"));
    });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(TELEMETRY_POLL_MS + 100);
    });
    await waitFor(() => expect(telemetrySpy.mock.calls.length).toBeGreaterThanOrEqual(3));
    const countBeforeDisable = telemetrySpy.mock.calls.length;

    // Disabling (e.g. when lost === true) stops polling.
    rerender(
      <QueryClientProvider client={qc}>
        <ApiProvider api={api}>
          <Harness enabled={false} />
        </ApiProvider>
      </QueryClientProvider>,
    );
    await act(async () => {
      await vi.advanceTimersByTimeAsync(TELEMETRY_POLL_MS * 2 + 100);
    });
    expect(telemetrySpy).toHaveBeenCalledTimes(countBeforeDisable);
  });
});
