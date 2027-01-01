import type { ModelLoadConfig } from "../api/types";

/** Smallest context window accepted by per-model load settings and inference profiles. */
export const MIN_MODEL_LOAD_CONTEXT = 512;

/** Largest context window a per-model load setting accepts: the same limit the server enforces. */
export const MAX_MODEL_LOAD_CONTEXT = 1_048_576;

/** Minimum GPU layers setting (`-1` offloads all layers to GPU). */
export const MIN_GPU_LAYERS = -1;

/** Maximum GPU layers setting accepted by the server. */
export const MAX_GPU_LAYERS = 999;

/** Minimum CPU thread count accepted by the server. */
export const MIN_CPU_THREADS = 1;

/** Maximum CPU thread count accepted by the server. */
export const MAX_CPU_THREADS = 256;

/** Supported KV cache quantization types enforced by the server. */
export const MODEL_LOAD_CACHE_TYPES = ["f16", "q8_0", "q4_0"] as const;

export type ModelLoadCacheType = (typeof MODEL_LOAD_CACHE_TYPES)[number];

export type ModelLoadConfigErrorCode =
  "ctx_size_out_of_range" | "gpu_layers_out_of_range" | "cache_type_invalid" | "threads_out_of_range";

export interface ModelLoadConfigErrors {
  ctx_size?: "ctx_size_out_of_range";
  gpu_layers?: "gpu_layers_out_of_range";
  cache_type?: "cache_type_invalid";
  threads?: "threads_out_of_range";
}

/** Type guard for the supported KV cache quantization values. */
export function isModelLoadCacheType(value: string | undefined): value is ModelLoadCacheType {
  return value !== undefined && (MODEL_LOAD_CACHE_TYPES as readonly string[]).includes(value);
}

/** Truncates a finite numeric hardware load field to an integer, returning `undefined` otherwise. */
export function normalizeModelLoadInt(value: number | undefined): number | undefined {
  if (typeof value !== "number" || !Number.isFinite(value)) return undefined;
  const truncated = Math.trunc(value);
  return truncated === 0 ? 0 : truncated;
}

/** Returns `true` when at least one hardware load override field is set. */
export function hasCustomLoadConfig(config: ModelLoadConfig | undefined): boolean {
  if (!config) return false;
  return (
    config.ctx_size !== undefined ||
    config.gpu_layers !== undefined ||
    config.flash_attn !== undefined ||
    (config.cache_type !== undefined && config.cache_type.trim() !== "") ||
    config.threads !== undefined
  );
}

/** Validates hardware load fields against the canonical server bounds and returns structured error codes. */
export function validateModelLoadConfig(config: ModelLoadConfig): ModelLoadConfigErrors {
  const errors: ModelLoadConfigErrors = {};
  if (
    config.ctx_size !== undefined &&
    (!Number.isFinite(config.ctx_size) ||
      config.ctx_size < MIN_MODEL_LOAD_CONTEXT ||
      config.ctx_size > MAX_MODEL_LOAD_CONTEXT)
  ) {
    errors.ctx_size = "ctx_size_out_of_range";
  }
  if (
    config.gpu_layers !== undefined &&
    (!Number.isFinite(config.gpu_layers) || config.gpu_layers < MIN_GPU_LAYERS || config.gpu_layers > MAX_GPU_LAYERS)
  ) {
    errors.gpu_layers = "gpu_layers_out_of_range";
  }
  const cacheType = config.cache_type?.trim();
  if (cacheType && !isModelLoadCacheType(cacheType)) {
    errors.cache_type = "cache_type_invalid";
  }
  if (
    config.threads !== undefined &&
    (!Number.isFinite(config.threads) || config.threads < MIN_CPU_THREADS || config.threads > MAX_CPU_THREADS)
  ) {
    errors.threads = "threads_out_of_range";
  }
  return errors;
}
