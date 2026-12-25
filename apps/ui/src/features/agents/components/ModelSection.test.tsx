import { screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { MockTransport } from "../../../shared/api/mock";
import { renderIn } from "../../../test-utils/render";
import { ModelSection } from "./ModelSection";

describe("ModelSection recommend gating", () => {
  it("does not call recommend when the agent uses a concrete inference profile", async () => {
    const api = new MockTransport();
    const [agents, profiles, runtimes] = await Promise.all([api.agents(), api.profiles(), api.runtimes()]);
    const agent = { ...agents[0], inference_profile: profiles[0].id };
    const recommendSpy = vi.spyOn(api, "recommend");

    renderIn(
      <ModelSection agent={agent} profiles={profiles} runtimes={runtimes} issues={[]} onChange={vi.fn()} />,
      api,
    );

    expect(screen.getByText(profiles[0].model)).toBeInTheDocument();
    await new Promise((r) => setTimeout(r, 50));
    expect(recommendSpy).not.toHaveBeenCalled();
  });

  it("calls recommend when switching from a concrete profile to an auto:* profile", async () => {
    const api = new MockTransport();
    const [agents, profiles, runtimes] = await Promise.all([api.agents(), api.profiles(), api.runtimes()]);
    const agent = { ...agents[0], inference_profile: profiles[0].id };
    const recommendSpy = vi.spyOn(api, "recommend");

    const { rerender } = renderIn(
      <ModelSection agent={agent} profiles={profiles} runtimes={runtimes} issues={[]} onChange={vi.fn()} />,
      api,
    );
    expect(recommendSpy).not.toHaveBeenCalled();

    rerender(
      <ModelSection
        agent={{ ...agent, inference_profile: "auto:agent" }}
        profiles={profiles}
        runtimes={runtimes}
        issues={[]}
        onChange={vi.fn()}
      />,
    );

    await waitFor(() => expect(recommendSpy).toHaveBeenCalledTimes(1));
  });
});
