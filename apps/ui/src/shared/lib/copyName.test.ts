import { describe, expect, it } from "vitest";
import { uniqueCopyName } from "./copyName";

describe("uniqueCopyName", () => {
  it("returns base unchanged when no existing name matches", () => {
    expect(uniqueCopyName("Copy of Coder", [])).toBe("Copy of Coder");
    expect(uniqueCopyName("Copy of Coder", ["Coder", "Planner"])).toBe("Copy of Coder");
  });

  it("appends (2), (3), ... case-insensitively until an unused name is found", () => {
    expect(uniqueCopyName("Copy of Coder", ["Copy of Coder"])).toBe("Copy of Coder (2)");
    expect(uniqueCopyName("Copy of Coder", ["copy of coder", "COPY OF CODER (2)"])).toBe("Copy of Coder (3)");
  });

  it("picks the first available suffix when there is a gap", () => {
    expect(uniqueCopyName("Copy of Coder", ["Copy of Coder", "Copy of Coder (3)"])).toBe("Copy of Coder (2)");
  });
});
