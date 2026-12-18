// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiProvider } from "../../../shared/api/context";
import type { Transport } from "../../../shared/api/transport";
import type { EvalReport, Session } from "../../../shared/api/types";
import { t } from "../../../shared/i18n";
import { ReportDetail } from "../../evals/components/ReportDetail";
import { RecentSessions } from "../../home/components/RecentSessions";
import { RUN_STATUS_LABEL } from "../model/labels";
import { SessionItem } from "./SessionItem";
import { SubagentCard } from "./SubagentCard";

afterEach(cleanup);

const baseSession = (overrides: Partial<Session> = {}): Session => ({
  id: "s-1",
  title: "Test session",
  agent_id: "operator",
  created_at: "2026-01-01T10:00:00Z",
  updated_at: "2026-01-01T10:05:00Z",
  last_status: "succeeded",
  ...overrides,
});

describe("SessionItem Led accessibility", () => {
  it.each([
    ["succeeded", "ok", () => RUN_STATUS_LABEL.succeeded],
    ["failed", "crit", () => RUN_STATUS_LABEL.failed],
    ["running", "run", () => RUN_STATUS_LABEL.running],
    ["cancelled", "warn", () => RUN_STATUS_LABEL.cancelled],
    [undefined, "off", () => t("chat.nessun_run")],
  ] as const)(
    "renders tone %s with a single localized sr-only label for status %s",
    (lastStatus, expectedTone, expectedLabel) => {
      const { container } = render(
        <ul>
          <SessionItem
            session={baseSession({ last_status: lastStatus })}
            agentName="Operatore"
            active={false}
            renaming={false}
            reflecting={false}
            onSelect={vi.fn()}
            onRename={vi.fn()}
            onRenamed={vi.fn()}
            onReflect={vi.fn()}
            onDelete={vi.fn()}
          />
        </ul>,
      );
      const led = container.querySelector(".ws-session-meta .led");
      expect(led).toHaveAttribute("data-tone", expectedTone);
      expect(led).not.toHaveAttribute("aria-hidden");
      expect(led?.querySelector("svg")).toHaveAttribute("aria-hidden", "true");
      const srLabels = container.querySelectorAll(".ws-session-meta .sr-only");
      expect(srLabels).toHaveLength(1);
      expect(srLabels[0]?.textContent).toBe(expectedLabel());
    },
  );
});

describe("SubagentCard Led accessibility", () => {
  it("renders a running Led with localized sr-only label while active", () => {
    const qc = new QueryClient();
    const { container } = render(
      <ApiProvider api={{} as Transport}>
        <QueryClientProvider client={qc}>
          <SubagentCard it={{ kind: "subagent", id: "sub-1", name: "Ricercatore" }} renderItem={() => null} />
        </QueryClientProvider>
      </ApiProvider>,
    );
    const led = container.querySelector(".ws-subagent .led");
    expect(led).toHaveAttribute("data-tone", "run");
    expect(led).not.toHaveAttribute("aria-hidden");
    expect(led?.querySelector(".sr-only")?.textContent).toBe(t("chat.in_esecuzione"));
  });
});

describe("RecentSessions Led accessibility", () => {
  it("renders per-tone glyphs and localized sr-only status labels", async () => {
    const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const transport = {
      sessions: async () => [
        baseSession({ id: "s-ok", title: "Done chat", last_status: "succeeded", updated_at: "2026-01-01T10:05:00Z" }),
        baseSession({ id: "s-fail", title: "Failed chat", last_status: "failed", updated_at: "2026-01-01T10:04:00Z" }),
        baseSession({
          id: "s-warn",
          title: "Cancelled chat",
          last_status: "cancelled",
          updated_at: "2026-01-01T10:03:00Z",
        }),
        baseSession({ id: "s-off", title: "Fresh chat", last_status: undefined, updated_at: "2026-01-01T10:02:00Z" }),
      ],
      agents: async () => [],
      config: async () => ({ effective: {}, layers: [] }),
    } as unknown as Transport;
    const { container } = render(
      <ApiProvider api={transport}>
        <QueryClientProvider client={qc}>
          <RecentSessions />
        </QueryClientProvider>
      </ApiProvider>,
    );
    await waitFor(() => expect(container.querySelectorAll(".list-item .led")).toHaveLength(4));
    const leds = [...container.querySelectorAll(".list-item .led")];
    expect(leds.map((el) => el.getAttribute("data-tone"))).toEqual(["ok", "crit", "warn", "off"]);
    expect(leds.map((el) => el.querySelector(".sr-only")?.textContent)).toEqual([
      RUN_STATUS_LABEL.succeeded,
      RUN_STATUS_LABEL.failed,
      RUN_STATUS_LABEL.cancelled,
      t("chat.nessun_run"),
    ]);
  });
});

describe("ReportDetail grader Led accessibility", () => {
  it("renders pass/fail glyphs and localized sr-only labels on grader rows", async () => {
    const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const report: EvalReport = {
      id: "rep-1",
      suite_id: "suite-1",
      suite_name: "Smoke suite",
      status: "completed",
      started_at: "2026-01-01T10:00:00Z",
      finished_at: "2026-01-01T10:01:00Z",
      repeat: 1,
      summary: { total: 1, passed: 0, pass_rate: 0, score: 0.5 },
      tasks: [
        {
          task_id: "task-1",
          attempt: 1,
          passed: false,
          score: 0.5,
          turns: 2,
          tokens: 100,
          duration_ms: 1200,
          graders: [
            { kind: "contains", passed: true, score: 1, detail: "matched output" },
            { kind: "regex", passed: false, score: 0, detail: "missing pattern" },
          ],
        },
      ],
    };
    const transport = {
      evalReport: async () => report,
    } as unknown as Transport;
    const { container } = render(
      <ApiProvider api={transport}>
        <QueryClientProvider client={qc}>
          <ReportDetail reportId="rep-1" reports={[report]} suites={[]} />
        </QueryClientProvider>
      </ApiProvider>,
    );
    await waitFor(() => expect(container.querySelectorAll(".ev-graders .led")).toHaveLength(2));
    const leds = [...container.querySelectorAll(".ev-graders .led")];
    expect(leds.map((el) => el.getAttribute("data-tone"))).toEqual(["ok", "crit"]);
    expect(leds.map((el) => el.querySelector(".sr-only")?.textContent)).toEqual([
      t("evals.riuscito"),
      t("evals.non_riuscito"),
    ]);
  });
});
