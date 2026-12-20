import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { ToolInfo } from "../../../shared/api/types";
import { keyed } from "../../../shared/lib/keyedList";
import { HooksEditor } from "./HooksEditor";
import { RuleList } from "./RuleList";

const mockTools: ToolInfo[] = [
  {
    name: "shell",
    description: "Run shell commands",
    source: "builtin",
    risk: "exec",
    enabled: true,
    available: true,
    parameters: {},
  },
  {
    name: "read_file",
    description: "Read a file",
    source: "builtin",
    risk: "read",
    enabled: true,
    available: true,
    parameters: {},
  },
  {
    name: "mcp_github_list",
    description: "List GitHub issues",
    source: "mcp",
    server: "github",
    risk: "read",
    enabled: true,
    available: true,
    parameters: {},
  },
];

vi.mock("../api", () => ({
  useToolList: () => ({ data: mockTools, isSuccess: true, isPending: false }),
  useHooks: () => ({
    data: {
      hooks: [{ event: "PreToolUse", matcher: "shell", command: "./check.sh", timeout_s: 30 }],
    },
    isSuccess: true,
    isPending: false,
    isError: false,
  }),
  useSetHooks: () => ({ mutateAsync: vi.fn(), isPending: false, error: null, reset: vi.fn() }),
}));

describe("Security tool pickers", () => {
  it("suggests registered tools and accepts custom globs in RuleList", () => {
    const onChange = vi.fn();
    render(
      <RuleList
        rows={keyed([{ tool: "", pattern: "", action: "ask" }])}
        issues={[]}
        marks={new Map()}
        tools={mockTools}
        onChange={onChange}
        onMove={vi.fn()}
        onRemove={vi.fn()}
        focusUid={null}
      />,
    );

    const input = screen.getByLabelText("Tool della regola 1");
    fireEvent.focus(input);
    expect(screen.getByRole("listbox")).toBeInTheDocument();
    expect(screen.getByText("read_file")).toBeInTheDocument();
    expect(screen.getByText("mcp_github_list")).toBeInTheDocument();

    fireEvent.mouseDown(screen.getByText("read_file"));
    expect(onChange).toHaveBeenCalledWith(expect.any(Number), { tool: "read_file" });

    fireEvent.change(input, { target: { value: "mcp_*" } });
    expect(onChange).toHaveBeenLastCalledWith(expect.any(Number), { tool: "mcp_*" });
  });

  it("populates HooksEditor tool matcher from useToolList()", () => {
    const qc = new QueryClient();
    render(
      <QueryClientProvider client={qc}>
        <HooksEditor />
      </QueryClientProvider>,
    );

    const matcher = screen.getByLabelText("Filtro sul tool dell'hook 1");
    expect(matcher).toHaveValue("shell");
    fireEvent.focus(matcher);
    expect(screen.getByRole("listbox")).toBeInTheDocument();
    expect(screen.getByText("shell")).toBeInTheDocument();
  });
});
