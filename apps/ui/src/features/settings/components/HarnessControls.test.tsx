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

const makeConfigView = (effective: Record<string, unknown>): ConfigView => ({
  layers: [],
  effective,
  schema: { type: "object", properties: {} },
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
        view={makeConfigView({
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
    const view = makeConfigView({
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
  it("retains focus on the activated version button without disabling fieldset and guards siblings and select", async () => {
    setLanguageSetting("en");
    const api = new MockTransport();
    const summary: HarnessSummary = {
      id: "h_1",
      scope: "agent",
      agent_id: "operator",
      domain: "ops",
      active: 1,
      versions: [1, 2, 3],
    };
    const imported: HarnessSummary = {
      id: "h_2",
      scope: "agent",
      agent_id: "writer",
      domain: "writing",
      active: 1,
      versions: [1],
    };
    api.harnesses = async () => [summary];
    api.agents = async () => [
      makeAgent("operator", "Operator"),
      makeAgent("writer", "Writer"),
      makeAgent("coder", "Coder"),
    ];
    let releaseActivate!: () => void;
    const activateSpy = vi.fn(
      () =>
        new Promise<HarnessSummary>((resolve) => {
          releaseActivate = () => resolve({ ...summary, active: 2 });
        }),
    );
    const importSpy = vi.fn(async () => imported);
    api.activateHarness = activateSpy;
    api.importHarness = importSpy;

    const { user } = renderIn(<HarnessVersions />, api);
    const activateV2 = await screen.findByRole("button", { name: "Activate version 2" });
    const activateV3 = screen.getByRole("button", { name: "Activate version 3" });
    const importBtn = screen.getByRole("button", { name: "Import configuration" });
    const agentSelect = screen.getByRole("combobox");

    await user.click(activateV2);
    await waitFor(() => expect(activateV2).toHaveAttribute("aria-busy", "true"));

    // Fieldset is not natively disabled, focus stays on the triggered button.
    expect(activateV2.closest("fieldset")).not.toHaveAttribute("disabled");
    expect(activateV2).not.toBeDisabled();
    expect(activateV2).toHaveAttribute("aria-disabled", "true");
    expect(activateV2).toHaveFocus();

    // Sibling buttons and select are soft-disabled and reject concurrent edits.
    expect(activateV3).not.toBeDisabled();
    expect(activateV3).toHaveAttribute("aria-disabled", "true");
    expect(importBtn).not.toBeDisabled();
    expect(importBtn).toHaveAttribute("aria-disabled", "true");
    expect(agentSelect).not.toBeDisabled();
    expect(agentSelect).toHaveAttribute("aria-disabled", "true");

    await user.click(activateV3);
    await user.click(importBtn);
    await user.selectOptions(agentSelect, "coder");
    expect(activateSpy).toHaveBeenCalledTimes(1);
    expect(importSpy).not.toHaveBeenCalled();
    expect(agentSelect).toHaveValue("writer");

    releaseActivate();
    await waitFor(() => expect(activateV2).not.toHaveAttribute("aria-busy"));
    expect(activateV2).not.toHaveAttribute("aria-disabled");
    expect(agentSelect).not.toHaveAttribute("aria-disabled");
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
