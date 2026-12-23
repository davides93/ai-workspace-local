import { fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { forceLocale } from "../../shared/i18n/locale";
import { ErrorBoundary } from "./ErrorBoundary";

function Boom({ shouldThrow = true }: { shouldThrow?: boolean }) {
  if (shouldThrow) throw new Error("overlay crash");
  return <div>Recovered content</div>;
}

describe("ErrorBoundary", () => {
  afterEach(() => {
    vi.restoreAllMocks();
    forceLocale("it");
  });

  it("catches uncaught render errors in app scope and displays a full-app recovery screen with reload", () => {
    forceLocale("en");
    vi.spyOn(console, "error").mockImplementation(() => {});
    const onReload = vi.fn();

    render(
      <ErrorBoundary scope="app" onReload={onReload}>
        <Boom />
      </ErrorBoundary>,
    );

    const alert = screen.getByRole("alert");
    expect(alert).toHaveClass("boot");
    expect(
      screen.getByRole("heading", { level: 1, name: "Something went wrong in the workspace" }),
    ).toBeInTheDocument();
    expect(screen.getByText("overlay crash")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Reload" }));
    expect(onReload).toHaveBeenCalledTimes(1);
  });

  it("preserves route-level ErrorBoundary recovery behavior by default", () => {
    forceLocale("en");
    vi.spyOn(console, "error").mockImplementation(() => {});

    let shouldThrow = true;
    // biome-ignore lint/correctness/noComponentHookFactories: test-local component declared inside the test body
    function FlakyView() {
      if (shouldThrow) throw new Error("route crash");
      return <div>Route recovered</div>;
    }

    render(
      <ErrorBoundary>
        <FlakyView />
      </ErrorBoundary>,
    );

    expect(screen.getByRole("alert")).toBeInTheDocument();
    expect(screen.getByText("This page didn't load")).toBeInTheDocument();

    shouldThrow = false;
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(screen.getByText("Route recovered")).toBeInTheDocument();
  });

  it("isolates overlay failures and says so, with a way to reload", () => {
    forceLocale("en");
    const errorSpy = vi.spyOn(console, "error").mockImplementation(() => {});
    const onReload = vi.fn();

    render(
      <div>
        <main>Main content stays intact</main>
        <ErrorBoundary scope="overlay" onReload={onReload}>
          <Boom />
        </ErrorBoundary>
      </div>,
    );

    expect(screen.getByRole("main")).toHaveTextContent("Main content stays intact");
    expect(screen.getByRole("alert")).toHaveTextContent("Part of the app didn't load");
    expect(screen.queryByRole("heading")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Reload" }));
    expect(onReload).toHaveBeenCalledTimes(1);
    expect(errorSpy).toHaveBeenCalled();
  });
});
