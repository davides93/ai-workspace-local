import { screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { renderApp } from "../../../test-utils/render";

describe("BriefingPanel", () => {
  it("links the background tasks overview directly to #/inbox/tasks in Developer mode", async () => {
    await renderApp({ route: "/", mode: "developer" });
    const taskLink = await screen.findByRole("link", { name: "Guarda i lavori" });
    expect(taskLink).toHaveAttribute("href", "#/inbox/tasks");
  });
});
