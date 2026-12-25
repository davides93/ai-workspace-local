import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { MockTransport } from "../../shared/api/mock";
import { renderApp } from "../../test-utils/render";

describe("Workflows view", () => {
  it("closes confirmDelete and clears del.error when switching workflows", async () => {
    const api = new MockTransport();
    vi.spyOn(api, "deleteWorkflow").mockRejectedValueOnce(new Error("Impossibile eliminare il workflow"));

    const { user } = await renderApp({ route: "/workflows/ordine-ricevuto", mode: "developer", api });

    // Open delete confirmation dialog and trigger a failure.
    await user.click(screen.getByRole("button", { name: "Elimina" }));
    const dialog = await screen.findByRole("dialog");
    await user.click(within(dialog).getByRole("button", { name: "Elimina" }));
    await waitFor(() =>
      expect(within(dialog).getByRole("alert")).toHaveTextContent("Impossibile eliminare il workflow"),
    );

    // Navigate to another workflow without manually closing the dialog.
    location.hash = "#/workflows/inbox-digest";
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());

    // Reopen delete dialog on the new workflow and verify no stale error alert appears.
    await user.click(screen.getByRole("button", { name: "Elimina" }));
    const nextDialog = await screen.findByRole("dialog");
    expect(within(nextDialog).queryByRole("alert")).toBeNull();
  });

  it("closes runDialog when switching workflows", async () => {
    const { user } = await renderApp({ route: "/workflows/inbox-digest", mode: "developer" });

    // inbox-digest has inputs, so clicking Run opens RunDialog.
    await user.click(screen.getByRole("button", { name: "Esegui ora" }));
    expect(await screen.findByRole("dialog")).toBeInTheDocument();

    // Switching workflows remounts WorkflowEditor and closes RunDialog.
    location.hash = "#/workflows/price-watch";
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("preserves the one-time webhook secret after creating a new webhook workflow and redirecting", async () => {
    const api = new MockTransport();
    const saveSpy = vi.spyOn(api, "saveWorkflow");

    const { user } = await renderApp({ route: "/workflows/new", mode: "developer", api });

    const nameInput = document.getElementById("wf-name") as HTMLInputElement;
    fireEvent.change(nameInput, { target: { value: "Nuovo Webhook Test" } });

    // Select Webhook trigger kind.
    const triggerSelect = document.getElementById("wf-trigger") as HTMLSelectElement;
    fireEvent.change(triggerSelect, { target: { value: "webhook" } });

    // Fill the first step's prompt so the draft is valid.
    const promptInput = document.querySelector<HTMLTextAreaElement>('textarea[id$="-prompt"]')!;
    expect(promptInput).not.toBeNull();
    fireEvent.change(promptInput, { target: { value: "Elabora il payload del webhook" } });

    // Create the workflow.
    const createBtn = await screen.findByRole("button", { name: "Crea workflow" });
    expect(createBtn).toBeEnabled();
    await user.click(createBtn);

    await waitFor(() => expect(location.hash).toBe("#/workflows/nuovo-webhook-test"));
    expect(saveSpy).toHaveBeenCalledTimes(1);
    const created = await saveSpy.mock.results[0].value;
    const generatedSecret = created.trigger.kind === "webhook" ? created.trigger.secret : "";
    expect(generatedSecret).toBeTruthy();

    // The one-time secret must still be revealable on the redirected workflow detail page (not replaced by disabled SECRET_MASK).
    const revealBtn = await screen.findByRole("button", { name: "Mostra" });
    await user.click(revealBtn);
    await waitFor(() => expect(screen.getByDisplayValue(generatedSecret)).toBeInTheDocument());
  });
});
