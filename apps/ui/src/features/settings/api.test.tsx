import { afterEach, describe, expect, it, vi } from "vitest";
import { MockTransport } from "../../shared/api/mock";
import { dismissToast, useToasts } from "../../shared/lib/toast";
import { renderIn, screen, waitFor } from "../../test-utils/render";
import { useRuntimes } from "../runtimes/api";
import { useSetConfig, useSetConfigBatch } from "./api";
import type { WritableLayer } from "./model/config";

function ToastProbe() {
  const toasts = useToasts();
  return (
    <ul data-testid="toasts">
      {toasts.map((item) => (
        <li key={item.id} data-tone={item.tone ?? "info"}>
          {item.text}
        </li>
      ))}
    </ul>
  );
}

function SingleHarness({
  layer = "global",
  keyName = "routing.mode",
  value = "hybrid_auto",
  silent = false,
}: {
  layer?: WritableLayer;
  keyName?: string;
  value?: unknown;
  silent?: boolean;
}) {
  const setConfig = useSetConfig();
  return (
    <>
      <button type="button" onClick={() => setConfig.mutate({ layer, key: keyName, value, title: "Routing", silent })}>
        Save
      </button>
      <ToastProbe />
    </>
  );
}

function BatchHarness({ entries }: { entries: Array<{ layer: WritableLayer; key: string; value: unknown }> }) {
  const batch = useSetConfigBatch();
  return (
    <>
      <button type="button" onClick={() => batch.mutate({ entries, title: "Strict offline" })}>
        Save batch
      </button>
      <ToastProbe />
    </>
  );
}

function RuntimesReader() {
  useRuntimes();
  return null;
}

describe("settings api mutations", () => {
  afterEach(async () => {
    vi.restoreAllMocks();
    for (let id = 1; id <= 200; id++) dismissToast(id);
    const api = new MockTransport();
    await api.setConfig("device", "routing.mode", null);
    await api.setConfig("device", "privacy.allow_cloud_models", null);
    await api.setConfig("device", "search.provider", null);
    await api.setConfig("device", "update.auto_check", null);
  });

  it("suppresses per-key toasts when silent is true", async () => {
    const api = new MockTransport();
    const { user } = renderIn(<SingleHarness silent />, api);

    await user.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(async () => {
      const cfg = await api.config();
      expect(cfg.effective["routing.mode"]).toBe("hybrid_auto");
    });
    expect(screen.getByTestId("toasts").children).toHaveLength(0);
  });

  it("reads the runtimes again after a privacy setting: each one says the masking it applies", async () => {
    const api = new MockTransport();
    vi.spyOn(api, "setConfig").mockImplementation(() => api.config());
    const runtimes = vi.spyOn(api, "runtimes");
    const key = "privacy.cloud_masking_mode";
    const { user } = renderIn(
      <>
        <RuntimesReader />
        <SingleHarness keyName={key} value="off" silent />
        <BatchHarness entries={[{ layer: "global", key, value: "mask" }]} />
      </>,
      api,
    );
    await waitFor(() => expect(runtimes).toHaveBeenCalledTimes(1));
    await user.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(runtimes).toHaveBeenCalledTimes(2));
    await user.click(screen.getByRole("button", { name: "Save batch" }));
    await waitFor(() => expect(runtimes).toHaveBeenCalledTimes(3));
  });

  it("warns when a higher layer still shadows the written value", async () => {
    const api = new MockTransport();
    await api.setConfig("device", "routing.mode", "local_only");

    const { user } = renderIn(<SingleHarness layer="global" keyName="routing.mode" value="hybrid_auto" />, api);
    await user.click(screen.getByRole("button", { name: "Save" }));

    await waitFor(() => {
      const items = [...screen.getByTestId("toasts").querySelectorAll("li")];
      expect(items).toHaveLength(1);
      expect(items[0].textContent).toContain("prevale lo strato device");
    });
  });

  it("executes batch writes sequentially and emits one summary toast on success", async () => {
    const api = new MockTransport();
    const order: string[] = [];
    const origSetConfig = api.setConfig.bind(api);
    let inFlight = 0;
    let maxConcurrent = 0;
    vi.spyOn(api, "setConfig").mockImplementation(async (layer, key, value) => {
      inFlight += 1;
      maxConcurrent = Math.max(maxConcurrent, inFlight);
      order.push(`${layer}:${key}`);
      await new Promise((r) => setTimeout(r, 5));
      const res = await origSetConfig(layer, key, value);
      inFlight -= 1;
      return res;
    });

    const { user } = renderIn(
      <BatchHarness
        entries={[
          { layer: "device", key: "privacy.allow_cloud_models", value: false },
          { layer: "device", key: "search.provider", value: "off" },
          { layer: "device", key: "update.auto_check", value: false },
        ]}
      />,
      api,
    );

    await user.click(screen.getByRole("button", { name: "Save batch" }));

    await waitFor(() => {
      const items = [...screen.getByTestId("toasts").querySelectorAll("li")];
      expect(items).toHaveLength(1);
      expect(items[0].textContent).toBe("«Strict offline» salvato nello strato device");
    });
    expect(maxConcurrent).toBe(1);
    expect(order).toEqual(["device:privacy.allow_cloud_models", "device:search.provider", "device:update.auto_check"]);
  });

  it("stops batch writes on the first error and emits one critical error toast", async () => {
    const api = new MockTransport();
    const origSetConfig = api.setConfig.bind(api);
    const spy = vi.spyOn(api, "setConfig").mockImplementation(async (layer, key, value) => {
      if (key === "search.provider") throw new Error("Disk full");
      return origSetConfig(layer, key, value);
    });

    const { user } = renderIn(
      <BatchHarness
        entries={[
          { layer: "global", key: "privacy.allow_cloud_models", value: false },
          { layer: "global", key: "search.provider", value: "off" },
          { layer: "global", key: "update.auto_check", value: false },
        ]}
      />,
      api,
    );

    await user.click(screen.getByRole("button", { name: "Save batch" }));

    await waitFor(() => {
      const items = [...screen.getByTestId("toasts").querySelectorAll("li")];
      expect(items).toHaveLength(1);
      expect(items[0]).toHaveAttribute("data-tone", "crit");
      expect(items[0].textContent).toContain("Disk full");
    });
    expect(spy).toHaveBeenCalledTimes(2);
    expect(spy).not.toHaveBeenCalledWith("global", "update.auto_check", false);
  });
});
