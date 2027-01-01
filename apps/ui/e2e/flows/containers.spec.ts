import { expect, openApp, test } from "../support/app";

// The guided check of Docker, from the developer interface: the menu on a phone, Security on a computer. The demo answers «Docker installed, not running».

test("the menu has «Un computer per i tuoi agenti» and it says what to do, and installs nothing", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await openApp(page, "/chat", { mode: "developer" });
  await page.getByRole("navigation", { name: "Sezioni principali" }).getByRole("button", { name: "Altro" }).click();
  await page.getByRole("button", { name: "Un computer per i tuoi agenti" }).click();

  const dialog = page.getByRole("dialog", { name: "Un computer per i tuoi agenti" });
  await expect(dialog.getByRole("heading", { name: "Docker è installato ma spento" })).toBeVisible();
  await expect(dialog.getByText("Apri l'app Docker Desktop")).toBeVisible();
  await expect(dialog.getByRole("button", { name: "Controlla di nuovo" })).toBeEnabled();

  await page.keyboard.press("Escape");
  await expect(dialog).toBeHidden();
});

test("on a computer Security → Sandbox opens the same check", async ({ page }) => {
  await openApp(page, "/security/sandbox", { mode: "developer" });
  await expect(page.getByRole("button", { name: "Altro", exact: true })).toBeHidden();
  await page.getByRole("button", { name: "Controlla Docker" }).click();

  const dialog = page.getByRole("dialog", { name: "Un computer per i tuoi agenti" });
  await expect(dialog.getByRole("heading", { name: "Docker è installato ma spento" })).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(dialog).toBeHidden();
});
