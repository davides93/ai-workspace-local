import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiProvider } from "../../shared/api/context";
import { MockTransport } from "../../shared/api/mock";
import type { AgentProfile, CompareGroup, InferenceProfile, Session } from "../../shared/api/types";
import { ChatHeader } from "./components/ChatHeader";
import { CompareTurnCard } from "./components/CompareTurnCard";
import { InspectorBody } from "./components/Inspector";

function wrap(ui: ReactNode) {
  const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return (
    <ApiProvider api={new MockTransport()}>
      <QueryClientProvider client={qc}>{ui}</QueryClientProvider>
    </ApiProvider>
  );
}

const PROFILES: InferenceProfile[] = [
  {
    id: "p-local",
    name: "Qwen Local",
    runtime_id: "llama-embedded",
    model: "qwen2.5-7b-instruct",
    params: { temperature: 0.7, max_tokens: 2048, context: 8192 },
  },
  {
    id: "p-cloud",
    name: "Claude Sonnet",
    runtime_id: "anthropic",
    model: "claude-3-5-sonnet",
    params: { temperature: 0.7, max_tokens: 4096, context: 32768 },
  },
  {
    id: "p-ollama",
    name: "Llama Local",
    runtime_id: "ollama",
    model: "llama3.2:latest",
    params: { temperature: 0.7, max_tokens: 2048, context: 8192 },
  },
  {
    id: "p-fourth",
    name: "Mistral",
    runtime_id: "ollama",
    model: "mistral:7b",
    params: { temperature: 0.7, max_tokens: 2048, context: 8192 },
  },
];

const AGENT: AgentProfile = {
  id: "assistant",
  name: "Assistant",
  description: "General assistant",
  inference_profile: "p-local",
  mode: "ask",
  sandbox: "read-only",
  system_prompt: "",
  tools: [],
  knowledge: [],
  max_turns: 8,
};

const SESSION: Session = {
  id: "s-1",
  title: "Compare test",
  agent_id: "assistant",
  created_at: "2026-01-01T00:00:00Z",
  updated_at: "2026-01-01T00:00:00Z",
};

function makeGroup(count: 2 | 3 = 2): CompareGroup {
  const candidates = [
    {
      id: "c-0",
      group_id: "cg-1",
      slot_index: 0,
      profile_id: "p-local",
      profile_name: "Qwen Local",
      model: "qwen2.5-7b-instruct",
      runtime_id: "llama-embedded",
      routing: "local",
      run_id: "run-0",
      status: "succeeded",
      content: "Local model response with **markdown**.",
      stats: { tokens_per_s: 45.2, ttft_ms: 210, completion_tokens: 142 },
      created_at: "2026-01-01T00:00:00Z",
    },
    {
      id: "c-1",
      group_id: "cg-1",
      slot_index: 1,
      profile_id: "p-cloud",
      profile_name: "Claude Sonnet",
      model: "claude-3-5-sonnet",
      runtime_id: "anthropic",
      routing: "cloud_masked",
      run_id: "run-1",
      status: "succeeded",
      content: "Cloud masked response with structured bullet points.",
      stats: { tokens_per_s: 72.8, ttft_ms: 480, completion_tokens: 210 },
      created_at: "2026-01-01T00:00:00Z",
    },
  ];
  if (count === 3) {
    candidates.push({
      id: "c-2",
      group_id: "cg-1",
      slot_index: 2,
      profile_id: "p-ollama",
      profile_name: "Llama Local",
      model: "llama3.2:latest",
      runtime_id: "ollama",
      routing: "local",
      run_id: "run-2",
      status: "succeeded",
      content: "Third model perspective.",
      stats: { tokens_per_s: 51.0, ttft_ms: 310, completion_tokens: 120 },
      created_at: "2026-01-01T00:00:00Z",
    });
  }
  return {
    id: "cg-1",
    session_id: "s-1",
    anchor_message_id: "m-user-1",
    status: "completed",
    created_at: "2026-01-01T00:00:00Z",
    candidates,
  };
}

const origMatchMedia = window.matchMedia;
function mockMatchMedia(matches: boolean) {
  window.matchMedia = vi.fn().mockImplementation((query: string) => ({
    matches,
    media: query,
    onchange: null,
    addListener: vi.fn(),
    removeListener: vi.fn(),
    addEventListener: vi.fn(),
    removeEventListener: vi.fn(),
    dispatchEvent: vi.fn(),
  })) as unknown as typeof window.matchMedia;
}

afterEach(() => {
  window.matchMedia = origMatchMedia;
});

describe("CompareTurnCard", () => {
  it("renders 2-model split-pane cards on desktop with routing badges, telemetry, Use this reply, and Merge", () => {
    mockMatchMedia(false);
    const onSelect = vi.fn();
    const onMerge = vi.fn();
    render(<CompareTurnCard group={makeGroup(2)} onSelectCandidate={onSelect} onMerge={onMerge} />);

    expect(screen.getByTestId("compare-card-0")).toBeInTheDocument();
    expect(screen.getByTestId("compare-card-1")).toBeInTheDocument();
    expect(screen.getByText("qwen2.5-7b-instruct")).toBeInTheDocument();
    expect(screen.getByText("claude-3-5-sonnet")).toBeInTheDocument();
    expect(screen.getByText(/45\.2 tok\/s|45,2 tok\/s/)).toBeInTheDocument();
    expect(screen.getByText(/TTFT 210 ms/)).toBeInTheDocument();
    expect(screen.getByText(/142 tok/)).toBeInTheDocument();

    fireEvent.click(screen.getByTestId("compare-use-1"));
    expect(onSelect).toHaveBeenCalledWith("cg-1", "c-1");

    fireEvent.click(screen.getByTestId("compare-merge-btn"));
    expect(onMerge).toHaveBeenCalledWith("cg-1");
  });

  it("renders 3-model split-pane grid and supports per-card Stop when queued or running", () => {
    mockMatchMedia(false);
    const group = makeGroup(3);
    group.status = "running";
    group.candidates[1].status = "running";
    group.candidates[2].status = "queued";
    group.candidates[2].content = "";
    const onStop = vi.fn();
    render(<CompareTurnCard group={group} onStopCandidate={onStop} onMerge={vi.fn()} />);

    expect(screen.getByTestId("compare-card-2")).toBeInTheDocument();
    expect(screen.getByTestId("compare-merge-btn")).toBeDisabled();
    const stopButtons = screen.getAllByRole("button", { name: /Stop|Ferma/ });
    expect(stopButtons.length).toBe(2);
    fireEvent.click(stopButtons[0]);
    expect(onStop).toHaveBeenCalledWith("run-1");
  });

  it("switches to accessible WAI-ARIA tabs on narrow viewports with keyboard navigation", () => {
    mockMatchMedia(true);
    render(<CompareTurnCard group={makeGroup(3)} onSelectCandidate={vi.fn()} />);

    const tabs = screen.getAllByRole("tab");
    expect(tabs).toHaveLength(3);
    expect(tabs[0]).toHaveAttribute("aria-selected", "true");
    expect(screen.getByRole("tabpanel")).toHaveAttribute("data-testid", "compare-card-0");

    fireEvent.keyDown(tabs[0], { key: "ArrowRight" });
    expect(tabs[1]).toHaveAttribute("aria-selected", "true");
    expect(screen.getByRole("tabpanel")).toHaveAttribute("data-testid", "compare-card-1");

    fireEvent.keyDown(tabs[1], { key: "End" });
    expect(tabs[2]).toHaveAttribute("aria-selected", "true");
    expect(screen.getByRole("tabpanel")).toHaveAttribute("data-testid", "compare-card-2");

    fireEvent.keyDown(tabs[2], { key: "Home" });
    expect(tabs[0]).toHaveAttribute("aria-selected", "true");
  });

  it("renders unmasked cloud routing badge without shield while cloud_masked shows the shield badge", () => {
    mockMatchMedia(false);
    const group = makeGroup(3);
    group.candidates[2] = {
      ...group.candidates[2],
      profile_id: "p-peer",
      profile_name: "LAN Peer",
      runtime_id: "aiw-peer",
      model: "qwen-peer",
      routing: "cloud",
    };
    render(<CompareTurnCard group={group} onSelectCandidate={vi.fn()} />);

    const maskedCard = screen.getByTestId("compare-card-1");
    const unmaskedCard = screen.getByTestId("compare-card-2");
    expect(maskedCard.textContent).toMatch(/Cloud\s*·\s*(Mascherato|Masked)/i);
    expect(unmaskedCard.textContent).not.toMatch(/Mascherato|Masked/i);
    expect(unmaskedCard.textContent).toMatch(/Cloud/);
  });
});

describe("ChatHeader & Inspector compare controls", () => {
  it("opens the header Compare popover, toggles profiles, and enforces the 3-model cap", () => {
    const onToggleProfile = vi.fn();
    const onClear = vi.fn();
    render(
      wrap(
        <ChatHeader
          session={SESSION}
          agent={AGENT}
          profile={PROFILES[0]}
          running={false}
          inspectorOpen={false}
          onToggleInspector={vi.fn()}
          onOpenWorktree={vi.fn()}
          compare={{
            activeIds: ["p-cloud", "p-ollama"],
            profiles: PROFILES,
            primaryProfileId: "p-local",
            onToggleProfile,
            onClear,
          }}
        />,
      ),
    );

    const pill = screen.getByTestId("chat-compare-pill");
    expect(pill.textContent).toContain("(3)");
    expect(pill.textContent).toContain("qwen2.5-7b-instruct vs claude-3-5-sonnet");

    fireEvent.click(pill);
    const dialog = screen.getByRole("dialog");
    expect(dialog).toBeInTheDocument();
    const checkboxes = screen.getAllByRole("checkbox");
    // Primary (disabled), p-cloud (checked), p-ollama (checked), p-fourth (disabled due to 3-model max)
    expect(checkboxes[0]).toBeDisabled();
    expect(checkboxes[1]).toBeChecked();
    expect(checkboxes[2]).toBeChecked();
    expect(checkboxes[3]).toBeDisabled();

    fireEvent.click(checkboxes[1]);
    expect(onToggleProfile).toHaveBeenCalledWith("p-cloud");
  });

  it("renders Inspector comparison profile picker and disables checkboxes while running", () => {
    const onToggle = vi.fn();
    render(
      wrap(
        <InspectorBody
          runState={{}}
          agent={AGENT}
          profile={PROFILES[0]}
          profiles={PROFILES}
          session={SESSION}
          pending={[]}
          running
          compactAt={0.8}
          compareIds={["p-cloud"]}
          onToggleCompareProfile={onToggle}
          onPatchSession={vi.fn()}
          onRespond={vi.fn()}
        />,
      ),
    );

    const picker = screen.getByTestId("inspector-compare-picker");
    const boxes = picker.querySelectorAll('input[type="checkbox"]');
    expect(boxes).toHaveLength(3);
    for (const box of boxes) {
      expect(box).toBeDisabled();
    }
  });
});
