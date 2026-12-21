import { waitFor } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { MockTransport } from "../../../shared/api/mock";
import type { AgentProfile, HarnessSummary } from "../../../shared/api/types";
import { renderIn, screen } from "../../../test-utils/render";
import { HarnessVersions } from "./HarnessVersions";

const AGENT_A: AgentProfile = {
  id: "agent_a",
  name: "Agente Alfa",
  description: "Alfa",
  inference_profile: "default",
  system_prompt: "",
  tools: [],
  mode: "ask",
  sandbox: "workspace-write",
  max_turns: 8,
};

const AGENT_B: AgentProfile = {
  id: "agent_b",
  name: "Agente Beta",
  description: "Beta",
  inference_profile: "default",
  system_prompt: "",
  tools: [],
  mode: "ask",
  sandbox: "workspace-write",
  max_turns: 8,
};

describe("HarnessVersions keyboard focus", () => {
  it("moves focus to the adjacent activate button when activating a version and to the harness list when importing the last agent", async () => {
    const api = new MockTransport();
    let harnesses: HarnessSummary[] = [
      {
        id: "h_a",
        scope: "agent",
        agent_id: "agent_a",
        domain: null,
        active: 1,
        versions: [1, 2, 3],
      },
    ];
    api.agents = async () => [AGENT_A, AGENT_B];
    api.harnesses = async () => harnesses.map((h) => ({ ...h, versions: [...h.versions] }));
    api.activateHarness = async (id, version) => {
      harnesses = harnesses.map((h) => (h.id === id ? { ...h, active: version } : h));
      return harnesses.find((h) => h.id === id) ?? harnesses[0];
    };
    api.importHarness = async (agentId) => {
      const created: HarnessSummary = {
        id: `h_${agentId}`,
        scope: "agent",
        agent_id: agentId,
        domain: null,
        active: 1,
        versions: [1],
      };
      harnesses = [...harnesses, created];
      return created;
    };

    const { user } = renderIn(<HarnessVersions />, api);

    // Activate v2 (inactive list swaps from [2, 3] to [1, 3]) -> focus stays in the activate buttons (not document.body)
    const activateV2 = await screen.findByRole("button", { name: /Attiva.*2/i });
    activateV2.focus();
    await user.keyboard("{Enter}");

    await waitFor(() => expect(screen.queryByRole("button", { name: /Attiva.*2/i })).toBeNull());
    expect(document.activeElement).toBe(screen.getByRole("button", { name: /Attiva.*1/i }));

    // Import the last available agent -> import block unmounts and focus moves off document.body
    const importBtn = screen.getByRole("button", { name: /Importa/i });
    importBtn.focus();
    await user.keyboard("{Enter}");

    await waitFor(() => expect(screen.queryByRole("button", { name: /Importa/i })).toBeNull());
    expect(document.activeElement).not.toBe(document.body);
  });
});
