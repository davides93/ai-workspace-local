import { describe, expect, it } from "vitest";
import { activeHashQuery, stripHashToken, withKnowledgeContext } from "./knowledge";

describe("knowledge picker helpers", () => {
  it("detects `#` trigger at start of input or after whitespace", () => {
    expect(activeHashQuery("#", 1)).toEqual({ start: 0, end: 1, query: "" });
    expect(activeHashQuery("#cas", 4)).toEqual({ start: 0, end: 4, query: "cas" });
    expect(activeHashQuery("Cerca in #casa", 14)).toEqual({ start: 9, end: 14, query: "casa" });
    expect(activeHashQuery("email#tag", 9)).toBeNull();
    expect(activeHashQuery("Cerca in #casa oggi", 19)).toBeNull();
  });

  it("strips the `#query` token cleanly without leaving double spaces", () => {
    expect(stripHashToken("#casa", 0, 5)).toBe("");
    expect(stripHashToken("Cerca in #casa oggi", 9, 14)).toBe("Cerca in oggi");
    expect(stripHashToken("Cerca #ca", 6, 9)).toBe("Cerca ");
  });

  it("prepends explicit collection context only when collections are selected", () => {
    expect(withKnowledgeContext("Quanto costa l'affitto?", [])).toBe("Quanto costa l'affitto?");
    expect(withKnowledgeContext("Quanto costa l'affitto?", ["Casa"])).toBe(
      "[Documenti: Casa]\n\nQuanto costa l'affitto?",
    );
    expect(withKnowledgeContext("Confronta", ["Casa", "Lavoro", "Casa"])).toBe(
      "[Documenti: Casa, Lavoro]\n\nConfronta",
    );
  });
});
