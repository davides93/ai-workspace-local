import { describe, expect, it } from "vitest";
import { matchesQuery, normalizeText } from "./text";

describe("text search", () => {
  it("lowercases and strips accents", () => {
    expect(normalizeText("Attività è già")).toBe("attivita e gia");
    expect(normalizeText("Città È")).toBe("citta e");
  });
  it("matches when every word of the query is somewhere in the text", () => {
    expect(matchesQuery("Riordino PDF in Downloads", "pdf downloads")).toBe(true);
    expect(matchesQuery("Riordino PDF in Downloads", "pdf fornitori")).toBe(false);
    expect(matchesQuery("Qwen3 4B Instruct Q4_K_M", "qwen q4")).toBe(true);
    expect(matchesQuery("Qwen3 4B Instruct", "qwen llama")).toBe(false);
  });
  it("ignores case, accents and extra spaces; an empty query matches everything", () => {
    expect(matchesQuery("Attività recente", "  ATTIVITA ")).toBe(true);
    expect(matchesQuery("qualsiasi cosa", "")).toBe(true);
    expect(matchesQuery("qualsiasi cosa", "   ")).toBe(true);
  });
});
