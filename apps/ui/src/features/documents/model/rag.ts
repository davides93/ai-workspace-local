import type { KbCollection } from "../../../shared/api/types";
import { t } from "../../../shared/i18n";

export interface RagSettings {
  chunk_size: number;
  chunk_overlap: number;
  top_k: number;
  min_similarity: number;
}

export interface RagDraft {
  chunk_size: string;
  chunk_overlap: string;
  top_k: string;
  min_similarity: string;
}

export type RagField = keyof RagSettings;
export type RagErrors = Partial<Record<RagField, string>>;
export type RagPresetId = "8k" | "default" | "32k";

export const RAG_LIMITS = {
  chunkSizeMin: 200,
  chunkSizeMax: 4000,
  topKMin: 1,
  topKMax: 30,
  minSimilarityMin: 0,
  minSimilarityMax: 1,
} as const;

export const RAG_DEFAULTS: RagSettings = {
  chunk_size: 1200,
  chunk_overlap: 150,
  top_k: 5,
  min_similarity: 0.25,
};

export const RAG_PRESETS: Record<RagPresetId, RagSettings> = {
  "8k": { chunk_size: 1000, chunk_overlap: 100, top_k: 5, min_similarity: 0.25 },
  default: { ...RAG_DEFAULTS },
  "32k": { chunk_size: 2000, chunk_overlap: 200, top_k: 10, min_similarity: 0.2 },
};

export function ragDraftFrom(source: Partial<RagSettings>): RagDraft {
  return {
    chunk_size: String(source.chunk_size ?? RAG_DEFAULTS.chunk_size),
    chunk_overlap: String(source.chunk_overlap ?? RAG_DEFAULTS.chunk_overlap),
    top_k: String(source.top_k ?? RAG_DEFAULTS.top_k),
    min_similarity: (source.min_similarity ?? RAG_DEFAULTS.min_similarity).toFixed(2),
  };
}

function parseIntStrict(raw: string): number | null {
  const s = raw.trim();
  if (!/^-?\d+$/.test(s)) return null;
  const n = Number(s);
  return Number.isSafeInteger(n) ? n : null;
}

function parseFloatStrict(raw: string): number | null {
  const s = raw.trim().replace(",", ".");
  if (!s) return null;
  const n = Number(s);
  return Number.isFinite(n) ? n : null;
}

export function validateRagDraft(draft: RagDraft): { values: RagSettings | null; errors: RagErrors } {
  const errors: RagErrors = {};

  const chunkSize = parseIntStrict(draft.chunk_size);
  const chunkSizeValid =
    chunkSize !== null && chunkSize >= RAG_LIMITS.chunkSizeMin && chunkSize <= RAG_LIMITS.chunkSizeMax;
  if (!chunkSizeValid) {
    errors.chunk_size = t("documents.rag_err_chunk_size");
  }

  const maxOverlap = chunkSizeValid ? Math.floor(chunkSize / 2) : RAG_LIMITS.chunkSizeMax / 2;
  const chunkOverlap = parseIntStrict(draft.chunk_overlap);
  if (chunkOverlap === null || chunkOverlap < 0 || chunkOverlap > maxOverlap) {
    errors.chunk_overlap = t("documents.rag_err_chunk_overlap", { max: maxOverlap });
  }

  const topK = parseIntStrict(draft.top_k);
  if (topK === null || topK < RAG_LIMITS.topKMin || topK > RAG_LIMITS.topKMax) {
    errors.top_k = t("documents.rag_err_top_k");
  }

  const minSim = parseFloatStrict(draft.min_similarity);
  if (minSim === null || minSim < RAG_LIMITS.minSimilarityMin || minSim > RAG_LIMITS.minSimilarityMax) {
    errors.min_similarity = t("documents.rag_err_min_similarity");
  }

  if (
    Object.keys(errors).length > 0 ||
    chunkSize === null ||
    chunkOverlap === null ||
    topK === null ||
    minSim === null
  ) {
    return { values: null, errors };
  }

  return {
    values: {
      chunk_size: chunkSize,
      chunk_overlap: chunkOverlap,
      top_k: topK,
      min_similarity: Math.round(minSim * 1000) / 1000,
    },
    errors,
  };
}

export function matchRagPreset(draft: RagDraft): RagPresetId | "" {
  const { values } = validateRagDraft(draft);
  if (!values) return "";
  for (const id of Object.keys(RAG_PRESETS) as RagPresetId[]) {
    const p = RAG_PRESETS[id];
    if (
      values.chunk_size === p.chunk_size &&
      values.chunk_overlap === p.chunk_overlap &&
      values.top_k === p.top_k &&
      Math.abs(values.min_similarity - p.min_similarity) < 1e-6
    ) {
      return id;
    }
  }
  return "";
}

export function hasChunkingChanged(
  collection: Pick<KbCollection, "chunk_size" | "chunk_overlap">,
  next: Pick<RagSettings, "chunk_size" | "chunk_overlap">,
): boolean {
  return (
    (collection.chunk_size ?? RAG_DEFAULTS.chunk_size) !== next.chunk_size ||
    (collection.chunk_overlap ?? RAG_DEFAULTS.chunk_overlap) !== next.chunk_overlap
  );
}
