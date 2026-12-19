import { screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { MockTransport } from "../../../shared/api/mock";
import { renderIn } from "../../../test-utils/render";
import { HooksEditor } from "./HooksEditor";

describe("HooksEditor accessibility", () => {
  it("links command, timeout, and matcher validation errors to their Field controls via aria-invalid and aria-describedby", async () => {
    const api = new MockTransport();
    vi.spyOn(api, "hooks").mockResolvedValue({ hooks: [] });
    const { user } = renderIn(<HooksEditor />, api);

    const addBtn = await screen.findByRole("button", { name: /Aggiungi.*hook/i });
    await user.click(addBtn);

    // Blank hook starts with an empty command error on the command Field.
    const commandInput = screen.getByLabelText(/Comando dell'hook 1/i);
    expect(commandInput).toHaveAttribute("aria-invalid", "true");
    const cmdErrId = commandInput.getAttribute("aria-describedby")!;
    expect(cmdErrId).toBeTruthy();
    expect(document.getElementById(cmdErrId)).toHaveAttribute("role", "alert");

    // Enter an invalid glob in the matcher field and an out-of-range timeout.
    const matcherInput = screen.getByLabelText(/Filtro sul tool dell'hook 1/i);
    await user.type(matcherInput, "[[bad");
    expect(matcherInput).toHaveAttribute("aria-invalid", "true");
    const matcherErrId = matcherInput.getAttribute("aria-describedby")!;
    expect(matcherErrId).toBeTruthy();
    expect(document.getElementById(matcherErrId)).toHaveAttribute("role", "alert");

    const timeoutInput = screen.getByLabelText(/Timeout in secondi dell'hook 1/i);
    await user.clear(timeoutInput);
    await user.type(timeoutInput, "0");
    expect(timeoutInput).toHaveAttribute("aria-invalid", "true");
    const timeoutErrId = timeoutInput.getAttribute("aria-describedby")!;
    expect(timeoutErrId).toBeTruthy();
    expect(document.getElementById(timeoutErrId)).toHaveAttribute("role", "alert");

    // Fixing the command clears aria-invalid on commandInput.
    await user.type(commandInput, "./check.sh");
    expect(commandInput).not.toHaveAttribute("aria-invalid");
  });
});
