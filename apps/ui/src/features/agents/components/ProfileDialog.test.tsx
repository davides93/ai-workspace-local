import { fireEvent } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { applyMockUiMode } from "../../../shared/api/mock/scenario";
import type { InferenceProfile, LocalModel, RuntimeInfo } from "../../../shared/api/types";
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

  it("shows inherited model load_config hints and saves profile-level hardware load overrides", async () => {
    applyMockUiMode("developer");
    const onSave = vi.fn();
    const modelWithLoad: LocalModel = {
      ...model,
      load_config: {
        ctx_size: 16384,
        gpu_layers: 28,
        flash_attn: true,
        cache_type: "q8_0",
        threads: 6,
      },
    };
    const profileNoOverride: InferenceProfile = {
      ...baseProfile,
      params: { temperature: 0.7, max_tokens: 512 },
    };
    renderIn(
      <ProfileDialog
        profile={profileNoOverride}
        profiles={[profileNoOverride]}
        runtimes={[runtime]}
        models={[modelWithLoad]}
        saving={false}
        onSave={onSave}
        onClose={vi.fn()}
      />,
    );

    await waitFor(() => expect(document.getElementById("pf-ctx")).not.toBeNull());
    expect(document.getElementById("pf-ctx")).toHaveAttribute("min", "512");
    expect(document.getElementById("pf-ctx")).toHaveAttribute("max", "1048576");
    expect(document.getElementById("pf-ctx")).toHaveAttribute("placeholder", "16384");
    expect(document.getElementById("pf-gpu-layers")).toHaveAttribute("min", "-1");
    expect(document.getElementById("pf-gpu-layers")).toHaveAttribute("max", "999");
    expect(document.getElementById("pf-gpu-layers")).toHaveAttribute("placeholder", "28");
    expect(document.getElementById("pf-threads")).toHaveAttribute("min", "1");
    expect(document.getElementById("pf-threads")).toHaveAttribute("max", "256");
    expect(document.getElementById("pf-threads")).toHaveAttribute("placeholder", "6");
    const cacheSelect = document.getElementById("pf-cache-type") as HTMLSelectElement;
    expect(Array.from(cacheSelect.options).map((o) => o.value)).toEqual(["", "f16", "q8_0", "q4_0"]);

    // Override gpu_layers, flash_attn, cache_type, and threads in the profile
    fireEvent.change(document.getElementById("pf-gpu-layers")!, { target: { value: "0" } });
    fireEvent.change(document.getElementById("pf-flash-attn")!, { target: { value: "off" } });
    fireEvent.change(document.getElementById("pf-cache-type")!, { target: { value: "q4_0" } });
    fireEvent.change(document.getElementById("pf-threads")!, { target: { value: "4" } });

    const saveBtn = document.querySelector(".overlay-foot .btn.primary") as HTMLButtonElement;
    fireEvent.click(saveBtn);

    await waitFor(() => expect(onSave).toHaveBeenCalledTimes(1));
    const saved = onSave.mock.calls[0][0] as InferenceProfile;
    expect(saved.params.gpu_layers).toBe(0);
    expect(saved.params.flash_attn).toBe(false);
    expect(saved.params.cache_type).toBe("q4_0");
    expect(saved.params.threads).toBe(4);
  });

  it("hides hardware load overrides for remote runtimes", async () => {
    applyMockUiMode("developer");
    const remoteRuntime: RuntimeInfo = { ...runtime, id: "openai-remote", kind: "remote" };
    const remoteProfile: InferenceProfile = { ...baseProfile, runtime_id: "openai-remote" };
    renderIn(
      <ProfileDialog
        profile={remoteProfile}
        profiles={[remoteProfile]}
        runtimes={[remoteRuntime]}
        models={[model]}
        saving={false}
        onSave={vi.fn()}
        onClose={vi.fn()}
      />,
    );

    await waitFor(() => expect(document.getElementById("pf-temp")).not.toBeNull());
    expect(document.getElementById("pf-gpu-layers")).toBeNull();
  });
});
