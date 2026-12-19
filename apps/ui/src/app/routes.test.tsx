import { Suspense } from "react";
import { render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { createLazyView, ROUTES } from "./routes";

describe("ROUTES preload", () => {
  it("invokes the route module loader once and reuses the same load when React.lazy mounts the view", async () => {
    function SampleView() {
      return <h1>Sample view loaded</h1>;
    }

    const load = vi.fn(async () => ({ SampleView }));
    const { View, preload } = createLazyView(load, "SampleView");

    const first = preload();
    const second = preload();
    expect(first).toBe(second);
    expect(load).toHaveBeenCalledTimes(1);

    await first;

    render(
      <Suspense fallback={<div>loading</div>}>
        <View />
      </Suspense>,
    );

    expect(await screen.findByRole("heading", { name: "Sample view loaded" })).toBeInTheDocument();
    expect(load).toHaveBeenCalledTimes(1);
  });

  it("clears the memoized promise if preload rejects so a subsequent attempt can retry", async () => {
    function RecoveredView() {
      return <h1>Recovered view</h1>;
    }

    const load = vi
      .fn<() => Promise<{ RecoveredView: typeof RecoveredView }>>()
      .mockRejectedValueOnce(new Error("transient chunk error"))
      .mockResolvedValueOnce({ RecoveredView });

    const { View, preload } = createLazyView(load, "RecoveredView");

    await expect(preload()).rejects.toThrow("transient chunk error");
    expect(load).toHaveBeenCalledTimes(1);

    render(
      <Suspense fallback={<div>loading</div>}>
        <View />
      </Suspense>,
    );

    expect(await screen.findByRole("heading", { name: "Recovered view" })).toBeInTheDocument();
    expect(load).toHaveBeenCalledTimes(2);
  });

  it("exposes a memoized preload function on every route in ROUTES", () => {
    expect(ROUTES).toHaveLength(19);
    for (const route of ROUTES) {
      expect(typeof route.preload).toBe("function");
    }
    const home = ROUTES.find((r) => r.id === "home")!;
    expect(home.preload()).toBe(home.preload());
  });
});
