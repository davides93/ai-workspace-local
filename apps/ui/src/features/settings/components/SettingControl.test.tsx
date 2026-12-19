import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import type { FieldSchema } from "../../../shared/api/types";
import { SettingControl } from "./SettingControl";

describe("SettingControl NumberSetting accessibility", () => {
  const field: FieldSchema = {
    type: "integer",
    title: "Max turns",
    minimum: 1,
    maximum: 100,
  };

  it("links invalid number error to the input via aria-describedby, aria-invalid, and role=alert, and clears on Escape", async () => {
    const user = userEvent.setup();
    const onCommit = vi.fn();

    render(
      <>
        <label htmlFor="set-max-turns">Max turns</label>
        <SettingControl id="set-max-turns" field={field} value={10} onCommit={onCommit} />
      </>,
    );

    const input = document.getElementById("set-max-turns")!;
    expect(input).not.toHaveAttribute("aria-invalid");
    expect(input).not.toHaveAttribute("aria-describedby");

    await user.clear(input);
    await user.type(input, "abc");

    const alert = screen.getByRole("alert");
    expect(alert.id).toBe("set-max-turns-err");
    expect(input).toHaveAttribute("aria-invalid", "true");
    expect(input).toHaveAttribute("aria-describedby", "set-max-turns-err");

    // Escape restores the previous value and clears the error.
    await user.keyboard("{Escape}");
    expect(input).toHaveValue("10");
    expect(input).not.toHaveAttribute("aria-invalid");
    expect(input).not.toHaveAttribute("aria-describedby");
    expect(screen.queryByRole("alert")).toBeNull();
    expect(onCommit).not.toHaveBeenCalled();
  });
});
