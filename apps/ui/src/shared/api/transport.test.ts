import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { t } from "../i18n";
import { createTransport } from "./transport";

function stubBrowser(search = "") {
  const url = `http://localhost:5173/${search}`;
  vi.stubGlobal("window", {});
  vi.stubGlobal("location", {
    href: url,
    origin: "http://localhost:5173",
    pathname: "/",
    search,
    hash: "",
  });
  vi.stubGlobal("history", { replaceState: vi.fn() });
}

describe("createTransport", () => {
  const originalDev = import.meta.env.DEV;

  beforeEach(() => {
    import.meta.env.DEV = originalDev;
    stubBrowser("");
  });

  afterEach(() => {
    import.meta.env.DEV = originalDev;
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });

  it("uses MockTransport when __AIW_FORCE_MOCK__ is true even in production", async () => {
    import.meta.env.DEV = false;
    vi.stubGlobal("__AIW_FORCE_MOCK__", true);
    const fetchSpy = vi.fn();
    vi.stubGlobal("fetch", fetchSpy);

    const transport = await createTransport();

    expect(transport.kind).toBe("mock");
    expect(transport.capabilities.demo).toBe(true);
    expect(fetchSpy).not.toHaveBeenCalled();
  });

  it("selects MockTransport for ?demo=1 in development", async () => {
    import.meta.env.DEV = true;
    stubBrowser("?demo=1");
    const fetchSpy = vi.fn();
    vi.stubGlobal("fetch", fetchSpy);

    const transport = await createTransport();

    expect(transport.kind).toBe("mock");
    expect(transport.capabilities.demo).toBe(true);
    expect(fetchSpy).not.toHaveBeenCalled();
  });

  it("ignores ?demo=1 in production and uses HttpTransport", async () => {
    import.meta.env.DEV = false;
    stubBrowser("?demo=1");
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => new Response(JSON.stringify({ mode: "local" }), { status: 200 })),
    );

    const transport = await createTransport();

    expect(transport.kind).toBe("http");
    expect(transport.capabilities.demo).toBe(false);
  });

  it("returns HttpTransport on 401 so LAN pairing can proceed in both dev and production", async () => {
    for (const dev of [true, false]) {
      import.meta.env.DEV = dev;
      vi.stubGlobal(
        "fetch",
        vi.fn(async () => new Response("Unauthorized", { status: 401 })),
      );

      const transport = await createTransport();

      expect(transport.kind).toBe("http");
      expect(transport.capabilities.pairing).toBe(true);
    }
  });

  it("falls back to MockTransport with notice when backend is unreachable in development", async () => {
    import.meta.env.DEV = true;
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => {
        throw new TypeError("Failed to fetch");
      }),
    );

    const transport = await createTransport();

    expect(transport.kind).toBe("mock");
    expect(transport.capabilities.demo).toBe(true);
    expect(transport.notice).toBe(t("shell.backend_unreachable_demo"));
  });

  it("rethrows unreachable-backend errors in production so BootError can render", async () => {
    import.meta.env.DEV = false;
    const networkError = new TypeError("Failed to fetch");
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => {
        throw networkError;
      }),
    );

    await expect(createTransport()).rejects.toThrow(networkError);
  });
});
