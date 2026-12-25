import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiProvider } from "../../shared/api/context";
import { ApiError } from "../../shared/api/http";
import { MockTransport } from "../../shared/api/mock";
import { applyMockUiMode } from "../../shared/api/mock/scenario";
import { forceLocale } from "../../shared/i18n/locale";
import { DeviceChip } from "./DeviceChip";

function renderChip(api: MockTransport) {
  const qc = new QueryClient({
    defaultOptions: { queries: { retry: false, staleTime: 0 } },
  });
  return render(
    <QueryClientProvider client={qc}>
      <ApiProvider api={api}>
        <DeviceChip />
      </ApiProvider>
    </QueryClientProvider>,
  );
}

describe("DeviceChip", () => {
  afterEach(() => {
    vi.restoreAllMocks();
    forceLocale("it");
    applyMockUiMode("simple");
  });

  it("shows localized offline state with critical LED when useSystem fails with a non-401 error", async () => {
    forceLocale("en");
    applyMockUiMode("developer");
    const api = new MockTransport();
    vi.spyOn(api, "system").mockRejectedValue(new ApiError(503, "unreachable"));

    const { container } = renderChip(api);

    await waitFor(() => expect(screen.getByText("Workspace offline")).toBeInTheDocument());
    expect(screen.getByText("Backend unreachable")).toBeInTheDocument();
    expect(screen.queryByText("Detecting…")).not.toBeInTheDocument();
    expect(container.querySelector(".led.crit")).toBeInTheDocument();
    const offlineLink = screen.getByRole("link");
    const offlineVisible = (offlineLink.textContent ?? "").replace(/\s+/g, " ").trim();
    expect(offlineLink.getAttribute("aria-label")).toContain(offlineVisible);
  });

  it("shows Italian offline strings in simple mode when offline", async () => {
    forceLocale("it");
    applyMockUiMode("simple");
    const api = new MockTransport();
    vi.spyOn(api, "system").mockRejectedValue(new ApiError(503, "unreachable"));

    const { container } = renderChip(api);

    await waitFor(() => expect(screen.getByText("Workspace offline")).toBeInTheDocument());
    expect(screen.getByText("Backend non raggiungibile")).toBeInTheDocument();
    expect(screen.queryByText("Rilevamento…")).not.toBeInTheDocument();
    expect(container.querySelector(".led.crit")).toBeInTheDocument();
  });

  it("does not show offline state on 401 unauthorized", async () => {
    forceLocale("en");
    const api = new MockTransport();
    vi.spyOn(api, "system").mockRejectedValue(new ApiError(401, "unauthorized"));

    const { container } = renderChip(api);

    await waitFor(() => expect(screen.getByText("Detecting…")).toBeInTheDocument());
    expect(screen.queryByText("Workspace offline")).not.toBeInTheDocument();
    expect(container.querySelector(".led.crit")).not.toBeInTheDocument();
  });

  it("shows device info with ok LED when online", async () => {
    forceLocale("en");
    applyMockUiMode("developer");
    const api = new MockTransport();

    const { container } = renderChip(api);

    await waitFor(() => expect(container.querySelector(".led.ok")).toBeInTheDocument());
    expect(screen.queryByText("Workspace offline")).not.toBeInTheDocument();
    await waitFor(() => expect(screen.getByText("19.4 / 24 GB")).toBeInTheDocument());
    expect(screen.getByText("26 / 64 GB")).toBeInTheDocument();
    const vramMeter = screen.getByRole("meter", { name: "VRAM usage" });
    const ramMeter = screen.getByRole("meter", { name: "RAM usage" });
    expect(vramMeter).toHaveClass("meter", "warn");
    expect(ramMeter).toHaveClass("meter", "ok");
    const link = screen.getByRole("link");
    expect(link.getAttribute("aria-label")).toContain("Studio-PC");
    expect(link.getAttribute("aria-label")).toContain("19.4 / 24 GB");
    expect(link.getAttribute("aria-label")).toContain("26 / 64 GB");
    const onlineVisible = (link.textContent ?? "").replace(/\s+/g, " ").trim();
    expect(link.getAttribute("aria-label")).toContain(onlineVisible);
  });

  it("renders crit tone above 85% and falls back to static VRAM when memory_used_mb is omitted", async () => {
    forceLocale("en");
    applyMockUiMode("simple");
    const api = new MockTransport();
    vi.spyOn(api, "telemetry").mockResolvedValue({
      memory_mb: 65536,
      available_memory_mb: 6554, // ~90% RAM used -> crit
      accelerators: [
        {
          kind: "cuda",
          name: "NVIDIA GeForce RTX 4090",
          memory_mb: 24564,
        },
        {
          kind: "vulkan",
          name: "NVIDIA GeForce RTX 4090",
          memory_mb: 24564,
        },
      ],
    });

    const { container } = renderChip(api);

    await waitFor(() => expect(screen.getByText("57.6 / 64 GB")).toBeInTheDocument());
    // Simple mode remains read-only (no link).
    expect(screen.queryByRole("link")).not.toBeInTheDocument();
    expect(container.querySelector(".device-chip.is-static")).toBeInTheDocument();
    // Static VRAM fallback: shows total capacity without a VRAM meter bar.
    expect(screen.getByText("24 GB")).toBeInTheDocument();
    expect(screen.queryByRole("meter", { name: "VRAM usage" })).not.toBeInTheDocument();
    // RAM meter reflects critical threshold tone.
    expect(screen.getByRole("meter", { name: "RAM usage" })).toHaveClass("meter", "crit");
  });
});
