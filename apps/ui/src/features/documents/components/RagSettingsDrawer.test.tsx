import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { ApiProvider } from "../../../shared/api/context";
import type { Transport } from "../../../shared/api/transport";
import type { KbCollection } from "../../../shared/api/types";
import { t } from "../../../shared/i18n";
import { RagSettingsDrawer } from "./RagSettingsDrawer";

const BASE_COLLECTION: KbCollection = {
  id: "col-1",
  name: "Casa",
  description: "Bollette e ricevute",
  documents: 2,
  chunks: 10,
  embedded_chunks: 10,
  chunk_size: 1200,
  chunk_overlap: 150,
  top_k: 5,
  min_similarity: 0.25,
  created_at: "2026-12-16T10:00:00Z",
};

function renderDrawer(
  overrides: {
    collection?: Partial<KbCollection>;
    running?: boolean;
    updateKbCollection?: Transport["updateKbCollection"];
    reindexKbCollection?: Transport["reindexKbCollection"];
    onClose?: () => void;
  } = {},
) {
  const updateKbCollection =
    overrides.updateKbCollection ??
    vi.fn(async (_id, patch) => ({
      ...BASE_COLLECTION,
      ...patch,
    }));
  const reindexKbCollection =
    overrides.reindexKbCollection ??
    vi.fn(async () => ({
      job: {
        id: "job-1",
        collection_id: "col-1",
        state: "running" as const,
        total: 2,
        done: 0,
        added: 0,
        replaced: 0,
        unchanged: 0,
        failed: 0,
        skipped: [],
        skipped_total: 0,
      },
    }));
  const onClose = overrides.onClose ?? vi.fn();
  const qc = new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } });
  const api = { updateKbCollection, reindexKbCollection } as unknown as Transport;

  render(
    <QueryClientProvider client={qc}>
      <ApiProvider api={api}>
        <RagSettingsDrawer
          collection={{ ...BASE_COLLECTION, ...overrides.collection }}
          running={overrides.running ?? false}
          onClose={onClose}
        />
      </ApiProvider>
    </QueryClientProvider>,
  );

  return { updateKbCollection, reindexKbCollection, onClose };
}

describe("RagSettingsDrawer", () => {
  it("applies presets, resets defaults, and validates invalid inputs", () => {
    renderDrawer();

    // Apply 32K+ preset
    fireEvent.click(screen.getByRole("button", { name: t("documents.rag_preset_32k") }));
    expect((screen.getByLabelText(t("documents.rag_chunk_size")) as HTMLInputElement).value).toBe("2000");
    expect((screen.getByLabelText(t("documents.rag_chunk_overlap")) as HTMLInputElement).value).toBe("200");
    expect((screen.getByLabelText(t("documents.rag_top_k")) as HTMLInputElement).value).toBe("10");
    expect((screen.getByLabelText(t("documents.rag_min_similarity")) as HTMLInputElement).value).toBe("0.20");

    // Reset defaults
    fireEvent.click(screen.getByRole("button", { name: t("documents.rag_reset_defaults") }));
    expect((screen.getByLabelText(t("documents.rag_chunk_size")) as HTMLInputElement).value).toBe("1200");
    expect((screen.getByLabelText(t("documents.rag_top_k")) as HTMLInputElement).value).toBe("5");

    // An overlap above half the chunk size disables save buttons and shows inline alert
    fireEvent.change(screen.getByLabelText(t("documents.rag_chunk_overlap")), { target: { value: "601" } });
    expect(screen.getByRole("alert")).toBeTruthy();
    expect((screen.getByRole("button", { name: t("documents.rag_save") }) as HTMLButtonElement).disabled).toBe(true);
    expect(
      (screen.getByRole("button", { name: t("documents.rag_save_and_reindex") }) as HTMLButtonElement).disabled,
    ).toBe(true);
  });

  it("saves settings without reindexing on Save", async () => {
    const { updateKbCollection, reindexKbCollection, onClose } = renderDrawer();

    fireEvent.change(screen.getByLabelText(t("documents.rag_top_k")), { target: { value: "12" } });
    fireEvent.change(screen.getByLabelText(t("documents.rag_min_similarity_slider")), { target: { value: "0.4" } });
    fireEvent.click(screen.getByRole("button", { name: t("documents.rag_save") }));

    await waitFor(() => expect(updateKbCollection).toHaveBeenCalledTimes(1));
    expect(updateKbCollection).toHaveBeenCalledWith("col-1", {
      chunk_size: 1200,
      chunk_overlap: 150,
      top_k: 12,
      min_similarity: 0.4,
    });
    expect(reindexKbCollection).not.toHaveBeenCalled();
    await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
  });

  it("saves and triggers force_rechunk reindex on Save & Reindex", async () => {
    const { updateKbCollection, reindexKbCollection, onClose } = renderDrawer();

    fireEvent.click(screen.getByRole("button", { name: t("documents.rag_preset_8k") }));
    fireEvent.click(screen.getByRole("button", { name: t("documents.rag_save_and_reindex") }));

    await waitFor(() => expect(reindexKbCollection).toHaveBeenCalledTimes(1));
    expect(updateKbCollection).toHaveBeenCalledWith("col-1", {
      chunk_size: 1000,
      chunk_overlap: 100,
      top_k: 5,
      min_similarity: 0.25,
    });
    expect(reindexKbCollection).toHaveBeenCalledWith("col-1", { force_rechunk: true });
    await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
  });

  it("disables Save & Reindex when a job is already running", () => {
    renderDrawer({ running: true });
    expect((screen.getByRole("button", { name: t("documents.rag_save") }) as HTMLButtonElement).disabled).toBe(false);
    expect(
      (screen.getByRole("button", { name: t("documents.rag_save_and_reindex") }) as HTMLButtonElement).disabled,
    ).toBe(true);
  });

  it("links the similarity RangeInput to scale context, aria-valuetext, and min_similarity validation errors", () => {
    renderDrawer();

    const slider = screen.getByRole("slider", { name: t("documents.rag_min_similarity_slider") });
    const scaleHint = screen.getByText(t("documents.rag_min_similarity_scale")).parentElement!;
    expect(slider).toHaveAttribute("aria-valuetext", t("documents.rag_min_similarity_valuetext", { value: "0.25" }));
    expect(slider).toHaveAttribute("aria-describedby", scaleHint.id);
    expect(slider).not.toHaveAttribute("aria-invalid");

    const numInput = screen.getByLabelText(t("documents.rag_min_similarity"));
    fireEvent.change(numInput, { target: { value: "1.5" } });

    const alert = screen.getByRole("alert");
    expect(numInput).toHaveAttribute("aria-invalid", "true");
    expect(numInput).toHaveAttribute("aria-describedby", alert.id);
    expect(slider).toHaveAttribute("aria-invalid", "true");
    expect(slider).toHaveAttribute("aria-describedby", `${alert.id} ${scaleHint.id}`);
  });
});
