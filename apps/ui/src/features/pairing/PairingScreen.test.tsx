import { describe, expect, it, vi } from "vitest";
import { MockTransport } from "../../shared/api/mock";
import type { Transport } from "../../shared/api/transport";
import { renderIn, screen, waitFor } from "../../test-utils/render";
import { PairingScreen } from "./PairingScreen";

const withPair = (pair: NonNullable<Transport["pair"]>): MockTransport => {
  const api = new MockTransport();
  (api as Transport).pair = pair;
  return api;
};

describe("PairingScreen", () => {
  it("renders a form with a visible label for pair-code and associated pairing instructions", () => {
    const { container } = renderIn(<PairingScreen />);

    expect(container.querySelector("form")).not.toBeNull();
    const input = screen.getByLabelText("Codice di pairing");
    expect(input.id).toBe("pair-code");
    const label = container.querySelector('label[for="pair-code"]');
    expect(label).not.toBeNull();

    const describedBy = input.getAttribute("aria-describedby");
    expect(describedBy).toBeTruthy();
    const hint = document.getElementById(describedBy!);
    expect(hint?.textContent).toContain("Dispositivi");
    expect(input).not.toHaveAttribute("aria-invalid");
  });

  it("shows an inline error and marks pair-code invalid when submitted with fewer than 6 digits", async () => {
    const pair = vi.fn().mockResolvedValue(undefined);
    const { user } = renderIn(<PairingScreen />, withPair(pair));

    const input = screen.getByLabelText("Codice di pairing");
    await user.type(input, "123{Enter}");

    const alert = screen.getByRole("alert");
    expect(alert.textContent).toBe("Il codice è di 6 cifre");
    expect(input).toHaveAttribute("aria-invalid", "true");
    const ids = (input.getAttribute("aria-describedby") ?? "").split(" ");
    expect(ids[0]).toBe(alert.id);
    expect(ids.length).toBe(2);
    expect(pair).not.toHaveBeenCalled();

    // Typing clears the stale error.
    await user.type(input, "4");
    expect(screen.queryByRole("alert")).toBeNull();
    expect(input).not.toHaveAttribute("aria-invalid");
  });

  it("shows an inline error when api.pair rejects and calls api.pair on a valid 6-digit code", async () => {
    const pair = vi.fn().mockRejectedValueOnce(new Error("Codice non valido")).mockResolvedValueOnce(undefined);
    const { user } = renderIn(<PairingScreen />, withPair(pair));

    const input = screen.getByLabelText("Codice di pairing");
    await user.type(input, "123 456");
    await user.click(screen.getByRole("button", { name: "Accoppia" }));

    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("Codice non valido");
    expect(input).toHaveAttribute("aria-invalid", "true");
    expect(pair).toHaveBeenCalledWith("123 456");

    await user.click(screen.getByRole("button", { name: "Accoppia" }));
    await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
    expect(pair).toHaveBeenCalledTimes(2);
  });
});
