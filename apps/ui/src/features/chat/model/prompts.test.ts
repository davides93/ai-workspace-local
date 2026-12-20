import { describe, expect, it } from "vitest";
import {
  detectSlashCommand,
  extractPromptVariables,
  renderPromptTemplate,
  replaceSlashToken,
  slugifyPromptTitle,
} from "./prompts";

describe("prompt template helpers", () => {
  it("extracts unique {{variable}} placeholders in order", () => {
    expect(extractPromptVariables("Summarize {{folder}} in a {{tone}} tone for {{folder}}.")).toEqual([
      "folder",
      "tone",
    ]);
    expect(extractPromptVariables("Plain prompt without variables")).toEqual([]);
    expect(extractPromptVariables("Check {{ topic }} and {{target_audience}}")).toEqual(["topic", "target_audience"]);
  });

  it("renders template variables cleanly", () => {
    expect(
      renderPromptTemplate("Review {{folder}} in a {{tone}} tone.", { folder: "~/Downloads", tone: "concise" }),
    ).toBe("Review ~/Downloads in a concise tone.");
  });

  it("detects slash commands at start of input or after whitespace", () => {
    expect(detectSlashCommand("/", 1)).toEqual({ start: 0, end: 1, query: "" });
    expect(detectSlashCommand("/sum", 4)).toEqual({ start: 0, end: 4, query: "sum" });
    expect(detectSlashCommand("Please /sum", 11)).toEqual({ start: 7, end: 11, query: "sum" });
    expect(detectSlashCommand("Line 1\n/brief", 13)).toEqual({ start: 7, end: 13, query: "brief" });
  });

  it("ignores file paths, URLs, and mid-word slashes", () => {
    expect(detectSlashCommand("/Users/name", 11)).toBeNull();
    expect(detectSlashCommand("Open /Users/name/doc.pdf", 24)).toBeNull();
    expect(detectSlashCommand("See https://example.com/docs", 28)).toBeNull();
    expect(detectSlashCommand("foo/bar", 7)).toBeNull();
    expect(detectSlashCommand("/Users/name", 4)).toBeNull();
  });

  it("replaces only the active slash token", () => {
    expect(replaceSlashToken("Please /sum now", { start: 7, end: 11 }, "summarize PDFs")).toEqual({
      nextValue: "Please summarize PDFs now",
      nextCursor: 21,
    });
  });

  it("slugifies titles into lowercase valid slugs", () => {
    expect(slugifyPromptTitle("Summarize PDF folder!")).toBe("summarize-pdf-folder");
    expect(slugifyPromptTitle("  Riassunto caffè  ")).toBe("riassunto-caffe");
  });
});
