import { describe, expect, it } from "vitest";
import {
  hasCustomLoadConfig,
  isModelLoadCacheType,
  MAX_CPU_THREADS,
  MAX_GPU_LAYERS,
  MAX_MODEL_LOAD_CONTEXT,
  MIN_CPU_THREADS,
  MIN_GPU_LAYERS,
  MIN_MODEL_LOAD_CONTEXT,
  MODEL_LOAD_CACHE_TYPES,
  normalizeModelLoadInt,
  validateModelLoadConfig,
} from "./modelLimits";

describe("modelLimits constants", () => {
  it("matches the canonical server bounds and KV cache types", () => {
    expect(MIN_MODEL_LOAD_CONTEXT).toBe(512);
    expect(MAX_MODEL_LOAD_CONTEXT).toBe(1_048_576);
    expect(MIN_GPU_LAYERS).toBe(-1);
    expect(MAX_GPU_LAYERS).toBe(999);
    expect(MIN_CPU_THREADS).toBe(1);
    expect(MAX_CPU_THREADS).toBe(256);
    expect(MODEL_LOAD_CACHE_TYPES).toEqual(["f16", "q8_0", "q4_0"]);
  });
});

describe("isModelLoadCacheType", () => {
  it("accepts only the supported KV cache quantization values", () => {
    expect(isModelLoadCacheType("f16")).toBe(true);
    expect(isModelLoadCacheType("q8_0")).toBe(true);
    expect(isModelLoadCacheType("q4_0")).toBe(true);
    expect(isModelLoadCacheType("q2_k")).toBe(false);
    expect(isModelLoadCacheType("F16")).toBe(false);
    expect(isModelLoadCacheType(" f16 ")).toBe(false);
    expect(isModelLoadCacheType("")).toBe(false);
    expect(isModelLoadCacheType(undefined)).toBe(false);
  });
});

describe("normalizeModelLoadInt", () => {
  it("truncates finite numbers and normalizes -0 to 0", () => {
    expect(normalizeModelLoadInt(4096)).toBe(4096);
    expect(normalizeModelLoadInt(4096.9)).toBe(4096);
    expect(normalizeModelLoadInt(-1.8)).toBe(-1);
    expect(Object.is(normalizeModelLoadInt(-0.4), 0)).toBe(true);
  });

  it("returns undefined for non-finite or missing values", () => {
    expect(normalizeModelLoadInt(undefined)).toBeUndefined();
    expect(normalizeModelLoadInt(Number.NaN)).toBeUndefined();
    expect(normalizeModelLoadInt(Number.POSITIVE_INFINITY)).toBeUndefined();
    expect(normalizeModelLoadInt(Number.NEGATIVE_INFINITY)).toBeUndefined();
  });
});

describe("hasCustomLoadConfig", () => {
  it("returns false for undefined, empty objects, or whitespace-only cache_type", () => {
    expect(hasCustomLoadConfig(undefined)).toBe(false);
    expect(hasCustomLoadConfig({})).toBe(false);
    expect(hasCustomLoadConfig({ cache_type: "" })).toBe(false);
    expect(hasCustomLoadConfig({ cache_type: "   " })).toBe(false);
  });

  it("returns true when any hardware load field is set", () => {
    expect(hasCustomLoadConfig({ ctx_size: 4096 })).toBe(true);
    expect(hasCustomLoadConfig({ gpu_layers: 0 })).toBe(true);
    expect(hasCustomLoadConfig({ flash_attn: false })).toBe(true);
    expect(hasCustomLoadConfig({ cache_type: "q8_0" })).toBe(true);
    expect(hasCustomLoadConfig({ threads: 4 })).toBe(true);
  });
});

describe("validateModelLoadConfig", () => {
  it("accepts empty configs and values on exact lower/upper boundaries", () => {
    expect(validateModelLoadConfig({})).toEqual({});
    expect(
      validateModelLoadConfig({
        ctx_size: MIN_MODEL_LOAD_CONTEXT,
        gpu_layers: MIN_GPU_LAYERS,
        cache_type: "f16",
        threads: MIN_CPU_THREADS,
      }),
    ).toEqual({});
    expect(
      validateModelLoadConfig({
        ctx_size: MAX_MODEL_LOAD_CONTEXT,
        gpu_layers: MAX_GPU_LAYERS,
        cache_type: " q4_0 ",
        threads: MAX_CPU_THREADS,
      }),
    ).toEqual({});
    expect(validateModelLoadConfig({ cache_type: "   " })).toEqual({});
  });

  it("returns structured error codes for out-of-range or invalid fields", () => {
    expect(validateModelLoadConfig({ ctx_size: MIN_MODEL_LOAD_CONTEXT - 1 })).toEqual({
      ctx_size: "ctx_size_out_of_range",
    });
    expect(validateModelLoadConfig({ ctx_size: MAX_MODEL_LOAD_CONTEXT + 1 })).toEqual({
      ctx_size: "ctx_size_out_of_range",
    });
    expect(validateModelLoadConfig({ ctx_size: Number.NaN })).toEqual({
      ctx_size: "ctx_size_out_of_range",
    });
    expect(validateModelLoadConfig({ gpu_layers: MIN_GPU_LAYERS - 1 })).toEqual({
      gpu_layers: "gpu_layers_out_of_range",
    });
    expect(validateModelLoadConfig({ gpu_layers: MAX_GPU_LAYERS + 1 })).toEqual({
      gpu_layers: "gpu_layers_out_of_range",
    });
    expect(validateModelLoadConfig({ cache_type: "q2_k" })).toEqual({
      cache_type: "cache_type_invalid",
    });
    expect(validateModelLoadConfig({ threads: MIN_CPU_THREADS - 1 })).toEqual({
      threads: "threads_out_of_range",
    });
    expect(validateModelLoadConfig({ threads: MAX_CPU_THREADS + 1 })).toEqual({
      threads: "threads_out_of_range",
    });
  });
});
