import { describe, expect, it } from "vitest";
import { MockTransport } from "../../shared/api/mock";
import type { ChannelInfo } from "../../shared/api/types";
import { renderIn, screen, within } from "../../test-utils/render";
import { ChannelsView } from "./ChannelsView";

const SAMPLE_CHANNEL: ChannelInfo = {
  id: "chn_1",
  kind: "telegram",
  name: "Telegram personale",
  enabled: false,
  agent_id: "operator",
  mode: "read_only",
  downgraded: false,
  allowed: [],
  briefing: false,
  settings: {},
  secrets: {},
  status: { state: "off", detail: "", handled: 0, ignored: 0, conversations: 0 },
};

describe("ChannelsView and ChannelCard keyboard focus", () => {
  it("moves focus into AddChannel on open and restores focus to the trigger button on cancel", async () => {
    const api = new MockTransport();
    api.channels = async () => [SAMPLE_CHANNEL];

    const { user } = renderIn(<ChannelsView />, api);
    const addBtn = await screen.findByRole("button", { name: "Aggiungi un canale" });
    addBtn.focus();
    await user.keyboard("{Enter}");

    // Focus moved inside the newly mounted AddChannel panel (first Segmented option)
    const telegramOpt = screen.getByRole("button", { name: "Telegram" });
    expect(document.activeElement).toBe(telegramOpt);

    // Closing AddChannel returns focus to the trigger button
    await user.click(screen.getByRole("button", { name: "Annulla" }));
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Aggiungi un canale" }));
  });

  it("moves focus to inline delete confirmation and restores focus to Delete on cancel", async () => {
    const api = new MockTransport();
    api.channels = async () => [SAMPLE_CHANNEL];

    const { user } = renderIn(<ChannelsView />, api);
    const card = await screen.findByRole("article", { name: /Telegram personale/ });
    const deleteBtn = within(card).getByRole("button", { name: "Elimina" });
    deleteBtn.focus();
    await user.keyboard("{Enter}");

    const confirmBtn = within(card).getByRole("button", { name: "Sì, elimina" });
    expect(document.activeElement).toBe(confirmBtn);

    await user.click(within(card).getByRole("button", { name: "Annulla" }));
    expect(document.activeElement).toBe(within(card).getByRole("button", { name: "Elimina" }));
  });
});
