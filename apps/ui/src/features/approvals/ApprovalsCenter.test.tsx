import { render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ApprovalsCenter } from "./ApprovalsCenter";

vi.mock("./api", () => ({ useApprovals: () => ({ data: [{ id: "apv_1" }] }) }));
vi.mock("./components/ApprovalsBanner", () => {
  throw new TypeError("Failed to fetch dynamically imported module");
});

describe("ApprovalsCenter", () => {
  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("does not hide a pending request when the banner chunk cannot be loaded", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});

    render(<ApprovalsCenter />);

    expect(await screen.findByRole("alert")).toHaveTextContent("Parte dell'app non caricata");
    expect(screen.getByRole("button", { name: "Ricarica" })).toBeInTheDocument();
  });
});
