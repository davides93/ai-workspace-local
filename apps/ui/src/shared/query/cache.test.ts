import { describe, expect, it } from "vitest";
import { upsert } from "./cache";

interface Item {
  id: string;
  name: string;
}

describe("upsert", () => {
  it("creates a single-element list when the cached list is undefined or empty", () => {
    const a: Item = { id: "a", name: "Alpha" };
    expect(upsert(undefined, a)).toEqual([a]);
    expect(upsert([], a)).toEqual([a]);
  });

  it("appends an item whose id is not yet in the list without mutating the input", () => {
    const existing: Item[] = [{ id: "a", name: "Alpha" }];
    const b: Item = { id: "b", name: "Beta" };
    const result = upsert(existing, b);
    expect(result).toEqual([
      { id: "a", name: "Alpha" },
      { id: "b", name: "Beta" },
    ]);
    expect(existing).toHaveLength(1);
  });

  it("replaces an existing item with the same id in place without mutating the input", () => {
    const existing: Item[] = [
      { id: "a", name: "Alpha" },
      { id: "b", name: "Beta" },
    ];
    const updated: Item = { id: "a", name: "Alpha v2" };
    const result = upsert(existing, updated);
    expect(result).toEqual([
      { id: "a", name: "Alpha v2" },
      { id: "b", name: "Beta" },
    ]);
    expect(existing[0].name).toBe("Alpha");
  });
});
