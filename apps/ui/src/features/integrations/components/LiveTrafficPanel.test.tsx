import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { ApiProvider } from "../../../shared/api/context";
import { MockTransport } from "../../../shared/api/mock";
import type { GatewayLogEntry } from "../../../shared/api/types";
import { t } from "../../../shared/i18n";
import { LiveTrafficPanel } from "./LiveTrafficPanel";

const toast = vi.hoisted(() => vi.fn());
vi.mock("../../../shared/lib/toast", () => ({ toast }));

function renderPanel(mock: MockTransport) {
  render(
    <ApiProvider api={mock}>
      <LiveTrafficPanel />
    </ApiProvider>,
  );
}

/** What the server sends for a request without headers, model or tokens: those fields are left out. */
function entry(id: string, over: Partial<GatewayLogEntry> = {}): GatewayLogEntry {
  return {
    id,
    timestamp: "2026-04-20T14:30:00.000Z",
    protocol: "openai",
    method: "GET",
    path: `/v1/${id}`,
    status: 200,
    latency_ms: 2,
    stream: false,
    ...over,
  };
}

const paths = () => [...document.querySelectorAll(".live-path")].map((el) => el.textContent);

describe("LiveTrafficPanel", () => {
  beforeEach(() => toast.mockClear());

  it("loads snapshot entries, streams new ones, filters, expands inspector, and clears", async () => {
    const mock = new MockTransport();
    render(
      <ApiProvider api={mock}>
        <LiveTrafficPanel />
      </ApiProvider>,
    );

    // Initial demo entries load
    expect(await screen.findByText("/v1/chat/completions")).toBeInTheDocument();
    expect(screen.getByText("/v1/messages")).toBeInTheDocument();
    expect(screen.getByText(t("integrations.live_streaming"))).toBeInTheDocument();

    // Stream a new live entry
    act(() => {
      mock.emitGatewayLog({
        id: "gw_live_99",
        timestamp: "2026-04-20T14:25:00.000Z",
        protocol: "anthropic",
        method: "POST",
        path: "/v1/messages/count_tokens",
        status: 200,
        requested_model: "claude-sonnet-4",
        resolved_model: "mlx:qwen3-8b",
        latency_ms: 19,
        ttft_ms: null,
        prompt_tokens: 128,
        completion_tokens: 0,
        tokens_per_sec: null,
        stream: false,
        error: null,
        headers: { "anthropic-version": "2023-06-01" },
        request_body: '{"model":"claude-sonnet-4"}',
        response_body: '{"input_tokens":128}',
        truncated: false,
      });
    });

    expect(await screen.findByText("/v1/messages/count_tokens")).toBeInTheDocument();

    // Filter by Errors
    fireEvent.click(screen.getByRole("button", { name: new RegExp(t("integrations.live_filter_errors")) }));
    expect(screen.getByText("/v1/messages")).toBeInTheDocument();
    expect(screen.queryByText("/v1/chat/completions")).not.toBeInTheDocument();

    // Expand the 401 row to inspect sanitized headers, error banner, and timing breakdown
    fireEvent.click(screen.getByText("/v1/messages"));
    expect(screen.getByText(t("integrations.live_sanitized_headers"))).toBeInTheDocument();
    expect(screen.getByText(t("integrations.live_timing_breakdown"))).toBeInTheDocument();
    expect(screen.getByText("Unauthorized: invalid or missing API token")).toBeInTheDocument();

    // Toggle payload capture on
    const captureToggle = screen.getByRole("switch", { name: t("integrations.live_capture_payloads") });
    expect(captureToggle).toHaveAttribute("aria-checked", "false");
    fireEvent.click(captureToggle);
    await waitFor(() => expect(captureToggle).toHaveAttribute("aria-checked", "true"));

    // Pause prevents newly emitted entries from appending
    fireEvent.click(screen.getByRole("button", { name: new RegExp(`^${t("integrations.live_filter_all")}`) }));
    fireEvent.click(screen.getByRole("button", { name: t("integrations.live_pause") }));
    expect(screen.getByText(t("integrations.live_paused"))).toBeInTheDocument();
    act(() => {
      mock.emitGatewayLog({
        id: "gw_paused_1",
        timestamp: "2026-04-20T14:26:00.000Z",
        protocol: "openai",
        method: "GET",
        path: "/v1/paused-should-not-appear",
        status: 200,
        latency_ms: 2,
        stream: false,
        headers: {},
      });
    });
    expect(screen.queryByText("/v1/paused-should-not-appear")).not.toBeInTheDocument();

    // Clear removes all entries
    fireEvent.click(screen.getByRole("button", { name: t("integrations.live_clear") }));
    expect(await screen.findByText(t("integrations.live_empty_title"))).toBeInTheDocument();
  });

  it("shows owner-only message when backend returns 403 for device scope", async () => {
    const mock = new MockTransport();
    mock.secretScope = "device";
    render(
      <ApiProvider api={mock}>
        <LiveTrafficPanel />
      </ApiProvider>,
    );

    expect(await screen.findByText(t("integrations.live_owner_only"))).toBeInTheDocument();
  });

  it("keeps the newest request on top, whether it comes from the snapshot or live", async () => {
    const mock = new MockTransport();
    await mock.clearGatewayLogs();
    mock.emitGatewayLog(entry("first"));
    mock.emitGatewayLog(entry("second"));
    renderPanel(mock);
    // It arrives before the snapshot does, which has it too.
    act(() => mock.emitGatewayLog(entry("third")));
    await waitFor(() => expect(paths()).toEqual(["/v1/third", "/v1/second", "/v1/first"]));
    act(() => mock.emitGatewayLog(entry("fourth")));
    expect(paths()).toEqual(["/v1/fourth", "/v1/third", "/v1/second", "/v1/first"]);
  });

  it("keeps a live request that the snapshot was too early to have", async () => {
    const mock = new MockTransport();
    let answer = (_: GatewayLogEntry[]) => {};
    vi.spyOn(mock, "gatewayLogs").mockReturnValue(
      new Promise((resolve) => {
        answer = (entries) => resolve({ entries, capture_payloads: false, capacity: 500 });
      }),
    );
    renderPanel(mock);
    act(() => mock.emitGatewayLog(entry("live")));
    await act(async () => answer([entry("old"), entry("recent")]));
    expect(paths()).toEqual(["/v1/live", "/v1/recent", "/v1/old"]);
  });

  it("takes the snapshot again when the server says entries were skipped", async () => {
    const mock = new MockTransport();
    await mock.clearGatewayLogs();
    mock.emitGatewayLog(entry("seen"));
    const subscribe = vi.spyOn(mock, "subscribeGatewayLogs");
    renderPanel(mock);
    await waitFor(() => expect(paths()).toEqual(["/v1/seen"]));
    vi.spyOn(mock, "gatewayLogs").mockResolvedValue({
      entries: [entry("seen"), entry("skipped")],
      capture_payloads: false,
      capacity: 500,
    });
    await act(async () => subscribe.mock.calls[0][2]?.());
    expect(paths()).toEqual(["/v1/skipped", "/v1/seen"]);
  });

  it("opens an entry without headers and shows its tokens", async () => {
    const mock = new MockTransport();
    await mock.clearGatewayLogs();
    mock.emitGatewayLog(entry("bare", { prompt_tokens: 12, completion_tokens: 34 }));
    renderPanel(mock);
    fireEvent.click(await screen.findByText("/v1/bare"));
    expect(screen.getByText(t("integrations.live_no_headers"))).toBeInTheDocument();
    const details = document.querySelector<HTMLElement>(".live-inspector")!;
    expect(within(details).getByText(t("integrations.live_col_tokens")).nextSibling).toHaveTextContent("12 / 34");
  });

  it("removes the captured bodies from the page when capture is turned off, also while paused", async () => {
    const mock = new MockTransport();
    await mock.clearGatewayLogs();
    await mock.setGatewayLogCapture(true);
    mock.emitGatewayLog(entry("captured", { request_body: '"my prompt"' }));
    renderPanel(mock);
    fireEvent.click(await screen.findByText("/v1/captured"));
    expect(document.body).toHaveTextContent("my prompt");
    fireEvent.click(screen.getByRole("button", { name: t("integrations.live_pause") }));
    act(() => mock.emitGatewayLog(entry("while-paused")));
    fireEvent.click(screen.getByRole("switch", { name: t("integrations.live_capture_payloads") }));
    await waitFor(() => expect(document.body).not.toHaveTextContent("my prompt"));
    expect(paths()).toEqual(["/v1/captured"]);
  });

  it("removes what was captured at once when capture is turned off, even if the reload then fails", async () => {
    const mock = new MockTransport();
    await mock.clearGatewayLogs();
    await mock.setGatewayLogCapture(true);
    mock.emitGatewayLog(
      entry("failed", { status: 502, request_body: '"my prompt"', response_body: '"my answer"', error: "my detail" }),
    );
    renderPanel(mock);
    fireEvent.click(await screen.findByText("/v1/failed"));
    for (const text of ["my prompt", "my answer", "my detail"]) expect(document.body).toHaveTextContent(text);
    vi.spyOn(mock, "gatewayLogs").mockRejectedValue(new Error("offline"));
    const toggle = screen.getByRole("switch", { name: t("integrations.live_capture_payloads") });
    fireEvent.click(toggle);
    await waitFor(() => expect(toggle).toHaveAttribute("aria-checked", "false"));
    for (const text of ["my prompt", "my answer", "my detail"]) expect(document.body).not.toHaveTextContent(text);
    expect(paths()).toEqual(["/v1/failed"]);
  });

  it("ignores what the old stream still delivers after capture is turned off, also once it is on again", async () => {
    const mock = new MockTransport();
    await mock.clearGatewayLogs();
    await mock.setGatewayLogCapture(true);
    const subscribe = vi.spyOn(mock, "subscribeGatewayLogs");
    renderPanel(mock);
    const toggle = screen.getByRole("switch", { name: t("integrations.live_capture_payloads") });
    await waitFor(() => expect(toggle).toHaveAttribute("aria-checked", "true"));
    vi.spyOn(mock, "gatewayLogs").mockRejectedValue(new Error("offline"));
    const late = entry("late", {
      status: 502,
      request_body: '"my prompt"',
      response_body: '"my answer"',
      error: "my detail",
    });
    fireEvent.click(toggle);
    await waitFor(() => expect(toggle).toHaveAttribute("aria-checked", "false"));
    act(() => subscribe.mock.calls[0][0](late));
    expect(paths()).toEqual([]);
    fireEvent.click(toggle);
    await waitFor(() => expect(toggle).toHaveAttribute("aria-checked", "true"));
    act(() => subscribe.mock.calls[0][0](late));
    expect(paths()).toEqual([]);
    // The new stream goes on.
    expect(subscribe).toHaveBeenCalledTimes(2);
    act(() => mock.emitGatewayLog(entry("next", { request_body: '"new prompt"' })));
    fireEvent.click(screen.getByText("/v1/next"));
    expect(document.body).toHaveTextContent("new prompt");
  });

  it("drops the texts of a live request when the snapshot says capture is off", async () => {
    const mock = new MockTransport();
    let answer = () => {};
    vi.spyOn(mock, "gatewayLogs").mockReturnValue(
      new Promise((resolve) => {
        answer = () => resolve({ entries: [], capture_payloads: false, capacity: 500 });
      }),
    );
    renderPanel(mock);
    act(() => mock.emitGatewayLog(entry("live", { request_body: '"my prompt"' })));
    await act(async () => answer());
    fireEvent.click(screen.getByText("/v1/live"));
    expect(document.body).not.toHaveTextContent("my prompt");
  });

  it("ignores a snapshot asked for before the switch changed or the log was cleared", async () => {
    const mock = new MockTransport();
    await mock.clearGatewayLogs();
    await mock.setGatewayLogCapture(true);
    mock.emitGatewayLog(entry("kept"));
    const snapshots = vi.spyOn(mock, "gatewayLogs");
    /** The next snapshot has what the server says now and stays on its way until it is delivered. */
    const hold = async () => {
      const snap = await mock.gatewayLogs();
      let deliver = () => {};
      const held = new Promise<typeof snap>((resolve) => {
        deliver = () => resolve(snap);
      });
      snapshots.mockClear();
      snapshots.mockReturnValueOnce(held);
      return () => act(async () => deliver());
    };
    const subscribe = vi.spyOn(mock, "subscribeGatewayLogs");
    const reset = () => act(async () => subscribe.mock.calls.at(-1)?.[2]?.());
    renderPanel(mock);
    const toggle = screen.getByRole("switch", { name: t("integrations.live_capture_payloads") });
    await waitFor(() => expect(toggle).toHaveAttribute("aria-checked", "true"));

    for (const next of ["false", "true"]) {
      const deliver = await hold();
      await reset();
      expect(snapshots).toHaveBeenCalledTimes(1);
      fireEvent.click(toggle);
      await waitFor(() => expect(toggle).toHaveAttribute("aria-checked", next));
      await deliver();
      expect(toggle).toHaveAttribute("aria-checked", next);
    }
    expect(paths()).toEqual(["/v1/kept"]);

    const deliver = await hold();
    await reset();
    fireEvent.click(screen.getByRole("button", { name: t("integrations.live_clear") }));
    await waitFor(() => expect(paths()).toEqual([]));
    await deliver();
    expect(paths()).toEqual([]);
  });

  it("says so when capture or clear fails, and changes nothing", async () => {
    const mock = new MockTransport();
    vi.spyOn(mock, "setGatewayLogCapture").mockRejectedValue(new Error("capture failed"));
    vi.spyOn(mock, "clearGatewayLogs").mockRejectedValue(new Error("clear failed"));
    renderPanel(mock);
    await screen.findByText("/v1/messages");
    const toggle = screen.getByRole("switch", { name: t("integrations.live_capture_payloads") });
    fireEvent.click(toggle);
    await waitFor(() => expect(toast).toHaveBeenCalledWith("capture failed", "crit"));
    expect(toggle).toHaveAttribute("aria-checked", "false");
    fireEvent.click(screen.getByRole("button", { name: t("integrations.live_clear") }));
    await waitFor(() => expect(toast).toHaveBeenCalledWith("clear failed", "crit"));
    expect(paths()).toHaveLength(5);
  });
});
