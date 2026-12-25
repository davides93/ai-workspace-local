import { fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { forceLocale } from "../i18n/locale";
import { VisualJsonModeToggle } from "./VisualJsonModeToggle";

afterEach(() => {
  forceLocale("it");
});

describe("VisualJsonModeToggle", () => {
  it("renders the Segmented group with Italian labels and aria-pressed state", () => {
    const onChange = vi.fn();
    render(<VisualJsonModeToggle value="visual" onChange={onChange} />);

    const group = screen.getByRole("group", { name: "Modalità di modifica" });
    expect(group).toHaveClass("seg");

    const visualBtn = screen.getByRole("button", { name: "Visuale" });
    const jsonBtn = screen.getByRole("button", { name: "JSON" });
    expect(visualBtn).toHaveAttribute("aria-pressed", "true");
    expect(jsonBtn).toHaveAttribute("aria-pressed", "false");

    fireEvent.click(jsonBtn);
    expect(onChange).toHaveBeenCalledWith("json");
  });

  it("renders English labels when locale is en and forwards clicks", () => {
    forceLocale("en");
    const onChange = vi.fn();
    render(<VisualJsonModeToggle value="json" onChange={onChange} />);

    expect(screen.getByRole("group", { name: "Editing mode" })).toBeInTheDocument();
    const visualBtn = screen.getByRole("button", { name: "Visual" });
    const jsonBtn = screen.getByRole("button", { name: "JSON" });
    expect(visualBtn).toHaveAttribute("aria-pressed", "false");
    expect(jsonBtn).toHaveAttribute("aria-pressed", "true");

    fireEvent.click(visualBtn);
    expect(onChange).toHaveBeenCalledWith("visual");
  });
});
