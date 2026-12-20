import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { EvalSuite } from "../../../shared/api/types";
import { SuiteDetail } from "./SuiteDetail";

const saveMutate = vi.fn();

vi.mock("../api", () => ({
  useSaveEvalSuite: () => ({ mutate: saveMutate, isPending: false, error: null, reset: vi.fn() }),
  useDeleteEvalSuite: () => ({ mutate: vi.fn(), isPending: false, error: null, reset: vi.fn() }),
}));

vi.mock("../../workflows/api", () => ({
  useAgentChoices: () => ({ data: [{ id: "coder", name: "Coder" }] }),
  useProfileChoices: () => ({ data: [{ id: "fast", name: "Fast", provider: "openai", model: "gpt-4o-mini" }] }),
}));

const sampleSuite: EvalSuite = {
  id: "smoke",
  name: "Smoke Suite",
  agent: "coder",
  profile: "fast",
  tasks: [
    {
      id: "t1",
      prompt: "Create hello.txt",
      files: { "input.txt": "hi" },
      graders: [{ kind: "file_exists", path: "hello.txt" }],
    },
  ],
};

describe("SuiteDetail", () => {
  it("renders the visual editor by default, supports switching grader kinds, and round-trips to JSON", () => {
    render(<SuiteDetail suiteId="smoke" suites={[sampleSuite]} />);

    expect(document.getElementById("ev-suite-name")).toHaveValue("Smoke Suite");
    expect(document.getElementById("ev-suite-agent")).toHaveValue("coder");
    expect(document.getElementById("ev-suite-profile")).toHaveValue("fast");

    // Switch grader kind to judge and check judge fields appear
    const kindSelect = document.getElementById("ev-g-0-0-kind") as HTMLSelectElement;
    fireEvent.change(kindSelect, { target: { value: "judge" } });
    expect(document.getElementById("ev-g-0-0-crit")).toBeInTheDocument();
    expect(document.getElementById("ev-g-0-0-thr")).toBeInTheDocument();

    // Switch to JSON mode and verify serialized JSON contains judge grader
    fireEvent.click(screen.getByRole("button", { name: "JSON" }));
    const textarea = document.getElementById("ev-json") as HTMLTextAreaElement;
    expect(textarea).toBeInTheDocument();
    const parsed = JSON.parse(textarea.value);
    expect(parsed.tasks[0].graders[0].kind).toBe("judge");
    expect(parsed.tasks[0].files).toEqual({ "input.txt": "hi" });
  });

  it("blocks switching from JSON to Visual when JSON is malformed", () => {
    render(<SuiteDetail suiteId="smoke" suites={[sampleSuite]} />);

    fireEvent.click(screen.getByRole("button", { name: "JSON" }));
    const textarea = document.getElementById("ev-json") as HTMLTextAreaElement;
    fireEvent.change(textarea, { target: { value: "{ broken" } });

    fireEvent.click(screen.getByRole("button", { name: "Visuale" }));
    // Still in JSON mode with inline error shown
    expect(document.getElementById("ev-json")).toBeInTheDocument();
    expect(screen.getByText(/JSON non valido/i)).toBeInTheDocument();
  });

  it("preserves unknown top-level keys across Visual edits", () => {
    const withExtra = { ...sampleSuite, custom_flag: true } as EvalSuite;
    render(<SuiteDetail suiteId="smoke" suites={[withExtra]} />);

    fireEvent.change(document.getElementById("ev-suite-name")!, { target: { value: "Updated Name" } });
    fireEvent.click(screen.getByRole("button", { name: "JSON" }));
    const textarea = document.getElementById("ev-json") as HTMLTextAreaElement;
    const parsed = JSON.parse(textarea.value);
    expect(parsed.name).toBe("Updated Name");
    expect(parsed.custom_flag).toBe(true);
  });
});
