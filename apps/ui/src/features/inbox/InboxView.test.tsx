import { screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { renderApp } from "../../test-utils/render";

describe("InboxView automation hub", () => {
  it("shows the shared automation safety bar and scheduled routines alongside tasks", async () => {
    await renderApp({ route: "/inbox", mode: "developer" });
    const bar = await screen.findByRole("status", { name: "Sicurezza in background" });
    expect(within(bar).getByText("Attiva")).toBeInTheDocument();
    expect(within(bar).getByText("Orario di silenzio spento")).toBeInTheDocument();
    expect(within(bar).getByText("Collegato")).toBeInTheDocument();
    expect(within(bar).getByText(/Budget giornaliero/)).toBeInTheDocument();

    const routines = await screen.findByRole("region", { name: "Routine programmate" });
    expect(within(routines).getByText("Routine programmate")).toBeInTheDocument();
    expect(within(routines).getByText("In pausa")).toBeInTheDocument();
    expect(within(routines).getByRole("button", { name: "Riprendi" })).toBeInTheDocument();
    expect(within(routines).getByRole("button", { name: "Annulla" })).toBeInTheDocument();
  });

  it("resumes a paused workflow run from ScheduledRoutinesPanel", async () => {
    const { user, api } = await renderApp({ route: "/inbox", mode: "developer" });
    const resumeSpy = vi.spyOn(api, "resumeWorkflowRun");
    const routines = await screen.findByRole("region", { name: "Routine programmate" });
    await user.click(within(routines).getByRole("button", { name: "Riprendi" }));
    await waitFor(() => expect(resumeSpy).toHaveBeenCalledWith("wfr_paused_digest", undefined));
    await waitFor(() => expect(within(routines).queryByRole("button", { name: "Riprendi" })).toBeNull());
  });

  it("reflects the emergency kill switch in the safety bar and scheduled routines", async () => {
    const { api, unmount } = await renderApp({ route: "/inbox", mode: "developer" });
    await screen.findByRole("status", { name: "Sicurezza in background" });
    await api.kill();
    unmount();
    await renderApp({ route: "/inbox", mode: "developer", api });
    const bar = await screen.findByRole("status", { name: "Sicurezza in background" });
    expect(within(bar).getByText(/Fermata dal pulsante di emergenza/)).toBeInTheDocument();
  });
});
