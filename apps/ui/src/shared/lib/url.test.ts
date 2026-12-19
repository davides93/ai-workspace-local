import { describe, expect, it } from "vitest";
import { isHttpUrl } from "./url";

describe("isHttpUrl", () => {
  it("accepts http and https addresses with a host, trimming surrounding whitespace", () => {
    expect(isHttpUrl("https://huggingface.co/x/resolve/main/m.gguf")).toBe(true);
    expect(isHttpUrl(" http://192.168.1.5:8080/m.gguf ")).toBe(true);
    expect(isHttpUrl("http://127.0.0.1:8931/mcp")).toBe(true);
    expect(isHttpUrl("https://x.test")).toBe(true);
  });

  it("rejects non-http schemes, missing hosts, bare hostnames, and invalid strings", () => {
    for (const u of [
      "ftp://x.org/m.gguf",
      "ftp://x.test",
      "file:///etc/passwd",
      "javascript:alert(1)",
      "http://",
      "x.test",
      "not a url",
      "",
      "   ",
    ]) {
      expect(isHttpUrl(u), u).toBe(false);
    }
  });
});
