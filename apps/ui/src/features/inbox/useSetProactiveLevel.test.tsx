import { describe, expect, it, vi } from "vitest";
import { MockTransport } from "../../shared/api/mock";
import type { ProactiveLevel } from "../../shared/api/types";
import { renderIn, screen, waitFor } from "../../test-utils/render";
import { useSetProactiveLevel } from "./useSetProactiveLevel";

function Harness({ level }: { level?: ProactiveLevel }) {
  const { resume, isPending } = useSetProactiveLevel();
  return (
    <button type="button" disabled={isPending} onClick={() => resume(level)}>
      Resume
    </button>
  );
}

describe("useSetProactiveLevel", () => {
  it("preserves proactive.level = off when resuming from a Kill Switch halt", async () => {
    const api = new MockTransport();
    await api.setConfig("global", "proactive.level", "off");
    await api.kill();
    const setConfigSpy = vi.spyOn(api, "setConfig");

    const { user } = renderIn(<Harness level="off" />, api);
    await user.click(screen.getByRole("button", { name: "Resume" }));

    await waitFor(() => expect(setConfigSpy).toHaveBeenCalledWith("global", "proactive.level", "off"));
    const status = await api.proactiveStatus();
    expect(status.stopped_by_kill_switch).toBe(false);
    expect(status.level).toBe("off");
  });

  it("defaults to off when currentLevel is undefined", async () => {
    const api = new MockTransport();
    await api.kill();
    const setConfigSpy = vi.spyOn(api, "setConfig");

    const { user } = renderIn(<Harness level={undefined} />, api);
    await user.click(screen.getByRole("button", { name: "Resume" }));

    await waitFor(() => expect(setConfigSpy).toHaveBeenCalledWith("global", "proactive.level", "off"));
  });

  it("preserves propose and act_readonly when resuming", async () => {
    const api = new MockTransport();
    await api.kill();
    const setConfigSpy = vi.spyOn(api, "setConfig");

    const { user, unmount } = renderIn(<Harness level="propose" />, api);
    await user.click(screen.getByRole("button", { name: "Resume" }));
    await waitFor(() => expect(setConfigSpy).toHaveBeenCalledWith("global", "proactive.level", "propose"));
    unmount();

    await api.kill();
    const { user: user2 } = renderIn(<Harness level="act_readonly" />, api);
    await user2.click(screen.getByRole("button", { name: "Resume" }));
    await waitFor(() => expect(setConfigSpy).toHaveBeenCalledWith("global", "proactive.level", "act_readonly"));
  });

  it("writes to the device layer when device defines proactive.level", async () => {
    const api = new MockTransport();
    await api.setConfig("device", "proactive.level", "off");
    const setConfigSpy = vi.spyOn(api, "setConfig");

    const { user } = renderIn(<Harness level="propose" />, api);
    await waitFor(async () => {
      expect((await api.config()).effective["proactive.level"]).toBe("off");
    });
    await user.click(screen.getByRole("button", { name: "Resume" }));

    await waitFor(() => expect(setConfigSpy).toHaveBeenCalledWith("device", "proactive.level", "propose"));
    expect((await api.config()).effective["proactive.level"]).toBe("propose");
  });
});
