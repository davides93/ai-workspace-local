import type { UseQueryResult } from "@tanstack/react-query";
import { screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { MockTransport } from "../../../shared/api/mock";
import type { TrainDoctor, TrainJob } from "../../../shared/api/types";
import { createQueryClient } from "../../../shared/query/client";
import { renderIn } from "../../../test-utils/render";
import { JobsTab } from "./JobsTab";

const FAILED_JOB: TrainJob = {
  id: "job-1",
  name: "LoRA · mlx · qwen2.5-7b-instruct",
  method: "sft",
  trainer: "mlx",
  base_model: "qwen2.5-7b-instruct",
  dataset_id: "ds-1",
  params: {},
  status: "failed",
  created_at: new Date().toISOString(),
  log_path: "/tmp/job-1.log",
};

const DOCTOR_QUERY = {
  data: undefined,
  isPending: true,
  isError: false,
  isFetching: false,
} as unknown as UseQueryResult<TrainDoctor>;

const JOBS_QUERY = {
  data: [FAILED_JOB],
  isPending: false,
  isError: false,
  isFetching: false,
} as unknown as UseQueryResult<TrainJob[]>;

describe("JobsTab JobLog", () => {
  it("shows a localized role=alert with a retry button instead of an empty-log message when log retrieval fails", async () => {
    const api = new MockTransport();
    let shouldFail = true;
    const logSpy = vi.spyOn(api, "trainJobLog").mockImplementation(async () => {
      if (shouldFail) throw new Error("Backend request timed out");
      return ["step 1/10 loss=0.42", "done"];
    });

    const client = createQueryClient();
    client.setDefaultOptions({ queries: { retry: false } });

    const { user } = renderIn(<JobsTab doctor={DOCTOR_QUERY} jobs={JOBS_QUERY} datasets={[]} />, api, client);

    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Impossibile caricare il log dell'addestramento: Backend request timed out");
    expect(screen.queryByText("Il log è ancora vuoto.")).not.toBeInTheDocument();

    const retry = screen.getByRole("button", { name: "Riprova" });
    shouldFail = false;
    await user.click(retry);

    await waitFor(() => expect(screen.queryByRole("alert")).not.toBeInTheDocument());
    expect(logSpy).toHaveBeenCalledTimes(2);
    expect(screen.getByText(/step 1\/10 loss=0\.42/)).toBeInTheDocument();
  });
});
