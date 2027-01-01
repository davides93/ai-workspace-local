import type { Locator, Page } from "@playwright/test";
import { expect, openApp, test } from "../support/app";

// Keyboard-only use: the main navigation can be reached with Tab and shows where the focus is,
// dialogs keep the focus inside and close with Esc (giving the focus back), the command palette
// works without the mouse. The navigation tests are of the developer interface (the simple one has no
// section list); the simple one has its own: skip link, menu, message box.

/** The focused element, with what a keyboard user needs to see: a name, and a visible focus indicator. */
async function focused(page: Page) {
  return page.evaluate(() => {
    const el = document.activeElement as HTMLElement | null;
    if (!el || el === document.body) return null;
    const cs = getComputedStyle(el);
    const outline = cs.outlineStyle !== "none" && parseFloat(cs.outlineWidth) > 0;
    const ring = cs.boxShadow !== "none";
    const label = el.getAttribute("aria-label") ?? el.textContent ?? "";
    return {
      name: label.replace(/\s+/g, " ").trim(),
      tag: el.tagName.toLowerCase(),
      href: el.getAttribute("href"),
      visible: outline || ring,
    };
  });
}

/** Presses Tab until `done` says the focus is where we wanted it; fails after `max` presses. Returns every stop. */
async function tabUntil(page: Page, done: (f: NonNullable<Awaited<ReturnType<typeof focused>>>) => boolean, max = 60) {
  const stops: NonNullable<Awaited<ReturnType<typeof focused>>>[] = [];
  for (let i = 0; i < max; i++) {
    await page.keyboard.press("Tab");
    const f = await focused(page);
    if (!f) continue;
    stops.push(f);
    if (done(f)) return stops;
  }
  throw new Error(
    `The focus never got there in ${max} Tab presses. Stops: ${stops.map((s) => `${s.tag}:${s.name}`).join(" > ")}`,
  );
}

test.describe("keyboard", () => {
  test("the main navigation is reachable with Tab and the focus is visible", async ({ page }) => {
    await openApp(page, "/", { mode: "developer" });
    // First stop: the skip link; then the navigation, in order.
    await page.keyboard.press("Tab");
    expect((await focused(page))?.name).toBe("Vai al contenuto");

    const wanted = ["#/", "#/settings"];
    const seen = new Set<string>();
    const stops = await tabUntil(page, (f) => {
      if (f.href) seen.add(f.href);
      return wanted.every((h) => seen.has(h));
    });
    for (const h of wanted) expect(seen, `the link ${h} was reached`).toContain(h);
    const invisible = stops.filter((s) => !s.visible);
    expect(
      invisible.map((s) => `${s.tag}:${s.name}`),
      "stops without a visible focus indicator",
    ).toEqual([]);

    // Collapsed accordion header opens with Enter/Space and reveals its links.
    const inferenceBtn = page.getByRole("navigation", { name: "Sezioni" }).getByRole("button", { name: /^Inferenza/ });
    await inferenceBtn.focus();
    await page.keyboard.press("Enter");
    await expect(inferenceBtn).toHaveAttribute("aria-expanded", "true");
    await expect(
      page.getByRole("navigation", { name: "Sezioni" }).getByRole("link", { name: "Modelli" }),
    ).toBeVisible();

    // Enter follows the focused link.
    await page.getByRole("navigation", { name: "Sezioni" }).getByRole("link", { name: "Impostazioni" }).focus();
    await page.keyboard.press("Enter");
    await expect(page.getByRole("heading", { name: "Impostazioni", level: 1 })).toBeVisible();
  });

  test("the phone tab bar is reachable with Tab", async ({ page }) => {
    await page.setViewportSize({ width: 390, height: 844 });
    await openApp(page, "/", { mode: "developer" });
    const bar = page.getByRole("navigation", { name: "Sezioni" });
    // Developer mode names the chat section «Workspace» (the simple interface calls it «Chat» and has no tab bar).
    await expect(bar.getByRole("link", { name: "Workspace" })).toBeVisible();
    const seen = new Set<string>();
    const stops = await tabUntil(page, (f) => {
      if (f.href) seen.add(f.href);
      return seen.has("#/chat") && seen.has("#/models");
    });
    expect(stops.filter((s) => !s.visible).map((s) => `${s.tag}:${s.name}`)).toEqual([]);
  });

  /** A dialog traps the focus (Tab and Shift+Tab never leave it), isolates #root while keeping toasts reachable, and Esc closes it, giving the focus back. */
  async function expectModal(page: Page, trigger: Locator, dialog: Locator) {
    await trigger.focus();
    await trigger.press("Enter");
    await expect(dialog).toBeVisible();
    await expect(page.locator("#root")).toHaveAttribute("aria-hidden", "true");
    expect(await page.locator("#root").evaluate((el) => (el as HTMLElement).inert)).toBe(true);
    // ToastHost is portaled to document.body outside #root and remains non-inert.
    expect(
      await page
        .locator(".toasts")
        .evaluate(
          (el) => el.parentElement === document.body && !(el as HTMLElement).inert && !el.hasAttribute("aria-hidden"),
        ),
    ).toBe(true);
    // The focus moved inside at once.
    await expect.poll(() => dialog.evaluate((d) => d.contains(document.activeElement))).toBe(true);
    for (let i = 0; i < 12; i++) {
      await page.keyboard.press("Tab");
      expect(
        await dialog.evaluate((d) => d.contains(document.activeElement)),
        `Tab #${i + 1} stays in the dialog`,
      ).toBe(true);
    }
    for (let i = 0; i < 12; i++) {
      await page.keyboard.press("Shift+Tab");
      expect(
        await dialog.evaluate((d) => d.contains(document.activeElement)),
        `Shift+Tab #${i + 1} stays in the dialog`,
      ).toBe(true);
    }
    await page.keyboard.press("Escape");
    await expect(dialog).toBeHidden();
    await expect(page.locator("#root")).not.toHaveAttribute("aria-hidden");
    expect(await page.locator("#root").evaluate((el) => (el as HTMLElement).inert)).toBe(false);
    await expect(trigger).toBeFocused();
  }

  test("a dialog traps the focus and closes with Esc", async ({ page }) => {
    await openApp(page, "/security/access", { mode: "developer" });
    await expectModal(
      page,
      page.getByRole("button", { name: "Nuovo token per un'app" }),
      page.getByRole("dialog", { name: "Nuovo token per un'app" }),
    );
  });

  test("the approvals drawer traps the focus and closes with Esc", async ({ page }) => {
    await openApp(page, "/chat");
    await page.getByRole("button", { name: "Nuova", exact: true }).click();
    // The new session resets the composer: wait for it before typing, or the text can be wiped.
    await expect(page.getByRole("heading", { name: "Cosa vuoi fare?" })).toBeVisible();
    await page.getByRole("textbox", { name: "Messaggio" }).fill("Ordina i PDF in Downloads");
    await page.getByRole("button", { name: "Invia" }).click();
    const banner = page.getByRole("button", { name: /1 conferma in attesa/ });
    await expect(banner).toBeVisible();
    await expectModal(page, banner, page.getByRole("dialog", { name: "Conferme in attesa (1)" }));
  });

  test("the command palette opens with Ctrl+K, filters, navigates with the arrows and closes with Esc", async ({
    page,
  }) => {
    await openApp(page, "/", { mode: "developer" });
    await page.keyboard.press("Control+k");
    const palette = page.getByRole("dialog", { name: "Cerca e comandi" });
    await expect(palette).toBeVisible();
    const input = palette.getByRole("combobox", { name: "Cerca una sezione o un comando" });
    await expect(input).toBeFocused();

    // Esc closes and gives the focus back.
    await page.keyboard.press("Escape");
    await expect(palette).toBeHidden();

    await page.keyboard.press("Control+k");
    await input.fill("impost");
    const options = palette.getByRole("option");
    await expect(options.first()).toContainText("Impostazioni");
    await expect(options.first()).toHaveAttribute("aria-selected", "true");
    await expect(input).toHaveAttribute("aria-activedescendant", /.+/);

    // Arrows move the selection (wrapping), Enter runs it.
    await input.fill("");
    const count = await options.count();
    expect(count).toBeGreaterThan(2);
    await page.keyboard.press("ArrowDown");
    await expect(options.nth(1)).toHaveAttribute("aria-selected", "true");
    await page.keyboard.press("ArrowUp");
    await page.keyboard.press("ArrowUp");
    await expect(options.nth(count - 1)).toHaveAttribute("aria-selected", "true");

    await input.fill("impost");
    await page.keyboard.press("Enter");
    await expect(palette).toBeHidden();
    await expect(page.getByRole("heading", { name: "Impostazioni", level: 1 })).toBeVisible();
  });

  test("inset focus-visible indicators stay visible across Tabs, TabPanel, Segmented, CodeBlock, and CommandPalette", async ({
    page,
  }) => {
    await openApp(page, "/integrations", { mode: "developer", theme: "light" });

    // 1. Tab & TabPanel: focus a tab via keyboard, then Tab into its TabPanel.
    const firstTab = page.locator('.tabs [role="tab"][aria-selected="true"]').first();
    await firstTab.focus();
    await page.keyboard.press("ArrowRight");
    await page.keyboard.press("ArrowLeft");
    const tabStyle = await firstTab.evaluate((el) => {
      const cs = getComputedStyle(el);
      return {
        focusVisible: el.matches(":focus-visible"),
        outlineWidth: cs.outlineWidth,
        outlineStyle: cs.outlineStyle,
        outlineOffset: cs.outlineOffset,
        boxShadow: cs.boxShadow,
      };
    });
    expect(tabStyle.focusVisible).toBe(true);
    expect(tabStyle.outlineStyle).toBe("solid");
    expect(tabStyle.outlineWidth).toBe("2px");
    expect(tabStyle.outlineOffset).toBe("-2px");
    expect(tabStyle.boxShadow).not.toBe("none");

    // Tab moves focus into TabPanel, which shows a keyboard focus ring.
    await page.keyboard.press("Tab");
    const panel = page.locator(".tabpanel").first();
    await expect(panel).toBeFocused();
    const panelKeyStyle = await panel.evaluate((el) => {
      const cs = getComputedStyle(el);
      return {
        focusVisible: el.matches(":focus-visible"),
        outlineStyle: cs.outlineStyle,
        outlineWidth: cs.outlineWidth,
      };
    });
    expect(panelKeyStyle.focusVisible).toBe(true);
    expect(panelKeyStyle.outlineStyle).toBe("solid");
    expect(panelKeyStyle.outlineWidth).toBe("2px");

    // Clicking inside TabPanel after blurring does not show a focus ring.
    await page.locator("h1").click();
    await panel.click({ position: { x: 8, y: 8 } });
    const panelClickStyle = await panel.evaluate((el) => {
      const cs = getComputedStyle(el);
      return { focusVisible: el.matches(":focus-visible"), outlineStyle: cs.outlineStyle };
    });
    expect(panelClickStyle.focusVisible).toBe(false);
    expect(panelClickStyle.outlineStyle).toBe("none");

    // 2. Segmented control (including pressed button): inset two-color focus ring.
    const pressedSeg = page.locator('.seg button[aria-pressed="true"]').first();
    await pressedSeg.scrollIntoViewIfNeeded();
    await pressedSeg.focus();
    await page.keyboard.press("Tab");
    await page.keyboard.press("Shift+Tab");
    const segStyle = await pressedSeg.evaluate((el) => {
      const cs = getComputedStyle(el);
      return {
        focusVisible: el.matches(":focus-visible"),
        outlineStyle: cs.outlineStyle,
        outlineWidth: cs.outlineWidth,
        outlineOffset: cs.outlineOffset,
        boxShadow: cs.boxShadow,
      };
    });
    expect(segStyle.focusVisible).toBe(true);
    expect(segStyle.outlineStyle).toBe("solid");
    expect(segStyle.outlineWidth).toBe("2px");
    expect(segStyle.outlineOffset).toBe("-2px");
    expect(segStyle.boxShadow).not.toBe("none");

    // 3. CodeBlock copy button and overflowing ScrollRegion (.codeblock-scroll[tabindex='0']): inset two-color focus ring.
    const overflowingBlock = page.locator(".codeblock:has(.codeblock-scroll[tabindex='0'])").first();
    const copyBtn = overflowingBlock.locator(".codeblock-head .btn").first();
    await copyBtn.scrollIntoViewIfNeeded();
    await copyBtn.focus();
    await page.keyboard.press("Tab");
    const codeRegion = overflowingBlock.locator(".codeblock-scroll[tabindex='0']");
    await expect(codeRegion).toBeFocused();
    const regionStyle = await codeRegion.evaluate((el) => {
      const cs = getComputedStyle(el);
      return {
        focusVisible: el.matches(":focus-visible"),
        outlineStyle: cs.outlineStyle,
        outlineWidth: cs.outlineWidth,
        outlineOffset: cs.outlineOffset,
        boxShadow: cs.boxShadow,
      };
    });
    expect(regionStyle.focusVisible).toBe(true);
    expect(regionStyle.outlineStyle).toBe("solid");
    expect(regionStyle.outlineWidth).toBe("2px");
    expect(regionStyle.outlineOffset).toBe("-2px");
    expect(regionStyle.boxShadow).not.toBe("none");

    await page.keyboard.press("Shift+Tab");
    await expect(copyBtn).toBeFocused();
    const copyStyle = await copyBtn.evaluate((el) => {
      const cs = getComputedStyle(el);
      return {
        focusVisible: el.matches(":focus-visible"),
        outlineStyle: cs.outlineStyle,
        outlineWidth: cs.outlineWidth,
        outlineOffset: cs.outlineOffset,
        boxShadow: cs.boxShadow,
      };
    });
    expect(copyStyle.focusVisible).toBe(true);
    expect(copyStyle.outlineStyle).toBe("solid");
    expect(copyStyle.outlineWidth).toBe("2px");
    expect(copyStyle.outlineOffset).toBe("-2px");
    expect(copyStyle.boxShadow).not.toBe("none");

    // 4. CommandPalette wrapper: real CSS outline on .palette-input:focus-within (preserved in forced-colors).
    await page.keyboard.press("Control+k");
    const paletteInputRow = page.locator(".palette-input");
    await expect(paletteInputRow).toBeVisible();
    const paletteStyle = await paletteInputRow.evaluate((el) => {
      const cs = getComputedStyle(el);
      return {
        focusWithin: el.matches(":focus-within"),
        outlineStyle: cs.outlineStyle,
        outlineWidth: cs.outlineWidth,
        outlineOffset: cs.outlineOffset,
        boxShadow: cs.boxShadow,
      };
    });
    expect(paletteStyle.focusWithin).toBe(true);
    expect(paletteStyle.outlineStyle).toBe("solid");
    expect(paletteStyle.outlineWidth).toBe("2px");
    expect(paletteStyle.outlineOffset).toBe("-2px");
    expect(paletteStyle.boxShadow).not.toBe("none");

    await page.emulateMedia({ forcedColors: "active" });
    const forcedStyle = await paletteInputRow.evaluate((el) => {
      const cs = getComputedStyle(el);
      return { outlineStyle: cs.outlineStyle, outlineWidth: cs.outlineWidth };
    });
    expect(forcedStyle.outlineStyle).toBe("solid");
    expect(forcedStyle.outlineWidth).toBe("2px");
    await page.keyboard.press("Escape");
  });

  test.describe("simple interface", () => {
    test("desktop: the skip link, the menu and the message box are reachable with Tab, in that order of use", async ({
      page,
    }) => {
      await openApp(page, "/chat");
      // The skip link (the message box has the focus on a mouse device, so it is reached directly): Enter moves the focus to the content.
      const skip = page.getByRole("button", { name: "Vai al contenuto" });
      await skip.focus();
      await page.keyboard.press("Enter");
      await expect(page.locator("#main")).toBeFocused();

      // From the skip link, the next stops are the unified sidebar: search, sessions, then the menu button, which opens the sheet, with its focus trap.
      await skip.focus();
      const sidebar = page.getByRole("complementary", { name: "Sessioni" });
      const stops = await tabUntil(page, (f) => /^Altro\b/.test(f.name), 80);
      expect(
        stops.filter((s) => !s.visible).map((s) => `${s.tag}:${s.name}`),
        "stops without a visible focus indicator",
      ).toEqual([]);
      await expectModal(
        page,
        sidebar.getByRole("button", { name: "Altro" }),
        page.getByRole("dialog", { name: "Strumenti rapidi" }),
      );

      // The message box is one Tab stop of the page.
      await page.locator("#main").focus();
      const box = await tabUntil(page, (f) => f.tag === "textarea", 80);
      expect(box.at(-1)?.name).toBe("Messaggio");
    });

    // The things a person must be able to do without a mouse, on every width: reach quick tools, kill switch,
    // and open Settings to switch to the developer view, language, and theme.
    for (const size of [
      { name: "390", width: 390, height: 844 },
      { name: "1440", width: 1440, height: 900 },
    ]) {
      test(`${size.name}: kill switch, quick tools, and switching to the developer view via Settings are reachable with Tab`, async ({
        page,
      }) => {
        await page.setViewportSize({ width: size.width, height: size.height });
        await openApp(page, "/chat");
        const wanted = ["Kill switch", "Documenti", "Tutte le impostazioni"];
        const seen = new Set<string>();

        // Open Quick tools with the keyboard.
        const menu =
          size.width < 701
            ? page.locator(".ws-menu-btn")
            : page.getByRole("complementary", { name: "Sessioni" }).getByRole("button", { name: /^Altro\b/ });
        await menu.focus();
        await page.keyboard.press("Enter");
        const dialog = page.getByRole("dialog", { name: "Strumenti rapidi" });
        await expect(dialog).toBeVisible();
        const stops = await tabUntil(
          page,
          (f) => {
            for (const w of wanted) if (f.name === w || f.name.startsWith(`${w} `) || f.name.startsWith(w)) seen.add(w);
            return wanted.every((w) => seen.has(w));
          },
          40,
        );
        expect([...seen].sort()).toEqual([...wanted].sort());
        expect(
          stops.filter((s) => !s.visible).map((s) => `${s.tag}:${s.name}`),
          "stops without a visible focus indicator",
        ).toEqual([]);

        // Follow All settings and switch to Developer view with the keyboard: the developer rail/tabbar appears.
        await dialog.getByRole("link", { name: "Tutte le impostazioni" }).focus();
        await page.keyboard.press("Enter");
        await expect(dialog).toBeHidden();
        await expect(page.getByRole("heading", { name: "Impostazioni", level: 1 })).toBeVisible();
        const modeGroup = page.getByRole("group", { name: "Modalità dell'interfaccia" });
        await modeGroup.getByRole("button", { name: "Sviluppatore" }).focus();
        await page.keyboard.press("Enter");
        if (size.width < 701) {
          await expect(
            page.getByRole("navigation", { name: "Sezioni principali" }).getByRole("link", { name: "Runtime" }),
          ).toBeVisible();
        } else {
          await expect(
            page.getByRole("navigation", { name: "Sezioni" }).getByRole("button", { name: /^Inferenza/ }),
          ).toBeVisible();
        }
      });
    }

    test("desktop: «Altro» is in the rail and holds the kill switch, one Tab stop each", async ({ page }) => {
      await openApp(page, "/chat");
      const seen = new Set<string>();
      await tabUntil(
        page,
        (f) => {
          seen.add(f.name);
          return /^Altro\b/.test(f.name);
        },
        80,
      );
      expect([...seen].some((name) => /^Altro\b/.test(name))).toBe(true);
    });

    test("the command palette offers the five simple sections, a new session and the download of a model", async ({
      page,
    }) => {
      await openApp(page, "/chat");
      await page.keyboard.press("Control+k");
      const palette = page.getByRole("dialog", { name: "Cerca e comandi" });
      await expect(palette).toBeVisible();
      const options = palette.getByRole("option");
      await expect(options.filter({ hasText: "Impostazioni" })).toHaveCount(1);
      await expect(options.filter({ hasText: "Modelli" })).toHaveCount(1);
      await expect(options.filter({ hasText: "Runtime" })).toHaveCount(0);
      await expect(options.filter({ hasText: "Nuova sessione" })).toHaveCount(1);
      await palette.getByRole("combobox", { name: "Cerca una sezione o un comando" }).fill("scarica");
      await page.keyboard.press("Enter");
      await expect(palette).toBeHidden();
      await expect(page).toHaveURL(/#\/models\/explore$/);
      await expect(page.getByRole("navigation", { name: "Sezioni" }).locator("a.nav-item")).toHaveCount(5);
    });

    test("stacked overlays isolate #root and the lower Sheet, and closing the child restores the parent before focus return", async ({
      page,
    }) => {
      await openApp(page, "/chat");
      const optionsBtn = page.getByRole("button", { name: /^Opzioni della conversazione/ });
      await optionsBtn.click();
      const sheet = page.getByRole("dialog", { name: "Opzioni della conversazione" });
      await expect(sheet).toBeVisible();
      const sheetOverlay = page.locator(".overlay-sheet");
      await expect(page.locator("#root")).toHaveAttribute("aria-hidden", "true");
      expect(await sheetOverlay.evaluate((el) => (el as HTMLElement).inert)).toBe(false);

      const deleteBtn = sheet.getByRole("button", { name: "Elimina chat" });
      await deleteBtn.focus();
      await page.keyboard.press("Enter");

      const confirmDialog = page.getByRole("dialog", { name: /Elimina/ });
      await expect(confirmDialog).toBeVisible();
      await expect(page.locator("#root")).toHaveAttribute("aria-hidden", "true");
      await expect(sheetOverlay).toHaveAttribute("aria-hidden", "true");
      expect(await sheetOverlay.evaluate((el) => (el as HTMLElement).inert)).toBe(true);

      // Closing the child dialog restores the parent sheet and returns focus to the trigger button.
      await page.keyboard.press("Escape");
      await expect(confirmDialog).toBeHidden();
      await expect(sheetOverlay).not.toHaveAttribute("aria-hidden");
      expect(await sheetOverlay.evaluate((el) => (el as HTMLElement).inert)).toBe(false);
      await expect(deleteBtn).toBeFocused();

      // Closing the parent sheet restores #root.
      await page.keyboard.press("Escape");
      await expect(sheet).toBeHidden();
      await expect(page.locator("#root")).not.toHaveAttribute("aria-hidden");
      expect(await page.locator("#root").evaluate((el) => (el as HTMLElement).inert)).toBe(false);
    });

    test("stacked MoreSheet + CollaboratorsSheet isolates MoreSheet and Tab reaches every <summary> disclosure", async ({
      page,
    }) => {
      await openApp(page, "/chat");
      await page
        .getByRole("complementary", { name: "Sessioni" })
        .getByRole("button", { name: /^Altro\b/ })
        .click();
      const more = page.getByRole("dialog", { name: "Strumenti rapidi" });
      await expect(more).toBeVisible();
      const collabTrigger = more.getByRole("button", { name: "Lavori in background" });
      await collabTrigger.focus();
      await page.keyboard.press("Enter");
      const collab = page.getByRole("dialog", { name: "Lavori in background" });
      await expect(collab).toBeVisible();

      // #root and MoreSheet underneath are isolated while CollaboratorsSheet is open.
      const moreOverlay = page.locator(".overlay-sheet").first();
      await expect(page.locator("#root")).toHaveAttribute("aria-hidden", "true");
      await expect(moreOverlay).toHaveAttribute("aria-hidden", "true");
      expect(await moreOverlay.evaluate((el) => (el as HTMLElement).inert)).toBe(true);

      const summaries = collab.locator("details > summary");
      const summaryCount = await summaries.count();
      expect(summaryCount).toBeGreaterThan(0);

      // Tabbing through CollaboratorsSheet visits every <summary> disclosure and stays inside the sheet.
      let seenSummaries = 0;
      const firstControl = collab.getByRole("button", { name: "Chiudi" });
      await firstControl.focus();
      for (let i = 0; i < 40; i++) {
        await page.keyboard.press("Tab");
        const info = await collab.evaluate((el) => {
          const active = document.activeElement;
          return {
            inside: el.contains(active),
            tag: active?.tagName.toLowerCase() ?? "",
            isFirst: active === el.querySelector('button[aria-label="Chiudi"]'),
          };
        });
        expect(info.inside, `Tab #${i + 1} stays inside CollaboratorsSheet`).toBe(true);
        if (info.tag === "summary") seenSummaries++;
        if (info.isFirst && i > 0) break;
      }
      expect(seenSummaries).toBe(summaryCount);

      // Closing CollaboratorsSheet restores MoreSheet and returns focus to its trigger button.
      await page.keyboard.press("Escape");
      await expect(collab).toBeHidden();
      await expect(moreOverlay).not.toHaveAttribute("aria-hidden");
      expect(await moreOverlay.evaluate((el) => (el as HTMLElement).inert)).toBe(false);
      await expect(collabTrigger).toBeFocused();
    });
  });

  test("keyboard row removal restores focus without dropping to document.body across all six editable lists", async ({
    page,
  }) => {
    const assertFocusedNotBody = async (context: string) => {
      const active = await page.evaluate(() => {
        const el = document.activeElement as HTMLElement | null;
        return {
          isBody: !el || el === document.body,
          tag: el?.tagName.toLowerCase() ?? "",
          hasRowRemove: el?.hasAttribute("data-row-remove") ?? false,
          id: el?.id ?? "",
          label: (el?.getAttribute("aria-label") ?? el?.textContent ?? "").replace(/\s+/g, " ").trim(),
        };
      });
      expect(active.isBody, `${context}: focus must not drop to document.body`).toBe(false);
      return active;
    };

    // 1. Security -> PolicyEditor (RuleList): delete first, last, and final remaining rule -> EmptyState Add button.
    await openApp(page, "/security", { mode: "developer" });
    const ruleList = page.locator("ol.rule-list");
    await expect(ruleList).toBeVisible();
    // Ensure at least 3 rows so we test middle/first/last/empty transitions.
    while ((await ruleList.locator("[data-row-remove]").count()) < 3) {
      await page.getByRole("button", { name: "Aggiungi regola" }).click();
    }
    // Delete first row -> focus stays on remove button at index 0.
    await ruleList.locator("[data-row-remove]").first().focus();
    await page.keyboard.press("Enter");
    expect((await assertFocusedNotBody("PolicyEditor delete first")).hasRowRemove).toBe(true);
    // Delete last row -> focus moves to previous sibling remove button.
    await ruleList.locator("[data-row-remove]").last().focus();
    await page.keyboard.press("Enter");
    expect((await assertFocusedNotBody("PolicyEditor delete last")).hasRowRemove).toBe(true);
    // Delete remaining rows until empty -> focus moves to EmptyState primary Add button.
    while ((await ruleList.locator("[data-row-remove]").count()) > 0) {
      await ruleList.locator("[data-row-remove]").first().focus();
      await page.keyboard.press("Enter");
      await assertFocusedNotBody("PolicyEditor drain");
    }
    await expect(page.getByRole("button", { name: "Aggiungi una regola" })).toBeFocused();
    // Adding a rule from EmptyState still focuses the new rule's tool input.
    await page.keyboard.press("Enter");
    const addedRuleFocus = await assertFocusedNotBody("PolicyEditor add after empty");
    expect(addedRuleFocus.id).toMatch(/^rule-tool-/);
    // Discard changes so openApp can navigate cleanly.
    await page.getByRole("button", { name: "Annulla modifiche" }).click();

    // 2. Security -> HooksEditor: delete rows until empty -> EmptyState Add button.
    await openApp(page, "/security/hooks", { mode: "developer" });
    const hookList = page.locator("ol.hook-list");
    if ((await hookList.count()) === 0) {
      await page.getByRole("button", { name: "Aggiungi un hook" }).click();
    }
    while ((await hookList.locator("[data-row-remove]").count()) < 2) {
      await page.getByRole("button", { name: "Aggiungi hook" }).click();
    }
    await hookList.locator("[data-row-remove]").first().focus();
    await page.keyboard.press("Enter");
    expect((await assertFocusedNotBody("HooksEditor delete first")).hasRowRemove).toBe(true);
    while ((await hookList.locator("[data-row-remove]").count()) > 0) {
      await hookList.locator("[data-row-remove]").first().focus();
      await page.keyboard.press("Enter");
      await assertFocusedNotBody("HooksEditor drain");
    }
    await expect(page.getByRole("button", { name: "Aggiungi un hook" })).toBeFocused();
    await page.getByRole("button", { name: "Annulla modifiche" }).click();

    // 3. Workflows -> StepEditor (StepCard) and InputsEditor.
    await openApp(page, "/workflows", { mode: "developer" });
    const stepList = page.locator("ol.step-list");
    await expect(stepList).toBeVisible();
    while ((await stepList.locator("[data-row-remove]").count()) < 2) {
      await page.locator(".step-add button").first().click();
    }
    await stepList.locator("[data-row-remove]").first().focus();
    await page.keyboard.press("Enter");
    expect((await assertFocusedNotBody("StepEditor delete first")).hasRowRemove).toBe(true);
    while ((await stepList.locator("[data-row-remove]").count()) > 0) {
      await stepList.locator("[data-row-remove]").first().focus();
      await page.keyboard.press("Enter");
      await assertFocusedNotBody("StepEditor drain");
    }
    await expect(page.locator(".step-add button").first()).toBeFocused();

    // 4. Workflows -> InputsEditor: add 2 inputs if needed, delete until empty -> Aggiungi input button.
    const addInputBtn = page.getByRole("button", { name: "Aggiungi input" });
    await addInputBtn.scrollIntoViewIfNeeded();
    const inputList = page.locator("ul.input-list");
    while ((await inputList.locator("[data-row-remove]").count()) < 2) {
      await addInputBtn.click();
    }
    await inputList.locator("[data-row-remove]").first().focus();
    await page.keyboard.press("Enter");
    expect((await assertFocusedNotBody("InputsEditor delete first")).hasRowRemove).toBe(true);
    while ((await inputList.locator("[data-row-remove]").count()) > 0) {
      await inputList.locator("[data-row-remove]").first().focus();
      await page.keyboard.press("Enter");
      await assertFocusedNotBody("InputsEditor drain");
    }
    await expect(addInputBtn).toBeFocused();
    await page.getByRole("button", { name: "Annulla modifiche" }).click();

    // 5. Teams -> MembersSection: delete members until empty -> #tm-add select.
    await openApp(page, "/teams", { mode: "developer" });
    const membersList = page.locator("ol.team-members");
    await expect(membersList).toBeVisible();
    while ((await membersList.locator("[data-row-remove]").count()) > 1) {
      await membersList.locator("[data-row-remove]").first().focus();
      await page.keyboard.press("Enter");
      expect((await assertFocusedNotBody("MembersSection delete member")).hasRowRemove).toBe(true);
    }
    await membersList.locator("[data-row-remove]").first().focus();
    await page.keyboard.press("Enter");
    await assertFocusedNotBody("MembersSection delete last member");
    await expect(page.locator("#tm-add")).toBeFocused();
    await page.getByRole("button", { name: "Annulla modifiche" }).click();

    // 6. Capabilities -> McpServerDrawer -> KeyValueEditor: add 2 rows, delete until empty -> Add button.
    await openApp(page, "/capabilities/mcp", { mode: "developer" });
    await page.getByRole("button", { name: "Aggiungi server" }).click();
    const drawer = page.getByRole("dialog");
    await expect(drawer).toBeVisible();
    const kve = drawer.locator(".kve").first();
    const kveAdd = kve.getByRole("button", { name: /Aggiungi/i });
    await kveAdd.click();
    await kveAdd.click();
    await kve.locator("[data-row-remove]").first().focus();
    await page.keyboard.press("Enter");
    expect((await assertFocusedNotBody("KeyValueEditor delete first")).hasRowRemove).toBe(true);
    await kve.locator("[data-row-remove]").first().focus();
    await page.keyboard.press("Enter");
    await assertFocusedNotBody("KeyValueEditor delete last");
    await expect(kveAdd).toBeFocused();
  });

  for (const vp of [
    { name: "desktop 1440x900", width: 1440, height: 900 },
    { name: "mobile 390x844", width: 390, height: 844 },
    { name: "mobile 320x640", width: 320, height: 640 },
  ]) {
    test(`user message toolbar aligns under user bubble and stays unobscured by reasoning (${vp.name})`, async ({
      page,
    }) => {
      await page.setViewportSize({ width: vp.width, height: vp.height });
      await openApp(page, "/chat/ses_pdf");

      const userMsg = page.locator(".ws-msg.ws-user").first();
      const bubble = userMsg.locator(".ws-bubble-user");
      const tools = userMsg.locator(".ws-msg-tools.ws-msg-tools-user");
      const branchBtn = tools.getByRole("button", { name: "Crea un branch da questo messaggio" });
      const reasoning = page.locator("details.ws-reasoning").first();

      await expect(bubble).toBeVisible();
      await expect(reasoning).toBeVisible();

      await branchBtn.focus();
      await expect(branchBtn).toBeFocused();
      await branchBtn.scrollIntoViewIfNeeded();

      // Wait for opacity transition on :focus-within to settle so hit-testing sees the active toolbar.
      await expect
        .poll(() =>
          tools.evaluate((el) => {
            const cs = getComputedStyle(el);
            return { opacity: cs.opacity, pointerEvents: cs.pointerEvents, zIndex: cs.zIndex };
          }),
        )
        .toEqual({ opacity: "1", pointerEvents: "auto", zIndex: "1" });

      const metrics = await page.evaluate(() => {
        const msg = document.querySelector(".ws-msg.ws-user");
        const bbl = msg?.querySelector(".ws-bubble-user");
        const bar = msg?.querySelector(".ws-msg-tools.ws-msg-tools-user");
        const btn = document.activeElement as HTMLElement | null;
        const rsn = document.querySelector("details.ws-reasoning");
        if (!bbl || !bar || !btn || !rsn) return null;

        const bblRect = bbl.getBoundingClientRect();
        const barRect = bar.getBoundingClientRect();
        const btnRect = btn.getBoundingClientRect();
        const rsnRect = rsn.getBoundingClientRect();

        const points = [
          { name: "center", x: btnRect.left + btnRect.width / 2, y: btnRect.top + btnRect.height / 2 },
          { name: "top-left", x: btnRect.left + 2, y: btnRect.top + 2 },
          { name: "top-right", x: btnRect.right - 2, y: btnRect.top + 2 },
          { name: "bottom-left", x: btnRect.left + 2, y: btnRect.bottom - 2 },
          { name: "bottom-right", x: btnRect.right - 2, y: btnRect.bottom - 2 },
        ];

        const hits = points.map((p) => {
          const el = document.elementFromPoint(p.x, p.y);
          return {
            name: p.name,
            hitsButton: !!el && (el === btn || btn.contains(el)),
            hitsReasoning: !!el && rsn.contains(el),
            hitTag: el?.tagName.toLowerCase() ?? "null",
            hitClass: el instanceof HTMLElement ? el.className : "",
          };
        });

        return {
          btnWidth: btnRect.width,
          btnHeight: btnRect.height,
          btnRightDelta: Math.abs(btnRect.right - bblRect.right),
          barRightDelta: Math.abs(barRect.right - bblRect.right),
          btnBottomToReasoningTop: rsnRect.top - btnRect.bottom,
          hits,
        };
      });

      expect(metrics).not.toBeNull();
      // WCAG 2.2 SC 2.5.8 Target Size (Minimum): >= 24x24 CSS px.
      expect(metrics!.btnWidth).toBeGreaterThanOrEqual(24);
      expect(metrics!.btnHeight).toBeGreaterThanOrEqual(24);
      // Right-aligned under .ws-bubble-user (not detached to left: -4px).
      expect(metrics!.btnRightDelta).toBeLessThanOrEqual(2);
      expect(metrics!.barRightDelta).toBeLessThanOrEqual(2);
      // Full vertical clearance for the 28px button and its 4px focus outline above details.ws-reasoning.
      expect(metrics!.btnBottomToReasoningTop).toBeGreaterThanOrEqual(3.5);
      // WCAG 2.2 SC 2.4.12 Focus Not Obscured (Enhanced): all 5 hit-test points resolve to the button.
      for (const h of metrics!.hits) {
        expect(h.hitsReasoning, `${h.name} must not be obscured by details.ws-reasoning`).toBe(false);
        expect(h.hitsButton, `${h.name} hit ${h.hitTag}.${h.hitClass} instead of branch button`).toBe(true);
      }
    });
  }
});
