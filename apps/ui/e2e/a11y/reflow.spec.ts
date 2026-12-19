import { fileURLToPath } from "node:url";
import { collectRoutePaths } from "../../scripts/lib/routes.mjs";
import { expect, openApp, test } from "../support/app";

const root = fileURLToPath(new URL("../..", import.meta.url));
const { paths } = collectRoutePaths(root);

test.describe("reflow (WCAG 2.2 SC 1.4.10)", () => {
  test.describe("320x568 narrow viewport", () => {
    test.use({ viewport: { width: 320, height: 568 }, colorScheme: "light" });

    for (const route of ["/chat", "/chat/ses_pdf", "/chat/ses_bug"]) {
      test(`composer wraps cleanly with full-width textarea on ${route}`, async ({ page }) => {
        await openApp(page, route, { mode: "developer" });
        const box = page.locator(".ws-composer-box");
        const textarea = page.locator("#composer");
        await expect(textarea).toBeVisible();

        const metrics = await box.evaluate((el) => {
          const ta = el.querySelector<HTMLTextAreaElement>("#composer")!;
          const boxRect = el.getBoundingClientRect();
          const taRect = ta.getBoundingClientRect();
          const buttons = Array.from(el.querySelectorAll<HTMLButtonElement>("button")).map((b) => {
            const r = b.getBoundingClientRect();
            return {
              label: b.getAttribute("aria-label") || b.textContent?.trim() || "",
              width: r.width,
              height: r.height,
              left: r.left,
              right: r.right,
              top: r.top,
              bottom: r.bottom,
            };
          });
          return {
            scrollWidth: el.scrollWidth,
            clientWidth: el.clientWidth,
            boxLeft: boxRect.left,
            boxRight: boxRect.right,
            taWidth: taRect.width,
            taBottom: taRect.bottom,
            buttons,
          };
        });

        expect(metrics.taWidth, `${route} textarea width`).toBeGreaterThanOrEqual(260);
        expect(metrics.scrollWidth, `${route} composer box horizontal overflow`).toBeLessThanOrEqual(
          metrics.clientWidth,
        );
        expect(metrics.buttons.length, `${route} composer action buttons`).toBeGreaterThanOrEqual(5);
        for (const btn of metrics.buttons) {
          expect(btn.width, `button "${btn.label}" visible width`).toBeGreaterThan(0);
          expect(btn.height, `button "${btn.label}" visible height`).toBeGreaterThan(0);
          expect(btn.left, `button "${btn.label}" inside box left`).toBeGreaterThanOrEqual(metrics.boxLeft - 1);
          expect(btn.right, `button "${btn.label}" inside box right`).toBeLessThanOrEqual(metrics.boxRight + 1);
          expect(btn.top, `button "${btn.label}" sits on row below textarea`).toBeGreaterThanOrEqual(
            metrics.taBottom - 2,
          );
        }
      });
    }

    test("tabs and A2UI tablists do not overflow horizontally across all routes", async ({ page }) => {
      const overflows: string[] = [];
      for (const route of paths) {
        await openApp(page, route, { mode: "developer" });
        const routeOverflows = await page.evaluate(() => {
          const found: string[] = [];
          for (const el of document.querySelectorAll<HTMLElement>(".tabs, .a2ui-tablist")) {
            if (el.scrollWidth > el.clientWidth) {
              found.push(`${el.className} (scrollWidth=${el.scrollWidth} > clientWidth=${el.clientWidth})`);
            }
          }
          return found;
        });
        for (const o of routeOverflows) overflows.push(`${route}: ${o}`);
      }
      expect(overflows, "tablists with horizontal overflow at 320px").toEqual([]);
    });

    test("/models wrapped tabs support ArrowLeft, ArrowRight, Home, and End with visible active state", async ({
      page,
    }) => {
      await openApp(page, "/models", { mode: "developer" });
      const tabs = page.locator('.tabs [role="tab"]');
      const count = await tabs.count();
      expect(count).toBe(4);

      // Verify tabs wrapped onto more than one row without overflow.
      const layout = await page.locator(".tabs").evaluate((el) => {
        const rects = Array.from(el.querySelectorAll<HTMLElement>('[role="tab"]')).map((t) =>
          t.getBoundingClientRect(),
        );
        const tops = new Set(rects.map((r) => Math.round(r.top)));
        return { scrollWidth: el.scrollWidth, clientWidth: el.clientWidth, rowCount: tops.size };
      });
      expect(layout.scrollWidth).toBeLessThanOrEqual(layout.clientWidth);
      expect(layout.rowCount).toBeGreaterThan(1);

      // Keyboard navigation with Home, ArrowRight, ArrowLeft, End.
      const selected = page.locator('.tabs [role="tab"][aria-selected="true"]');
      await selected.focus();

      await page.keyboard.press("Home");
      await expect(tabs.nth(0)).toHaveAttribute("aria-selected", "true");
      await expect(tabs.nth(0)).toBeFocused();

      await page.keyboard.press("ArrowRight");
      await expect(tabs.nth(1)).toHaveAttribute("aria-selected", "true");
      await expect(tabs.nth(1)).toBeFocused();

      await page.keyboard.press("ArrowLeft");
      await expect(tabs.nth(0)).toHaveAttribute("aria-selected", "true");
      await expect(tabs.nth(0)).toBeFocused();

      await page.keyboard.press("End");
      await expect(tabs.nth(count - 1)).toHaveAttribute("aria-selected", "true");
      await expect(tabs.nth(count - 1)).toBeFocused();
    });
  });

  test.describe("1280x800 desktop viewport", () => {
    test.use({ viewport: { width: 1280, height: 800 }, colorScheme: "light" });

    test("composer and tabs keep their single-row desktop layout", async ({ page }) => {
      await openApp(page, "/chat/ses_pdf", { mode: "developer" });
      const composer = await page.locator(".ws-composer-box").evaluate((el) => {
        const ta = el.querySelector<HTMLElement>("#composer")!.getBoundingClientRect();
        const send = el.querySelector<HTMLElement>("button.primary")!.getBoundingClientRect();
        return { taTop: ta.top, taBottom: ta.bottom, sendTop: send.top, sendBottom: send.bottom };
      });
      // Single row: textarea and send button overlap vertically.
      expect(composer.sendTop).toBeLessThan(composer.taBottom);
      expect(composer.taTop).toBeLessThan(composer.sendBottom);

      await openApp(page, "/models", { mode: "developer" });
      const tabRows = await page.locator(".tabs").evaluate((el) => {
        const rects = Array.from(el.querySelectorAll<HTMLElement>('[role="tab"]')).map((t) =>
          t.getBoundingClientRect(),
        );
        return new Set(rects.map((r) => Math.round(r.top))).size;
      });
      expect(tabRows).toBe(1);
    });
  });
});
