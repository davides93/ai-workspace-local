import { describe, expect, it } from "vitest";
import { hasChunkingChanged, matchRagPreset, RAG_DEFAULTS, RAG_PRESETS, ragDraftFrom, validateRagDraft } from "./rag";

describe("RAG settings model", () => {
  it("accepts defaults and all presets", () => {
    for (const [id, preset] of Object.entries(RAG_PRESETS)) {
      const draft = ragDraftFrom(preset);
      const { values, errors } = validateRagDraft(draft);
      expect(errors).toEqual({});
      expect(values).toEqual(preset);
      expect(matchRagPreset(draft)).toBe(id);
    }
  });

  it("rejects out-of-range chunk_size, chunk_overlap, top_k, and min_similarity", () => {
    const { values, errors } = validateRagDraft({
      chunk_size: "100",
      chunk_overlap: "-1",
      top_k: "31",
      min_similarity: "1.5",
    });
    expect(values).toBeNull();
    expect(errors.chunk_size).toBeTruthy();
    expect(errors.chunk_overlap).toBeTruthy();
    expect(errors.top_k).toBeTruthy();
    expect(errors.min_similarity).toBeTruthy();
  });

  it("accepts an overlap of half the chunk size and rejects anything above", () => {
    const draft = { chunk_size: "500", chunk_overlap: "250", top_k: "5", min_similarity: "0.25" };
    expect(validateRagDraft(draft).values?.chunk_overlap).toBe(250);
    const { values, errors } = validateRagDraft({ ...draft, chunk_overlap: "251" });
    expect(values).toBeNull();
    expect(errors.chunk_overlap).toBeTruthy();
    expect(errors.chunk_size).toBeUndefined();
  });

  it("returns empty preset id for custom values", () => {
    const draft = ragDraftFrom({ ...RAG_DEFAULTS, top_k: 8 });
    expect(matchRagPreset(draft)).toBe("");
  });

  it("detects chunking parameter changes", () => {
    expect(hasChunkingChanged(RAG_DEFAULTS, RAG_DEFAULTS)).toBe(false);
    expect(hasChunkingChanged(RAG_DEFAULTS, { ...RAG_DEFAULTS, chunk_size: 1600 })).toBe(true);
    expect(hasChunkingChanged(RAG_DEFAULTS, { ...RAG_DEFAULTS, chunk_overlap: 200 })).toBe(true);
  });
});
