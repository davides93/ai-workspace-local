import { screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { t } from "../../shared/i18n";
import { renderIn } from "../../test-utils/render";
import { CollaboratorsSheet } from "./CollaboratorsSheet";

describe("CollaboratorsSheet", () => {
  it("renders the intro copy once, shows the automation safety bar and scheduled routines, and closes on Open chat", async () => {
    const onClose = vi.fn();
    const { user, api } = renderIn(<CollaboratorsSheet onClose={onClose} />);
    const cancelSpy = vi.spyOn(api, "cancelWorkflowRun");

    // Regression: intro paragraph must only appear once, and sheet title matches the unified Background tasks label.
    expect(await screen.findByRole("dialog", { name: t("collab.title") })).toBeInTheDocument();
    const intros = await screen.findAllByText(t("collab.intro"));
    expect(intros).toHaveLength(1);

    // Shared automation status and scheduled routines are shown inside the sheet.
    const bar = await screen.findByRole("region", { name: "Sicurezza in background" });
    expect(within(bar).getByText("Attiva")).toBeInTheDocument();

    const routines = await screen.findByRole("region", { name: "Routine programmate" });
    expect(within(routines).getByText("Routine programmate")).toBeInTheDocument();

    // Cancelling a paused workflow run opens a confirmation dialog before calling the API.
    await user.click(within(routines).getByRole("button", { name: "Annulla" }));
    expect(cancelSpy).not.toHaveBeenCalled();
    const confirmDialog = await screen.findByRole("dialog", { name: t("inbox.routines_cancel_title") });
    await user.click(within(confirmDialog).getByRole("button", { name: t("inbox.routines_cancel_confirm") }));
    await waitFor(() => expect(cancelSpy).toHaveBeenCalledWith("wfr_paused_digest"));

    // Clicking "Apri la chat" on a task card invokes onClose so the modal dismisses.
    const openChatLinks = await screen.findAllByRole("link", { name: "Apri la chat" });
    expect(openChatLinks.length).toBeGreaterThan(0);
    await user.click(openChatLinks[0]);
    await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
  });
});
