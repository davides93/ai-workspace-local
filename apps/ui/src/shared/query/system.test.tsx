import { QueryClient, QueryClientProvider, useQuery } from "@tanstack/react-query";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiProvider } from "../api/context";
import { ApiError } from "../api/http";
import { MockTransport } from "../api/mock";
import { SYSTEM_POLL_MS, useConnection } from "./system";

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

    const systemSpy = vi.spyOn(api, "system").mockImplementation(() => (
      offline ? Promise.reject(new ApiError(503, "workspace offline")) : origSystem()
    ));
    const sessionsSpy = vi.spyOn(api, "sessions").mockImplementation(() => (
      offline ? Promise.reject(new ApiError(503, "workspace offline")) : origSessions()
    ));

    function Harness() {
      const conn = useConnection();
      const sessions = useQuery({ queryKey: ["test", "sessions"], queryFn: () => api.sessions() });
      return (
        <div>
          <span data-testid="lost">{String(conn.lost)}</span>
          <span data-testid="sessions">{sessions.isError ? "error" : sessions.data ? `ok:${sessions.data.length}` : "pending"}</span>
          <button type="button" onClick={conn.retry}>Retry</button>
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

    vi.spyOn(api, "system").mockImplementation(() => (
      offline ? Promise.reject(new ApiError(503, "workspace offline")) : origSystem()
    ));
    const runtimesSpy = vi.spyOn(api, "runtimes").mockImplementation(() => (
      offline ? Promise.reject(new ApiError(503, "workspace offline")) : origRuntimes()
    ));

    // Mount two consumers of useConnection to verify recovery is deduplicated per QueryClient.
    function SecondaryConsumer() {
      const { lost } = useConnection();
      return <span data-testid="secondary-lost">{String(lost)}</span>;
    }

    function Harness() {
      const { lost } = useConnection();
      const runtimes = useQuery({ queryKey: ["test", "runtimes"], queryFn: () => api.runtimes() });
      return (
        <div>
          <span data-testid="lost">{String(lost)}</span>
          <span data-testid="runtimes">{runtimes.isError ? "error" : runtimes.data ? `ok:${runtimes.data.length}` : "pending"}</span>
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
