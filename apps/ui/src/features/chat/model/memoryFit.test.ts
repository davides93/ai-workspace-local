import { describe, expect, it } from "vitest";
import type { LocalModel } from "../../../shared/api/types";
import { memoryFitNotice } from "./memoryFit";

const model = (fit: LocalModel["fit"], fit_detail = ""): LocalModel => ({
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
