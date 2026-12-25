import { act, renderHook, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { MockTransport } from "../../../shared/api/mock";
import type { InstallJob, InstallPlan, RuntimeInfo } from "../../../shared/api/types";
import { dismissToast, useToasts } from "../../../shared/lib/toast";
import { createQueryClient } from "../../../shared/query/client";
import { qk } from "../../../shared/query/keys";
import { renderIn } from "../../../test-utils/render";
import { RuntimeInstall } from "../../runtimes/components/RuntimeInstall";
import { InstallRuntimeAction } from "./common";

const INSTALLABLE_RUNTIME: RuntimeInfo = {
  id: "ollama",
  name: "Ollama",
  kind: "system",
  description: "Local runtime",
  platforms: ["linux"],
  accelerators: ["cpu"],
  formats: ["gguf"],
  api: "ollama",
  capabilities: ["chat"],
  status: "installable",
  loaded_models: [],
  install_auto: true,
  settings_schema: { type: "object", properties: {} },
  settings: {},
};

const INSTALL_PLAN: InstallPlan = {
  runtime_id: "ollama",
  runtime_name: "Ollama",
  automatic: true,
  steps: [{ title: "Install", command: "install ollama" }],
  prerequisites: [{ name: "curl", ok: true }],
  note: "",
};

const RUNNING_JOB: InstallJob = {
  runtime_id: "ollama",
  state: "running",
  step: 1,
  steps: 2,
  log: ["starting…"],
};

describe("InstallRuntimeAction", () => {
  afterEach(() => {
    const { result, unmount } = renderHook(() => useToasts());
    act(() => {
      for (const item of result.current) dismissToast(item.id);
    });
    unmount();
  });

  it("renders an inline role=alert on install failure with no duplicate error toast and allows retrying", async () => {
    const api = new MockTransport();
    vi.spyOn(api, "runtimes").mockResolvedValue([INSTALLABLE_RUNTIME]);
    const installSpy = vi
      .spyOn(api, "installRuntime")
      .mockRejectedValueOnce(new Error("Disk full"))
      .mockResolvedValueOnce(RUNNING_JOB);

    const client = createQueryClient();
    client.setQueryData(qk.runtimes.list(), [INSTALLABLE_RUNTIME]);

    const { user } = renderIn(
      <InstallRuntimeAction
        candidates={[{ id: "ollama", name: "Ollama", available: false, reason: "Not installed" }]}
      />,
      api,
      client,
    );

    const button = await screen.findByRole("button", { name: "Installa Ollama" });
    await user.click(button);

    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Disk full");
    expect(button).toBeEnabled();

    const { result: toastsResult, unmount: unmountToasts } = renderHook(() => useToasts());
    expect(toastsResult.current.filter((t) => t.tone === "crit")).toHaveLength(0);
    unmountToasts();

    await user.click(button);
    await waitFor(() => expect(installSpy).toHaveBeenCalledTimes(2));
    await waitFor(() => expect(screen.queryByRole("alert")).not.toBeInTheDocument());
  });

  it("RuntimeInstall renders one inline role=alert with no duplicate critical toast when install fails", async () => {
    const api = new MockTransport();
    vi.spyOn(api, "runtimeInstallPlan").mockResolvedValue(INSTALL_PLAN);
    vi.spyOn(api, "runtimeInstall").mockResolvedValue(null);
    vi.spyOn(api, "installRuntime").mockRejectedValue(new Error("Installer failed"));

    const client = createQueryClient();
    const { user } = renderIn(<RuntimeInstall runtime={INSTALLABLE_RUNTIME} />, api, client);

    const button = await screen.findByRole("button", { name: "Installa Ollama" });
    await user.click(button);

    const alerts = await screen.findAllByRole("alert");
    expect(alerts).toHaveLength(1);
    expect(alerts[0]).toHaveTextContent("Installer failed");

    const { result: toastsResult, unmount: unmountToasts } = renderHook(() => useToasts());
    expect(toastsResult.current.filter((t) => t.tone === "crit")).toHaveLength(0);
    unmountToasts();
  });
});
