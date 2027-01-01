import { useId, useState } from "react";
import type { KbCollection } from "../../../shared/api/types";
import { t } from "../../../shared/i18n";
import { errorMessage } from "../../../shared/lib/errors";
import { toast } from "../../../shared/lib/toast";
import { Button, Drawer, Field, Input, RangeInput, Segmented, type SegmentedOption } from "../../../shared/ui";
import { useReindex, useUpdateCollection } from "../api";
import {
  matchRagPreset,
  RAG_DEFAULTS,
  RAG_LIMITS,
  RAG_PRESETS,
  type RagDraft,
  type RagPresetId,
  ragDraftFrom,
  validateRagDraft,
} from "../model/rag";

interface Props {
  collection: KbCollection;
  running: boolean;
  onClose: () => void;
}

/** Per-collection RAG parameters (chunking + retrieval) with presets and optional forced reindex. */
export function RagSettingsDrawer({ collection, running, onClose }: Props) {
  const formId = useId();
  const update = useUpdateCollection();
  const reindex = useReindex();
  const [draft, setDraft] = useState<RagDraft>(() => ragDraftFrom(collection));
  const [submitting, setSubmitting] = useState<"save" | "reindex" | null>(null);

  const { values, errors } = validateRagDraft(draft);
  const activePreset = matchRagPreset(draft);
  const busy = submitting !== null;

  const presetOptions: SegmentedOption<RagPresetId>[] = [
    { id: "8k", label: t("documents.rag_preset_8k") },
    { id: "default", label: t("documents.rag_preset_default") },
    { id: "32k", label: t("documents.rag_preset_32k") },
  ];

  const setField = (key: keyof RagDraft, value: string) => {
    setDraft((prev) => ({ ...prev, [key]: value }));
  };

  const parsedSim = Number(draft.min_similarity.replace(",", "."));
  const sliderValue = Number.isFinite(parsedSim)
    ? Math.min(RAG_LIMITS.minSimilarityMax, Math.max(RAG_LIMITS.minSimilarityMin, parsedSim))
    : RAG_DEFAULTS.min_similarity;
  const minSimErrorId = `${formId}-min-sim-error`;

  const chunkSizeNum = Number(draft.chunk_size);
  const maxOverlap =
    Number.isInteger(chunkSizeNum) && chunkSizeNum >= RAG_LIMITS.chunkSizeMin && chunkSizeNum <= RAG_LIMITS.chunkSizeMax
      ? Math.floor(chunkSizeNum / 2)
      : RAG_LIMITS.chunkSizeMax / 2;

  const submit = async (andReindex: boolean) => {
    if (!values || busy) return;
    if (andReindex && running) return;
    setSubmitting(andReindex ? "reindex" : "save");
    try {
      await update.mutateAsync({ id: collection.id, patch: values });
      if (andReindex) {
        await reindex.mutateAsync({ collectionId: collection.id, forceRechunk: true });
        toast(t("documents.rag_saved_reindexing"));
      } else {
        toast(t("documents.rag_saved"));
      }
      onClose();
    } catch {
      // Mutation state renders the error inline below.
    } finally {
      setSubmitting(null);
    }
  };

  const apiError = update.isError ? update.error : reindex.isError ? reindex.error : null;

  return (
    <Drawer
      title={t("documents.rag_settings_title", { name: collection.name })}
      onClose={onClose}
      footer={
        <div className="kb-rag-foot">
          <Button type="button" variant="ghost" disabled={busy} onClick={() => setDraft(ragDraftFrom(RAG_DEFAULTS))}>
            {t("documents.rag_reset_defaults")}
          </Button>
          <div className="kb-rag-foot-actions">
            <Button
              type="button"
              disabled={busy || !values}
              pending={submitting === "save"}
              onClick={() => void submit(false)}
            >
              {t("documents.rag_save")}
            </Button>
            <Button
              type="button"
              variant="primary"
              disabled={busy || !values || running}
              pending={submitting === "reindex"}
              onClick={() => void submit(true)}
            >
              {t("documents.rag_save_and_reindex")}
            </Button>
          </div>
        </div>
      }
    >
      <form
        id={formId}
        className="kb-rag-form"
        noValidate
        onSubmit={(e) => {
          e.preventDefault();
          void submit(false);
        }}
      >
        <section className="kb-rag-section">
          <h3 className="kb-rag-heading">{t("documents.rag_presets")}</h3>
          <Segmented
            className="kb-rag-presets"
            label={t("documents.rag_presets")}
            options={presetOptions}
            value={activePreset as RagPresetId}
            onChange={(id) => setDraft(ragDraftFrom(RAG_PRESETS[id]))}
          />
        </section>

        <section className="kb-rag-section">
          <h3 className="kb-rag-heading">{t("documents.rag_chunking")}</h3>
          <div className="kb-rag-grid">
            <Field label={t("documents.rag_chunk_size")} error={errors.chunk_size}>
              <Input
                type="number"
                inputMode="numeric"
                min={RAG_LIMITS.chunkSizeMin}
                max={RAG_LIMITS.chunkSizeMax}
                step={50}
                value={draft.chunk_size}
                onChange={(e) => setField("chunk_size", e.target.value)}
              />
            </Field>
            <Field label={t("documents.rag_chunk_overlap")} error={errors.chunk_overlap}>
              <Input
                type="number"
                inputMode="numeric"
                min={0}
                max={maxOverlap}
                step={10}
                value={draft.chunk_overlap}
                onChange={(e) => setField("chunk_overlap", e.target.value)}
              />
            </Field>
          </div>
          <p className="kb-rag-notice muted text-xs">{t("documents.rag_upload_notice")}</p>
        </section>

        <section className="kb-rag-section">
          <h3 className="kb-rag-heading">{t("documents.rag_retrieval")}</h3>
          <div className="kb-rag-grid">
            <Field label={t("documents.rag_top_k")} error={errors.top_k}>
              <Input
                type="number"
                inputMode="numeric"
                min={RAG_LIMITS.topKMin}
                max={RAG_LIMITS.topKMax}
                step={1}
                value={draft.top_k}
                onChange={(e) => setField("top_k", e.target.value)}
              />
            </Field>
            <Field label={t("documents.rag_min_similarity")} error={errors.min_similarity} errorId={minSimErrorId}>
              <Input
                type="number"
                inputMode="decimal"
                min={RAG_LIMITS.minSimilarityMin}
                max={RAG_LIMITS.minSimilarityMax}
                step={0.05}
                value={draft.min_similarity}
                onChange={(e) => setField("min_similarity", e.target.value)}
              />
            </Field>
          </div>
          <Field
            label={t("documents.rag_min_similarity_slider")}
            labelHidden
            className="kb-rag-slider-wrap"
            externalErrorId={errors.min_similarity ? minSimErrorId : undefined}
            hint={
              <>
                <span className="sr-only">{t("documents.rag_min_similarity_scale")}</span>
                <span className="kb-rag-ticks" aria-hidden="true">
                  <span>0.00</span>
                  <span>1.00</span>
                </span>
              </>
            }
          >
            <RangeInput
              className="kb-rag-slider"
              min={RAG_LIMITS.minSimilarityMin}
              max={RAG_LIMITS.minSimilarityMax}
              step={0.01}
              value={sliderValue}
              valueText={t("documents.rag_min_similarity_valuetext", { value: sliderValue.toFixed(2) })}
              onChange={(e) => setField("min_similarity", Number(e.target.value).toFixed(2))}
            />
          </Field>
        </section>

        {apiError && (
          <p className="kb-error text-sm" role="alert">
            {errorMessage(apiError)}
          </p>
        )}
      </form>
    </Drawer>
  );
}
