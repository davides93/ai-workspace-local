import { afterEach, describe, expect, it, vi } from "vitest";
import { MockTransport } from "../../shared/api/mock";
import type { ConfigView, RuntimeInfo } from "../../shared/api/types";
import { dismissToast, useToasts } from "../../shared/lib/toast";
import { renderIn, screen, waitFor } from "../../test-utils/render";
import { useRefreshRuntimes, useRuntimes, useUpdateRuntimeSettings } from "../runtimes/api";
import { useConfig, useSetConfig, useSetConfigBatch } from "./api";
import type { WritableLayer } from "./model/config";
import { isMaskingActiveForRuntime } from "./model/privacy";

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

/** What the chat would say about the masking of the first runtime. */
function MaskingProbe() {
  const config = useConfig();
  const runtimes = useRuntimes();
  const refresh = useRefreshRuntimes();
  const update = useUpdateRuntimeSettings();
  const active = isMaskingActiveForRuntime(runtimes.data?.[0], config.data?.effective);
  return (
    <>
      <p data-testid="state">{`${runtimes.status}/${active ? "masked" : "no promise"}`}</p>
      <button type="button" onClick={() => void config.refetch()}>
        Read config
      </button>
      <button type="button" onClick={() => refresh.mutate()}>
        Detect
      </button>
      <button type="button" onClick={() => update.mutate({ id: "remote-openai", settings: { privacy_mode: "off" } })}>
        Save runtime
      </button>
    </>
  );
}

describe("masking said by the runtimes", () => {
  const KEY = "privacy.cloud_masking_mode";

  /** A server with one cloud runtime that follows the general setting; `state` is what it applies now. */
  async function server() {
    const api = new MockTransport();
    const base = await api.config();
    const state = { mode: "mask", reads: 0 };
    const config = (): ConfigView => ({ ...base, effective: { ...base.effective, [KEY]: state.mode } });
    const list = () =>
      [
        { id: "remote-openai", kind: "remote", is_external: true, cloud_masking: state.mode, settings: {} },
      ] as unknown as RuntimeInfo[];
    const read = vi.spyOn(api, "runtimes").mockImplementation(async () => {
      state.reads += 1;
      return list();
    });
    vi.spyOn(api, "config").mockImplementation(async () => config());
    const write = vi.spyOn(api, "setConfig").mockImplementation(async (_layer, _key, value) => {
      state.mode = String(value);
      return config();
    });
    return { api, state, list, read, write };
  }

  const shows = (text: string, timeout = 1000) =>
    waitFor(() => expect(screen.getByTestId("state")).toHaveTextContent(text), { timeout });

  /** From now on the probe must never say «masked». */
  function watch() {
    const seen: string[] = [];
    const el = screen.getByTestId("state");
    const observer = new MutationObserver(() => seen.push(el.textContent ?? ""));
    observer.observe(el, { characterData: true, childList: true, subtree: true });
    return seen;
  }

  const mount = (api: MockTransport, value = "off") =>
    renderIn(
      <>
        <MaskingProbe />
        <SingleHarness keyName={KEY} value={value} silent />
        <BatchHarness entries={[{ layer: "global", key: KEY, value }]} />
      </>,
      api,
    );

  it.each(["Save", "Save batch"])(
    "promises nothing from the write until the runtimes are read again (%s)",
    async (button) => {
      const { api, state, read, write } = await server();
      let answer = () => {};
      write.mockImplementation(async (_layer, _key, value) => {
        // Applied, with the answer still on its way.
        state.mode = String(value);
        await new Promise<void>((resolve) => {
          answer = resolve;
        });
        return api.config();
      });
      const { user } = mount(api);
      await shows("success/masked");
      read.mockRejectedValue(new Error("offline"));
      await user.click(screen.getByRole("button", { name: button }));
      await shows("success/no promise");
      const seen = watch();
      answer();
      await shows("error/no promise", 4000);
      expect(seen.join()).not.toContain("/masked");
    },
  );

  it("says masked again only once the runtimes say so", async () => {
    const { api, state } = await server();
    state.mode = "off";
    const { user } = mount(api, "strict");
    await shows("success/no promise");
    await user.click(screen.getByRole("button", { name: "Save" }));
    await shows("success/masked");
    expect(state.reads).toBe(2);
  });

  it("promises nothing when the write fails: the server may have applied it", async () => {
    const { api, read, write } = await server();
    const { user } = mount(api);
    await shows("success/masked");
    write.mockRejectedValue(new Error("connection lost"));
    read.mockRejectedValue(new Error("offline"));
    await user.click(screen.getByRole("button", { name: "Save" }));
    await shows("error/no promise", 4000);
  });

  it("does not believe a list asked for before the write and arrived after it", async () => {
    const { api, state, list, read } = await server();
    const { user } = mount(api);
    await shows("success/masked");
    const old = list();
    let answer = () => {};
    vi.spyOn(api, "refreshRuntimes").mockReturnValue(
      new Promise((resolve) => {
        answer = () => resolve(old);
      }),
    );
    await user.click(screen.getByRole("button", { name: "Detect" }));
    await user.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(state.reads).toBe(2));
    read.mockRejectedValue(new Error("offline"));
    const seen = watch();
    answer();
    await shows("error/no promise", 4000);
    expect(seen.join()).not.toContain("/masked");
  });

  it("promises nothing when the setting turns out to be changed from elsewhere", async () => {
    const { api, state, read } = await server();
    const { user } = mount(api);
    await shows("success/masked");
    state.mode = "off";
    read.mockRejectedValue(new Error("offline"));
    await user.click(screen.getByRole("button", { name: "Read config" }));
    await shows("error/no promise", 4000);
  });

  it("promises nothing after the settings of a runtime are saved and it cannot be read again", async () => {
    const { api, list, read } = await server();
    const { user } = mount(api);
    await shows("success/masked");
    vi.spyOn(api, "updateRuntimeSettings").mockResolvedValue(list()[0]);
    read.mockRejectedValue(new Error("offline"));
    await user.click(screen.getByRole("button", { name: "Save runtime" }));
    await shows("error/no promise", 4000);
  });

  it("asks again when the first list was on its way while the masking changed", async () => {
    const { api, list, state, read } = await server();
    const old = list();
    let answer = () => {};
    read.mockReturnValueOnce(
      new Promise((resolve) => {
        answer = () => resolve(old);
      }),
    );
    const { user } = mount(api, "strict");
    await waitFor(() => expect(read).toHaveBeenCalledTimes(1));
    await user.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(state.mode).toBe("strict"));
    answer();
    await shows("success/masked");
    expect(read).toHaveBeenCalledTimes(2);
  });

  it.each(["Save", "Save batch"])(
    "promises nothing when the answer to another setting shows the masking changed from elsewhere (%s)",
    async (button) => {
      const { api, state, read, write } = await server();
      write.mockImplementation(async () => api.config());
      const { user } = renderIn(
        <>
          <MaskingProbe />
          <SingleHarness keyName="update.channel" value="stable" silent />
          <BatchHarness entries={[{ layer: "global", key: "update.channel", value: "stable" }]} />
        </>,
        api,
      );
      await shows("success/masked");
      state.mode = "off";
      read.mockRejectedValue(new Error("offline"));
      await user.click(screen.getByRole("button", { name: button }));
      await shows("error/no promise", 4000);
    },
  );

  it("does not believe a detection made while writes are open, until the last one ends", async () => {
    const { api, state, write } = await server();
    const ends: Array<() => void> = [];
    write.mockImplementation(async (_layer, _key, value) => {
      await new Promise<void>((resolve) => ends.push(resolve));
      state.mode = String(value);
      return api.config();
    });
    const detect = vi.spyOn(api, "refreshRuntimes");
    detect.mockImplementation(async () => api.runtimes());
    const { user } = mount(api);
    await shows("success/masked");
    const seen = watch();
    await user.click(screen.getByRole("button", { name: "Save" }));
    await user.click(screen.getByRole("button", { name: "Save batch" }));
    await waitFor(() => expect(ends).toHaveLength(2));
    await user.click(screen.getByRole("button", { name: "Detect" }));
    await waitFor(() => expect(detect).toHaveBeenCalledTimes(1));
    ends[0]();
    await waitFor(() => expect(state.mode).toBe("off"));
    // Turned on again from elsewhere: a detection would say so, but a write is still open.
    state.mode = "mask";
    await user.click(screen.getByRole("button", { name: "Detect" }));
    await waitFor(() => expect(detect).toHaveBeenCalledTimes(2));
    await shows("success/no promise");
    ends[1]();
    await waitFor(() => expect(state.mode).toBe("off"));
    await shows("success/no promise");
    expect(seen.join()).not.toContain("/masked");
  });
});
