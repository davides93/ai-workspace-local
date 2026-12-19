import { screen, waitFor } from "@testing-library/react";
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
});
