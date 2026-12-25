import { fireEvent, screen, waitFor } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { renderApp } from "../../test-utils/render";

describe("Agents view", () => {
  it("renders the agents workspace without a duplicate Profiles tab bar and links to /models/profiles", async () => {
    await renderApp({ route: "/agents", mode: "developer" });
    expect(screen.getByRole("heading", { name: "Agenti", level: 1 })).toBeInTheDocument();
    expect(screen.queryByRole("tablist")).toBeNull();
    const profileLinks = screen.getAllByRole("link", { name: /Profili di inferenza/ });
    expect(profileLinks.length).toBeGreaterThanOrEqual(1);
    expect(profileLinks[0]).toHaveAttribute("href", "#/models/profiles");
  });

  it("redirects legacy #/agents?tab=profiles to #/models/profiles", async () => {
    await renderApp({ route: "/agents?tab=profiles", mode: "developer" });
    await waitFor(() => expect(location.hash).toBe("#/models/profiles"));
    expect(screen.getByRole("heading", { name: "Modelli", level: 1 })).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: "Profili" })).toHaveAttribute("aria-selected", "true");
  });

  it("clears schemaError and keeps Save enabled when switching agents after invalid JSON in OutputSection", async () => {
    const { user } = await renderApp({ route: "/agents/coder", mode: "developer" });

    // Switch OutputSection to JSON mode and type invalid JSON (does not dirty draft).
    await user.click(screen.getByRole("button", { name: "JSON" }));
    const textarea = document.getElementById("ag-schema") as HTMLTextAreaElement;
    fireEvent.change(textarea, { target: { value: "{invalid json" } });
    expect(textarea).toHaveAttribute("aria-invalid", "true");

    // Switch to another agent via the list.
    const plannerLink = screen.getByRole("link", { name: /Pianificatore/ });
    await user.click(plannerLink);
    await waitFor(() => expect(location.hash).toBe("#/agents/planner"));

    // Modify a field on the newly selected agent to show SaveBar and confirm Save is enabled.
    const descInput = document.getElementById("ag-desc") as HTMLTextAreaElement;
    fireEvent.change(descInput, { target: { value: "Descrizione aggiornata" } });

    const saveBtn = await screen.findByRole("button", { name: "Salva" });
    expect(saveBtn).toBeEnabled();
  });

  it("still prompts via useUnsavedGuard when leaving a dirty agent", async () => {
    const { user } = await renderApp({ route: "/agents/coder", mode: "developer" });

    const descInput = document.getElementById("ag-desc") as HTMLTextAreaElement;
    fireEvent.change(descInput, { target: { value: "Modifica non salvata" } });

    const plannerLink = screen.getByRole("link", { name: /Pianificatore/ });
    await user.click(plannerLink);

    // Navigation is blocked and the unsaved changes dialog appears.
    expect(await screen.findByRole("dialog")).toBeInTheDocument();
    expect(location.hash).toBe("#/agents/coder");
  });

  it("starts a chat with an assistant from the agent list and from the agent editor", async () => {
    const { user, api } = await renderApp({ route: "/agents/coder", mode: "simple" });
    const startBtn = await screen.findByRole("button", { name: "Avvia chat" });
    await user.click(startBtn);
    await waitFor(() => expect(location.hash).toMatch(/^#\/chat\/ses_/));
    const sessions = await api.sessions();
    expect(sessions[0]?.agent_id).toBe("coder");
  });

  it("starts a chat from the compact launch button in the agent list", async () => {
    const { user, api } = await renderApp({ route: "/agents", mode: "simple" });
    const quickLaunch = await screen.findByRole("button", { name: "Avvia chat con Coder" });
    await user.click(quickLaunch);
    await waitFor(() => expect(location.hash).toMatch(/^#\/chat\/ses_/));
    const sessions = await api.sessions();
    expect(sessions[0]?.agent_id).toBe("coder");
  });
});
