import type { CatalogModel, LocalModel } from "../../../shared/api/types";

/** Models for a phone or tablet: the ones the OS provides plus the catalog entries tagged `mobile`. */
export function isGalleryModel(c: Pick<CatalogModel, "tags" | "downloadable" | "source" | "format">): boolean {
  if (c.format === "embeddings" || c.tags.includes("embeddings") || c.format === "ggml" || c.format === "piper")
    return false;
  if (!c.downloadable) return c.source.kind === "system" && c.source.runtime !== "phi-silica";
  return c.tags.includes("mobile");
}

/** System models first (nothing to download), then the lightest. */
export function galleryModels(list: CatalogModel[]): CatalogModel[] {
  return list
    .filter(isGalleryModel)
    .sort(
      (a, b) =>
        Number(a.downloadable) - Number(b.downloadable) || a.params_b - b.params_b || a.name.localeCompare(b.name),
    );
}

function fileName(path: string | undefined): string | null {
  if (!path) return null;
  const name = path.split(/[\\/]/).pop();
  return name || null;
}

function hfRepoOf(source: string | undefined): string | null {
  if (!source?.startsWith("hf:")) return null;
  return source.slice(3).split(/[@#]/)[0] || null;
}

/** The local model that a downloaded catalog entry became: matched by its file name or HF repository. */
export function findInstalled(
  c: Pick<CatalogModel, "source" | "downloadable"> & Partial<Pick<CatalogModel, "quant" | "format">>,
  models: LocalModel[],
): LocalModel | undefined {
  if (!c.downloadable) return undefined;
  if (c.source.kind !== "hf") return undefined;
  const repo = c.source.repo.toLowerCase();
  const wantedFile = fileName(c.source.file)?.toLowerCase();
  if (wantedFile) {
    const byFile = models.find((m) => fileName(m.path)?.toLowerCase() === wantedFile);
    if (byFile) return byFile;
    return models.find((m) => {
      if (hfRepoOf(m.source)?.toLowerCase() !== repo) return false;
      if (c.quant && m.quant) return m.quant.toLowerCase() === c.quant.toLowerCase();
      return !c.format || m.format === c.format;
    });
  }
  return models.find((m) => hfRepoOf(m.source)?.toLowerCase() === repo);
}

/** The local model behind a system catalog entry (same id). */
export function findSystem(c: Pick<CatalogModel, "id" | "downloadable">, models: LocalModel[]): LocalModel | undefined {
  return c.downloadable ? undefined : models.find((m) => m.id === c.id && m.origin === "system");
}
