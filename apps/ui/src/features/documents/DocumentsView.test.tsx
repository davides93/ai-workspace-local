import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { MockTransport } from "../../shared/api/mock";
import type { KbCollection, KbDocument, KbSearchResult } from "../../shared/api/types";
import { renderApp, renderIn } from "../../test-utils/render";
import { CollectionList } from "./components/CollectionList";
import { DocumentList } from "./components/DocumentList";
import { DocumentsDrawer } from "./components/DocumentsDrawer";

const COL_A: KbCollection = {
  id: "col-a",
  name: "Archivio A",
  description: "Prima raccolta",
  documents: 1,
  chunks: 2,
  embedded_chunks: 2,
  chunk_size: 1200,
  chunk_overlap: 150,
  top_k: 5,
  min_similarity: 0.25,
  created_at: new Date().toISOString(),
};

const COL_B: KbCollection = {
  id: "col-b",
  name: "Archivio B",
  description: "Seconda raccolta",
  documents: 1,
  chunks: 1,
  embedded_chunks: 1,
  chunk_size: 1200,
  chunk_overlap: 150,
  top_k: 5,
  min_similarity: 0.25,
  created_at: new Date().toISOString(),
};

const DOC_A: KbDocument = {
  id: "doc-a",
  collection_id: "col-a",
  name: "alpha.txt",
  source: "caricato",
  mime: "text/plain",
  size: 120,
  sha256: "a".repeat(64),
  status: "ready",
  chunks: 2,
  embedded_chunks: 2,
  chunk_size: 1200,
  chunk_overlap: 150,
  top_k: 5,
  min_similarity: 0.25,
  created_at: new Date().toISOString(),
};

const DOC_B: KbDocument = {
  id: "doc-b",
  collection_id: "col-b",
  name: "beta.txt",
  source: "caricato",
  mime: "text/plain",
  size: 80,
  sha256: "b".repeat(64),
  status: "ready",
  chunks: 1,
  embedded_chunks: 1,
  chunk_size: 1200,
  chunk_overlap: 150,
  top_k: 5,
  min_similarity: 0.25,
  created_at: new Date().toISOString(),
};

function makeTwoCollectionApi() {
  const api = new MockTransport();
  vi.spyOn(api, "kbCollections").mockResolvedValue([COL_A, COL_B]);
  vi.spyOn(api, "kbDocuments").mockImplementation(async (id) => (id === COL_A.id ? [DOC_A] : [DOC_B]));
  vi.spyOn(api, "kbStatus").mockResolvedValue({ embedding_model: "nomic-embed-text", jobs: [] });
  return api;
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

describe("Documents view and drawer collection switching", () => {
  it("resets search query, hits, rejected notes, and folder path when switching collections in DocumentsView", async () => {
    const api = makeTwoCollectionApi();
    vi.spyOn(api, "kbSearch").mockResolvedValue({
      semantic: true,
      hits: [
        {
          chunk_id: "c1",
          document_id: DOC_A.id,
          document_name: DOC_A.name,
          collection_id: COL_A.id,
          collection_name: COL_A.name,
          part: 1,
          text: "Contenuto di Archivio A",
          score: 0.95,
        },
      ],
    });

    const { user } = await renderApp({ route: "/documents", mode: "developer", api });
    await screen.findByRole("heading", { name: COL_A.name, level: 2 });

    // Trigger search hit, rejected-file note, and folder path input on Collection A.
    const searchInput = screen.getByRole("searchbox", { name: "Cosa cerchi?" });
    await user.type(searchInput, "alpha{Enter}");
    expect(await screen.findByText("Contenuto di Archivio A")).toBeInTheDocument();

    const picker = screen.getByTestId("kb-picker") as HTMLInputElement;
    fireEvent.change(picker, { target: { files: [new File([], "vuoto.txt", { type: "text/plain" })] } });
    const notesList = await screen.findByRole("list", { name: "File lasciati fuori" });
    expect(within(notesList).getByText(/vuoto\.txt/)).toBeInTheDocument();

    const pathInput = screen.getByLabelText("Percorso della cartella") as HTMLInputElement;
    fireEvent.change(pathInput, { target: { value: "/tmp/docs-a" } });
    expect(pathInput.value).toBe("/tmp/docs-a");

    // Switch to Collection B.
    await user.click(screen.getByRole("button", { name: /Archivio B/ }));
    await screen.findByRole("heading", { name: COL_B.name, level: 2 });

    expect((screen.getByRole("searchbox", { name: "Cosa cerchi?" }) as HTMLInputElement).value).toBe("");
    expect(screen.queryByText("Contenuto di Archivio A")).toBeNull();
    expect(screen.queryByText(/vuoto\.txt/)).toBeNull();
    expect((screen.getByLabelText("Percorso della cartella") as HTMLInputElement).value).toBe("");
  });

  it("resets search state and rejected notes when switching collections in DocumentsDrawer", async () => {
    const api = makeTwoCollectionApi();
    vi.spyOn(api, "kbSearch").mockResolvedValue({
      semantic: true,
      hits: [
        {
          chunk_id: "c1",
          document_id: DOC_A.id,
          document_name: DOC_A.name,
          collection_id: COL_A.id,
          collection_name: COL_A.name,
          part: 1,
          text: "Risultato drawer A",
          score: 0.9,
        },
      ],
    });

    const { user } = renderIn(<DocumentsDrawer onClose={vi.fn()} />, api);
    await screen.findByText(DOC_A.name);

    const searchInput = screen.getByRole("searchbox", { name: "Cosa cerchi?" });
    await user.type(searchInput, "drawer{Enter}");
    expect(await screen.findByText("Risultato drawer A")).toBeInTheDocument();

    const picker = screen.getByTestId("kb-picker") as HTMLInputElement;
    fireEvent.change(picker, { target: { files: [new File([], "scartato.txt", { type: "text/plain" })] } });
    const notesList = await screen.findByRole("list", { name: "File lasciati fuori" });
    expect(within(notesList).getByText(/scartato\.txt/)).toBeInTheDocument();

    // Switch to Collection B inside the drawer.
    await user.click(screen.getByRole("button", { name: /Archivio B/ }));
    await screen.findByText(DOC_B.name);

    expect((screen.getByRole("searchbox", { name: "Cosa cerchi?" }) as HTMLInputElement).value).toBe("");
    expect(screen.queryByText("Risultato drawer A")).toBeNull();
    expect(screen.queryByText(/scartato\.txt/)).toBeNull();
  });

  it("guards in-flight upload and search callbacks so Collection A never leaks into Collection B", async () => {
    const api = makeTwoCollectionApi();
    const pendingSearch = deferred<KbSearchResult>();
    const pendingUpload = deferred<{ job: never }>();
    vi.spyOn(api, "kbSearch").mockImplementation(() => pendingSearch.promise);
    vi.spyOn(api, "addKbFiles").mockImplementation(() => pendingUpload.promise);

    const { container, user } = await renderApp({ route: "/documents", mode: "developer", api });
    await screen.findByRole("heading", { name: COL_A.name, level: 2 });

    // Start an in-flight upload (one valid file + one rejected empty file) and an in-flight search on Collection A.
    const pickerA = screen.getByTestId("kb-picker") as HTMLInputElement;
    fireEvent.change(pickerA, {
      target: {
        files: [
          new File(["hello"], "valido.txt", { type: "text/plain" }),
          new File([], "rifiutato.txt", { type: "text/plain" }),
        ],
      },
    });
    const searchInputA = screen.getByRole("searchbox", { name: "Cosa cerchi?" });
    await user.type(searchInputA, "ciao{Enter}");

    // Switch to Collection B while both requests are still in flight.
    await user.click(screen.getByRole("button", { name: /Archivio B/ }));
    await screen.findByRole("heading", { name: COL_B.name, level: 2 });

    // File picker button on Collection B must stay enabled.
    expect(screen.getByRole("button", { name: "Scegli file" })).toBeEnabled();

    // Resolve both Collection A promises after switching to Collection B.
    pendingUpload.resolve({
      job: {
        id: "job-a",
        collection_id: COL_A.id,
        state: "running",
        total: 1,
        done: 0,
        added: 0,
        skipped: [],
        skipped_total: 0,
        started_at: new Date().toISOString(),
      } as never,
    });
    pendingSearch.resolve({
      semantic: true,
      hits: [
        {
          chunk_id: "c-late",
          document_id: DOC_A.id,
          document_name: DOC_A.name,
          collection_id: COL_A.id,
          collection_name: COL_A.name,
          part: 1,
          text: "Risultato tardivo A",
          score: 0.9,
        },
      ],
    });

    // Wait a tick for promises to settle and confirm Collection B stays clean.
    await waitFor(() => {
      expect(screen.queryByText(/rifiutato\.txt/)).toBeNull();
      expect(screen.queryByText("Risultato tardivo A")).toBeNull();
    });
    const liveRegions = Array.from(container.querySelectorAll('[role="status"][aria-live="polite"]'));
    for (const region of liveRegions) {
      expect(region.textContent).not.toContain("rifiutato.txt");
      expect(region.textContent).not.toContain("1 risultato trovato");
    }
  });

  it("resets del.error when canceling a failed delete dialog in DocumentList and CollectionList", async () => {
    const api = makeTwoCollectionApi();
    vi.spyOn(api, "deleteKbDocument").mockRejectedValueOnce(new Error("Eliminazione documento fallita"));
    vi.spyOn(api, "deleteKbCollection").mockRejectedValueOnce(new Error("Eliminazione raccolta fallita"));

    // DocumentList: fail delete, cancel, reopen -> no stale error.
    const docView = renderIn(<DocumentList collectionId={COL_A.id} />, api);
    await screen.findByText(DOC_A.name);
    await docView.user.click(screen.getByRole("button", { name: `Elimina ${DOC_A.name}` }));
    const docDialog = await screen.findByRole("dialog");
    await docView.user.click(within(docDialog).getByRole("button", { name: "Togli" }));
    await waitFor(() =>
      expect(within(docDialog).getByRole("alert")).toHaveTextContent("Eliminazione documento fallita"),
    );
    await docView.user.click(within(docDialog).getByRole("button", { name: "Annulla" }));
    expect(screen.queryByRole("dialog")).toBeNull();

    await docView.user.click(screen.getByRole("button", { name: `Elimina ${DOC_A.name}` }));
    const nextDocDialog = await screen.findByRole("dialog");
    expect(within(nextDocDialog).queryByRole("alert")).toBeNull();
    docView.unmount();

    // CollectionList: fail delete, cancel, reopen -> no stale error.
    const colView = renderIn(
      <CollectionList collections={[COL_A, COL_B]} selected={COL_A.id} onSelect={vi.fn()} />,
      api,
    );
    await colView.user.click(screen.getByRole("button", { name: `Elimina «${COL_A.name}»` }));
    const colDialog = await screen.findByRole("dialog");
    await colView.user.click(within(colDialog).getByRole("button", { name: "Elimina" }));
    await waitFor(() =>
      expect(within(colDialog).getByRole("alert")).toHaveTextContent("Eliminazione raccolta fallita"),
    );
    await colView.user.click(within(colDialog).getByRole("button", { name: "Annulla" }));
    expect(screen.queryByRole("dialog")).toBeNull();

    await colView.user.click(screen.getByRole("button", { name: `Elimina «${COL_A.name}»` }));
    const nextColDialog = await screen.findByRole("dialog");
    expect(within(nextColDialog).queryByRole("alert")).toBeNull();
  });
});
