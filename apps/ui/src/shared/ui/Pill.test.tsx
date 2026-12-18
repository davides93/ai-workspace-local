// @vitest-environment jsdom
import { cleanup, render } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { Led, StatusPill, type LedTone } from "./index";

afterEach(cleanup);

const TONES: LedTone[] = ["ok", "run", "warn", "crit", "off"];

describe("Led", () => {
  it("renders a distinct non-color SVG glyph for every LedTone", () => {
    const signatures = new Set<string>();
    for (const tone of TONES) {
      const { container, unmount } = render(<Led tone={tone} label={`status-${tone}`} />);
      const led = container.querySelector(".led");
      const svg = led?.querySelector("svg");
      expect(led).toHaveAttribute("data-tone", tone);
      expect(led).not.toHaveAttribute("aria-hidden");
      expect(svg).not.toBeNull();
      expect(svg).toHaveAttribute("aria-hidden", "true");
      signatures.add(svg!.innerHTML);
      unmount();
    }
    expect(signatures.size).toBe(TONES.length);
  });

  it("renders a screen-reader label for standalone Led", () => {
    const { container } = render(<Led tone="crit" small label="Failed" />);
    const led = container.querySelector(".led.crit.sm");
    expect(led).not.toBeNull();
    expect(led).not.toHaveAttribute("aria-hidden");
    expect(led?.querySelector(".sr-only")?.textContent).toBe("Failed");
  });

  it("hides decorative Led from assistive technology without sr-only text", () => {
    const { container } = render(<Led tone="ok" small decorative />);
    const led = container.querySelector(".led.ok.sm");
    expect(led).toHaveAttribute("aria-hidden", "true");
    expect(led?.querySelector(".sr-only")).toBeNull();
    expect(led?.querySelector("svg")).not.toBeNull();
  });

  it("enforces either label or decorative at the TypeScript level", () => {
    // @ts-expect-error standalone Led requires label or decorative
    const missingLabel = <Led tone="ok" />;
    // @ts-expect-error decorative Led cannot also specify label
    const conflicting = <Led tone="ok" label="Passed" decorative />;
    expect(missingLabel).toBeDefined();
    expect(conflicting).toBeDefined();
  });
});

describe("StatusPill", () => {
  it("marks its internal Led as decorative so the status is announced once", () => {
    const { container } = render(<StatusPill status="failed" />);
    const pill = container.querySelector(".pill.crit");
    expect(pill).not.toBeNull();
    const led = pill?.querySelector(".led.crit.sm");
    expect(led).toHaveAttribute("aria-hidden", "true");
    expect(pill?.querySelector(".sr-only")).toBeNull();
    expect(pill?.textContent?.trim().length).toBeGreaterThan(0);
  });
});
