import { afterEach, describe, expect, it, vi } from "vitest";
import { MockTransport } from "../../../shared/api/mock";
import type { AgentProfile, ConfigView, HarnessSummary } from "../../../shared/api/types";
import { setLanguageSetting } from "../../../shared/i18n";
import { renderIn, screen, waitFor } from "../../../test-utils/render";
import { HarnessControls } from "./HarnessControls";
import { HarnessVersions } from "./HarnessVersions";

afterEach(() => {
  setLanguageSetting("it");
});

const makeAgent = (id: string, name: string): AgentProfile => ({
  id,
  name,
  description: "",
  inference_profile: "default",
  system_prompt: "",
  tools: [],
  mode: "ask",
  sandbox: "workspace-write",
  max_turns: 8,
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
});

describe("HarnessControls soft-disabled pending actions", () => {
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

describe("HarnessVersions soft-disabled pending actions", () => {
  it("retains focus on Save snapshot while it runs and guards a second click", async () => {
    setLanguageSetting("en");
    const api = new MockTransport();
    const summary: HarnessSummary = {
      id: "h_1",
      scope: "agent",
      agent_id: "operator",
      domain: "ops",
      active: null,
      versions: [1, 2],
    };
    api.harnesses = async () => [summary];
    api.agents = async () => [makeAgent("operator", "Operator")];
    let releaseSave!: () => void;
    const saveSpy = vi.fn(
      () =>
        new Promise<{ version: number }>((resolve) => {
          releaseSave = () => resolve({ version: 3 });
        }),
    );
    api.saveHarnessVersion = saveSpy;

    const { user } = renderIn(<HarnessVersions />, api);
    const saveBtn = await screen.findByRole("button", { name: "Save snapshot" });
    await user.click(saveBtn);

    await waitFor(() => expect(saveBtn).toHaveAttribute("aria-busy", "true"));
    expect(saveBtn).not.toBeDisabled();
    expect(saveBtn).toHaveAttribute("aria-disabled", "true");
    expect(saveBtn).toHaveFocus();
    // No version can be activated while the new one is being saved.
    for (const activate of screen.getAllByRole("button", { name: "Activate" })) expect(activate).toBeDisabled();

    await user.click(saveBtn);
    expect(saveSpy).toHaveBeenCalledTimes(1);

    releaseSave();
    await waitFor(() => expect(saveBtn).not.toHaveAttribute("aria-busy"));
    expect(saveBtn).not.toHaveAttribute("aria-disabled");
    expect(saveBtn).toHaveFocus();
  });

  it("retains focus on the Import button while importing an agent", async () => {
    setLanguageSetting("en");
    const api = new MockTransport();
    const imported: HarnessSummary = {
      id: "h_2",
      scope: "agent",
      agent_id: "writer",
      domain: "writing",
      active: 1,
      versions: [1],
    };
    api.harnesses = async () => [];
    api.agents = async () => [makeAgent("writer", "Writer")];
    let releaseImport!: () => void;
    const importSpy = vi.fn(
      () =>
        new Promise<HarnessSummary>((resolve) => {
          releaseImport = () => resolve(imported);
        }),
    );
    api.importHarness = importSpy;

    const { user } = renderIn(<HarnessVersions />, api);
    const importBtn = await screen.findByRole("button", { name: "Import configuration" });
    await user.click(importBtn);

    await waitFor(() => expect(importBtn).toHaveAttribute("aria-busy", "true"));
    expect(importBtn).not.toBeDisabled();
    expect(importBtn).toHaveAttribute("aria-disabled", "true");
    expect(importBtn).toHaveFocus();

    await user.click(importBtn);
    expect(importSpy).toHaveBeenCalledTimes(1);

    releaseImport();
    await waitFor(() => expect(importBtn).not.toHaveAttribute("aria-busy"));
  });
});
