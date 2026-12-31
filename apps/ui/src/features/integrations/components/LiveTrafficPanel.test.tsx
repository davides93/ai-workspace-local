import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { ApiProvider } from "../../../shared/api/context";
import { MockTransport } from "../../../shared/api/mock";
import { t } from "../../../shared/i18n";
import { LiveTrafficPanel } from "./LiveTrafficPanel";

describe("LiveTrafficPanel", () => {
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
});
