import { screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { Session } from "../../../shared/api/types";
import { renderIn } from "../../../test-utils/render";
import { SessionItem } from "./SessionItem";

const session: Session = {
  id: "ses_1",
  title: "Daily notes",
  agent_id: "default",
  created_at: "2026-01-01T00:00:00Z",
  updated_at: "2026-01-01T00:00:00Z",
};

describe("SessionItem RenameForm accessibility", () => {
  it("links empty-title validation error to the rename input via aria-describedby and aria-invalid", async () => {
    const onRenamed = vi.fn();
    const { user } = renderIn(
      <ul>
        <SessionItem
          session={session}
          agentName="Assistente"
          active={false}
          renaming={true}
          reflecting={false}
          onSelect={vi.fn()}
          onRename={vi.fn()}
          onRenamed={onRenamed}
          onReflect={vi.fn()}
          onDelete={vi.fn()}
        />
      </ul>,
    );

    const input = screen.getByRole("textbox");
    expect(input).not.toHaveAttribute("aria-invalid");
    expect(input).not.toHaveAttribute("aria-describedby");

    await user.clear(input);
    await user.keyboard("{Enter}");

    const alert = screen.getByRole("alert");
    expect(alert.id).toBeTruthy();
    expect(input).toHaveAttribute("aria-invalid", "true");
    expect(input).toHaveAttribute("aria-describedby", alert.id);

    // Editing clears the error; Escape cancels rename.
    await user.type(input, "Updated");
    expect(input).not.toHaveAttribute("aria-invalid");
    expect(screen.queryByRole("alert")).toBeNull();

    await user.keyboard("{Escape}");
    expect(onRenamed).toHaveBeenCalledTimes(1);
  });
});
