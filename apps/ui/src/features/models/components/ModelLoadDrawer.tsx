import { useMemo, useState } from "react";
import type { LocalModel, ModelLoadConfig } from "../../../shared/api/types";
import { t } from "../../../shared/i18n";
import { cx } from "../../../shared/lib/cx";
import {
  hasCustomLoadConfig,
  MAX_CPU_THREADS,
  MAX_GPU_LAYERS,
  MAX_MODEL_LOAD_CONTEXT,
  MIN_CPU_THREADS,
  MIN_GPU_LAYERS,
  MIN_MODEL_LOAD_CONTEXT,
  MODEL_LOAD_CACHE_TYPES,
  type ModelLoadCacheType,
  normalizeModelLoadInt,
  validateModelLoadConfig,
} from "../../../shared/lib/modelLimits";
import {
  Button,
  Drawer,
  Field,
  FieldGroup,
  Icon,
  Input,
  RangeInput,
  Segmented,
  type SegmentedOption,
  Select,
} from "../../../shared/ui";
import { useDeleteModelLoadConfig, useSetModelLoadConfig } from "../api";

const CTX_PRESETS = [
  { label: "4K", value: 4096 },
  { label: "8K", value: 8192 },
  { label: "16K", value: 16384 },
  { label: "32K", value: 32768 },
] as const;

const CACHE_TYPE_LABEL_KEYS: Record<
  ModelLoadCacheType,
  "models.load_cache_f16" | "models.load_cache_q8_0" | "models.load_cache_q4_0"
> = {
  f16: "models.load_cache_f16",
  q8_0: "models.load_cache_q8_0",
  q4_0: "models.load_cache_q4_0",
};

const numStr = (v: number | undefined): string => (v === undefined || Number.isNaN(v) ? "" : String(v));
const parseIntField = (s: string): number | undefined => {
  const trimmed = s.trim();
  if (trimmed === "") return undefined;
  return normalizeModelLoadInt(Number(trimmed)) ?? Number.NaN;
};

/** Slide-over drawer for editing per-model hardware load defaults (`ctx_size`, `gpu_layers`, `flash_attn`, `cache_type`, `threads`). */
export function ModelLoadDrawer({ model, onClose }: { model: LocalModel; onClose: () => void }) {
  const initial = model.load_config ?? {};
  const [ctxText, setCtxText] = useState(() => numStr(initial.ctx_size));
  const [gpuText, setGpuText] = useState(() => numStr(initial.gpu_layers));
  const [flashAttn, setFlashAttn] = useState<boolean | undefined>(initial.flash_attn);
  const [cacheType, setCacheType] = useState<string>(initial.cache_type ?? "");
  const [threadsText, setThreadsText] = useState(() => numStr(initial.threads));

  const saveMutation = useSetModelLoadConfig();
  const deleteMutation = useDeleteModelLoadConfig();
  const busy = saveMutation.isPending || deleteMutation.isPending;

  const ctxVal = parseIntField(ctxText);
  const gpuVal = parseIntField(gpuText);
  const threadsVal = parseIntField(threadsText);

  const errors = useMemo(() => {
    const raw = validateModelLoadConfig({
      ctx_size: ctxVal,
      gpu_layers: gpuVal,
      cache_type: cacheType || undefined,
      threads: threadsVal,
    });
    const out: { ctx?: string; gpu?: string; threads?: string } = {};
    if (raw.ctx_size) out.ctx = t("models.load_err_ctx");
    if (raw.gpu_layers) out.gpu = t("models.load_err_gpu");
    if (raw.threads) out.threads = t("models.load_err_threads");
    return out;
  }, [ctxVal, gpuVal, cacheType, threadsVal]);

  const hasErrors = Boolean(errors.ctx || errors.gpu || errors.threads);
  const hasSaved = hasCustomLoadConfig(model.load_config);
  const hasDraft =
    ctxText.trim() !== "" ||
    gpuText.trim() !== "" ||
    flashAttn !== undefined ||
    cacheType !== "" ||
    threadsText.trim() !== "";

  const sliderValue =
    gpuVal === undefined || Number.isNaN(gpuVal) ? MIN_GPU_LAYERS : Math.min(100, Math.max(MIN_GPU_LAYERS, gpuVal));

  const handleSave = async () => {
    if (hasErrors || busy) return;
    const payload: ModelLoadConfig = {};
    if (ctxVal !== undefined) payload.ctx_size = ctxVal;
    if (gpuVal !== undefined) payload.gpu_layers = gpuVal;
    if (flashAttn !== undefined) payload.flash_attn = flashAttn;
    if (cacheType !== "") payload.cache_type = cacheType;
    if (threadsVal !== undefined) payload.threads = threadsVal;
    await saveMutation.mutateAsync({ id: model.id, config: payload });
    onClose();
  };

  const handleReset = async () => {
    if (busy) return;
    if (hasSaved) {
      await deleteMutation.mutateAsync(model.id);
    }
    onClose();
  };

  const flashAttnValue: "default" | "on" | "off" = flashAttn === undefined ? "default" : flashAttn ? "on" : "off";
  const flashAttnOptions: SegmentedOption<"default" | "on" | "off">[] = [
    { id: "default", label: t("models.load_flash_attn_default") },
    { id: "on", label: t("models.load_flash_attn_on") },
    { id: "off", label: t("models.load_flash_attn_off") },
  ];
  // An empty field leaves the choice to the runtime: it is not the same as -1 (all layers on the GPU).
  const gpuValueText =
    gpuVal === undefined
      ? t("models.load_gpu_placeholder")
      : sliderValue === -1
        ? t("models.load_gpu_auto")
        : String(sliderValue);

  return (
    <Drawer
      title={t("models.load_settings")}
      subtitle={t("models.load_settings_subtitle", { name: model.name })}
      onClose={onClose}
      footer={
        <div className="mh-load-foot">
          <Button
            variant="ghost"
            size="sm"
            disabled={busy || (!hasSaved && !hasDraft)}
            onClick={() => void handleReset()}
          >
            {deleteMutation.isPending ? t("models.load_resetting") : t("models.load_reset")}
          </Button>
          <div className="row">
            <Button size="sm" disabled={busy} onClick={onClose}>
              {t("models.annulla")}
            </Button>
            <Button type="submit" form="ml-load-form" variant="primary" size="sm" disabled={busy || hasErrors}>
              {saveMutation.isPending ? t("models.load_saving") : t("models.load_save")}
            </Button>
          </div>
        </div>
      }
    >
      <form
        id="ml-load-form"
        className="stack stack-lg"
        onSubmit={(e) => {
          e.preventDefault();
          void handleSave();
        }}
        noValidate
      >
        <aside className="mh-load-info">
          <Icon name="info" size={16} />
          <p className="text-xs muted">{t("models.load_settings_info")}</p>
        </aside>

        <Field label={t("models.load_ctx_label")} htmlFor="ml-ctx" hint={t("models.load_ctx_hint")} error={errors.ctx}>
          <Input
            id="ml-ctx"
            className="num"
            type="number"
            min={MIN_MODEL_LOAD_CONTEXT}
            max={MAX_MODEL_LOAD_CONTEXT}
            step={1024}
            value={ctxText}
            placeholder={t("models.load_ctx_placeholder")}
            onChange={(e) => setCtxText(e.target.value)}
            aria-invalid={!!errors.ctx}
            data-autofocus
          />
          <div className="mh-load-presets" role="group" aria-label={t("models.load_ctx_presets")}>
            {CTX_PRESETS.map((preset) => {
              const active = ctxVal === preset.value;
              return (
                <button
                  key={preset.value}
                  type="button"
                  className={cx("mh-preset-chip", active && "active")}
                  aria-pressed={active}
                  onClick={() => setCtxText(String(preset.value))}
                >
                  {preset.label}
                </button>
              );
            })}
          </div>
        </Field>

        <Field label={t("models.load_gpu_label")} htmlFor="ml-gpu" hint={t("models.load_gpu_hint")} error={errors.gpu}>
          <div className="mh-load-slider-row">
            <RangeInput
              id="ml-gpu-range"
              className="mh-load-range"
              aria-label={t("models.load_gpu_label")}
              min={MIN_GPU_LAYERS}
              max={100}
              step={1}
              value={sliderValue}
              valueText={gpuValueText}
              onChange={(e) => setGpuText(e.target.value)}
            />
            <Input
              id="ml-gpu"
              className="num mh-load-num"
              type="number"
              min={MIN_GPU_LAYERS}
              max={MAX_GPU_LAYERS}
              step={1}
              value={gpuText}
              placeholder={t("models.load_gpu_placeholder")}
              onChange={(e) => setGpuText(e.target.value)}
            />
          </div>
        </Field>

        <FieldGroup legend={t("models.load_flash_attn_label")} hint={t("models.load_flash_attn_hint")}>
          <Segmented
            className="mh-load-segmented"
            label={t("models.load_flash_attn_label")}
            options={flashAttnOptions}
            value={flashAttnValue}
            onChange={(next) => setFlashAttn(next === "default" ? undefined : next === "on")}
          />
        </FieldGroup>

        <Field
          label={t("models.load_cache_type_label")}
          htmlFor="ml-cache-type"
          hint={t("models.load_cache_type_hint")}
        >
          <Select id="ml-cache-type" value={cacheType} onChange={(e) => setCacheType(e.target.value)}>
            <option value="">{t("models.load_cache_default")}</option>
            {MODEL_LOAD_CACHE_TYPES.map((ct) => (
              <option key={ct} value={ct}>
                {t(CACHE_TYPE_LABEL_KEYS[ct])}
              </option>
            ))}
          </Select>
        </Field>

        <Field
          label={t("models.load_threads_label")}
          htmlFor="ml-threads"
          hint={t("models.load_threads_hint")}
          error={errors.threads}
        >
          <Input
            id="ml-threads"
            className="num"
            type="number"
            min={MIN_CPU_THREADS}
            max={MAX_CPU_THREADS}
            step={1}
            value={threadsText}
            placeholder={t("models.load_threads_placeholder")}
            onChange={(e) => setThreadsText(e.target.value)}
            aria-invalid={!!errors.threads}
          />
        </Field>
      </form>
    </Drawer>
  );
}
