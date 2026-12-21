import { screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiError } from "../../../shared/api/http";
import { MockTransport } from "../../../shared/api/mock";
import type { HarnessSummary } from "../../../shared/api/types";
import { forceLocale } from "../../../shared/i18n";
import { renderIn } from "../../../test-utils/render";
import { HarnessVersions } from "./HarnessVersions";

afterEach(() => {
  forceLocale("it");
});

describe("HarnessVersions", () => {
  it("shows SkeletonLines while loading and ErrorState with a working Retry button on failure", async () => {
    forceLocale("en");
    const api = new MockTransport();
    let rejectFirst!: (reason: unknown) => void;
    const harnessesSpy = vi
      .spyOn(api, "harnesses")
      .mockImplementationOnce(
        () =>
          new Promise<HarnessSummary[]>((_, reject) => {
            rejectFirst = reject;
          }),
      )
      .mockResolvedValueOnce([
        { id: "hrn_demo", scope: "agent", agent_id: "operator", domain: null, active: 0, versions: [0] },
      ]);

    const { user } = renderIn(<HarnessVersions />, api);

    // Loading skeleton is visible while the request is pending.
    expect(screen.getByRole("status", { name: "Loading" })).toBeInTheDocument();

    rejectFirst(new ApiError(503, "Harness store temporarily unavailable"));

    const alert = await screen.findByRole("alert");
    expect(within(alert).getByText("Harness store temporarily unavailable")).toBeInTheDocument();

    await user.click(within(alert).getByRole("button", { name: "Try again" }));

    await waitFor(() => expect(harnessesSpy).toHaveBeenCalledTimes(2));
    expect(await screen.findByText("Active: v0")).toBeInTheDocument();
  });

  it("renders harness cards with scope, active version, binding badges, Save snapshot, and Inspect even when only v0 exists", async () => {
    forceLocale("en");
    const api = new MockTransport();
    renderIn(<HarnessVersions />, api);

    // Wait for both demo harnesses (operator bound own, coder unbound with only v0)
    const operatorHeading = await screen.findByRole("heading", { name: /Operatore/ });
    const operatorCard = operatorHeading.closest(".hv-card") as HTMLElement;
    expect(within(operatorCard).getByText("Agent")).toBeInTheDocument();
    expect(within(operatorCard).getByText("Active: v0")).toBeInTheDocument();
    expect(within(operatorCard).getByText("2 snapshots")).toBeInTheDocument();
    expect(await within(operatorCard).findByText("Live: Operatore (own)")).toBeInTheDocument();
    expect(within(operatorCard).getByRole("button", { name: "Save snapshot" })).toBeEnabled();
    expect(within(operatorCard).getAllByRole("button", { name: "Inspect" })).toHaveLength(2);
    expect(within(operatorCard).getAllByRole("button", { name: "Activate" })).toHaveLength(1);

    const coderHeading = await screen.findByRole("heading", { name: /Coder/ });
    const coderCard = coderHeading.closest(".hv-card") as HTMLElement;
    expect(within(coderCard).getByText("Agent")).toBeInTheDocument();
    expect(within(coderCard).getByText("Active: v0")).toBeInTheDocument();
    expect(within(coderCard).getByText("1 snapshot")).toBeInTheDocument();
    expect(within(coderCard).getByText("Unbound · archive only")).toBeInTheDocument();
    expect(within(coderCard).getByRole("button", { name: "Save snapshot" })).toBeEnabled();
    expect(within(coderCard).getByRole("button", { name: "Inspect" })).toBeEnabled();
    expect(within(coderCard).queryByRole("button", { name: "Activate" })).toBeNull();
  });

  it("opens Drawer on Inspect and renders all files returned by harnessVersion", async () => {
    forceLocale("en");
    const api = new MockTransport();
    vi.spyOn(api, "harnessVersion").mockResolvedValue({
      n: 1,
      files: {
        "prompt.md": "# Operator v1\nStrict local guardrails.",
        "rules/safety.md": "Never run destructive commands.",
      },
    });

    const { user } = renderIn(<HarnessVersions />, api);
    const operatorHeading = await screen.findByRole("heading", { name: /Operatore/ });
    const operatorCard = operatorHeading.closest(".hv-card") as HTMLElement;
    await within(operatorCard).findByText("Live: Operatore (own)");

    const inspectButtons = within(operatorCard).getAllByRole("button", { name: "Inspect" });
    await user.click(inspectButtons[1]);

    const drawer = await screen.findByRole("dialog", { name: "Operatore · Version v1" });
    expect(await within(drawer).findByText("prompt.md")).toBeInTheDocument();
    expect(within(drawer).getByText(/Strict local guardrails\./)).toBeInTheDocument();
    expect(within(drawer).getByText("rules/safety.md")).toBeInTheDocument();
    expect(within(drawer).getByText(/Never run destructive commands\./)).toBeInTheDocument();
    expect(
      within(drawer).getByText(/Live impact: Operatore \(own\) will use v1 on the next run\./),
    ).toBeInTheDocument();
    expect(within(drawer).getByRole("button", { name: "Activate v1" })).toBeInTheDocument();
  });

  it("saves a manual snapshot without HARNESS.toml and appends the new version without changing active", async () => {
    forceLocale("en");
    const api = new MockTransport();
    const saveSpy = vi.spyOn(api, "saveHarnessVersion");

    const { user } = renderIn(<HarnessVersions />, api);
    const coderHeading = await screen.findByRole("heading", { name: /Coder/ });
    const coderCard = coderHeading.closest(".hv-card") as HTMLElement;

    await user.click(within(coderCard).getByRole("button", { name: "Save snapshot" }));

    await waitFor(() => expect(saveSpy).toHaveBeenCalledTimes(1));
    const [id, files, origin, parent] = saveSpy.mock.calls[0];
    expect(id).toBe("hrn_coder");
    expect(origin).toBe("manual");
    expect(parent).toEqual({ harness_id: "hrn_coder", version: 0 });
    expect(Object.keys(files)).toEqual(["prompt.md"]);
    expect("HARNESS.toml" in files).toBe(false);

    // v1 is appended while Active remains v0.
    expect(await within(coderCard).findByText("2 snapshots")).toBeInTheDocument();
    expect(within(coderCard).getByText("Active: v0")).toBeInTheDocument();
    expect(within(coderCard).getByText("v1")).toBeInTheDocument();
  });

  it("discloses own and inherit live bindings in DecisionDialog, sends expected_active, and shows 409/403 inline while refreshing", async () => {
    forceLocale("en");
    const api = new MockTransport();
    vi.spyOn(api, "harnesses").mockResolvedValue([
      { id: "hrn_domain", scope: "domain", agent_id: null, domain: "legal", active: 0, versions: [0, 1] },
      { id: "hrn_unbound", scope: "agent", agent_id: "coder", domain: null, active: 0, versions: [0, 1] },
    ]);
    vi.spyOn(api, "agentHarness").mockImplementation(async (agentId) => {
      if (agentId === "operator") return { mode: "own", harness_id: "hrn_domain" };
      if (agentId === "browser") return { mode: "inherit", harness_id: "hrn_domain" };
      return { mode: "none" };
    });
    const activateSpy = vi
      .spyOn(api, "activateHarness")
      .mockRejectedValueOnce(new ApiError(409, "Active version conflict"))
      .mockRejectedValueOnce(new ApiError(403, "Owner scope required"));
    const listSpy = vi.spyOn(api, "harnesses");

    const { user } = renderIn(<HarnessVersions />, api);

    const domainHeading = await screen.findByRole("heading", { name: /legal/ });
    const domainCard = domainHeading.closest(".hv-card") as HTMLElement;
    await within(domainCard).findByText(/Live: Operatore \(own\), Navigatore \(inherit\)/);

    await user.click(within(domainCard).getByRole("button", { name: "Activate" }));

    const dialog = await screen.findByRole("dialog", { name: "Activate v1 for legal?" });
    expect(
      within(dialog).getByText(/Operatore \(own\): replaces system_prompt with the active version's prompt\.md\./),
    ).toBeInTheDocument();
    expect(
      within(dialog).getByText(/Navigatore \(inherit\): appends the domain method to the agent's prompt\./),
    ).toBeInTheDocument();

    const callsBefore = listSpy.mock.calls.length;
    await user.click(within(dialog).getByRole("button", { name: "Activate v1" }));

    expect(activateSpy).toHaveBeenCalledWith("hrn_domain", 1, 0);
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("Active version conflict");
    await waitFor(() => expect(listSpy.mock.calls.length).toBeGreaterThan(callsBefore));

    // Confirm again to verify 403 error also renders inline.
    await user.click(within(dialog).getByRole("button", { name: "Activate v1" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("Owner scope required");

    // Close and verify unbound harness discloses archive-only impact.
    await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
    const unboundHeading = await screen.findByRole("heading", { name: /Coder/ });
    const unboundCard = unboundHeading.closest(".hv-card") as HTMLElement;
    await user.click(within(unboundCard).getByRole("button", { name: "Activate" }));

    const unboundDialog = await screen.findByRole("dialog", { name: "Activate v1 for Coder?" });
    expect(
      within(unboundDialog).getByText(
        /No live agents are bound to this harness\. Activating updates only the archive pointer/,
      ),
    ).toBeInTheDocument();
  });

  it("isolates pending mutation state per harness ID so sibling harnesses stay interactive", async () => {
    forceLocale("en");
    const api = new MockTransport();
    let resolveSave!: (value: { version: number }) => void;
    vi.spyOn(api, "saveHarnessVersion").mockImplementationOnce(
      () =>
        new Promise<{ version: number }>((resolve) => {
          resolveSave = resolve;
        }),
    );

    const { user } = renderIn(<HarnessVersions />, api);
    const operatorHeading = await screen.findByRole("heading", { name: /Operatore/ });
    const operatorCard = operatorHeading.closest(".hv-card") as HTMLElement;
    const coderHeading = await screen.findByRole("heading", { name: /Coder/ });
    const coderCard = coderHeading.closest(".hv-card") as HTMLElement;

    await user.click(within(operatorCard).getByRole("button", { name: "Save snapshot" }));

    // Operator's mutation buttons are disabled while in flight, but Coder's remain enabled.
    await waitFor(() => expect(within(operatorCard).getByRole("button", { name: "Save snapshot" })).toBeDisabled());
    expect(within(operatorCard).getByRole("button", { name: "Activate" })).toBeDisabled();
    expect(within(coderCard).getByRole("button", { name: "Save snapshot" })).toBeEnabled();

    resolveSave({ version: 2 });
    await waitFor(() => expect(within(operatorCard).getByRole("button", { name: "Save snapshot" })).toBeEnabled());
  });
});
