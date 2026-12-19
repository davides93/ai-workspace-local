import { describe, expect, it } from "vitest";
import { slugify, uniqueSlug } from "./slug";

describe("slugify", () => {
  it("lowercases, strips accents and punctuation, and joins words with dashes", () => {
    expect(slugify("Revisore di codice")).toBe("revisore-di-codice");
    expect(slugify("Qwen3.5 · Veloce!")).toBe("qwen3-5-veloce");
    expect(slugify("Città d'arte")).toBe("citta-d-arte");
  });

  it("uses the default or custom fallback when no alphanumeric characters remain", () => {
    expect(slugify("···")).toBe("elemento");
    expect(slugify("···", "profilo")).toBe("profilo");
    expect(slugify("   ", "profilo")).toBe("profilo");
  });

  it("truncates to at most 40 characters without a trailing dash", () => {
    expect(slugify("x".repeat(80)).length).toBeLessThanOrEqual(40);
    expect(slugify(`${"a".repeat(39)} b`)).toBe("a".repeat(39));
  });
});

describe("uniqueSlug", () => {
  it("returns base when untaken and appends -2, -3 on collisions", () => {
    expect(uniqueSlug("a", ["b"])).toBe("a");
    expect(uniqueSlug("a", ["a"])).toBe("a-2");
    expect(uniqueSlug("a", ["a", "a-2"])).toBe("a-3");
  });

  it("accepts any Iterable<string> for taken slugs", () => {
    expect(uniqueSlug("a", new Set(["b"]))).toBe("a");
    expect(uniqueSlug("a", new Set(["a", "a-2"]))).toBe("a-3");
  });

  it("reserves 'new' by default and allows overriding the reserved list", () => {
    expect(uniqueSlug("new", [])).toBe("new-2");
    expect(uniqueSlug("new", [], [])).toBe("new");
    expect(uniqueSlug("new", new Set(["new"]), [])).toBe("new-2");
  });
});
