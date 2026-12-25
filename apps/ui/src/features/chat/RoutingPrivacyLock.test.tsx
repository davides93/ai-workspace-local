import { screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { MockTransport } from "../../shared/api/mock";
import { renderApp } from "../../test-utils/render";

describe("Solo locale derived routing ceiling across MoreSheet, ConversationOptions, and ChatHeader", () => {
  it("clamps MoreSheet, ConversationOptions, and ChatHeader when privacy.allow_cloud_models is false, and restores saved routing.mode when turned off", async () => {
    const api = new MockTransport();
    await api.setConfig("global", "routing.mode", "hybrid_auto");
    await api.setConfig("global", "privacy.allow_cloud_models", false);
    await api.setConfig("global", "search.provider", "off");
    await api.setConfig("global", "update.auto_check", false);

    const { user } = await renderApp({ route: "/chat/ses_pdf", mode: "simple", api });

    // While privacy.allow_cloud_models is false, ChatHeader hides the hybrid routing pill and shows the Local destination badge.
    expect(screen.queryByTestId("chat-routing-pill")).toBeNull();
    const initialMeta = screen.getByRole("list", { name: "Come lavora questa sessione" });
    expect(within(initialMeta).getByText("Locale")).toBeInTheDocument();
    expect(within(initialMeta).queryByText("Ibrido")).toBeNull();

    // Open ConversationOptions: privacy-lock notice is shown and hybrid options are disabled.
    const meta = screen.getByRole("list", { name: "Come lavora questa sessione" });
    await user.click(within(meta).getByRole("button", { name: /^Opzioni della conversazione/ }));
    const options = await screen.findByRole("dialog", { name: "Opzioni della conversazione" });
    expect(await within(options).findByTestId("conv-routing-privacy-notice")).toBeInTheDocument();
    const convSelect = within(options).getByRole("combobox", { name: "Routing modelli cloud" }) as HTMLSelectElement;
    const askOpt = within(convSelect).getByRole("option", { name: "Chiedi prima" }) as HTMLOptionElement;
    const autoOpt = within(convSelect).getByRole("option", { name: "Automatico" }) as HTMLOptionElement;
    expect(askOpt.disabled).toBe(true);
    expect(autoOpt.disabled).toBe(true);

    // Persisted routing.mode was NOT overwritten.
    const cfgWhileLocked = await api.config();
    expect(cfgWhileLocked.effective["privacy.allow_cloud_models"]).toBe(false);
    expect(cfgWhileLocked.effective["routing.mode"]).toBe("hybrid_auto");

    // Clicking the Privacy and control link inside the notice closes ConversationOptions and opens MoreSheet.
    await user.click(within(options).getByRole("button", { name: "Privacy e controllo" }));
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Opzioni della conversazione" })).toBeNull());

    // MoreSheet shows routing locked to local-only, hybrid segments disabled, and privacy notice shown.
    const more = await screen.findByRole("dialog", { name: "Altro" });
    const routingSection = within(more).getByTestId("more-routing-section");
    expect(within(routingSection).getByTestId("more-routing-privacy-notice")).toBeInTheDocument();
    expect(within(routingSection).getByRole("button", { name: "Solo sul dispositivo" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    expect(within(routingSection).getByRole("button", { name: "Chiedi prima" })).toBeDisabled();
    expect(within(routingSection).getByRole("button", { name: "Automatico" })).toBeDisabled();

    // Turning Strict offline mode off re-enables cloud models and restores hybrid_auto without extra edits.
    await user.click(within(more).getByRole("switch", { name: "Modalità offline rigorosa" }));
    await waitFor(() => {
      expect(within(routingSection).queryByTestId("more-routing-privacy-notice")).toBeNull();
      expect(within(routingSection).getByRole("button", { name: "Automatico" })).toHaveAttribute(
        "aria-pressed",
        "true",
      );
      expect(within(routingSection).getByRole("button", { name: "Automatico" })).toBeEnabled();
    });

    // Close MoreSheet: ChatHeader restores the hybrid routing pill and shows the neutral Hybrid destination badge.
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Altro" })).toBeNull());
    expect(await screen.findByTestId("chat-routing-pill")).toBeInTheDocument();
    const updatedMeta = screen.getByRole("list", { name: "Come lavora questa sessione" });
    expect(within(updatedMeta).getByText("Ibrido")).toBeInTheDocument();
    expect(within(updatedMeta).queryByText("Locale")).toBeNull();
  });
});
