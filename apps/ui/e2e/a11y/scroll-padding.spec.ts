import type { Page } from "@playwright/test";
import { expect, openApp, test } from "../support/app";

// WCAG 2.2 SC 2.4.11 Focus Not Obscured (Minimum) via Technique C43 (scroll-padding).
// Verifies that shared scroll containers (.page, .th-panel, mobile .th) reserve scroll-padding
// matching sticky/fixed bars (.savebar, .set-bar, .th-undo, .view-bar) at 100% and 200% zoom
// across desktop and mobile viewports, keeping keyboard-focused controls unobscured.

const FOCUS_RING_PX = 4;

async function scrollPad(page: Page, selector: string) {
  return page
    .locator(selector)
    .first()
    .evaluate((el) => {
      const cs = getComputedStyle(el);
      return {
        top: parseFloat(cs.scrollPaddingTop) || 0,
        bottom: parseFloat(cs.scrollPaddingBottom) || 0,
      };
    });
}

async function activeNotObscuredByBar(page: Page, barSelector: string, position: "top" | "bottom") {
  return page.evaluate(
    ({ sel, pos, ring }) => {
      const active = document.activeElement as HTMLElement | null;
      const bar = document.querySelector(sel) as HTMLElement | null;
      if (!active || !bar) return { ok: true, skipped: true };
      if (bar.contains(active) || active === document.body) return { ok: true, skipped: true };
      const barRect = bar.getBoundingClientRect();
      if (barRect.width === 0 || barRect.height === 0) return { ok: true, skipped: true };
      const elRect = active.getBoundingClientRect();
      if (pos === "bottom") {
        // For tall multi-line textareas, Chromium scrolls the active caret/top into view rather than the bottom edge.
        const isTallTextarea = active.tagName.toLowerCase() === "textarea" && elRect.height > 80;
        const ok = isTallTextarea ? elRect.top + 24 <= barRect.top : elRect.bottom + ring <= barRect.top + 1;
        return {
          ok,
          skipped: false,
          tag: active.tagName.toLowerCase(),
          elTop: elRect.top,
          elBottom: elRect.bottom,
          barTop: barRect.top,
          barHeight: barRect.height,
        };
      }
      const ok = elRect.top - ring >= barRect.bottom - 1;
      return {
        ok,
        skipped: false,
        tag: active.tagName.toLowerCase(),
        elTop: elRect.top,
        barBottom: barRect.bottom,
        barHeight: barRect.height,
      };
    },
    { sel: barSelector, pos: position, ring: FOCUS_RING_PX },
  );
}

async function dirtyCurrentEditor(page: Page) {
  const input = page
    .locator(
      ".page .md-detail input[type='text'], .page .md-detail input:not([type]), .page input[type='text'], .page input:not([type])",
    )
    .first();
  if (await input.count()) {
    const val = await input.inputValue();
    await input.fill(`${val}x`);
    if (await page.locator(".savebar.dirty").count()) return;
  }
  const sel = page.locator(".page select").first();
  if (await sel.count()) {
    const opts = await sel.locator("option").evaluateAll((os) => os.map((o) => (o as HTMLOptionElement).value));
    const current = await sel.inputValue();
    const next = opts.find((v) => v !== current);
    if (next) await sel.selectOption(next);
  }
}

async function discardCurrentEditor(page: Page) {
  const discard = page.locator(".savebar.dirty .savebar-actions .btn.ghost").first();
  if (await discard.isVisible()) {
    await discard.click();
    await expect(page.locator(".savebar")).toBeHidden();
  }
}

test.describe("scroll-padding focus clearance (WCAG 2.4.11 / C43)", () => {
  test("editors hide idle .savebar when clean, reserve bottom scroll-padding when dirty, and keep focused controls above .savebar on desktop", async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1440, height: 700 });

    // Verify all five editors hide idle .savebar when clean and reuse .page:has(.savebar) when dirty.
    const editorRoutes = [
      { route: "/agents", name: "AgentEditor" },
      { route: "/workflows", name: "WorkflowEditor" },
      { route: "/teams", name: "TeamEditor" },
      { route: "/security/policy", name: "PolicyEditor" },
      { route: "/security/hooks", name: "HooksEditor" },
    ];

    for (const { route, name } of editorRoutes) {
      await openApp(page, route, { mode: "developer" });
      await expect(page.locator(".savebar"), `${name}: idle .savebar hidden when clean`).toBeHidden();
      const cleanPad = await scrollPad(page, ".page");
      expect(cleanPad.bottom, `${name}: scroll-padding-bottom is 0 when clean`).toBe(0);

      await dirtyCurrentEditor(page);
      await expect(page.locator(".savebar.dirty"), `${name}: .savebar.dirty visible after edit`).toBeVisible();
      const pad = await scrollPad(page, ".page");
      const barHeight = await page.locator(".savebar.dirty").evaluate((el) => el.getBoundingClientRect().height);
      expect(pad.bottom, `${name}: scroll-padding-bottom >= .savebar height + focus ring`).toBeGreaterThanOrEqual(
        barHeight + FOCUS_RING_PX,
      );

      // When scrolled partway, sticky .savebar sits flush with .page bottom so content cannot peek underneath.
      const bottomGap = await page.evaluate(() => {
        const p = document.querySelector(".page") as HTMLElement | null;
        const sb = document.querySelector(".savebar.dirty") as HTMLElement | null;
        if (!p || !sb || p.scrollHeight <= p.clientHeight + 60) return null;
        p.scrollTop = 40;
        return p.getBoundingClientRect().bottom - sb.getBoundingClientRect().bottom;
      });
      if (bottomGap !== null) {
        expect(bottomGap, `${name}: sticky .savebar clears .page bottom edge`).toBeLessThanOrEqual(1);
      }

      await discardCurrentEditor(page);
    }

    // Tab forward through dirty AgentEditor controls and ensure none are obscured by .savebar.
    await openApp(page, "/agents", { mode: "developer" });
    await dirtyCurrentEditor(page);
    await expect(page.locator(".savebar.dirty")).toBeVisible();
    await page.locator(".page").evaluate((el) => {
      el.scrollTop = 0;
    });
    const firstInput = page
      .locator(".page .md-detail input, .page .md-detail textarea, .page .md-detail select")
      .first();
    await firstInput.focus();
    for (let i = 0; i < 25; i++) {
      await page.keyboard.press("Tab");
      const insidePage = await page.evaluate(() => {
        const p = document.querySelector(".page");
        return Boolean(p && document.activeElement && p.contains(document.activeElement));
      });
      if (!insidePage) break;
      const check = await activeNotObscuredByBar(page, ".savebar", "bottom");
      expect(check.ok, `AgentEditor Tab #${i + 1}: ${JSON.stringify(check)}`).toBe(true);
    }
  });

  test("mobile .savebar resets scroll-padding when hidden and increases clearance when dirty", async ({ page }) => {
    await page.setViewportSize({ width: 390, height: 640 });
    await openApp(page, "/security/policy", { mode: "developer" });

    // Clean state: .savebar:not(.dirty) is display: none on <= 700px, so scroll-padding-bottom is 0.
    await expect(page.locator(".savebar")).toBeHidden();
    const cleanPad = await scrollPad(page, ".page");
    expect(cleanPad.bottom).toBe(0);

    // Dirty state: toggle or edit a control so .savebar.dirty becomes visible.
    const toggleOrSelect = page.locator(".page select, .page button[role='switch'], .page input").first();
    await toggleOrSelect.click();
    if ((await page.locator(".savebar.dirty").count()) === 0) {
      // Fallback: pick another option on a select or type in an input.
      const sel = page.locator(".page select").first();
      if (await sel.count()) {
        const opts = await sel.locator("option").evaluateAll((os) => os.map((o) => (o as HTMLOptionElement).value));
        const current = await sel.inputValue();
        const next = opts.find((v) => v !== current);
        if (next) await sel.selectOption(next);
      }
    }
    await expect(page.locator(".savebar.dirty")).toBeVisible();
    const dirtyPad = await scrollPad(page, ".page");
    const barHeight = await page.locator(".savebar.dirty").evaluate((el) => el.getBoundingClientRect().height);
    expect(dirtyPad.bottom, "mobile dirty scroll-padding-bottom covers stacked .savebar").toBeGreaterThanOrEqual(
      barHeight + FOCUS_RING_PX,
    );
  });

  test("SettingsView reserves top scroll-padding for .set-bar on desktop and resets on mobile", async ({ page }) => {
    await page.setViewportSize({ width: 1440, height: 600 });
    await openApp(page, "/settings", { mode: "developer" });
    await expect(page.locator(".set-bar")).toBeVisible();

    const desktopPad = await scrollPad(page, ".page");
    const barClear = await page.locator(".set-bar").evaluate((el) => {
      const cs = getComputedStyle(el);
      return el.getBoundingClientRect().height + (parseFloat(cs.top) || 0);
    });
    expect(desktopPad.top, "desktop scroll-padding-top clears sticky .set-bar + top offset").toBeGreaterThanOrEqual(
      barClear + FOCUS_RING_PX,
    );

    // Scroll down and Shift+Tab upward through settings controls: focused control stays below .set-bar.
    const controls = page.locator(".set-row input, .set-row select, .set-row button");
    const count = await controls.count();
    expect(count).toBeGreaterThan(5);
    await controls.nth(Math.min(count - 1, 15)).scrollIntoViewIfNeeded();
    await controls.nth(Math.min(count - 1, 15)).focus();
    for (let i = 0; i < 12; i++) {
      await page.keyboard.press("Shift+Tab");
      const inRow = await page.evaluate(() => Boolean(document.activeElement?.closest(".set-row")));
      if (!inRow) break;
      const check = await activeNotObscuredByBar(page, ".set-bar", "top");
      expect(check.ok, `SettingsView Shift+Tab #${i + 1}: ${JSON.stringify(check)}`).toBe(true);
    }

    // Mobile (<= 700px): .set-bar is static, so scroll-padding-top resets to 0.
    await page.setViewportSize({ width: 390, height: 844 });
    const mobilePad = await scrollPad(page, ".page");
    expect(mobilePad.top).toBe(0);
  });

  test("TeachView MemoryPanel activates bottom scroll-padding for .th-undo on desktop and mobile", async ({ page }) => {
    await page.setViewportSize({ width: 1440, height: 700 });
    await openApp(page, "/teach", { mode: "developer" });

    // Before forgetting a memory, no .th-undo is present.
    expect((await scrollPad(page, ".th-panel")).bottom).toBe(0);

    // Trigger .th-undo by clicking the first forget icon button in MemoryPanel.
    const forgetBtn = page
      .locator(".th-panel")
      .getByRole("button", { name: /Dimentica|Forget/i })
      .first();
    await expect(forgetBtn).toBeVisible();
    await forgetBtn.click();
    await expect(page.locator(".th-undo")).toBeVisible();

    const desktopPad = await scrollPad(page, ".th-panel");
    const desktopBarH = await page.locator(".th-undo").evaluate((el) => el.getBoundingClientRect().height);
    expect(desktopPad.bottom).toBeGreaterThanOrEqual(desktopBarH + FOCUS_RING_PX);

    // Mobile (<= 900px): .th is the scroll container and gets --sticky-undo-clear.
    await page.setViewportSize({ width: 390, height: 700 });
    const mobilePad = await scrollPad(page, ".th");
    const mobileBarH = await page.locator(".th-undo").evaluate((el) => el.getBoundingClientRect().height);
    expect(mobilePad.bottom).toBeGreaterThanOrEqual(mobileBarH + FOCUS_RING_PX);
  });

  test(".view-bar adds fixed clearance alone and composes additively with .savebar and .th-undo", async ({ page }) => {
    await page.setViewportSize({ width: 1440, height: 700 });

    // 1. Plain page without sticky bottom bar + .view-bar.
    await openApp(page, "/settings", { mode: "developer" });
    expect((await scrollPad(page, ".page")).bottom).toBe(0);
    await page.evaluate(() => {
      const bar = document.createElement("div");
      bar.className = "view-bar";
      bar.setAttribute("role", "status");
      bar.innerHTML = '<span>Viewing</span><button class="btn sm danger" type="button">Stop</button>';
      document.querySelector(".shell")?.appendChild(bar);
    });
    const plainWithViewBar = await scrollPad(page, ".page");
    const viewBarClear = await page.locator(".view-bar").evaluate((el) => {
      const rect = el.getBoundingClientRect();
      return window.innerHeight - rect.top;
    });
    expect(plainWithViewBar.bottom).toBeGreaterThanOrEqual(viewBarClear + FOCUS_RING_PX);
    await page.evaluate(() => {
      document.querySelectorAll(".view-bar").forEach((el) => {
        el.remove();
      });
    });

    // 2. Editor with active .savebar + .view-bar: clearance composes additively.
    await openApp(page, "/agents", { mode: "developer" });
    await dirtyCurrentEditor(page);
    await expect(page.locator(".savebar.dirty")).toBeVisible();
    const saveOnly = (await scrollPad(page, ".page")).bottom;
    expect(saveOnly).toBeGreaterThan(0);
    await page.evaluate(() => {
      const bar = document.createElement("div");
      bar.className = "view-bar";
      bar.setAttribute("role", "status");
      bar.innerHTML = '<span>Viewing</span><button class="btn sm danger" type="button">Stop</button>';
      document.querySelector(".shell")?.appendChild(bar);
    });
    const savePlusView = (await scrollPad(page, ".page")).bottom;
    expect(savePlusView).toBeCloseTo(saveOnly + plainWithViewBar.bottom, 0);
    await page.evaluate(() => {
      document.querySelectorAll(".view-bar").forEach((el) => {
        el.remove();
      });
    });
    await discardCurrentEditor(page);

    // 3. TeachView with .th-undo + .view-bar: clearance composes additively.
    await openApp(page, "/teach", { mode: "developer" });
    await page
      .locator(".th-panel")
      .getByRole("button", { name: /Dimentica|Forget/i })
      .first()
      .click();
    await expect(page.locator(".th-undo")).toBeVisible();
    const undoOnly = (await scrollPad(page, ".th-panel")).bottom;
    await page.evaluate(() => {
      const bar = document.createElement("div");
      bar.className = "view-bar";
      bar.setAttribute("role", "status");
      bar.innerHTML = '<span>Viewing</span><button class="btn sm danger" type="button">Stop</button>';
      document.querySelector(".shell")?.appendChild(bar);
    });
    const undoPlusView = (await scrollPad(page, ".th-panel")).bottom;
    expect(undoPlusView).toBeCloseTo(undoOnly + plainWithViewBar.bottom, 0);
  });

  test("rem scroll-padding tokens scale proportionally at 200% text zoom", async ({ page }) => {
    await page.setViewportSize({ width: 1440, height: 800 });
    await openApp(page, "/agents", { mode: "developer" });
    await dirtyCurrentEditor(page);
    await expect(page.locator(".savebar.dirty")).toBeVisible();
    const basePad = (await scrollPad(page, ".page")).bottom;

    await page.evaluate(() => {
      document.documentElement.style.fontSize = "200%";
    });
    const zoomedPad = (await scrollPad(page, ".page")).bottom;
    const zoomedBarH = await page.locator(".savebar").evaluate((el) => el.getBoundingClientRect().height);
    expect(zoomedPad).toBeCloseTo(basePad * 2, 0);
    expect(zoomedPad, "200% text zoom scroll-padding still clears .savebar").toBeGreaterThanOrEqual(
      zoomedBarH + FOCUS_RING_PX,
    );

    await page.evaluate(() => {
      document.documentElement.style.fontSize = "";
    });
    await discardCurrentEditor(page);
    await openApp(page, "/settings", { mode: "developer" });
    const baseTop = (await scrollPad(page, ".page")).top;
    await page.evaluate(() => {
      document.documentElement.style.fontSize = "200%";
    });
    const zoomedTop = (await scrollPad(page, ".page")).top;
    const zoomedSetBarClear = await page.locator(".set-bar").evaluate((el) => {
      const cs = getComputedStyle(el);
      return el.getBoundingClientRect().height + (parseFloat(cs.top) || 0);
    });
    expect(zoomedTop).toBeCloseTo(baseTop * 2, 0);
    expect(zoomedTop, "200% text zoom scroll-padding-top still clears .set-bar").toBeGreaterThanOrEqual(
      zoomedSetBarClear + FOCUS_RING_PX,
    );
  });
});
