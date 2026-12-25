import { screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { ApiError } from "../../../shared/api/http";
import { MockTransport } from "../../../shared/api/mock";
import * as platform from "../../../shared/lib/platform";
import { renderApp } from "../../../test-utils/render";

describe("ProfilesPanel", () => {
  it("links Models hint to /models/installed so Apple mobile users open Installed", async () => {
    const spy = vi.spyOn(platform, "isApplePhoneOrTablet").mockReturnValue(true);
    try {
      const { user } = await renderApp({ route: "/models/profiles", mode: "developer" });
      const panel = await screen.findByRole("tabpanel");
      const link = within(panel).getByRole("link", { name: "Modelli" });
      expect(link).toHaveAttribute("href", "#/models/installed");
      await user.click(link);
      await waitFor(() => expect(location.hash).toBe("#/models/installed"));
      expect(screen.getByRole("tab", { name: /^Disponibili qui/ })).toHaveAttribute("aria-selected", "true");
    } finally {
      spy.mockRestore();
    }
  });

  it("opens a loading dialog shell immediately when New profile is clicked while runtimes are pending", async () => {
    const api = new MockTransport();
    let resolveRuntimes!: (v: Awaited<ReturnType<MockTransport["runtimes"]>>) => void;
    const baseRuntimes = api.runtimes.bind(api);
    api.runtimes = () =>
      new Promise((resolve) => {
        resolveRuntimes = resolve;
      });

    const { user } = await renderApp({ route: "/models/profiles", mode: "developer", api });
    await user.click(await screen.findByRole("button", { name: "Nuovo profilo" }));

    const dialog = await screen.findByRole("dialog", { name: "Nuovo profilo di inferenza" });
    expect(within(dialog).getByRole("status")).toBeInTheDocument();

    resolveRuntimes(await baseRuntimes());
    expect(await screen.findByLabelText("Nome")).toBeInTheDocument();
  });

  it("opens an error dialog with a working Retry button when models fail to load", async () => {
    const api = new MockTransport();
    const baseModels = api.models.bind(api);
    let attempts = 0;
    api.models = async () => {
      attempts += 1;
      if (attempts === 1) throw new ApiError(400, "models boom");
      return baseModels();
    };

    const { user } = await renderApp({ route: "/models/profiles", mode: "developer", api });
    const editButtons = await screen.findAllByRole("button", { name: /^Modifica il profilo/ });
    await user.click(editButtons[0]);

    const dialog = await screen.findByRole("dialog");
    expect(await within(dialog).findByText(/models boom/)).toBeInTheDocument();
    await user.click(within(dialog).getByRole("button", { name: "Riprova" }));

    expect(await screen.findByLabelText("Nome")).toBeInTheDocument();
    expect(attempts).toBeGreaterThanOrEqual(2);
  });
});
