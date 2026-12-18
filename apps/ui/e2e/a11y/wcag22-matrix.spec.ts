import { fileURLToPath } from "node:url";
import { collectRoutePaths } from "../../scripts/lib/routes.mjs";
import { expect, openApp, test } from "../support/app";
import { expectNoBlockingViolations, expectNoHorizontalScroll } from "../support/scan";

// WCAG 2.2 AA reflow (320 CSS px) and OLED dark touch mode (`hasTouch: true` activates
// `@media (pointer: coarse) and (hover: none)` in `src/shared/styles/oled.css`).
// Runs in the parallel `a11y-wcag22` Playwright project / `ui-a11y-wcag22` CI job.
const root = fileURLToPath(new URL("../..", import.meta.url));
const { paths } = collectRoutePaths(root);

const REFLOW_VIEWPORT = { width: 320, height: 568 } as const;

test.describe("320 · light · reflow", () => {
  test.use({ viewport: REFLOW_VIEWPORT, colorScheme: "light" });
  for (const route of paths) {
    test(route, async ({ page }, info) => {
      await openApp(page, route, { theme: "light", mode: "developer" });
      await expectNoHorizontalScroll(page);
      await expectNoBlockingViolations(page, info);
    });
  }
});

test.describe("320 · dark · oled", () => {
  test.use({ viewport: REFLOW_VIEWPORT, colorScheme: "dark", hasTouch: true });
  for (const route of paths) {
    test(route, async ({ page }, info) => {
      await openApp(page, route, { theme: "dark", mode: "developer" });
      const oledActive = await page.evaluate(() => {
        const matches = window.matchMedia("(pointer: coarse) and (hover: none)").matches;
        const bg = getComputedStyle(document.documentElement).getPropertyValue("--bg").trim();
        return { matches, bg };
      });
      expect(oledActive.matches, "Chromium touch mode matches oled.css media query").toBe(true);
      expect(oledActive.bg, "oled.css true black --bg override is active").toMatch(/^#000(000)?$/i);
      await expectNoHorizontalScroll(page);
      await expectNoBlockingViolations(page, info);
    });
  }
});
