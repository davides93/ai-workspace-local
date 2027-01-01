import { fireEvent, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { MockTransport } from "../../shared/api/mock";
import type { McpElicitation } from "../../shared/api/types";
import { renderIn } from "../../test-utils/render";
import { ElicitationDialog } from "./ElicitationDialog";
import * as model from "./model";

const REQUEST: McpElicitation = {
  id: "eli-1",
  run_id: "run-1",
  server: "filesystem",
  message: "Confirm operation settings",
  schema: {
    type: "object",
    required: ["confirm_overwrite"],
    properties: {
      confirm_overwrite: {
        type: "boolean",
        title: "Overwrite existing files",
        description: "Replaces files with matching names in the target folder.",
      },
      dry_run: {
        type: "boolean",
        title: "Dry run",
        description: "Preview changes without modifying disk.",
      },
    },
  },
};

describe("ElicitationDialog boolean fields", () => {
  it("renders boolean schema properties inside inline Field with description, aria-required, and validation error linkage", () => {
    const toContentSpy = vi.spyOn(model, "toContent").mockReturnValueOnce({
      error: "Confirmation is required",
      field: "confirm_overwrite",
    });

    renderIn(<ElicitationDialog request={REQUEST} />, new MockTransport());

    const requiredToggle = screen.getByRole("switch", { name: "Overwrite existing files" });
    const requiredDesc = screen.getByText("Replaces files with matching names in the target folder.");
    expect(document.querySelectorAll(".field.field-inline .field-inline-row")).toHaveLength(2);
    expect(requiredToggle).toHaveAttribute("aria-required", "true");
    expect(requiredToggle).toHaveAttribute("aria-describedby", requiredDesc.id);
    expect(requiredToggle).not.toHaveAttribute("aria-invalid");

    const optionalToggle = screen.getByRole("switch", { name: "Dry run" });
    const optionalDesc = screen.getByText("Preview changes without modifying disk.");
    expect(optionalToggle).not.toHaveAttribute("aria-required");
    expect(optionalToggle).toHaveAttribute("aria-describedby", optionalDesc.id);

    // Submitting triggers a field-level validation error linked via aria-describedby and aria-invalid
    fireEvent.click(screen.getByRole("button", { name: "Invia" }));
    const alert = screen.getByRole("alert");
    expect(alert).toHaveTextContent("Confirmation is required");
    expect(requiredToggle).toHaveAttribute("aria-invalid", "true");
    expect(requiredToggle).toHaveAttribute("aria-describedby", `${alert.id} ${requiredDesc.id}`);

    // Toggling the field clears its validation error
    fireEvent.click(requiredToggle);
    expect(screen.queryByRole("alert")).toBeNull();
    expect(requiredToggle).not.toHaveAttribute("aria-invalid");
    expect(requiredToggle).toHaveAttribute("aria-describedby", requiredDesc.id);

    toContentSpy.mockRestore();
  });
});
