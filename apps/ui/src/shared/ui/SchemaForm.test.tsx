import { render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { SettingsSchema } from "../api/types";
import { SchemaForm } from "./SchemaForm";

describe("SchemaForm ARIA associations", () => {
  const schema: SettingsSchema = {
    type: "object",
    properties: {
      enabled: { type: "boolean", title: "Enable sync", description: "Sync settings automatically", default: false },
      quiet: { type: "boolean", title: "Quiet mode", default: true },
      mode: {
        type: "string",
        title: "Mode",
        description: "Execution mode",
        enum: ["fast", "accurate"],
        default: "fast",
      },
      temp: {
        type: "number",
        title: "Temperature",
        description: "Sampling randomness",
        minimum: 0,
        maximum: 2,
        step: 0.1,
        default: 0.7,
      },
      args: { type: "array", title: "Flags", description: "CLI flags", default: [] },
      token: { type: "string", title: "API token", description: "Stored locally", secret: true, default: "" },
    },
  };

  it("wires boolean Toggle with aria-labelledby and aria-describedby and omits redundant aria-label", () => {
    render(<SchemaForm schema={schema} value={{}} onChange={vi.fn()} idPrefix="sf" />);

    const toggle = screen.getByRole("switch", { name: "Enable sync" });
    const hint = screen.getByText("Sync settings automatically");
    expect(toggle).toHaveAttribute("aria-labelledby", "sf-enabled-label");
    expect(toggle).toHaveAttribute("aria-describedby", hint.id);
    expect(toggle).not.toHaveAttribute("aria-label");

    const quiet = screen.getByRole("switch", { name: "Quiet mode" });
    expect(quiet).toHaveAttribute("aria-labelledby", "sf-quiet-label");
    expect(quiet).not.toHaveAttribute("aria-describedby");
    expect(quiet).not.toHaveAttribute("aria-label");
  });

  it("associates hints on enum, range+number, array TagInput, and secret Input controls", () => {
    render(<SchemaForm schema={schema} value={{}} onChange={vi.fn()} idPrefix="sf" />);

    const select = screen.getByLabelText("Mode");
    expect(select).toHaveAttribute("aria-describedby", screen.getByText("Execution mode").id);

    const slider = screen.getByRole("slider", { name: "Temperature" });
    const numberInput = screen.getByRole("spinbutton", { name: "Temperature" });
    const tempHint = screen.getByText("Sampling randomness");
    expect(slider).toHaveAttribute("aria-describedby", tempHint.id);
    expect(numberInput).toHaveAttribute("aria-describedby", tempHint.id);

    const tagInput = screen.getByRole("textbox", { name: "Flags" });
    expect(tagInput).toHaveAttribute("aria-describedby", screen.getByText("CLI flags").id);

    const secretInput = screen.getByLabelText("API token");
    expect(secretInput).toHaveAttribute("type", "password");
    expect(secretInput).toHaveAttribute("aria-describedby", screen.getByText("Stored locally").id);
  });
});
