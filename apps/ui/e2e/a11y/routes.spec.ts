import { fileURLToPath } from "node:url";
import { collectRoutePaths } from "../../scripts/lib/routes.mjs";
import { expect, openApp, test } from "../support/app";
import { expectNoBlockingViolations, expectNoPlaceholderLeaks } from "../support/scan";

// Every route of the route table (the same list as the smoke test) at phone and desktop width, in the
// light and the dark theme, scanned with axe-core. Violations of impact `critical` or `serious` fail
// the test; the others are attached to the report. See e2e/support/axe.ts for the rules switched off.
// The routes are scanned in developer mode (`?ui=developer`): the simple interface has the chat only, and `openApp`
// checks that each route opened as asked, so that a redirect to the chat cannot make this suite scan the chat 19 times.
// The simple interface has its own tests below: the chat, its menu and an address that redirects.
const root = fileURLToPath(new URL("../..", import.meta.url));
const { paths } = collectRoutePaths(root);

const SIZES = [
  { name: "390", viewport: { width: 390, height: 844 } },
  { name: "1440", viewport: { width: 1440, height: 900 } },
] as const;

for (const size of SIZES) {
  for (const theme of ["light", "dark"] as const) {
    test.describe(`${size.name} · ${theme}`, () => {
      test.use({ viewport: size.viewport, colorScheme: theme });
      for (const route of paths) {
        test(route, async ({ page }, info) => {
          await openApp(page, route, { theme, mode: "developer" });
          await expectNoBlockingViolations(page, info);
          await expectNoPlaceholderLeaks(page);
        });
      }
    });

    test.describe(`${size.name} · ${theme} · simple interface`, () => {
      test.use({ viewport: size.viewport, colorScheme: theme });
      test("/chat", async ({ page }, info) => {
        await openApp(page, "/chat", { theme });
        await expect(page.getByRole("textbox", { name: "Messaggio" })).toBeVisible();
        await expectNoBlockingViolations(page, info);
        await expectNoPlaceholderLeaks(page);
      });
      test("the menu", async ({ page }, info) => {
        await openApp(page, "/chat", { theme });
        await page
          .getByRole("button", { name: /^Altro\b/ })
          .first()
          .click();
        await expect(page.getByRole("dialog", { name: "Strumenti rapidi" })).toBeVisible();
        await expectNoBlockingViolations(page, info);
        await expectNoPlaceholderLeaks(page);
      });
      if (size.name === "390") {
        test("the sessions drawer", async ({ page }, info) => {
          await openApp(page, "/chat", { theme });
          await page.getByRole("button", { name: "Sessioni", exact: true }).click();
          await expect(page.getByRole("dialog", { name: "Sessioni" })).toBeVisible();
          await expectNoBlockingViolations(page, info);
          await expectNoPlaceholderLeaks(page);
        });
      }
      test("a Developer-only route shows the interstitial", async ({ page }, info) => {
        await openApp(page, "/runtimes", { theme });
        await expect(page).toHaveURL(/#\/runtimes$/);
        await expect(
          page.getByRole("heading", { name: /Runtime.*è nella vista Sviluppatore/, level: 1 }),
        ).toBeVisible();
        await expect(page.getByRole("button", { name: "Passa alla vista Sviluppatore" })).toBeVisible();
        await expect(page.getByRole("link", { name: "Torna alla Panoramica" })).toBeVisible();
        await expectNoBlockingViolations(page, info);
        await expectNoPlaceholderLeaks(page);
      });
    });
  }
}

const EN_DETAIL_ROUTES = ["/teams/revisione", "/workflows/inbox-digest", "/agents/coder", "/runtimes"] as const;
const RESPONSIVE_SIZES = [
  { name: "390", viewport: { width: 390, height: 844 } },
  { name: "900", viewport: { width: 900, height: 900 } },
  { name: "1440", viewport: { width: 1440, height: 900 } },
] as const;

for (const size of RESPONSIVE_SIZES) {
  test.describe(`${size.name} · light · English · detail routes`, () => {
    test.use({ viewport: size.viewport, colorScheme: "light", locale: "en-US" });
    for (const route of EN_DETAIL_ROUTES) {
      test(route, async ({ page }, info) => {
        await openApp(page, route, { theme: "light", mode: "developer" });
        await expect(page.locator("html")).toHaveAttribute("lang", "en");
        await expectNoBlockingViolations(page, info);
        await expectNoPlaceholderLeaks(page);
      });
    }
  });
}
