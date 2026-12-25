import { render } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { HighlightedSnippet, parseSnippet, SNIPPET_MARK_END, SNIPPET_MARK_START } from "./snippet";

describe("snippet parser and HighlightedSnippet", () => {
  it("splits marker delimiters into plain and highlighted segments", () => {
    const raw = `...Il più pesante è ${SNIPPET_MARK_START}progetto-casa${SNIPPET_MARK_END}-2026.pdf...`;
    expect(parseSnippet(raw)).toEqual([
      { text: "...Il più pesante è ", mark: false },
      { text: "progetto-casa", mark: true },
      { text: "-2026.pdf...", mark: false },
    ]);
  });

  it("renders plain React <mark> elements and never interprets HTML tags", () => {
    const xss = `<img src=x onerror=alert(1)> ${SNIPPET_MARK_START}<script>bad()</script>${SNIPPET_MARK_END}`;
    const { container } = render(<HighlightedSnippet text={xss} />);
    expect(container.querySelector("img")).toBeNull();
    expect(container.querySelector("script")).toBeNull();
    const marks = container.querySelectorAll("mark.search-mark");
    expect(marks).toHaveLength(1);
    expect(marks[0].textContent).toBe("<script>bad()</script>");
    expect(container.textContent).toContain("<img src=x onerror=alert(1)>");
  });
});
