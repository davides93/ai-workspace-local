import { describe, expect, it } from "vitest";
import type { LocalModel } from "../../../shared/api/types";
import { findLocalModel, memoryFitNotice } from "./memoryFit";

const model = (fit: LocalModel["fit"], fit_detail = "", overrides: Partial<LocalModel> = {}): LocalModel => ({
  id: "m",
  name: "M",
  format: "gguf",
  size_bytes: 1,
  capabilities: [],
  runtimes: [],
  origin: "aiw",
  removable: true,
  runtime_compat: [],
  fit,
  fit_detail,
  ...overrides,
});

describe("findLocalModel", () => {
  const models = [
    model("tight", "servono 9 GB", { id: "qwen3-8b-q4_k_m", name: "Qwen3 8B" }),
    model("no", "servono 16 GB", { id: "llama3-70b-q4", name: "Llama 3 70B" }),
  ];

  it("resolves a model by id or name", () => {
    expect(findLocalModel(models, "qwen3-8b-q4_k_m")?.name).toBe("Qwen3 8B");
    expect(findLocalModel(models, "Qwen3 8B")?.id).toBe("qwen3-8b-q4_k_m");
    expect(findLocalModel(models, "Llama 3 70B")?.id).toBe("llama3-70b-q4");
  });

  it("returns undefined for missing, empty, or unknown references", () => {
    expect(findLocalModel(undefined, "qwen3-8b-q4_k_m")).toBeUndefined();
    expect(findLocalModel(models, undefined)).toBeUndefined();
    expect(findLocalModel(models, null)).toBeUndefined();
    expect(findLocalModel(models, "")).toBeUndefined();
    expect(findLocalModel(models, "unknown-model")).toBeUndefined();
  });

  it("feeds memoryFitNotice for tight and no fits when matched by id or name", () => {
    expect(memoryFitNotice(findLocalModel(models, "Qwen3 8B"))).toMatchObject({ fit: "tight", detail: "servono 9 GB" });
    expect(memoryFitNotice(findLocalModel(models, "llama3-70b-q4"))).toMatchObject({
      fit: "no",
      detail: "servono 16 GB",
    });
    expect(memoryFitNotice(findLocalModel(models, "Llama 3 70B"))).toMatchObject({
      fit: "no",
      detail: "servono 16 GB",
    });
  });
});

describe("memoryFitNotice", () => {
  it("says nothing for unknown, unrated or comfortable models", () => {
    expect(memoryFitNotice(undefined)).toBeNull();
    expect(memoryFitNotice(model(""))).toBeNull();
    expect(memoryFitNotice(model("great"))).toBeNull();
    expect(memoryFitNotice(model("ok"))).toBeNull();
  });
  it("warns when it is tight or does not fit, keeping the backend's reason", () => {
    expect(memoryFitNotice(model("tight", "servono 9 GB"))).toMatchObject({ fit: "tight", detail: "servono 9 GB" });
    expect(memoryFitNotice(model("no"))?.fit).toBe("no");
  });
});
