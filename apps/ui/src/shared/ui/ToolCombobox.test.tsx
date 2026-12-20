import { fireEvent, render, screen } from "@testing-library/react";
import { useState } from "react";
import { describe, expect, it } from "vitest";
import { ToolCombobox } from "./ToolCombobox";

const TOOLS = [
  { name: "read_file", description: "Reads a file from the workspace" },
  { name: "shell", description: "Runs a shell command" },
  { name: "write_file", description: "Writes text to a file" },
];

function Harness({ initial = "" }: { initial?: string }) {
  const [value, setValue] = useState(initial);
  return <ToolCombobox aria-label="Tool" tools={TOOLS} value={value} onChange={setValue} />;
}

describe("ToolCombobox", () => {
  it("opens catalog suggestions on focus, filters by name or description, and selects an option", () => {
    render(<Harness />);
    const input = screen.getByRole("combobox", { name: "Tool" });
    fireEvent.focus(input);

    expect(screen.getByRole("listbox")).toBeInTheDocument();
    expect(screen.getAllByRole("option")).toHaveLength(3);

    fireEvent.change(input, { target: { value: "shell" } });
    const options = screen.getAllByRole("option");
    expect(options).toHaveLength(1);
    expect(options[0]).toHaveTextContent("shell");
    expect(options[0]).toHaveTextContent("Runs a shell command");

    fireEvent.mouseDown(options[0]);
    expect(input).toHaveValue("shell");
    expect(screen.queryByRole("listbox")).toBeNull();
  });

  it("supports keyboard navigation and still allows custom glob patterns", () => {
    render(<Harness />);
    const input = screen.getByRole("combobox", { name: "Tool" });
    fireEvent.focus(input);
    fireEvent.keyDown(input, { key: "ArrowDown" });
    fireEvent.keyDown(input, { key: "Enter" });
    expect(input).toHaveValue("shell");

    fireEvent.change(input, { target: { value: "mcp_*" } });
    fireEvent.blur(input);
    expect(input).toHaveValue("mcp_*");
  });
});
