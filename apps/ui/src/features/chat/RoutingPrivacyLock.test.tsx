import { screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { MockTransport } from "../../shared/api/mock";
import { renderApp } from "../../test-utils/render";
import { forgetWebSearchChoice, getWebSearchChoice, setWebSearchChoice } from "./model/webSearchChoice";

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
    const more = await screen.findByRole("dialog", { name: "Strumenti rapidi" });
    const routingSection = within(more).getByTestId("more-routing-section");
    const privacyNotice = within(routingSection).getByTestId("more-routing-privacy-notice");
    expect(privacyNotice).toBeInTheDocument();

    // Activating the Simple-mode privacy notice button moves keyboard focus to the privacy panel.
    const noticeLink = within(privacyNotice).getByRole("button", { name: "Privacy e controllo" });
    await user.click(noticeLink);
    expect(document.activeElement).toBe(within(more).getByTestId("privacy-panel"));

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
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Strumenti rapidi" })).toBeNull());
    expect(await screen.findByTestId("chat-routing-pill")).toBeInTheDocument();
    const updatedMeta = screen.getByRole("list", { name: "Come lavora questa sessione" });
    expect(within(updatedMeta).getByText("Ibrido")).toBeInTheDocument();
    expect(within(updatedMeta).queryByText("Locale")).toBeNull();
  });
});

describe("Web search fail-closed privacy lock and branch preservation in ChatView", () => {
  afterEach(() => {
    localStorage.clear();
  });

  it("locks web search to off in Simple and Developer modes under local_only routing even when search.provider is duckduckgo", async () => {
    const api = new MockTransport();
    await api.setConfig("global", "search.provider", "duckduckgo");
    await api.setConfig("global", "routing.mode", "local_only");

    // Simple mode: Composer globe button disabled + ConversationOptions shows locked off & local_only privacy notice.
    const { user, unmount } = await renderApp({ route: "/chat/ses_pdf", mode: "simple", api });
    const globe = await screen.findByRole("button", { name: "Ricerca web: Spenta" });
    expect(globe).toBeDisabled();
    expect(globe).not.toHaveAttribute("aria-pressed");
    expect(globe).toHaveAttribute("title", "Ricerca web disattivata in modalità «Solo locale».");

    const meta = screen.getByRole("list", { name: "Come lavora questa sessione" });
    await user.click(within(meta).getByRole("button", { name: /^Opzioni della conversazione/ }));
    const options = await screen.findByRole("dialog", { name: "Opzioni della conversazione" });
    const select = within(options).getByRole("combobox", { name: "Ricerca web" }) as HTMLSelectElement;
    expect(select).toBeDisabled();
    expect(select).toHaveValue("off");
    expect(within(options).getByTestId("conv-web-search-privacy-notice")).toHaveTextContent("Solo locale");
    unmount();

    // Developer mode: Composer web search select is disabled at "off" with local_only reason.
    await renderApp({ route: "/chat/ses_pdf", mode: "developer", api });
    const devSelect = (await screen.findByRole("combobox", { name: "Ricerca web" })) as HTMLSelectElement;
    expect(devSelect).toBeDisabled();
    expect(devSelect).toHaveValue("off");
    expect(devSelect.closest("label")).toHaveAttribute("title", "Ricerca web disattivata in modalità «Solo locale».");
  });

  it("locks web search to off in Simple and Developer modes under strict privacy even with hybrid routing and duckduckgo", async () => {
    const api = new MockTransport();
    await api.setConfig("global", "search.provider", "duckduckgo");
    await api.setConfig("global", "routing.mode", "hybrid_ask");
    await api.setConfig("global", "privacy.cloud_masking_mode", "strict");

    const { user, unmount } = await renderApp({ route: "/chat/ses_pdf", mode: "simple", api });
    const globe = await screen.findByRole("button", { name: "Ricerca web: Spenta" });
    expect(globe).toBeDisabled();
    expect(globe).not.toHaveAttribute("aria-pressed");
    expect(globe).toHaveAttribute("title", "Ricerca web disattivata in modalità privacy «Rigorosa».");

    const meta = screen.getByRole("list", { name: "Come lavora questa sessione" });
    await user.click(within(meta).getByRole("button", { name: /^Opzioni della conversazione/ }));
    const options = await screen.findByRole("dialog", { name: "Opzioni della conversazione" });
    const select = within(options).getByRole("combobox", { name: "Ricerca web" }) as HTMLSelectElement;
    expect(select).toBeDisabled();
    expect(select).toHaveValue("off");
    expect(within(options).getByTestId("conv-web-search-privacy-notice")).toHaveTextContent("Rigorosa");
    unmount();

    await renderApp({ route: "/chat/ses_pdf", mode: "developer", api });
    const devSelect = (await screen.findByRole("combobox", { name: "Ricerca web" })) as HTMLSelectElement;
    expect(devSelect).toBeDisabled();
    expect(devSelect).toHaveValue("off");
    expect(devSelect.closest("label")).toHaveAttribute(
      "title",
      "Ricerca web disattivata in modalità privacy «Rigorosa».",
    );
  });

  it("preserves an explicit per-chat web_search=off choice when branching via branchFrom", async () => {
    const api = new MockTransport();
    await api.setConfig("global", "search.provider", "duckduckgo");
    await api.setConfig("global", "routing.mode", "hybrid_ask");
    await api.setConfig("global", "privacy.cloud_masking_mode", "mask");
    setWebSearchChoice("ses_pdf", "off");

    const { user } = await renderApp({ route: "/chat/ses_pdf", mode: "developer", api });
    const devSelect = (await screen.findByRole("combobox", { name: "Ricerca web" })) as HTMLSelectElement;
    expect(devSelect).toBeEnabled();
    expect(devSelect).toHaveValue("off");

    // Branch the conversation from a message action (calls branchFrom).
    const branchButtons = await screen.findAllByRole("button", { name: "Crea un branch da questo messaggio" });
    await user.click(branchButtons[0]);

    // Wait for navigation to the child branch and verify its web search choice is still "off".
    await waitFor(async () => {
      const sessions = await api.sessions();
      const child = sessions.find((s) => s.parent_id === "ses_pdf");
      expect(child).toBeDefined();
      expect(getWebSearchChoice(child!.id)).toBe("off");
    });
    const childSelect = (await screen.findByRole("combobox", { name: "Ricerca web" })) as HTMLSelectElement;
    expect(childSelect).toHaveValue("off");
    forgetWebSearchChoice("ses_pdf");
  });
});
