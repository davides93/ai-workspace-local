import { render, screen, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { ConnectionBanner } from "./Banners";

const mockUseConnection = vi.fn();

vi.mock("../../shared/query/system", () => ({
  useConnection: () => mockUseConnection(),
}));

describe("ConnectionBanner", () => {
  it("keeps an assertive role=alert container mounted when connection is healthy and injects the banner when lost", () => {
    mockUseConnection.mockReturnValue({
      lost: false,
      retry: vi.fn(),
      retrying: false,
      needsPairing: false,
    });

    const { rerender } = render(<ConnectionBanner />);
    const alertRegion = screen.getByRole("alert");
    expect(alertRegion).toHaveAttribute("aria-live", "assertive");
    expect(alertRegion).toBeEmptyDOMElement();

    mockUseConnection.mockReturnValue({
      lost: true,
      retry: vi.fn(),
      retrying: false,
      needsPairing: false,
    });

    rerender(<ConnectionBanner />);
    expect(screen.getByRole("alert")).toBe(alertRegion);
    expect(within(alertRegion).getByText("Connessione al workspace persa")).toBeInTheDocument();
    expect(within(alertRegion).getByRole("button", { name: "Riprova" })).toBeInTheDocument();
  });
});
