import { screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { renderApp } from "../../../test-utils/render";

// On a computer the developer interface has no "More" sheet: this is the only way to the container check.
describe("Sandbox panel", () => {
  it("opens the container check", async () => {
    const { user } = await renderApp({ route: "/security/sandbox", mode: "developer" });
    await user.click(await screen.findByRole("button", { name: "Controlla Docker" }));
    expect(await screen.findByRole("dialog", { name: "Un computer per i tuoi agenti" })).toBeInTheDocument();
  });
});
