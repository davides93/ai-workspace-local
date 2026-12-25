import { screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { MockTransport } from "../../../shared/api/mock";
import type { DownloadProgress } from "../../../shared/api/types";
import { renderIn } from "../../../test-utils/render";
import { DownloadsTab } from "./DownloadsTab";

const JOB: DownloadProgress = {
  id: "dl_1",
  model_id: "qwen3-8b",
  file: "qwen3-8b.gguf",
  received: 1024,
  total: 4096,
  status: "running",
  provider: "hf",
  model_ref: "qwen3-8b",
  variant: "Q4_K_M",
  files_total: 1,
  files_done: 0,
  speed_bps: 512,
  dest: "/models/qwen3-8b.gguf",
};

describe("DownloadsTab catalog gating", () => {
  it("does not call catalog when the download queue is empty", async () => {
    const api = new MockTransport();
    const catalogSpy = vi.spyOn(api, "catalog");

    renderIn(<DownloadsTab jobs={[]} />, api);
    expect(screen.getByRole("heading", { name: "Nessun download" })).toBeInTheDocument();
    await new Promise((r) => setTimeout(r, 50));

    expect(catalogSpy).not.toHaveBeenCalled();
  });

  it("calls catalog when there is at least one download job", async () => {
    const api = new MockTransport();
    const catalogSpy = vi.spyOn(api, "catalog");

    renderIn(<DownloadsTab jobs={[JOB]} />, api);
    await waitFor(() => expect(catalogSpy).toHaveBeenCalledTimes(1));
  });
});
