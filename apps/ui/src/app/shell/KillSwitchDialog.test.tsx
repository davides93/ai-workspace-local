import { screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { MockTransport } from "../../shared/api/mock";
import { renderIn } from "../../test-utils/render";
import { KillSwitchDialog } from "./KillSwitchDialog";

describe("KillSwitchDialog", () => {
  it("focuses cancel by default, previews active subsystem counts, warns about persistent channels, and cancels without calling kill", async () => {
    const api = new MockTransport();
    vi.spyOn(api, "sessions").mockResolvedValue([
      {
        id: "ses_1",
        title: "Active chat",
        agent_id: "operator",
        created_at: "2026-12-17T00:00:00Z",
        updated_at: "2026-12-17T00:00:00Z",
        last_status: "running",
      },
      {
        id: "ses_2",
        title: "Done chat",
        agent_id: "operator",
        created_at: "2026-12-17T00:00:00Z",
        updated_at: "2026-12-17T00:00:00Z",
        last_status: "succeeded",
      },
    ]);
    vi.spyOn(api, "approvals").mockResolvedValue([
      { id: "apv_1", run_id: "run_1", tool: "shell", args: {}, reason: "Run cmd", risk: "medium" },
    ]);
    vi.spyOn(api, "channels").mockResolvedValue([
      {
        id: "chn_1",
        kind: "telegram",
        name: "Telegram",
        enabled: true,
        agent_id: "operator",
        mode: "ask",
        allowed: ["alice"],
        briefing: false,
        secrets: { bot_token: "••••••••" },
        settings: {},
        status: { state: "connected", detail: "ok", ignored: 0, handled: 0, conversations: 0 },
        downgraded: false,
      },
    ]);
    const killSpy = vi.spyOn(api, "kill");
    const onClose = vi.fn();

    const { user } = renderIn(<KillSwitchDialog onClose={onClose} />, api);

    const dialog = screen.getByRole("dialog", { name: "Attivare il kill switch?" });
    const cancelBtn = within(dialog).getByRole("button", { name: "Annulla" });
    expect(cancelBtn).toHaveFocus();

    const preview = within(dialog).getByRole("list", { name: "Cosa verrà fermato ora" });
    await waitFor(() => {
      expect(within(preview).getByText("Run attivi").closest("li")).toHaveTextContent("1");
      expect(within(preview).getByText("Conferme in attesa").closest("li")).toHaveTextContent("1");
      expect(within(preview).getByText("Canali attivi").closest("li")).toHaveTextContent("1");
      expect(within(preview).getByText("Automazione proattiva").closest("li")).toHaveTextContent(
        "Attiva (verrà fermata)",
      );
    });

    expect(within(dialog).getByRole("note")).toHaveTextContent(/1 canale attivo verrà spento in modo persistente/);

    await user.click(cancelBtn);
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(killSpy).not.toHaveBeenCalled();
  });

  it("calls api.kill() and closes only when confirmed", async () => {
    const api = new MockTransport();
    const killSpy = vi.spyOn(api, "kill");
    const onClose = vi.fn();

    const { user } = renderIn(<KillSwitchDialog onClose={onClose} />, api);

    const dialog = screen.getByRole("dialog", { name: "Attivare il kill switch?" });
    await user.click(within(dialog).getByRole("button", { name: "Ferma tutto" }));

    await waitFor(() => expect(killSpy).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
  });
});
