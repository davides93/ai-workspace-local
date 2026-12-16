import { screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { MockTransport } from "../../shared/api/mock";
import { renderApp } from "../../test-utils/render";

describe("Solo locale derived routing ceiling across MoreSheet, ConversationOptions, and ChatHeader", () => {
  it("clamps MoreSheet, ConversationOptions, and ChatHeader when Solo locale turns on, and restores saved routing.mode when turned off", async () => {
    const api = new MockTransport();
    await api.setConfig("global", "routing.mode", "hybrid_auto");
    await api.setConfig("global", "privacy.allow_cloud_models", true);

    const { user } = await renderApp({ route: "/chat/ses_pdf", mode: "simple", api });

    // Initially hybrid_auto is active: ChatHeader shows the hybrid routing pill.
    expect(await screen.findByTestId("chat-routing-pill")).toBeInTheDocument();

    // Open ConversationOptions and turn Solo locale on via PrivacyPanel.
    const meta = screen.getByRole("list", { name: "Come lavora questa sessione" });
    await user.click(within(meta).getByRole("button", { name: /^Opzioni della conversazione/ }));
    const options = await screen.findByRole("dialog", { name: "Opzioni della conversazione" });
    const privacyToggle = within(options).getByRole("switch", { name: "Solo locale" });
    await user.click(privacyToggle);

    // ConversationOptions immediately shows the privacy-lock notice and disables hybrid options.
    expect(await within(options).findByTestId("conv-routing-privacy-notice")).toBeInTheDocument();
    const convSelect = within(options).getByRole("combobox", { name: "Routing ibrido" }) as HTMLSelectElement;
    const askOpt = within(convSelect).getByRole("option", { name: "Chiedi prima del cloud" }) as HTMLOptionElement;
    const autoOpt = within(convSelect).getByRole("option", { name: "Ibrido automatico" }) as HTMLOptionElement;
    expect(askOpt.disabled).toBe(true);
    expect(autoOpt.disabled).toBe(true);

    // Persisted routing.mode was NOT overwritten by Solo locale.
    const cfgWhileLocked = await api.config();
    expect(cfgWhileLocked.effective["privacy.allow_cloud_models"]).toBe(false);
    expect(cfgWhileLocked.effective["routing.mode"]).toBe("hybrid_auto");

    // Close ConversationOptions: ChatHeader hides the hybrid routing pill while clamped.
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Opzioni della conversazione" })).toBeNull());
    expect(screen.queryByTestId("chat-routing-pill")).toBeNull();

    // Open MoreSheet: Hybrid routing is locked to Local only, hybrid segments disabled, privacy notice shown.
    const sidebar = screen.getByRole("navigation", { name: "Elenco delle sessioni" }).closest("aside")!;
    await user.click(within(sidebar).getByRole("button", { name: "Altro" }));
    const more = await screen.findByRole("dialog", { name: "Altro" });
    const routingSection = within(more).getByTestId("more-routing-section");
    expect(within(routingSection).getByTestId("more-routing-privacy-notice")).toBeInTheDocument();
    expect(within(routingSection).getByRole("button", { name: "Solo locale" })).toHaveAttribute("aria-pressed", "true");
    expect(within(routingSection).getByRole("button", { name: "Chiedi prima del cloud" })).toBeDisabled();
    expect(within(routingSection).getByRole("button", { name: "Ibrido automatico" })).toBeDisabled();

    // Clicking the Privacy and control link inside the notice opens PrivacyPanel in Simple mode.
    await user.click(within(routingSection).getByRole("button", { name: "Privacy e controllo" }));
    const privacySheet = await screen.findByRole("dialog", { name: "Privacy e controllo" });
    await user.click(within(privacySheet).getByRole("switch", { name: "Solo locale" }));

    // Close privacy sheet: MoreSheet immediately restores hybrid_auto without extra edits!
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Privacy e controllo" })).toBeNull());
    await waitFor(() => {
      expect(within(routingSection).queryByTestId("more-routing-privacy-notice")).toBeNull();
      expect(within(routingSection).getByRole("button", { name: "Ibrido automatico" })).toHaveAttribute("aria-pressed", "true");
      expect(within(routingSection).getByRole("button", { name: "Ibrido automatico" })).toBeEnabled();
    });

    // Close MoreSheet: ChatHeader restores the hybrid routing pill.
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Altro" })).toBeNull());
    expect(await screen.findByTestId("chat-routing-pill")).toBeInTheDocument();
  });
});
