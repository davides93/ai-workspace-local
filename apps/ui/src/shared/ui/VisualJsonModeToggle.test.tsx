import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { t } from "../i18n";
import { VisualJsonModeToggle } from "./VisualJsonModeToggle";

describe("VisualJsonModeToggle", () => {
  it("renders the Visual/JSON Segmented group with expected ARIA attributes and invokes onChange", () => {
    const onChange = vi.fn();
    render(<VisualJsonModeToggle value="visual" onChange={onChange} />);

    const group = screen.getByRole("group", { name: t("ui.mode_editor") });
    expect(group).toBeInTheDocument();

    const visualBtn = screen.getByRole("button", { name: t("ui.mode_visual") });
    const jsonBtn = screen.getByRole("button", { name: t("ui.mode_json") });
    expect(visualBtn).toHaveAttribute("aria-pressed", "true");
    expect(jsonBtn).toHaveAttribute("aria-pressed", "false");

    fireEvent.click(jsonBtn);
    expect(onChange).toHaveBeenCalledWith("json");
  });
});
