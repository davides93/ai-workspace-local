import { screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { MockTransport } from "../../shared/api/mock";
import { renderApp } from "../../test-utils/render";

describe("ChatView recommend gating", () => {
  it("does not call recommend when the active session uses a concrete inference profile", async () => {
    const api = new MockTransport();
    const recommendSpy = vi.spyOn(api, "recommend");

    await renderApp({ route: "/chat/ses_pdf", mode: "developer", api });
    await screen.findByRole("log", { name: "Conversazione" });
    await waitFor(() => expect(location.hash).toBe("#/chat/ses_pdf"));

    expect(recommendSpy).not.toHaveBeenCalled();
  });

  it("calls recommend when the active session resolves an auto:* inference profile", async () => {
    const api = new MockTransport();
    const origSessions = api.sessions.bind(api);
    api.sessions = async (params) => {
      const list = await origSessions(params);
      return list.map((s) => (s.id === "ses_pdf" ? { ...s, profile: "auto:agent" } : s));
    };
    const recommendSpy = vi.spyOn(api, "recommend");

    await renderApp({ route: "/chat/ses_pdf", mode: "developer", api });
    await screen.findByRole("log", { name: "Conversazione" });
    await waitFor(() => expect(recommendSpy).toHaveBeenCalledTimes(1));
  });
});
