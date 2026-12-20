import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { ForeachFields, ParallelFields, type StepCatalog, ToolFields, WorkflowFields } from "./StepForms";

const catalog: StepCatalog = {
  workflows: [{ id: "sub-flow", name: "Sub Flow" }],
  agents: [
    {
      id: "coder",
      name: "Coder",
      description: "",
      inference_profile: "fast",
      system_prompt: "",
      tools: [],
      mode: "ask",
      sandbox: "off",
      max_turns: 10,
    },
  ],
  teams: [{ id: "alpha", name: "Alpha", description: "", strategy: "pipeline", members: [] }],
  profiles: [{ id: "fast", name: "Fast", runtime_id: "openai", model: "gpt-4o-mini", params: {} }],
  tools: [
    {
      name: "read_file",
      description: "Read a file",
      source: "builtin",
      risk: "read",
      enabled: true,
      available: true,
      parameters: {
        type: "object",
        required: ["path"],
        properties: {
          path: { type: "string", description: "File path" },
          max_lines: { type: "integer", description: "Max lines" },
          raw: { type: "boolean", description: "Raw mode" },
        },
      },
    },
  ],
};

describe("Workflow guided StepForms", () => {
  it("renders typed parameter inputs from tool.parameters in ToolFields and syncs to JSON mode", () => {
    const onChange = vi.fn();
    render(
      <ToolFields
        step={{ id: "t1", kind: "tool", tool: "read_file", args: '{"path": "a.txt"}' }}
        uid={1}
        issues={[]}
        catalog={catalog}
        before={[]}
        inputKeys={["folder"]}
        others={[]}
        onChange={onChange}
      />,
    );

    const pathInput = document.getElementById("st-1-arg-path") as HTMLInputElement;
    expect(pathInput).toBeInTheDocument();
    expect(pathInput.value).toBe("a.txt");

    fireEvent.change(pathInput, { target: { value: "b.txt" } });
    const nextArgs = JSON.parse(onChange.mock.calls.at(-1)?.[0].args);
    expect(nextArgs.path).toBe("b.txt");

    // Switch to JSON mode
    fireEvent.click(screen.getByRole("button", { name: "JSON" }));
    expect(document.getElementById("st-1-args")).toBeInTheDocument();
  });

  it("renders nested visual step editor in ForeachFields and exposes {{item}} and {{index}} placeholders", () => {
    const onChange = vi.fn();
    render(
      <ForeachFields
        step={{
          id: "f1",
          kind: "foreach",
          items: '["a", "b"]',
          body: JSON.stringify({ id: "inner", kind: "agent", agent: "coder", prompt: "Handle {{item}}" }),
        }}
        uid={2}
        issues={[]}
        catalog={catalog}
        before={[]}
        inputKeys={[]}
        others={[]}
        onChange={onChange}
      />,
    );

    // Inner step visual card is rendered by default (not raw JSON textarea)
    expect(document.getElementById("st-2-body")).not.toBeInTheDocument();
    expect(screen.getByDisplayValue("inner")).toBeInTheDocument();
    expect(screen.getByDisplayValue("Handle {{item}}")).toBeInTheDocument();

    // Verify placeholder selector inside the inner step offers {{item}} and {{index}}
    const placeholderSelects = screen.getAllByLabelText("Inserisci un segnaposto");
    const innerSelect = placeholderSelects.at(-1)!;
    const optionValues = Array.from(innerSelect.querySelectorAll("option")).map((o) => o.value);
    expect(optionValues).toContain("{{item}}");
    expect(optionValues).toContain("{{index}}");
  });

  it("renders nested visual branch cards in ParallelFields and supports adding a branch", () => {
    const onChange = vi.fn();
    render(
      <ParallelFields
        step={{
          id: "p1",
          kind: "parallel",
          steps: JSON.stringify([{ id: "b1", kind: "agent", agent: "coder", prompt: "First" }]),
        }}
        uid={3}
        issues={[]}
        catalog={catalog}
        before={[]}
        inputKeys={[]}
        others={[]}
        onChange={onChange}
      />,
    );

    expect(document.getElementById("st-3-steps")).not.toBeInTheDocument();
    expect(screen.getByDisplayValue("b1")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: /Aggiungi passo parallelo/i }));
    const updated = JSON.parse(onChange.mock.calls.at(-1)?.[0].steps);
    expect(updated).toHaveLength(2);
  });

  it("renders structured key/value input rows in WorkflowFields with JSON toggle", () => {
    const onChange = vi.fn();
    render(
      <WorkflowFields
        step={{ id: "w1", kind: "workflow", workflow: "sub-flow", inputs: '{"env": "prod"}' }}
        uid={4}
        issues={[]}
        catalog={catalog}
        before={[]}
        inputKeys={[]}
        others={[]}
        onChange={onChange}
      />,
    );

    expect(document.getElementById("st-4-inputs")).not.toBeInTheDocument();
    expect(screen.getByDisplayValue("env")).toBeInTheDocument();
    expect(screen.getByDisplayValue("prod")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "JSON" }));
    expect(document.getElementById("st-4-inputs")).toBeInTheDocument();
  });
});
