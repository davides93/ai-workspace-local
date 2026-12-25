import { waitFor } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { MockTransport } from "../../shared/api/mock";
import { renderApp, screen } from "../../test-utils/render";

describe("ChatView topic suggestion bar dismiss focus", () => {
  it("moves focus to the composer textarea when dismissing the topic suggestion bar", async () => {
    const api = new MockTransport();
    const sessions = await api.sessions();
    const target = sessions.find((s) => s.id === "ses_pdf") ?? sessions[0];
    let suggested: typeof target.topic_suggestion = {
      topic: "Nuovo argomento",
      message_id: "msg_1",
      reason: "Cambio argomento",
    };

    const origSessions = api.sessions.bind(api);
    const origPatch = api.patchSession.bind(api);
    api.sessions = async () => {
      const list = await origSessions();
      return list.map((s) => (s.id === target.id ? { ...s, topic_suggestion: suggested } : s));
    };
    api.patchSession = async (id, patch) => {
      if (patch.dismiss_topic_suggestion) suggested = undefined;
      const updated = await origPatch(id, patch);
      return { ...updated, topic_suggestion: suggested };
    };

    const { user } = await renderApp({ route: `/chat/${target.id}`, mode: "simple", api });

    const dismissBtn = await screen.findByRole("button", { name: "Ignora suggerimento" });
    dismissBtn.focus();
    await user.keyboard("{Enter}");

    await waitFor(() => expect(screen.queryByRole("button", { name: "Ignora suggerimento" })).toBeNull());
    expect(document.activeElement).toBe(document.getElementById("composer"));
  });
});
