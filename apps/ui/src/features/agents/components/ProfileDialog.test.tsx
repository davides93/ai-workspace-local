import { fireEvent } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { InferenceProfile, LocalModel, RuntimeInfo } from "../../../shared/api/types";
import { applyMockUiMode } from "../../../shared/api/mock/scenario";
import { renderIn, waitFor } from "../../../test-utils/render";
import { ProfileDialog } from "./ProfileDialog";

const runtime: RuntimeInfo = {
  id: "rt-1",
  name: "llama.cpp",
  kind: "sidecar",
  description: "Local runtime",
  platforms: ["linux"],
  accelerators: ["cpu"],
  formats: ["gguf"],
  api: "openai",
  status: "running",
  capabilities: ["chat"],
  loaded_models: [],
  settings_schema: { type: "object", properties: {} },
  settings: {},
};

const model: LocalModel = {
  id: "m1",
  name: "Gemma 4B",
  format: "gguf",
  size_bytes: 2_000_000_000,
  capabilities: ["chat"],
  runtimes: ["rt-1"],
  runtime_compat: [{ id: "rt-1", name: "llama.cpp", available: true, reason: "" }],
  origin: "manual",
  removable: true,
  fit: "",
  fit_detail: "OK",
};

const baseProfile: InferenceProfile = {
  id: "p1",
  name: "Fast",
  runtime_id: "rt-1",
  model: "m1",
  params: {
    temperature: 0.7,
    context: 4096,
    max_tokens: 512,
    thinking_budget: 256,
    top_p: 0.9,
    adapters: [{ path: "/tmp/adapter.gguf", scale: 1 }],
  },
};

describe("ProfileDialog ARIA associations", () => {
  it("applies aria-invalid and aria-describedby to parameter inputs and keeps pf-adapter-scale aria-invalid=false", async () => {
    applyMockUiMode("developer");
    renderIn(
      <ProfileDialog
        profile={baseProfile}
        profiles={[baseProfile]}
        runtimes={[runtime]}
        models={[model]}
        saving={false}
        onSave={vi.fn()}
        onClose={vi.fn()}
      />,
    );

    await waitFor(() => expect(document.getElementById("pf-temp")).not.toBeNull());

    const temp = document.getElementById("pf-temp")!;
    const ctx = document.getElementById("pf-ctx")!;
    const max = document.getElementById("pf-max")!;
    const tbudget = document.getElementById("pf-tbudget")!;
    const topp = document.getElementById("pf-topp")!;
    const adapter = document.getElementById("pf-adapter")!;
    const adapterScale = document.getElementById("pf-adapter-scale")!;

    // Trigger validation errors on all 5 parameters; runtime has no adapter_format so existing adapter path errors too.
    fireEvent.change(temp, { target: { value: "5" } });
    fireEvent.change(ctx, { target: { value: "100" } });
    fireEvent.change(max, { target: { value: "0" } });
    fireEvent.change(tbudget, { target: { value: "0" } });
    fireEvent.change(topp, { target: { value: "2" } });

    for (const input of [temp, ctx, max, tbudget, topp]) {
      expect(input).toHaveAttribute("aria-invalid", "true");
      const firstId = (input.getAttribute("aria-describedby") ?? "").split(" ")[0];
      expect(firstId).toBeTruthy();
      expect(document.getElementById(firstId)?.getAttribute("role")).toBe("alert");
    }

    expect(adapter).toHaveAttribute("aria-invalid", "true");
    const adapterErrId = (adapter.getAttribute("aria-describedby") ?? "").split(" ")[0];
    expect(document.getElementById(adapterErrId)?.getAttribute("role")).toBe("alert");
    expect(adapterScale).toHaveAttribute("aria-invalid", "false");
  });
});
