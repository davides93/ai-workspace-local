import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { ApiProvider } from "../api/context";
import { MockTransport } from "../api/mock";
import type { KillResult } from "../api/types";
import { ToastHost } from "../ui";
import { qk } from "./keys";
import { formatKillSummary, useKill } from "./system";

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
      expect(screen.getByText(/1 run, 2 conferme, 1 canale spento, browser chiuso/)).toBeInTheDocument();
    });

    const invalidatedKeys = invalidateSpy.mock.calls.map((c) => c[0]?.queryKey);
    expect(invalidatedKeys).toContainEqual(qk.channels.all());
    expect(invalidatedKeys).toContainEqual(qk.questions());
    expect(invalidatedKeys).toContainEqual(qk.secretRequests());
    expect(invalidatedKeys).toContainEqual(qk.browser());
    expect(invalidatedKeys).toContainEqual(qk.proactive());
    expect(invalidatedKeys).toContainEqual(qk.sessions.all());
  });
});
