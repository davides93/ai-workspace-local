import { describe, expect, it, vi } from "vitest";
import type { ConfigView } from "../../../shared/api/types";
import { renderIn, screen } from "../../../test-utils/render";
import { HarnessControls } from "./HarnessControls";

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
});
