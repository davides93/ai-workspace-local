import { expect, openApp, test } from "../support/app";

test.describe("unsaved guard", () => {
  test("RuntimeDrawer: Escape prompts when dirty, Keep editing preserves draft, Discard and Save-and-continue close cleanly", async ({
    page,
  }) => {
    await openApp(page, "/runtimes/llama-server", { mode: "developer" });

    const drawer = page.locator(".overlay-drawer [role='dialog']");
    await expect(drawer).toBeVisible();

    // Clean Escape closes immediately with zero prompts
    await page.keyboard.press("Escape");
    await expect(drawer).toHaveCount(0);
    await expect(page).toHaveURL(/#\/runtimes$/);

    // Re-open llama.cpp server and edit a numeric setting
    await page.evaluate(() => {
      location.hash = "/runtimes/llama-server";
    });
    await expect(drawer).toBeVisible();
    const firstNumber = drawer.locator('input[type="number"]').first();
    const original = await firstNumber.inputValue();
    const changed = String(Number(original || "4096") + 512);
    await firstNumber.fill(changed);
    await expect(drawer.getByText("Modifiche non salvate")).toBeVisible();

    // Escape opens UnsavedChangesDialog stacked on top of the drawer
    await page.keyboard.press("Escape");
    const confirm = page.getByRole("dialog", { name: "Modifiche non salvate" });
    await expect(confirm).toBeVisible();
    await expect(page.locator(".overlay-drawer")).toHaveAttribute("aria-hidden", "true");

    // Keep editing closes only the confirmation dialog and keeps the draft intact
    await confirm.getByRole("button", { name: "Continua a modificare" }).click();
    await expect(confirm).toHaveCount(0);
    await expect(drawer).toBeVisible();
    await expect(firstNumber).toHaveValue(changed);

    // Cancel -> Discard closes the drawer and navigates back to /runtimes
    await drawer.getByRole("button", { name: "Annulla" }).click();
    await expect(confirm).toBeVisible();
    await confirm.getByRole("button", { name: "Scarta" }).click();
    await expect(confirm).toHaveCount(0);
    await expect(drawer).toHaveCount(0);
    await expect(page).toHaveURL(/#\/runtimes$/);

    // Re-open, edit, and Save and continue
    await page.evaluate(() => {
      location.hash = "/runtimes/llama-server";
    });
    await expect(drawer).toBeVisible();
    await firstNumber.fill(changed);
    await page.keyboard.press("Escape");
    await expect(confirm).toBeVisible();
    await confirm.getByRole("button", { name: "Salva e continua" }).click();
    await expect(confirm).toHaveCount(0);
    await expect(drawer).toHaveCount(0);
    await expect(page).toHaveURL(/#\/runtimes$/);
  });

  test("SettingsView: search filtering preserves unsaved IMAP edits in MailAccountsEditor and prompts on route leave", async ({
    page,
  }) => {
    await openApp(page, "/settings", { mode: "developer" });

    await page.getByRole("button", { name: "Aggiungi un account" }).click();
    const hostInput = page.getByLabel("Server IMAP").last();
    await hostInput.fill("imap.esempio.it");

    // Filter out the connectors section via Settings search
    await page.getByLabel("Cerca un'impostazione").fill("zzzz-nessuna-corrispondenza");

    // Compact notice appears while connectors section is hidden
    const notice = page.getByText(/Hai modifiche non salvate negli account di posta/);
    await expect(notice).toBeVisible();

    // Clicking "Mostra sezione" restores visibility with the draft intact
    await page.getByRole("button", { name: "Mostra sezione" }).click();
    await expect(page.getByLabel("Server IMAP").last()).toHaveValue("imap.esempio.it");

    // Leaving the route triggers UnsavedChangesDialog
    await page.getByRole("navigation", { name: "Sezioni" }).getByRole("link", { name: "Sicurezza" }).click();
    const confirm = page.getByRole("dialog", { name: "Modifiche non salvate" });
    await expect(confirm).toBeVisible();
    await confirm.getByRole("button", { name: "Scarta" }).click();
    await expect(page).toHaveURL(/#\/security/);
  });

  test("SuiteDetail: editing JSON prompts before switching eval tabs", async ({ page }) => {
    await openApp(page, "/evals/suites", { mode: "developer" });

    await page.getByRole("button", { name: "JSON", exact: true }).click();
    const editor = page.getByRole("textbox", { name: "Suite" });
    await expect(editor).toBeVisible();
    const current = await editor.inputValue();
    await editor.fill(`${current}\n`);

    await page.getByRole("tab", { name: /Report/ }).click();
    const confirm = page.getByRole("dialog", { name: "Modifiche non salvate" });
    await expect(confirm).toBeVisible();

    // Keep editing stays on suites
    await confirm.getByRole("button", { name: "Continua a modificare" }).click();
    await expect(confirm).toHaveCount(0);
    await expect(page).toHaveURL(/#\/evals\/suites/);

    // Discard completes tab switch
    await page.getByRole("tab", { name: /Report/ }).click();
    await expect(confirm).toBeVisible();
    await confirm.getByRole("button", { name: "Scarta" }).click();
    await expect(page).toHaveURL(/#\/evals\/reports/);
  });
});
