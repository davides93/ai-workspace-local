import { expect, openApp, test } from "../support/app";

test.describe("settings", () => {
  test("language: Italian to English updates <html lang> and the texts", async ({ page }) => {
    await openApp(page, "/settings", { mode: "developer" });
    await expect(page.locator("html")).toHaveAttribute("lang", "it");
    await expect(page.getByRole("heading", { name: "Impostazioni", level: 1 })).toBeVisible();

    await page.getByRole("group", { name: "Lingua" }).getByRole("button", { name: "English" }).click();

    await expect(page.locator("html")).toHaveAttribute("lang", "en");
    await expect(page.getByRole("heading", { name: "Settings", level: 1 })).toBeVisible();
    await expect(
      page.getByRole("group", { name: "Language" }).getByRole("button", { name: "English" }),
    ).toHaveAttribute("aria-pressed", "true");
    await expect(page.getByRole("navigation", { name: "Sections" }).getByRole("link", { name: "Home" })).toBeVisible();
  });

  test("interface mode: simple shows 5 sections and shows interstitial on developer-only routes; switching to developer and back works", async ({
    page,
  }) => {
    // Simple mode: 5 sections in the rail; Developer-only routes show an interstitial.
    await openApp(page, "/chat");
    const nav = page.getByRole("navigation", { name: "Sezioni" });
    await expect(nav.locator("a.nav-item")).toHaveCount(5);
    await page.evaluate(() => {
      location.hash = "/evals";
    });
    await expect(page).toHaveURL(/#\/evals$/);
    await expect(page.getByRole("heading", { name: /è nella vista Sviluppatore$/, level: 1 })).toBeVisible();
    await page.getByRole("link", { name: "Torna alla Panoramica" }).click();
    await expect(page).toHaveURL(/#\/$/);

    // Settings is directly reachable in Simple mode.
    await nav.getByRole("link", { name: "Impostazioni" }).click();
    await expect(page.getByRole("heading", { name: "Impostazioni", level: 1 })).toBeVisible();

    // Switch to Developer mode from Settings.
    const settingsMode = page.getByRole("group", { name: "Modalità dell'interfaccia" });
    await settingsMode.getByRole("button", { name: "Sviluppatore" }).click();

    // Developer mode: Control is expanded, Inference can be expanded to reveal Runtime.
    await expect(nav.getByRole("link", { name: "Sicurezza" })).toBeVisible();
    await expect(nav.getByRole("link", { name: "Attività" })).toBeVisible();
    await nav.getByRole("button", { name: /^Inferenza/ }).click();
    await expect(nav.getByRole("link", { name: "Runtime" })).toBeVisible();

    // Back to simple from Settings: stays on Settings with the 5-item rail.
    await settingsMode.getByRole("button", { name: "Semplice" }).click();
    await expect(page).toHaveURL(/#\/settings$/);
    await expect(nav.locator("a.nav-item")).toHaveCount(5);
    await expect(page.getByRole("heading", { name: "Impostazioni", level: 1 })).toBeVisible();
  });

  test("backup: create it and download the archive", async ({ page }) => {
    await openApp(page, "/settings", { mode: "developer" });
    const download = page.waitForEvent("download");
    await page.getByRole("button", { name: "Crea e scarica il backup" }).click();
    const file = await download;
    expect(file.suggestedFilename()).toBe("aiw-backup-demo.tar.gz");
    await expect(page.locator(".toast-text", { hasText: /Backup creato/ })).toBeVisible();
  });
});
