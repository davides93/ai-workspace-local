import { fireEvent } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import type { KbCollection } from "../../../shared/api/types";
import { t } from "../../../shared/i18n";
import { renderIn, screen } from "../../../test-utils/render";
import { CollectionDetailPanel } from "./CollectionDetailPanel";

const baseCollection: KbCollection = {
  id: "kbk_test",
  name: "Casa",
  description: "",
  documents: 0,
  chunks: 0,
  embedded_chunks: 0,
  chunk_size: 1200,
  chunk_overlap: 150,
  top_k: 5,
  min_similarity: 0.25,
  created_at: "2026-01-01T00:00:00Z",
};

describe("CollectionDetailPanel", () => {
  it("renders .kb-title with h2 heading when showHeading is true, even with no description or coverage", () => {
    const { container } = renderIn(
      <CollectionDetailPanel collection={baseCollection} jobs={[]} local developer={false} showHeading />,
    );

    expect(container.querySelector(".kb-title")).not.toBeNull();
    expect(screen.getByRole("heading", { level: 2, name: "Casa" })).toBeInTheDocument();
    expect(screen.getByRole("region", { name: "Cartelle collegate" })).toBeInTheDocument();
    expect(screen.getByRole("searchbox", { name: "Cosa cerchi?" })).toBeInTheDocument();
  });

  it("omits .kb-title when showHeading is false and description and coverage are empty", () => {
    const { container } = renderIn(
      <CollectionDetailPanel collection={baseCollection} jobs={[]} local developer={false} showHeading={false} />,
    );

    expect(container.querySelector(".kb-title")).toBeNull();
    expect(screen.queryByRole("heading", { level: 2, name: "Casa" })).toBeNull();
  });

  it("renders .kb-title without h2 when showHeading is false and description or coverage is present", () => {
    const withMeta: KbCollection = {
      ...baseCollection,
      description: "Documenti di casa",
      documents: 1,
      chunks: 4,
      embedded_chunks: 4,
      chunk_size: 1200,
      chunk_overlap: 150,
      top_k: 5,
      min_similarity: 0.25,
    };
    const { container } = renderIn(
      <CollectionDetailPanel collection={withMeta} jobs={[]} local developer={false} showHeading={false} />,
    );

    expect(container.querySelector(".kb-title")).not.toBeNull();
    expect(screen.queryByRole("heading", { level: 2, name: "Casa" })).toBeNull();
    expect(screen.getByText("Documenti di casa")).toBeInTheDocument();
  });

  it("lets the local machine link a folder, and shows a paired device the list only", () => {
    const { unmount } = renderIn(
      <CollectionDetailPanel collection={baseCollection} jobs={[]} local developer={false} showHeading />,
    );
    expect(screen.getByLabelText("Percorso della cartella")).toBeInTheDocument();
    unmount();

    renderIn(
      <CollectionDetailPanel collection={baseCollection} jobs={[]} local={false} developer={false} showHeading />,
    );
    expect(screen.queryByLabelText("Percorso della cartella")).toBeNull();
  });

  it("opens the search settings of the collection from the heading", async () => {
    renderIn(<CollectionDetailPanel collection={baseCollection} jobs={[]} local developer={false} showHeading />);
    fireEvent.click(screen.getByRole("button", { name: t("documents.rag_settings") }));
    expect(await screen.findByRole("dialog")).toBeInTheDocument();
    expect(screen.getByLabelText(t("documents.rag_chunk_size"))).toHaveValue(1200);
  });
});
