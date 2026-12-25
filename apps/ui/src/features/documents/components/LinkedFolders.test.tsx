import { screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { MockTransport } from "../../../shared/api/mock";
import { renderApp } from "../../../test-utils/render";

describe("LinkedFolders in Documents", () => {
  it("renders linked folders in Developer mode and lets the user toggle auto-sync, change cadence, add, sync, and unlink", async () => {
    const api = new MockTransport();
    const { user } = await renderApp({ route: "/documents", mode: "developer", api });

    expect(await screen.findByRole("heading", { name: "Cartelle collegate" })).toBeInTheDocument();
    expect(await screen.findByText("/home/name/Documents/Casa")).toBeInTheDocument();

    const toggle = screen.getByRole("switch", {
      name: /Sincronizzazione automatica per \/home\/name\/Documents\/Casa/i,
    });
    expect(toggle).toHaveAttribute("aria-checked", "true");
    await user.click(toggle);
    await waitFor(() => expect(toggle).toHaveAttribute("aria-checked", "false"));

    const cadence = screen.getByLabelText(/Frequenza di sincronizzazione per \/home\/name\/Documents\/Casa/i);
    expect(cadence).toHaveValue("manual");
    await user.selectOptions(cadence, "900");
    await waitFor(() => expect(cadence).toHaveValue("900"));
    await waitFor(() => expect(toggle).toHaveAttribute("aria-checked", "true"));

    const input = screen.getByLabelText("Percorso della cartella");
    await user.type(input, "/home/name/Notes");
    await user.click(screen.getByRole("button", { name: "Aggiungi cartella" }));
    expect(await screen.findByText("/home/name/Notes")).toBeInTheDocument();

    const unlinkBtn = screen.getByRole("button", { name: /Scollega \/home\/name\/Notes/i });
    await user.click(unlinkBtn);
    await user.click(await screen.findByRole("button", { name: "Scollega" }));
    await waitFor(() => expect(screen.queryByText("/home/name/Notes")).not.toBeInTheDocument());
  });

  it("exposes linked folders inside Simple mode DocumentsDrawer", async () => {
    const api = new MockTransport();
    const { user } = await renderApp({ route: "/chat/ses_pdf", mode: "simple", api });

    await user.click(screen.getByRole("button", { name: "Allega documenti" }));
    const popover = await screen.findByRole("dialog", { name: "Scegli una raccolta" });
    await user.click(within(popover).getByRole("button", { name: "Gestisci documenti" }));

    const drawer = await screen.findByRole("dialog", { name: "Documenti" });
    expect(await within(drawer).findByRole("heading", { name: "Cartelle collegate" })).toBeInTheDocument();
    expect(await within(drawer).findByText("/home/name/Documents/Casa")).toBeInTheDocument();
    expect(within(drawer).getByLabelText("Percorso della cartella")).toBeInTheDocument();
  });

  it("renders linked folders as read-only when connected from a remote device (local: false)", async () => {
    const api = new MockTransport();
    const origStatus = api.kbStatus.bind(api);
    api.kbStatus = async () => ({ ...(await origStatus()), local: false });

    await renderApp({ route: "/documents", mode: "developer", api });

    expect(await screen.findByText("/home/name/Documents/Casa")).toBeInTheDocument();
    expect(screen.getByText(/sola lettura/i)).toBeInTheDocument();
    expect(screen.queryByLabelText("Percorso della cartella")).not.toBeInTheDocument();
    expect(
      screen.getByRole("switch", { name: /Sincronizzazione automatica per \/home\/name\/Documents\/Casa/i }),
    ).toBeDisabled();
    expect(screen.getByRole("button", { name: "Sincronizza ora" })).toBeDisabled();
    expect(screen.getByRole("button", { name: /Scollega \/home\/name\/Documents\/Casa/i })).toBeDisabled();
  });
});
