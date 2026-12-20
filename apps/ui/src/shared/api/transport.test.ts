import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { t } from "../i18n";
import { createBootTransport, createTransport } from "./transport";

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

describe("createBootTransport", () => {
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

  it("invokes GET /api/system once, runs GET /api/config in parallel, and returns both payloads on 200", async () => {
    import.meta.env.DEV = false;
    const systemPayload = { version: "0.5.0", mode: "daemon" };
    const configPayload = {
      effective: { "ui.mode": "developer" },
      layers: [],
      schema: { type: "object", properties: {} },
    };

    let resolveSystem!: (r: Response) => void;
    let resolveConfig!: (r: Response) => void;
    const requestedPaths: string[] = [];

    const fetchSpy = vi.fn((input: string | URL | Request) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      const pathname = new URL(url, "http://localhost:5173").pathname;
      requestedPaths.push(pathname);
      if (pathname === "/api/system") {
        return new Promise<Response>((resolve) => {
          resolveSystem = resolve;
        });
      }
      if (pathname === "/api/config") {
        return new Promise<Response>((resolve) => {
          resolveConfig = resolve;
        });
      }
      return Promise.reject(new Error(`Unexpected fetch: ${pathname}`));
    });
    vi.stubGlobal("fetch", fetchSpy);

    const bootPromise = createBootTransport();

    // Wait for both parallel requests to be initiated before either resolves.
    await vi.waitFor(() => {
      expect(requestedPaths).toContain("/api/system");
      expect(requestedPaths).toContain("/api/config");
    });

    resolveSystem(new Response(JSON.stringify(systemPayload), { status: 200 }));
    resolveConfig(new Response(JSON.stringify(configPayload), { status: 200 }));

    const boot = await bootPromise;
    expect(boot.api.kind).toBe("http");
    expect(boot.initialSystem).toEqual(systemPayload);
    expect(boot.initialConfig).toEqual(configPayload);
    expect(requestedPaths.filter((p) => p === "/api/system")).toHaveLength(1);
    expect(requestedPaths.filter((p) => p === "/api/config")).toHaveLength(1);
  });

  it("discards GET /api/config failure and still resolves with initialSystem on 200", async () => {
    import.meta.env.DEV = false;
    const systemPayload = { version: "0.5.0", mode: "daemon" };
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: string | URL | Request) => {
        const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
        if (url.endsWith("/api/system")) return new Response(JSON.stringify(systemPayload), { status: 200 });
        return new Response("Internal Server Error", { status: 500 });
      }),
    );

    const boot = await createBootTransport();
    expect(boot.api.kind).toBe("http");
    expect(boot.initialSystem).toEqual(systemPayload);
    expect(boot.initialConfig).toBeUndefined();
  });

  it("returns HttpTransport without seeded data on 401 so pairing proceeds", async () => {
    for (const dev of [true, false]) {
      import.meta.env.DEV = dev;
      vi.stubGlobal(
        "fetch",
        vi.fn(async () => new Response("Unauthorized", { status: 401 })),
      );

      const boot = await createBootTransport();
      expect(boot.api.kind).toBe("http");
      expect(boot.api.capabilities.pairing).toBe(true);
      expect(boot.initialSystem).toBeUndefined();
      expect(boot.initialConfig).toBeUndefined();
    }
  });

  it("falls back to MockTransport without seeded data on network failure in development", async () => {
    import.meta.env.DEV = true;
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => {
        throw new TypeError("Failed to fetch");
      }),
    );

    const boot = await createBootTransport();
    expect(boot.api.kind).toBe("mock");
    expect(boot.api.notice).toBe(t("shell.backend_unreachable_demo"));
    expect(boot.initialSystem).toBeUndefined();
    expect(boot.initialConfig).toBeUndefined();
  });

  it("rethrows network failure in production", async () => {
    import.meta.env.DEV = false;
    const networkError = new TypeError("Failed to fetch");
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => {
        throw networkError;
      }),
    );

    await expect(createBootTransport()).rejects.toThrow(networkError);
  });
});
