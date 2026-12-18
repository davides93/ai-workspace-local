import { QueryClient, QueryClientProvider, type UseQueryResult } from "@tanstack/react-query";
import { fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiProvider } from "../api/context";
import { ApiError } from "../api/http";
import { MockTransport } from "../api/mock";
import { forceLocale } from "../i18n/locale";
import * as systemQuery from "../query/system";
import { EmptyState, ErrorState, PageSkeleton, QueryState, SkeletonLines } from "./states";

afterEach(() => {
  vi.restoreAllMocks();
  forceLocale("it");
});

describe("EmptyState", () => {
  it("defaults to heading level 3 and supports levels 1, 2, and 3", () => {
    const { rerender } = render(<EmptyState title="Vuoto" />);
    expect(screen.getByRole("heading", { level: 3, name: "Vuoto" })).toBeInTheDocument();

    rerender(<EmptyState title="Pagina non trovata" headingLevel={1} />);
    expect(screen.getByRole("heading", { level: 1, name: "Pagina non trovata" })).toBeInTheDocument();

    rerender(<EmptyState title="Nessun risultato" headingLevel={2} />);
    expect(screen.getByRole("heading", { level: 2, name: "Nessun risultato" })).toBeInTheDocument();
  });
});

describe("ErrorState", () => {
  it("defaults to heading level 3 and supports levels 1, 2, and 3", () => {
    const { rerender } = render(<ErrorState title="Errore" error={new Error("boom")} />);
    expect(screen.getByRole("heading", { level: 3, name: "Errore" })).toBeInTheDocument();
    expect(screen.getByRole("alert")).toBeInTheDocument();

    rerender(<ErrorState title="Pagina non caricata" error={new Error("boom")} headingLevel={1} />);
    expect(screen.getByRole("heading", { level: 1, name: "Pagina non caricata" })).toBeInTheDocument();

    rerender(<ErrorState title="Sezione in errore" error={new Error("boom")} headingLevel={2} />);
    expect(screen.getByRole("heading", { level: 2, name: "Sezione in errore" })).toBeInTheDocument();
  });
});

describe("loading skeletons live regions", () => {
  it("SkeletonLines exposes sr-only localized loading text inside role=status and keeps skeletons aria-hidden", () => {
    const { container } = render(<SkeletonLines lines={3} />);
    const status = screen.getByRole("status", { name: "Caricamento" });

    const srText = within(status).getByText("Caricamento");
    expect(srText).toHaveClass("sr-only");
    expect(srText).not.toHaveAttribute("aria-hidden", "true");

    const skeletons = container.querySelectorAll(".skeleton");
    expect(skeletons).toHaveLength(3);
    for (const sk of skeletons) {
      expect(sk).toHaveAttribute("aria-hidden", "true");
    }
  });

  it("PageSkeleton exposes sr-only localized loading text inside role=status and keeps skeletons aria-hidden", () => {
    forceLocale("en");
    const { container } = render(<PageSkeleton />);
    const status = screen.getByRole("status", { name: "Loading" });

    const srText = within(status).getByText("Loading");
    expect(srText).toHaveClass("sr-only");
    expect(srText).not.toHaveAttribute("aria-hidden", "true");

    const skeletons = container.querySelectorAll(".skeleton");
    expect(skeletons.length).toBeGreaterThan(0);
    for (const sk of skeletons) {
      expect(sk).toHaveAttribute("aria-hidden", "true");
    }
  });
});

function renderWithProviders(node: React.ReactNode) {
  const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={qc}>
      <ApiProvider api={new MockTransport()}>{node}</ApiProvider>
    </QueryClientProvider>,
  );
}

function makeQuery<T>(overrides: Partial<UseQueryResult<T>>): UseQueryResult<T> {
  return {
    data: undefined,
    error: null,
    isPending: false,
    isError: false,
    isFetching: false,
    refetch: vi.fn().mockResolvedValue({}),
    ...overrides,
  } as unknown as UseQueryResult<T>;
}

describe("QueryState connection-aware behavior", () => {
  it("renders a muted offline placeholder without role=alert or retry button when workspace is offline", () => {
    forceLocale("en");
    vi.spyOn(systemQuery, "useConnection").mockReturnValue({
      system: undefined,
      needsPairing: false,
      lost: true,
      retry: vi.fn(),
      retrying: false,
    });

    const query = makeQuery<string>({
      isError: true,
      error: new ApiError(503, "workspace offline"),
    });

    const { container } = renderWithProviders(
      <QueryState query={query}>{(data) => <div>{data}</div>}</QueryState>,
    );

    expect(screen.getByText("Waiting for workspace")).toBeInTheDocument();
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Try again" })).not.toBeInTheDocument();
    expect(container.querySelector(".error-state")).toBeNull();
    expect(container.querySelector(".offline-state")).toBeInTheDocument();
  });

  it("preserves ErrorState with role=alert and Try again button when online", () => {
    forceLocale("en");
    vi.spyOn(systemQuery, "useConnection").mockReturnValue({
      system: undefined,
      needsPairing: false,
      lost: false,
      retry: vi.fn(),
      retrying: false,
    });

    const refetch = vi.fn().mockResolvedValue({});
    const query = makeQuery<string>({
      isError: true,
      error: new Error("single endpoint failure"),
      refetch,
    });

    renderWithProviders(
      <QueryState query={query}>{(data) => <div>{data}</div>}</QueryState>,
    );

    expect(screen.getByRole("alert")).toBeInTheDocument();
    expect(screen.getByText("single endpoint failure")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(refetch).toHaveBeenCalledTimes(1);
  });

  it("preserves cached data during an outage when query.data is defined", () => {
    forceLocale("en");
    vi.spyOn(systemQuery, "useConnection").mockReturnValue({
      system: undefined,
      needsPairing: false,
      lost: true,
      retry: vi.fn(),
      retrying: false,
    });

    const query = makeQuery<string>({
      isError: true,
      error: new ApiError(503, "workspace offline"),
      data: "Cached panel content",
    });

    renderWithProviders(
      <QueryState query={query}>{(data) => <div>{data}</div>}</QueryState>,
    );

    expect(screen.getByText("Cached panel content")).toBeInTheDocument();
    expect(screen.queryByText("Waiting for workspace")).not.toBeInTheDocument();
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("does not suppress 401 unauthorized errors", () => {
    forceLocale("en");
    vi.spyOn(systemQuery, "useConnection").mockReturnValue({
      system: undefined,
      needsPairing: false,
      lost: true,
      retry: vi.fn(),
      retrying: false,
    });

    const query = makeQuery<string>({
      isError: true,
      error: new ApiError(401, "unauthorized"),
    });

    renderWithProviders(
      <QueryState query={query}>{(data) => <div>{data}</div>}</QueryState>,
    );

    expect(screen.getByRole("alert")).toBeInTheDocument();
    expect(screen.queryByText("Waiting for workspace")).not.toBeInTheDocument();
  });
});
