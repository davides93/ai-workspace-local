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
  });
});
