import { afterEach, describe, expect, it, vi } from "vitest";
import { MockTransport } from "../../../shared/api/mock";
import type { ConfigView } from "../../../shared/api/types";
import { setLanguageSetting } from "../../../shared/i18n";
import { renderIn, screen, waitFor } from "../../../test-utils/render";
import { HarnessControls } from "./HarnessControls";

afterEach(() => {
  setLanguageSetting("it");
});

function makeView(effective: Record<string, unknown>): ConfigView {
  return {
    layers: [
      { name: "defaults", values: {} },
      { name: "global", values: effective },
      { name: "device", values: {} },
      { name: "workspace", values: {} },
    ],
    effective,
    schema: { type: "object", properties: {} },
  };
}

describe("HarnessControls", () => {
  it("disables hybrid escalation when privacy.allow_cloud_models is false", () => {
    renderIn(
      <HarnessControls
        view={makeView({ "routing.mode": "local_only", "privacy.allow_cloud_models": false })}
        layer="global"
        pending={false}
        commit={vi.fn()}
      />,
    );
    expect(screen.getByRole("button", { name: "Ibrido con conferma" })).toBeDisabled();
  });

  it("ignores nonexistent privacy.local_only key and allows hybrid escalation when cloud models are allowed", () => {
    renderIn(
      <HarnessControls
        view={makeView({
          "routing.mode": "local_only",
          "privacy.allow_cloud_models": true,
          "privacy.local_only": true,
        })}
        layer="global"
        pending={false}
        commit={vi.fn()}
      />,
    );
    expect(screen.getByRole("button", { name: "Ibrido con conferma" })).toBeEnabled();
  });

  it("soft-disables Check now with pending and retains focus while a tick runs, keeping static disabled blocks", async () => {
    setLanguageSetting("en");
    const api = new MockTransport();
    const origTick = api.proactiveTick.bind(api);
    let release!: () => void;
    const tickSpy = vi.fn(
      () =>
        new Promise<Awaited<ReturnType<typeof origTick>>>((resolve) => {
          release = () => void origTick().then(resolve);
        }),
    );
    api.proactiveTick = tickSpy;
    const commit = vi.fn();

    const { user } = renderIn(
      <HarnessControls
        view={makeView({
          "routing.mode": "local_only",
          "proactive.level": "propose",
          "privacy.allow_cloud_models": false,
        })}
        layer="global"
        pending={false}
        commit={commit}
      />,
      api,
    );

    const localBtn = screen.getByRole("button", { name: "Local only" });
    const hybridBtn = screen.getByRole("button", { name: "Hybrid with confirmation" });
    const pauseBtn = screen.getByRole("button", { name: "Pause routines" });
    const checkBtn = screen.getByRole("button", { name: "Run routines now" });

    // Static policy/state blocks remain natively disabled.
    expect(localBtn).toBeDisabled();
    expect(hybridBtn).toBeDisabled();

    await user.click(checkBtn);
    await waitFor(() => expect(checkBtn).toHaveAttribute("aria-busy", "true"));
    expect(checkBtn).not.toBeDisabled();
    expect(checkBtn).toHaveAttribute("aria-disabled", "true");
    expect(checkBtn).toHaveFocus();
    expect(checkBtn.querySelector(".btn-spinner")).not.toBeNull();

    // Sibling action is soft-disabled without native disabled and ignores clicks.
    expect(pauseBtn).not.toBeDisabled();
    expect(pauseBtn).toHaveAttribute("aria-disabled", "true");
    await user.click(pauseBtn);
    expect(commit).not.toHaveBeenCalled();

    release();
    await waitFor(() => expect(checkBtn).not.toHaveAttribute("aria-busy"));
    expect(checkBtn).not.toHaveAttribute("aria-disabled");
    expect(pauseBtn).not.toHaveAttribute("aria-disabled");
  });

  it("sets pending on the triggered commit button and preserves focus while pending prop is true", async () => {
    setLanguageSetting("en");
    const commit = vi.fn();
    const view = makeView({
      "routing.mode": "local_only",
      "proactive.level": "propose",
      "privacy.allow_cloud_models": true,
    });

    const { user, rerender } = renderIn(<HarnessControls view={view} layer="global" pending={false} commit={commit} />);
    const pauseBtn = screen.getByRole("button", { name: "Pause routines" });
    await user.click(pauseBtn);
    expect(commit).toHaveBeenCalledWith("proactive.level", "Harness 2", "off");
    expect(pauseBtn).toHaveFocus();

    rerender(<HarnessControls view={view} layer="global" pending commit={commit} />);
    expect(pauseBtn).not.toBeDisabled();
    expect(pauseBtn).toHaveAttribute("aria-busy", "true");
    expect(pauseBtn).toHaveAttribute("aria-disabled", "true");
    expect(pauseBtn).toHaveFocus();

    await user.click(pauseBtn);
    expect(commit).toHaveBeenCalledTimes(1);
  });
});
