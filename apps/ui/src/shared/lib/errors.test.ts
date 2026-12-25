import { describe, expect, it } from "vitest";
import { ApiError, RequestTimeoutError } from "../api/http";
import { errorMessage, errorStatus, ignoreNotFound, isForbidden, isNotFound, isUnauthorized } from "./errors";

describe("errors", () => {
  it("reads the message and the HTTP status of whatever was thrown", () => {
    expect(errorMessage(new ApiError(404, "sessione x non trovata"))).toBe("sessione x non trovata");
    expect(errorMessage("testo")).toBe("testo");
    expect(errorMessage({ message: "m" })).toBe("m");
    expect(errorMessage(null)).toBe("Errore sconosciuto");
    expect(errorStatus(new ApiError(409, "x"))).toBe(409);
    expect(errorStatus(new Error("x"))).toBeUndefined();
  });
  it("maps timeout and abort errors to the localized timeout message", () => {
    expect(errorMessage(new RequestTimeoutError())).toBe("La richiesta ha impiegato troppo tempo. Riprova.");
    expect(errorMessage(new DOMException("The operation was aborted.", "AbortError"))).toBe(
      "La richiesta ha impiegato troppo tempo. Riprova.",
    );
    expect(errorMessage(new DOMException("The operation timed out.", "TimeoutError"))).toBe(
      "La richiesta ha impiegato troppo tempo. Riprova.",
    );
  });
  it("tells a 404 (gone) and a 401 (pairing) apart", () => {
    expect(isNotFound(new ApiError(404, "x"))).toBe(true);
    expect(isNotFound(new ApiError(400, "x"))).toBe(false);
    expect(isNotFound(new Error("404"))).toBe(false);
    expect(isUnauthorized(new ApiError(401, "x"))).toBe(true);
  });
  it("tells a 403 (this device may not) from the other refusals", () => {
    expect(isForbidden(new ApiError(403, "x"))).toBe(true);
    expect(isForbidden(new ApiError(401, "x"))).toBe(false);
    expect(isForbidden(new ApiError(409, "x"))).toBe(false);
    expect(isForbidden(new Error("403"))).toBe(false);
  });
  it("treats deleting something that is already gone as done, and rethrows anything else", async () => {
    await expect(ignoreNotFound(Promise.reject(new ApiError(404, "gone")))).resolves.toBeUndefined();
    await expect(ignoreNotFound(Promise.resolve("ok"))).resolves.toBeUndefined();
    await expect(ignoreNotFound(Promise.reject(new ApiError(409, "in uso")))).rejects.toMatchObject({ status: 409 });
    await expect(ignoreNotFound(Promise.reject(new Error("rete")))).rejects.toThrow("rete");
  });
  it("translates known ApiError codes in the active locale and falls back to the server message for unknown codes", async () => {
    const { forceLocale } = await import("../i18n");
    try {
      const egressErr = new ApiError(403, "server fallback", "cloud_egress_blocked", { runtime_id: "remote-openai" });
      const rateLimitErr = new ApiError(429, "server fallback", "pair.rate_limited", { retry_after_s: 45 });
      const coercedErr = new ApiError(400, "server fallback", "request.invalid_json", { detail: true });

      forceLocale("en");
      expect(errorMessage(egressErr)).toContain("Remote cloud models are blocked");
      expect(errorMessage(egressErr)).toContain("remote-openai");
      expect(errorMessage(rateLimitErr)).toBe("Too many failed pairing attempts: try again in 45 seconds.");
      expect(errorMessage(coercedErr)).toBe("Invalid JSON: true");

      forceLocale("it");
      expect(errorMessage(egressErr)).toContain("I modelli remoti/cloud sono bloccati");
      expect(errorMessage(egressErr)).toContain("remote-openai");
      expect(errorMessage(rateLimitErr)).toBe("Troppi tentativi di pairing falliti: riprova tra 45 secondi.");
      expect(errorMessage(new ApiError(400, "custom server detail", "unknown_code"))).toBe("custom server detail");
    } finally {
      forceLocale("it");
    }
  });
});
