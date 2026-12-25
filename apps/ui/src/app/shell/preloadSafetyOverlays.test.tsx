import { waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { renderApp } from "../../test-utils/render";

const loaded = vi.hoisted(() => new Set<string>());

vi.mock("../../features/approvals/components/ApprovalsBanner", () => {
  loaded.add("ApprovalsBanner");
  return { ApprovalsBanner: () => null };
});
vi.mock("../../features/approvals/components/ApprovalDrawer", () => {
  loaded.add("ApprovalDrawer");
  return { ApprovalDrawer: () => null };
});
vi.mock("../../features/ask/AskCenterBanner", () => {
  loaded.add("AskCenterBanner");
  return { AskCenterBanner: () => null };
});
vi.mock("../../features/mcp/ElicitationDialog", () => {
  loaded.add("ElicitationDialog");
  return { ElicitationDialog: () => null };
});
vi.mock("../../features/browser/ViewRequestOverlay", () => {
  loaded.add("ViewRequestOverlay");
  return { ViewRequestOverlay: () => null };
});
vi.mock("./KillSwitchDialog", () => {
  loaded.add("KillSwitchDialog");
  return { KillSwitchDialog: () => null };
});

describe("safety overlays", () => {
  it("are fetched right after start, before any of them has to be shown", async () => {
    await renderApp({ route: "/", mode: "simple" });
    await waitFor(() =>
      expect([...loaded].sort()).toEqual([
        "ApprovalDrawer",
        "ApprovalsBanner",
        "AskCenterBanner",
        "ElicitationDialog",
        "KillSwitchDialog",
        "ViewRequestOverlay",
      ]),
    );
  });
});
