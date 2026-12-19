import { fireEvent, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { MAX_TASK_INSTRUCTION_CHARS } from "../../../shared/api/types";
import { renderIn } from "../../../test-utils/render";
import { TaskInstructionBox } from "./TaskInstructionBox";

describe("TaskInstructionBox accessibility", () => {
  it("merges the over-limit FieldError id before hint and counter in Textarea aria-describedby", () => {
    renderIn(<TaskInstructionBox busy={false} onSend={vi.fn()} />);

    const textarea = screen.getByRole("textbox");
    expect(textarea).not.toHaveAttribute("aria-invalid");
    const baseIds = (textarea.getAttribute("aria-describedby") ?? "").split(" ");
    expect(baseIds).toHaveLength(2);
    expect(screen.queryByRole("alert")).toBeNull();

    fireEvent.change(textarea, { target: { value: "a".repeat(MAX_TASK_INSTRUCTION_CHARS + 1) } });

    const alert = screen.getByRole("alert");
    expect(alert.id).toBeTruthy();
    expect(textarea).toHaveAttribute("aria-invalid", "true");
    expect((textarea.getAttribute("aria-describedby") ?? "").split(" ")).toEqual([alert.id, ...baseIds]);
  });
});
