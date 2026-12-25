import { screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { MockTransport } from "../../shared/api/mock";
import { renderApp } from "../../test-utils/render";

describe("Pending action buttons across Workflows, Documents, and Chat", () => {
  it("shows pending spinner, aria-busy, aria-disabled, retains focus, and suppresses repeat clicks on WorkflowEditor Run now button", async () => {
    const api = new MockTransport();
    const wfs = await api.workflows();
    const target = wfs.find((w) => Object.keys(w.inputs).length === 0) ?? wfs[0];
    if (Object.keys(target.inputs).length > 0) {
      target.inputs = {};
      await api.saveWorkflow(target);
    }
    const origRun = api.runWorkflow.bind(api);
    let release!: () => void;
    const runSpy = vi.fn(
      (...args: Parameters<typeof origRun>) =>
        new Promise<Awaited<ReturnType<typeof origRun>>>((resolve) => {
          release = () => void origRun(...args).then(resolve);
        }),
    );
    api.runWorkflow = runSpy;

    const { user } = await renderApp({ route: `/workflows/${encodeURIComponent(target.id)}`, mode: "developer", api });
    const btn = await screen.findByRole("button", { name: "Esegui ora" });
    await user.click(btn);

    const busyBtn = await screen.findByRole("button", { name: "In esecuzione…" });
    expect(busyBtn).not.toBeDisabled();
    expect(busyBtn).toHaveAttribute("aria-disabled", "true");
    expect(busyBtn).toHaveAttribute("aria-busy", "true");
    expect(busyBtn).toHaveFocus();
    expect(busyBtn.querySelector(".btn-spinner")).not.toBeNull();

    await user.click(busyBtn);
    await user.keyboard("{Enter}");
    expect(runSpy).toHaveBeenCalledTimes(1);

    release();
    await waitFor(() => expect(busyBtn).not.toHaveAttribute("aria-busy"));
    expect(busyBtn).not.toHaveAttribute("aria-disabled");
  });

  it("shows pending spinner, aria-busy, aria-disabled, and retains focus on Add folder and Reindex buttons in Documents", async () => {
    const api = new MockTransport();
    const origAddFolder = api.addKbWatchedFolder.bind(api);
    const origReindex = api.reindexKbCollection.bind(api);
    let releaseAdd!: () => void;
    let releaseReindex!: () => void;
    const addFolderSpy = vi.fn(
      (...args: Parameters<typeof origAddFolder>) =>
        new Promise<Awaited<ReturnType<typeof origAddFolder>>>((resolve) => {
          releaseAdd = () => void origAddFolder(...args).then(resolve);
        }),
    );
    const reindexSpy = vi.fn(
      (collectionId: string) =>
        new Promise<Awaited<ReturnType<typeof origReindex>>>((resolve) => {
          releaseReindex = () => void origReindex(collectionId).then(resolve);
        }),
    );
    api.addKbWatchedFolder = addFolderSpy;
    api.reindexKbCollection = reindexSpy;

    const { user } = await renderApp({ route: "/documents", mode: "developer", api });
    const reindexBtn = await screen.findByRole("button", { name: "Reindicizza" });
    await user.click(reindexBtn);
    await waitFor(() => expect(reindexBtn).toHaveAttribute("aria-busy", "true"));
    expect(reindexBtn).not.toBeDisabled();
    expect(reindexBtn).toHaveAttribute("aria-disabled", "true");
    expect(reindexBtn).toHaveFocus();
    expect(reindexBtn.querySelector(".btn-spinner")).not.toBeNull();
    await user.click(reindexBtn);
    expect(reindexSpy).toHaveBeenCalledTimes(1);
    releaseReindex();
    await waitFor(() => expect(reindexBtn).not.toHaveAttribute("aria-busy"));

    const pathInput = screen.getByLabelText(/Percorso della cartella/i);
    await user.type(pathInput, "/tmp/docs");
    const addBtn = screen.getByRole("button", { name: "Aggiungi cartella" });
    await user.click(addBtn);

    await waitFor(() => expect(addBtn).toHaveAttribute("aria-busy", "true"));
    expect(addBtn).not.toBeDisabled();
    expect(addBtn).toHaveAttribute("aria-disabled", "true");
    expect(addBtn).toHaveFocus();
    expect(addBtn.querySelector(".btn-spinner")).not.toBeNull();
    await user.click(addBtn);
    await user.keyboard("{Enter}");
    expect(addFolderSpy).toHaveBeenCalledTimes(1);
    releaseAdd();
    await waitFor(() => expect(addBtn).not.toHaveAttribute("aria-busy"));
  });

  it("shows pending spinner, aria-busy, aria-disabled, and retains focus on New session button in Chat", async () => {
    const api = new MockTransport();
    const origCreate = api.createSession.bind(api);
    let releaseCreate!: () => void;
    const createSpy = vi.fn(
      (input: Parameters<typeof origCreate>[0]) =>
        new Promise<Awaited<ReturnType<typeof origCreate>>>((resolve) => {
          releaseCreate = () => void origCreate(input).then(resolve);
        }),
    );
    api.createSession = createSpy;

    const { user } = await renderApp({ route: "/chat", mode: "developer", api });
    const newBtn = await screen.findByRole("button", { name: "Nuova" });
    await user.click(newBtn);

    await waitFor(() => expect(newBtn).toHaveAttribute("aria-busy", "true"));
    expect(newBtn).not.toBeDisabled();
    expect(newBtn).toHaveAttribute("aria-disabled", "true");
    expect(newBtn).toHaveFocus();
    expect(newBtn.querySelector(".btn-spinner")).not.toBeNull();

    await user.click(newBtn);
    expect(createSpy).toHaveBeenCalledTimes(1);

    releaseCreate();
    await waitFor(() => expect(newBtn).not.toHaveAttribute("aria-busy"));
    expect(newBtn).not.toHaveAttribute("aria-disabled");
  });
});
