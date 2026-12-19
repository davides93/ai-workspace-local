import { useState } from "react";
import { screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { MockTransport } from "../../shared/api/mock";
import { setStoredUiMode } from "../../shared/lib/uiMode";
import { renderIn } from "../../test-utils/render";
import { MoreSheet } from "./MoreSheet";
import type { MenuSection } from "./openMenu";

function mockRects() {
  return vi.spyOn(HTMLElement.prototype, "getClientRects").mockImplementation(function (this: HTMLElement) {
    if (this.hasAttribute("hidden") || this.closest("[hidden]")) {
      return [] as unknown as DOMRectList;
    }
    return [{ width: 100, height: 24, top: 0, left: 0, bottom: 24, right: 100, x: 0, y: 0, toJSON: () => ({}) }] as unknown as DOMRectList;
  });
}

describe("MoreSheet privacy focus management", () => {
  beforeEach(() => {
    setStoredUiMode("simple");
    mockRects();
  });

  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("focuses the privacy region on open when focusSection='privacy', keeps Tab order on privacy controls, and restores focus to opener on close", async () => {
    const scrollSpy = vi.fn();
    Element.prototype.scrollIntoView = scrollSpy;

    function Host() {
      const [open, setOpen] = useState(false);
      return (
        <>
          <button type="button" aria-haspopup="dialog" onClick={() => setOpen(true)}>
            Privacy: Solo locale
          </button>
          {open && (
            <MoreSheet onKill={() => {}}
              focusSection="privacy"
              onClose={() => setOpen(false)}
              onOpenPalette={() => {}}
            />
          )}
        </>
      );
    }

    const { user } = renderIn(<Host />);
    const opener = screen.getByRole("button", { name: "Privacy: Solo locale" });
    opener.focus();
    await user.click(opener);

    const dialog = await screen.findByRole("dialog");
    const privacyPanel = within(dialog).getByTestId("privacy-panel");
    expect(privacyPanel).toHaveAttribute("tabindex", "-1");
    expect(privacyPanel).toHaveAttribute("data-autofocus", "");
    expect(document.activeElement).toBe(privacyPanel);
    expect(scrollSpy).toHaveBeenCalledWith({ block: "nearest" });

    const strictOfflineToggle = within(privacyPanel).getByRole("switch");
    await waitFor(() => expect(strictOfflineToggle).toBeEnabled());

    // Pressing Tab from the privacy region advances directly into the privacy controls,
    // not through unrelated controls above the privacy section.
    await user.tab();
    expect(document.activeElement).toBe(strictOfflineToggle);

    // Pressing Escape closes the sheet and restores focus to the opener button.
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(document.activeElement).toBe(opener);
  });

  it("preserves initial focus on the Close button when focusSection is omitted and moves focus if focusSection updates to 'privacy' while open", async () => {
    const scrollSpy = vi.fn();
    Element.prototype.scrollIntoView = scrollSpy;

    const { rerender } = renderIn(
      <MoreSheet onKill={() => {}} onClose={() => {}} onOpenPalette={() => {}} />,
    );

    const dialog = await screen.findByRole("dialog");
    const closeBtn = within(dialog).getByRole("button", { name: "Chiudi" });
    const privacyPanel = within(dialog).getByTestId("privacy-panel");

    expect(privacyPanel).not.toHaveAttribute("data-autofocus");
    expect(document.activeElement).toBe(closeBtn);
    expect(scrollSpy).not.toHaveBeenCalled();

    // Updating focusSection to "privacy" while already open scrolls and moves focus to the privacy region.
    rerender(<MoreSheet onKill={() => {}} focusSection="privacy" onClose={() => {}} onOpenPalette={() => {}} />);
    expect(scrollSpy).toHaveBeenCalledWith({ block: "nearest" });
    expect(document.activeElement).toBe(privacyPanel);
  });

  it("still focuses the privacy region when config is loading and the strict offline toggle is disabled", async () => {
    const api = new MockTransport();
    vi.spyOn(api, "config").mockReturnValue(new Promise(() => {}));

    renderIn(
      <MoreSheet onKill={() => {}} focusSection={"privacy" as MenuSection} onClose={() => {}} onOpenPalette={() => {}} />,
      api,
    );

    const dialog = await screen.findByRole("dialog");
    const privacyPanel = within(dialog).getByTestId("privacy-panel");
    const strictOfflineToggle = within(privacyPanel).getByRole("switch");

    expect(strictOfflineToggle).toBeDisabled();
    expect(document.activeElement).toBe(privacyPanel);
  });
});
