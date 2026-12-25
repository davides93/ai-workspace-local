import { afterEach, describe, expect, it, vi } from "vitest";
import { MockTransport } from "../../../shared/api/mock";
import type { CatalogModel, DownloadProgress } from "../../../shared/api/types";
import { setLanguageSetting } from "../../../shared/i18n";
import { renderIn, screen, waitFor } from "../../../test-utils/render";
import { CatalogCard } from "./CatalogCard";

afterEach(() => {
  setLanguageSetting("it");
});

const baseModel = (over: Partial<CatalogModel> = {}): CatalogModel => ({
  id: "qwen-2.5-7b",
  name: "Qwen 2.5 7B",
  family: "qwen2.5",
  publisher: "Qwen",
  license: "Apache-2.0",
  description: "Fast local model",
  params_b: 7,
  format: "gguf",
  quant: "Q4_K_M",
  context_length: 32768,
  size_bytes: 4_500_000_000,
  min_memory_mb: 6144,
  tags: ["chat"],
  capabilities: ["chat", "tools"],
  fit: "great",
  fit_detail: "Fits comfortably in memory",
  downloadable: true,
  installed: false,
  runtime_compat: [{ id: "llama.cpp", name: "llama.cpp", available: true, reason: "" }],
  source: { kind: "hf", repo: "Qwen/Qwen2.5-7B-Instruct-GGUF", file: "qwen2.5-7b-q4_k_m.gguf" },
  ...over,
});

const baseJob = (over: Partial<DownloadProgress> = {}): DownloadProgress => ({
  id: "job_1",
  model_id: "qwen-2.5-7b",
  file: "qwen2.5-7b-q4_k_m.gguf",
  status: "running",
  received: 1_000_000_000,
  total: 4_500_000_000,
  provider: "hf",
  model_ref: "Qwen/Qwen2.5-7B-Instruct-GGUF",
  variant: "Q4_K_M",
  files_total: 1,
  files_done: 0,
  speed_bps: 25_000_000,
  dest: "/models/qwen2.5-7b-q4_k_m.gguf",
  ...over,
});

describe("CatalogCard soft-disabled pending buttons", () => {
  it("soft-disables Download with pending, aria-busy, aria-disabled, and retains focus while starting", async () => {
    setLanguageSetting("en");
    const api = new MockTransport();
    let releasePull!: () => void;
    const pullSpy = vi.fn(
      () =>
        new Promise<DownloadProgress>((resolve) => {
          releasePull = () => resolve(baseJob({ status: "queued", received: 0, speed_bps: 0 }));
        }),
    );
    api.pullModel = pullSpy;

    const { user } = renderIn(<CatalogCard model={baseModel()} onSetToken={vi.fn()} />, api);
    const downloadBtn = screen.getByRole("button", { name: /Download/i });
    await user.click(downloadBtn);

    await waitFor(() => expect(downloadBtn).toHaveAttribute("aria-busy", "true"));
    expect(downloadBtn).not.toBeDisabled();
    expect(downloadBtn).toHaveAttribute("aria-disabled", "true");
    expect(downloadBtn).toHaveFocus();
    expect(downloadBtn.querySelector(".btn-spinner")).not.toBeNull();

    await user.click(downloadBtn);
    expect(pullSpy).toHaveBeenCalledTimes(1);

    releasePull();
    await waitFor(() => expect(downloadBtn).not.toHaveAttribute("aria-busy"));
  });

  it("keeps native disabled attribute when model is incompatible (blocked)", () => {
    setLanguageSetting("en");
    const blocked = baseModel({ fit: "no", fit_detail: "Requires 48 GB RAM", downloadable: true });
    renderIn(<CatalogCard model={blocked} onSetToken={vi.fn()} />);
    const btn = screen.getByRole("button", { name: /Not compatible/i });
    expect(btn).toBeDisabled();
    expect(btn).not.toHaveAttribute("aria-busy");
  });

  it("soft-disables Cancel with pending and retains focus while canceling a download", async () => {
    setLanguageSetting("en");
    const api = new MockTransport();
    let releaseCancel!: () => void;
    const cancelSpy = vi.fn(
      () =>
        new Promise<DownloadProgress>((resolve) => {
          releaseCancel = () => resolve(baseJob({ status: "cancelled" }));
        }),
    );
    api.cancelDownload = cancelSpy;
    const job = baseJob();

    const { user } = renderIn(<CatalogCard model={baseModel()} job={job} onSetToken={vi.fn()} />, api);
    const cancelBtn = screen.getByRole("button", { name: "Cancel" });
    await user.click(cancelBtn);

    await waitFor(() => expect(cancelBtn).toHaveAttribute("aria-busy", "true"));
    expect(cancelBtn).not.toBeDisabled();
    expect(cancelBtn).toHaveAttribute("aria-disabled", "true");
    expect(cancelBtn).toHaveFocus();
    expect(cancelBtn.querySelector(".btn-spinner")).not.toBeNull();

    await user.click(cancelBtn);
    expect(cancelSpy).toHaveBeenCalledTimes(1);

    releaseCancel();
    await waitFor(() => expect(cancelBtn).not.toHaveAttribute("aria-busy"));
  });
});
