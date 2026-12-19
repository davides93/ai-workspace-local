import type { UseQueryResult } from "@tanstack/react-query";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AgentList } from "../../features/agents/components/AgentList";
import { SessionList } from "../../features/chat/components/SessionList";
import { AddDocuments } from "../../features/documents/components/AddDocuments";
import { SearchBox } from "../../features/documents/components/SearchBox";
import { RuntimesView } from "../../features/runtimes/RuntimesView";
import { SettingsView } from "../../features/settings/SettingsView";
import { MemoryPanel } from "../../features/teach/components/MemoryPanel";
import { WorkflowList } from "../../features/workflows/components/WorkflowList";
import { renderIn } from "../../test-utils/render";
import { MockTransport } from "../api/mock";
import type { AgentProfile, KbJob, Session, WorkflowDef } from "../api/types";
import { LIVE_DEBOUNCE_MS } from "../lib/liveStatus";

afterEach(() => {
  vi.useRealTimers();
});

const getPoliteStatus = (container: HTMLElement): HTMLElement => {
  const el = container.querySelector('[role="status"][aria-live="polite"][aria-atomic="true"]');
  if (!el) throw new Error("Expected a mounted LiveStatus region");
  return el as HTMLElement;
};

const makeAgents = (count: number): AgentProfile[] =>
  Array.from({ length: count }, (_, i) => ({
    id: `agent-${i}`,
    name: i === 0 ? "Planner" : `Agent ${i}`,
    description: i === 0 ? "Plans tasks" : `Helper ${i}`,
    inference_profile: "default",
    mode: "ask",
    sandbox: "workspace-write",
    max_turns: 10,
    system_prompt: "",
    tools: [],
  }));

const makeWorkflows = (count: number): WorkflowDef[] =>
  Array.from({ length: count }, (_, i) => ({
    id: `wf-${i}`,
    name: i === 0 ? "Morning Digest" : `Workflow ${i}`,
    description: i === 0 ? "Daily summary" : `Flow ${i}`,
    enabled: true,
    trigger: { kind: "manual" },
    inputs: {},
    steps: [],
  }));

const makeSessions = (): Session[] => [
  {
    id: "s1",
    title: "Release checklist",
    agent_id: "default",
    created_at: "2026-01-01T10:00:00Z",
    updated_at: "2026-01-01T10:00:00Z",
  },
  {
    id: "s2",
    title: "Budget review",
    agent_id: "default",
    created_at: "2026-01-01T09:00:00Z",
    updated_at: "2026-01-01T09:00:00Z",
  },
];

const makeJob = (overrides: Partial<KbJob>): KbJob => ({
  id: "job-1",
  collection_id: "col-1",
  state: "running",
  total: 4,
  done: 1,
  added: 0,
  replaced: 0,
  unchanged: 0,
  failed: 0,
  skipped_total: 0,
  skipped: [],
  current: "doc1.md",
  ...overrides,
});

function SessionListHarness({ all }: { all: Session[] }) {
  const [query, setQuery] = useState("");
  const data = query.trim() ? all.filter((s) => s.title.toLowerCase().includes(query.trim().toLowerCase())) : all;
  const sessions = {
    data,
    isPending: false,
    isFetching: false,
    isError: false,
    error: null,
    refetch: vi.fn(),
  } as unknown as UseQueryResult<Session[]>;
  return (
    <SessionList
      sessions={sessions}
      agents={makeAgents(1)}
      defaultAgent="agent-0"
      activeId={null}
      creating={false}
      query={query}
      onQueryChange={setQuery}
      showArchived={false}
      onToggleArchived={vi.fn()}
      onCreate={vi.fn()}
      onSelect={vi.fn()}
      onPin={vi.fn()}
      onArchive={vi.fn()}
      onBranch={vi.fn()}
      onDeleted={vi.fn()}
    />
  );
}

describe("LiveStatus announcements across search/filter views and AddDocuments", () => {
  it("AgentList stays silent on mount and announces debounced counts and empty states without moving focus", () => {
    vi.useFakeTimers();
    const { container } = renderIn(<AgentList agents={makeAgents(8)} selectedId={undefined} />);
    const status = getPoliteStatus(container);
    const input = screen.getByRole("searchbox", { name: "Cerca un agente" });

    expect(status).toHaveTextContent("");

    input.focus();
    fireEvent.change(input, { target: { value: "Planner" } });
    expect(status).toHaveTextContent("");

    act(() => vi.advanceTimersByTime(LIVE_DEBOUNCE_MS));
    expect(status).toHaveTextContent("1 risultato trovato");
    expect(document.activeElement).toBe(input);

    fireEvent.change(input, { target: { value: "zzzz-none" } });
    act(() => vi.advanceTimersByTime(LIVE_DEBOUNCE_MS));
    expect(status).toHaveTextContent("Nessun agente corrisponde.");
    expect(document.activeElement).toBe(input);
  });

  it("WorkflowList stays silent on mount and announces debounced counts and empty states without moving focus", () => {
    vi.useFakeTimers();
    const { container } = renderIn(
      <WorkflowList
        workflows={makeWorkflows(8)}
        runs={[]}
        selectedId={undefined}
        onToggle={vi.fn()}
        togglingId={null}
      />,
    );
    const status = getPoliteStatus(container);
    const input = screen.getByRole("searchbox", { name: "Cerca un workflow" });

    expect(status).toHaveTextContent("");

    input.focus();
    fireEvent.change(input, { target: { value: "Morning" } });
    act(() => vi.advanceTimersByTime(LIVE_DEBOUNCE_MS));
    expect(status).toHaveTextContent("1 risultato trovato");
    expect(document.activeElement).toBe(input);

    fireEvent.change(input, { target: { value: "no-match" } });
    act(() => vi.advanceTimersByTime(LIVE_DEBOUNCE_MS));
    expect(status).toHaveTextContent("Nessun workflow corrisponde.");
    expect(document.activeElement).toBe(input);
  });

  it("SessionList stays silent on mount and announces debounced filtered counts and zero results", () => {
    vi.useFakeTimers();
    const all = makeSessions();

    const { container } = renderIn(<SessionListHarness all={all} />);
    const status = getPoliteStatus(container);
    const input = screen.getByRole("searchbox", { name: "Cerca nelle sessioni" });

    expect(status).toHaveTextContent("");

    input.focus();
    fireEvent.change(input, { target: { value: "Release" } });
    act(() => vi.advanceTimersByTime(LIVE_DEBOUNCE_MS));
    expect(status).toHaveTextContent("1 risultato trovato");
    expect(document.activeElement).toBe(input);

    fireEvent.change(input, { target: { value: "missing-term" } });
    act(() => vi.advanceTimersByTime(LIVE_DEBOUNCE_MS));
    expect(status).toHaveTextContent("Nessun risultato");
    expect(document.activeElement).toBe(input);
  });

  it("SearchBox stays silent on mount and announces hit counts and zero-result responses", async () => {
    const api = new MockTransport();
    const kbSearch = vi
      .spyOn(api, "kbSearch")
      .mockResolvedValueOnce({
        semantic: false,
        hits: [
          {
            chunk_id: "c1",
            document_id: "d1",
            document_name: "affitto.md",
            collection_id: "col-1",
            collection_name: "Casa",
            part: 1,
            text: "800 euro",
            score: 0.9,
          },
          {
            chunk_id: "c2",
            document_id: "d1",
            document_name: "affitto.md",
            collection_id: "col-1",
            collection_name: "Casa",
            part: 2,
            text: "spese",
            score: 0.8,
          },
        ],
      })
      .mockResolvedValueOnce({ semantic: false, hits: [] });

    const { container, user } = renderIn(<SearchBox collectionName="Casa" />, api);
    const status = getPoliteStatus(container);
    const input = screen.getByRole("searchbox", { name: "Cosa cerchi?" });

    expect(status).toHaveTextContent("");

    await user.type(input, "affitto{Enter}");
    await waitFor(() => expect(status).toHaveTextContent("2 risultati trovati"));
    expect(kbSearch).toHaveBeenCalledTimes(1);

    await user.clear(input);
    await user.type(input, "inesistente{Enter}");
    await waitFor(() => expect(status).toHaveTextContent("Non ho trovato nulla in questi documenti."));
  });

  it("SettingsView stays silent on mount and announces debounced filtered counts and empty state", async () => {
    const { container } = renderIn(<SettingsView />);
    const input = await screen.findByRole("searchbox", { name: "Cerca un'impostazione" });
    const status = getPoliteStatus(container);

    expect(status).toHaveTextContent("");

    input.focus();
    fireEvent.change(input, { target: { value: "zzzz-no-setting" } });
    await waitFor(() => expect(status).toHaveTextContent("Nessuna impostazione corrisponde"), { timeout: 2000 });
    expect(document.activeElement).toBe(input);

    fireEvent.change(input, { target: { value: "" } });
    await waitFor(() => expect(status.textContent).toMatch(/\d+ risultat[oi] trovat[oi]/), { timeout: 2000 });
  });

  it("RuntimesView stays silent on mount and announces debounced filtered counts and empty state", async () => {
    const { container } = renderIn(<RuntimesView />);
    const input = await screen.findByRole("searchbox", { name: "Cerca" });
    await waitFor(() => expect(container.querySelector(".skeleton-lines")).toBeNull());
    const status = getPoliteStatus(container);

    expect(status).toHaveTextContent("");

    input.focus();
    fireEvent.change(input, { target: { value: "zzzz-no-runtime" } });
    await waitFor(() => expect(status).toHaveTextContent("Nessun runtime corrisponde"), { timeout: 2000 });
    expect(document.activeElement).toBe(input);

    fireEvent.change(input, { target: { value: "" } });
    await waitFor(() => expect(status.textContent).toMatch(/\d+ risultat[oi] trovat[oi]/), { timeout: 2000 });
  });

  it("MemoryPanel stays silent on mount and announces debounced search matches and zero-result state", async () => {
    const { container } = renderIn(<MemoryPanel />);
    const input = await screen.findByRole("searchbox", { name: "Cerca tra i ricordi" });
    await waitFor(() => expect(container.querySelector(".skeleton-lines")).toBeNull());
    const status = getPoliteStatus(container);

    expect(status).toHaveTextContent("");

    input.focus();
    fireEvent.change(input, { target: { value: "zzzz-no-memory" } });
    await waitFor(() => expect(status).toHaveTextContent("Nessun ricordo corrisponde"), { timeout: 2500 });
    expect(document.activeElement).toBe(input);

    fireEvent.change(input, { target: { value: "" } });
    await waitFor(() => expect(status.textContent).toMatch(/\d+ risultat[oi] trovat[oi]/), { timeout: 2500 });
  });

  it("AddDocuments announces skipped files, job start once, ignores polling ticks, and announces completion summary", async () => {
    const api = new MockTransport();
    const initialDone = makeJob({ id: "old-job", state: "done", added: 2 });
    const { container, rerender } = renderIn(
      <AddDocuments collectionId="col-1" jobs={[initialDone]} developer={false} />,
      api,
    );
    const status = getPoliteStatus(container);

    // Existing historical completed job on initial mount stays silent.
    expect(status).toHaveTextContent("");

    // Uploading an empty file triggers a skipped-file announcement without moving focus.
    const picker = screen.getByTestId("kb-picker") as HTMLInputElement;
    const emptyFile = new File([], "vuoto.txt", { type: "text/plain" });
    fireEvent.change(picker, { target: { files: [emptyFile] } });
    await waitFor(() => expect(status.textContent).toContain("1 file lasciato fuori"));
    expect(status.textContent).toContain("vuoto.txt");

    // A new running job announces indexing started once.
    const running1 = makeJob({ id: "job-2", state: "running", total: 4, done: 1, current: "a.md" });
    rerender(<AddDocuments collectionId="col-1" jobs={[running1, initialDone]} developer={false} />);
    expect(status).toHaveTextContent("Indicizzazione avviata");

    // Intermediate polling ticks while still running do NOT re-announce or overwrite with progress ticks.
    const running2 = makeJob({ id: "job-2", state: "running", total: 4, done: 2, current: "b.md" });
    rerender(<AddDocuments collectionId="col-1" jobs={[running2, initialDone]} developer={false} />);
    expect(status).toHaveTextContent("Indicizzazione avviata");

    // Job completion announces the summary including skipped files.
    const completed = makeJob({ id: "job-2", state: "done", total: 4, done: 4, added: 3, skipped_total: 1 });
    rerender(<AddDocuments collectionId="col-1" jobs={[completed, initialDone]} developer={false} />);
    expect(status).toHaveTextContent("3 documenti aggiunti, 1 file saltato.");
  });
});
