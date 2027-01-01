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

const toggleOff = () => screen.queryByRole("switch", { name: t("integrations.live_capture_payloads"), checked: false });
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
    const toggle = await screen.findByRole("switch", { name: t("integrations.live_capture_payloads") });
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
    const read = vi
      .spyOn(mock, "gatewayLogs")
      .mockReturnValueOnce(
        new Promise((resolve) => {
          answer = () => resolve({ entries: [], capture_payloads: false, capacity: 500 });
        }),
      )
      .mockResolvedValue({ entries: [entry("live")], capture_payloads: false, capacity: 500 });
    renderPanel(mock);
    act(() => mock.emitGatewayLog(entry("live", { request_body: '"my prompt"' })));
    await act(async () => answer());
    // The text says on, the snapshot says off: asked once more, and no text in the meantime.
    expect(read).toHaveBeenCalledTimes(2);
    expect(toggleOff()).toBeInTheDocument();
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
    const toggle = await screen.findByRole("switch", { name: t("integrations.live_capture_payloads") });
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
    const toggle = () => screen.findByRole("switch", { name: t("integrations.live_capture_payloads") });
    fireEvent.click(await toggle());
    await waitFor(() => expect(toast).toHaveBeenCalledWith("capture failed", "crit"));
    expect(await toggle()).toHaveAttribute("aria-checked", "false");
    fireEvent.click(screen.getByRole("button", { name: t("integrations.live_clear") }));
    await waitFor(() => expect(toast).toHaveBeenCalledWith("clear failed", "crit"));
    expect(paths()).toHaveLength(5);
  });

  describe("when the state of the capture is not certain", () => {
    const toggle = () => screen.queryByRole("switch", { name: t("integrations.live_capture_payloads") });
    const unknown = () => screen.queryByText(t("integrations.live_capture_unknown"));
    const late = entry("late", { status: 502, request_body: '"my prompt"', error: "my detail" });

    it("does not show it off when the log cannot be read, and lets one try again", async () => {
      const mock = new MockTransport();
      await mock.setGatewayLogCapture(true);
      const read = vi.spyOn(mock, "gatewayLogs").mockRejectedValue(new Error("offline"));
      await act(async () => renderPanel(mock));
      expect(screen.getByText(t("integrations.live_streaming"))).toBeInTheDocument();
      expect(unknown()).toBeInTheDocument();
      expect(toggle()).toBeNull();
      // Nor does an opened request say that it is off.
      act(() => mock.emitGatewayLog(entry("bare")));
      fireEvent.click(screen.getByText("/v1/bare"));
      expect(screen.queryByText(t("integrations.live_payload_off_hint"))).toBeNull();
      await act(async () => fireEvent.click(screen.getByRole("button", { name: t("ui.riprova") })));
      expect(unknown()).toBeInTheDocument();
      read.mockRestore();
      await act(async () => fireEvent.click(screen.getByRole("button", { name: t("ui.riprova") })));
      expect(toggle()).toHaveAttribute("aria-checked", "true");
      expect(unknown()).toBeNull();
    });

    it.each([true, false])("asks the server again when the answer to a change to %s is lost", async (next) => {
      const mock = new MockTransport();
      await mock.clearGatewayLogs();
      await mock.setGatewayLogCapture(!next);
      const put = mock.setGatewayLogCapture.bind(mock);
      let fail = () => {};
      vi.spyOn(mock, "setGatewayLogCapture").mockImplementation(async (enabled) => {
        await put(enabled);
        await new Promise((_, reject) => {
          fail = () => reject(new Error("answer lost"));
        });
        return { capture_payloads: enabled };
      });
      const subscribe = vi.spyOn(mock, "subscribeGatewayLogs");
      await act(async () => renderPanel(mock));
      await act(async () => fireEvent.click(toggle()!));
      // Until the server says off, it may be on.
      expect(toggle()).toHaveAttribute("aria-checked", "true");
      const read = vi.spyOn(mock, "gatewayLogs").mockRejectedValueOnce(new Error("offline"));
      await act(async () => fail());
      expect(toast).toHaveBeenCalledWith("answer lost", "crit");
      expect(unknown()).toBeInTheDocument();
      expect(read).toHaveBeenCalledTimes(1);
      await act(async () => fireEvent.click(screen.getByRole("button", { name: t("ui.riprova") })));
      expect(toggle()).toHaveAttribute("aria-checked", String(next));
      act(() => subscribe.mock.calls[0][0](late));
      expect(paths()).toEqual([]);
    });

    it("ignores what a snapshot read during a change says about it", async () => {
      const mock = new MockTransport();
      let answer = () => {};
      vi.spyOn(mock, "setGatewayLogCapture").mockReturnValue(
        new Promise((resolve) => {
          answer = () => resolve({ capture_payloads: true });
        }),
      );
      const subscribe = vi.spyOn(mock, "subscribeGatewayLogs");
      await act(async () => renderPanel(mock));
      await act(async () => fireEvent.click(toggle()!));
      await act(async () => subscribe.mock.calls[0][2]?.());
      expect(toggle()).toHaveAttribute("aria-checked", "true");
      vi.spyOn(mock, "gatewayLogs").mockRejectedValue(new Error("offline"));
      await act(async () => answer());
      expect(toggle()).toHaveAttribute("aria-checked", "true");
    });

    it("no longer trusts the switch when the log cannot be read after a gap, also while paused", async () => {
      const mock = new MockTransport();
      const subscribe = vi.spyOn(mock, "subscribeGatewayLogs");
      await act(async () => renderPanel(mock));
      expect(toggle()).toHaveAttribute("aria-checked", "false");
      fireEvent.click(screen.getByRole("button", { name: t("integrations.live_pause") }));
      vi.spyOn(mock, "gatewayLogs").mockRejectedValue(new Error("offline"));
      await act(async () => subscribe.mock.calls[0][2]?.());
      expect(unknown()).toBeInTheDocument();
      expect(paths()).toHaveLength(5);
    });

    it("remembers the gap when the read after it gives way to another one", async () => {
      const mock = new MockTransport();
      const subscribe = vi.spyOn(mock, "subscribeGatewayLogs");
      await act(async () => renderPanel(mock));
      vi.spyOn(mock, "gatewayLogs")
        .mockReturnValueOnce(new Promise(() => {}))
        .mockRejectedValue(new Error("offline"));
      await act(async () => subscribe.mock.calls[0][2]?.());
      await act(async () => fireEvent.click(screen.getByRole("button", { name: t("integrations.live_clear") })));
      expect(unknown()).toBeInTheDocument();
    });

    it("shows no texts while the switch says off, also when the log cannot be read", async () => {
      const mock = new MockTransport();
      await act(async () => renderPanel(mock));
      vi.spyOn(mock, "gatewayLogs").mockRejectedValue(new Error("offline"));
      await act(async () => mock.emitGatewayLog(late));
      expect(unknown()).toBeInTheDocument();
      fireEvent.click(screen.getByText("/v1/late"));
      for (const text of ["my prompt", "my detail"]) expect(document.body).not.toHaveTextContent(text);
    });

    it.each([false, true])("lets one read answer while texts keep arriving (paused: %s)", async (paused) => {
      const mock = new MockTransport();
      await mock.clearGatewayLogs();
      await act(async () => renderPanel(mock));
      expect(toggleOff()).toBeInTheDocument();
      if (paused) fireEvent.click(screen.getByRole("button", { name: t("integrations.live_pause") }));
      await mock.setGatewayLogCapture(true);
      const get = mock.gatewayLogs.bind(mock);
      let answer = () => {};
      const read = vi.spyOn(mock, "gatewayLogs").mockImplementation(async () => {
        const snap = await get();
        await new Promise<void>((resolve) => {
          answer = resolve;
        });
        return snap;
      });
      const text = (id: string) => mock.emitGatewayLog(entry(id, { request_body: `"prompt ${id}"` }));
      await act(async () => text("a"));
      expect(unknown()).toBeInTheDocument();
      await act(async () => ["b", "c"].map(text));
      expect(read).toHaveBeenCalledTimes(1);
      if (!paused) {
        fireEvent.click(screen.getByText("/v1/c"));
        expect(document.body).not.toHaveTextContent("prompt c");
      }
      await act(async () => answer());
      expect(toggle()).toHaveAttribute("aria-checked", "true");
      expect(read).toHaveBeenCalledTimes(1);
      // The texts that the snapshot does not have yet are there too.
      if (!paused) expect(document.body).toHaveTextContent("prompt c");
      await act(async () => text("d"));
      expect(read).toHaveBeenCalledTimes(1);
    });

    it("stays not confirmed while what it reads and what arrives disagree", async () => {
      const mock = new MockTransport();
      await act(async () => renderPanel(mock));
      const answers: Array<() => void> = [];
      const get = mock.gatewayLogs.bind(mock);
      vi.spyOn(mock, "gatewayLogs").mockImplementation(async () => {
        const snap = await get();
        await new Promise<void>((resolve) => answers.push(resolve));
        return snap;
      });
      await act(async () => mock.emitGatewayLog(late));
      await act(async () => mock.emitGatewayLog(entry("later", { request_body: '"my prompt"' })));
      await act(async () => answers[0]());
      expect(unknown()).toBeInTheDocument();
      expect(answers).toHaveLength(2);
      await act(async () => answers[1]());
      expect(toggleOff()).toBeInTheDocument();
      expect(answers).toHaveLength(2);
    });

    it("applies each read while entries keep being missed, and reads once more at the end", async () => {
      const mock = new MockTransport();
      await mock.clearGatewayLogs();
      const subscribe = vi.spyOn(mock, "subscribeGatewayLogs");
      await act(async () => renderPanel(mock));
      const answers: Array<() => void> = [];
      const get = mock.gatewayLogs.bind(mock);
      vi.spyOn(mock, "gatewayLogs").mockImplementation(async () => {
        const snap = await get();
        await new Promise<void>((resolve) => answers.push(resolve));
        return snap;
      });
      const lagged = () => act(async () => subscribe.mock.calls[0][2]?.());
      await mock.setGatewayLogCapture(true);
      await lagged();
      await lagged();
      await lagged();
      expect(answers).toHaveLength(1);
      await act(async () => answers[0]());
      expect(toggle()).toHaveAttribute("aria-checked", "true");
      expect(answers).toHaveLength(2);
      await act(async () => answers[1]());
      expect(answers).toHaveLength(2);
    });

    it.each(["a gap", "a gap while paused", "a lost change", "a lost clear"])(
      "takes the texts off the rows already there after %s, until the log is read again",
      async (what) => {
        const mock = new MockTransport();
        await mock.clearGatewayLogs();
        await mock.setGatewayLogCapture(true);
        const subscribe = vi.spyOn(mock, "subscribeGatewayLogs");
        await act(async () => renderPanel(mock));
        act(() => mock.emitGatewayLog(late));
        fireEvent.click(screen.getByText("/v1/late"));
        expect(document.body).toHaveTextContent("my prompt");
        expect(document.body).toHaveTextContent("my detail");

        const read = vi.spyOn(mock, "gatewayLogs").mockRejectedValue(new Error("offline"));
        if (what === "a lost change") {
          vi.spyOn(mock, "setGatewayLogCapture").mockRejectedValueOnce(new Error("answer lost"));
          await act(async () => fireEvent.click(toggle() as HTMLElement));
        } else if (what === "a lost clear") {
          vi.spyOn(mock, "clearGatewayLogs").mockRejectedValueOnce(new Error("answer lost"));
          await act(async () => fireEvent.click(screen.getByRole("button", { name: t("integrations.live_clear") })));
        } else {
          if (what.endsWith("paused"))
            fireEvent.click(screen.getByRole("button", { name: t("integrations.live_pause") }));
          await act(async () => subscribe.mock.calls[0][2]?.());
        }
        expect(unknown()).toBeInTheDocument();
        expect(paths()).toEqual(["/v1/late"]);
        expect(document.body).not.toHaveTextContent("my prompt");
        expect(document.body).not.toHaveTextContent("my detail");
        // Nor does what is copied or searched have them.
        const writeText = vi.fn().mockResolvedValue(undefined);
        vi.stubGlobal("navigator", Object.create(navigator, { clipboard: { value: { writeText } } }));
        await act(async () => fireEvent.click(screen.getByRole("button", { name: t("integrations.live_copy_json") })));
        vi.unstubAllGlobals();
        expect(writeText).toHaveBeenCalledTimes(1);
        expect(writeText.mock.calls[0][0]).toContain("/v1/late");
        expect(writeText.mock.calls[0][0]).not.toMatch(/my prompt|my detail/);
        const search = screen.getByPlaceholderText(t("integrations.live_search_placeholder"));
        fireEvent.change(search, { target: { value: "my detail" } });
        expect(paths()).toEqual([]);
        fireEvent.change(search, { target: { value: "" } });

        read.mockRestore();
        await act(async () => fireEvent.click(screen.getByRole("button", { name: t("ui.riprova") })));
        expect(toggle()).toHaveAttribute("aria-checked", "true");
        expect(document.body).toHaveTextContent("my prompt");
      },
    );

    it("shows the error of a live request only as the log has it, while the switch says off", async () => {
      const mock = new MockTransport();
      await act(async () => renderPanel(mock));
      const get = mock.gatewayLogs.bind(mock);
      let answer = () => {};
      const read = vi.spyOn(mock, "gatewayLogs").mockImplementation(async () => {
        const snap = await get();
        await new Promise<void>((resolve) => {
          answer = resolve;
        });
        return snap;
      });
      // No body: nothing tells an error that quotes the prompt from one that does not.
      await act(async () => mock.emitGatewayLog(entry("first", { status: 502, error: "first detail" })));
      await act(async () => mock.emitGatewayLog(entry("second", { status: 502, error: "second detail" })));
      expect(toggleOff()).toBeInTheDocument();
      fireEvent.click(screen.getByText("/v1/second"));
      expect(document.body).not.toHaveTextContent("second detail");
      // This answer is too early to have the second one: it is asked for again.
      await act(async () => answer());
      expect(document.body).not.toHaveTextContent("second detail");
      expect(read).toHaveBeenCalledTimes(2);
      await act(async () => answer());
      expect(document.body).toHaveTextContent("second detail");
      expect(toggleOff()).toBeInTheDocument();
      expect(read).toHaveBeenCalledTimes(2);
    });

    it("notices that capture was turned on from elsewhere", async () => {
      const mock = new MockTransport();
      await act(async () => renderPanel(mock));
      expect(toggle()).toHaveAttribute("aria-checked", "false");
      await mock.setGatewayLogCapture(true);
      await act(async () => mock.emitGatewayLog(entry("other", { request_body: '"my prompt"' })));
      expect(toggle()).toHaveAttribute("aria-checked", "true");
      fireEvent.click(screen.getByText("/v1/other"));
      expect(document.body).toHaveTextContent("my prompt");
    });
  });

  it.each([false, true])("does not bring back emptied rows from the old stream (answer lost: %s)", async (lost) => {
    const mock = new MockTransport();
    await mock.setGatewayLogCapture(true);
    const clear = mock.clearGatewayLogs.bind(mock);
    vi.spyOn(mock, "clearGatewayLogs").mockImplementation(async () => {
      const done = await clear();
      if (lost) throw new Error("answer lost");
      return done;
    });
    const subscribe = vi.spyOn(mock, "subscribeGatewayLogs");
    await act(async () => renderPanel(mock));
    await act(async () => fireEvent.click(screen.getByRole("button", { name: t("integrations.live_clear") })));
    expect(paths()).toEqual([]);
    act(() => subscribe.mock.calls[0][0](entry("late", { request_body: '"my prompt"' })));
    expect(paths()).toEqual([]);
    // The new stream goes on.
    act(() => mock.emitGatewayLog(entry("next")));
    expect(paths()).toEqual(["/v1/next"]);
  });
});
