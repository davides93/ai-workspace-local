import { fireEvent, screen, waitFor } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { renderApp } from "../../test-utils/render";

describe("Teams view", () => {
  it("clears schemaError and keeps Save enabled when switching teams after invalid JSON in OutputSection", async () => {
    const { user } = await renderApp({ route: "/teams/revisione", mode: "developer" });

    // Switch OutputSection to JSON mode and enter invalid JSON (does not dirty draft).
    await user.click(screen.getByRole("button", { name: "JSON" }));
    const textarea = document.getElementById("ag-schema") as HTMLTextAreaElement;
    fireEvent.change(textarea, { target: { value: "{invalid json" } });
    expect(textarea).toHaveAttribute("aria-invalid", "true");

    // Switch to another team.
    await user.click(screen.getByRole("link", { name: /Ricerca e sintesi/ }));
    await waitFor(() => expect(location.hash).toBe("#/teams/ricerca"));

    // Edit description to activate SaveBar and verify Save is not locked by stale schemaError.
    const descInput = document.getElementById("tm-desc") as HTMLTextAreaElement;
    fireEvent.change(descInput, { target: { value: "Nuova descrizione team" } });

    const saveBtn = await screen.findByRole("button", { name: "Salva" });
    expect(saveBtn).toBeEnabled();
  });
});
