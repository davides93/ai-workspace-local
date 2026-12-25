import { screen, waitFor } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { MockTransport } from "../../shared/api/mock";
import { renderApp } from "../../test-utils/render";

describe("Pending action buttons across Workflows, Documents, and Chat", () => {
  it("shows pending spinner, aria-busy, and Running label on WorkflowEditor Run now button", async () => {
    const api = new MockTransport();
    const wfs = await api.workflows();
    const target = wfs.find((w) => Object.keys(w.inputs).length === 0) ?? wfs[0];
    if (Object.keys(target.inputs).length > 0) {
      target.inputs = {};
      await api.saveWorkflow(target);
    }
    const origRun = api.runWorkflow.bind(api);
    let release!: () => void;
    api.runWorkflow = (id, inputs, opts) =>
      new Promise((resolve) => {
        release = () => void origRun(id, inputs, opts).then(resolve);
      });

    const { user } = await renderApp({ route: `/workflows/${encodeURIComponent(target.id)}`, mode: "developer", api });
    const btn = await screen.findByRole("button", { name: "Esegui ora" });
    await user.click(btn);

    const busyBtn = await screen.findByRole("button", { name: "In esecuzione…" });
    expect(busyBtn).toBeDisabled();
    expect(busyBtn).toHaveAttribute("aria-busy", "true");
    expect(busyBtn.querySelector(".btn-spinner")).not.toBeNull();

    release();
    await waitFor(() => expect(busyBtn).not.toHaveAttribute("aria-busy"));
  });

  it("shows pending spinner and aria-busy on Add folder and Reindex buttons in Documents", async () => {
    const api = new MockTransport();
    const origAddFolder = api.addKbWatchedFolder.bind(api);
    const origReindex = api.reindexKbCollection.bind(api);
    let releaseAdd!: () => void;
    let releaseReindex!: () => void;
    api.addKbWatchedFolder = (collectionId, body) =>
      new Promise((resolve) => {
        releaseAdd = () => void origAddFolder(collectionId, body).then(resolve);
      });
    api.reindexKbCollection = (collectionId) =>
      new Promise((resolve) => {
        releaseReindex = () => void origReindex(collectionId).then(resolve);
      });

    const { user } = await renderApp({ route: "/documents", mode: "developer", api });
    const reindexBtn = await screen.findByRole("button", { name: "Reindicizza" });
    await user.click(reindexBtn);
    await waitFor(() => expect(reindexBtn).toHaveAttribute("aria-busy", "true"));
    expect(reindexBtn).toBeDisabled();
    expect(reindexBtn.querySelector(".btn-spinner")).not.toBeNull();
    releaseReindex();
    await waitFor(() => expect(reindexBtn).not.toHaveAttribute("aria-busy"));

    const pathInput = screen.getByLabelText(/Percorso della cartella/i);
    await user.type(pathInput, "/tmp/docs");
    const addBtn = screen.getByRole("button", { name: "Aggiungi cartella" });
    await user.click(addBtn);

    await waitFor(() => expect(addBtn).toHaveAttribute("aria-busy", "true"));
    expect(addBtn).toBeDisabled();
    expect(addBtn.querySelector(".btn-spinner")).not.toBeNull();
    releaseAdd();
    await waitFor(() => expect(addBtn).not.toHaveAttribute("aria-busy"));
  });

  it("shows pending spinner and aria-busy on New session button in Chat", async () => {
    const api = new MockTransport();
    const origCreate = api.createSession.bind(api);
    let releaseCreate!: () => void;
    api.createSession = (input) =>
      new Promise((resolve) => {
        releaseCreate = () => void origCreate(input).then(resolve);
      });

    const { user } = await renderApp({ route: "/chat", mode: "developer", api });
    const newBtn = await screen.findByRole("button", { name: "Nuova" });
    await user.click(newBtn);

    await waitFor(() => expect(newBtn).toHaveAttribute("aria-busy", "true"));
    expect(newBtn).toBeDisabled();
    expect(newBtn.querySelector(".btn-spinner")).not.toBeNull();

    releaseCreate();
    await waitFor(() => expect(newBtn).not.toHaveAttribute("aria-busy"));
  });
});
