import { screen, waitFor, within } from "@testing-library/react";
import { useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { MockTransport } from "../../shared/api/mock";
import { dismissToast, useToasts } from "../../shared/lib/toast";
import { setStoredUiMode } from "../../shared/lib/uiMode";
import { renderIn } from "../../test-utils/render";
import { MoreSheet } from "./MoreSheet";
import type { MenuSection } from "./openMenu";

function ToastProbe() {
  const toasts = useToasts();
  return (
    <ul data-testid="toasts">
      {toasts.map((item) => (
        <li key={item.id}>{item.text}</li>
      ))}
    </ul>
  );
}

function mockRects() {
  return vi.spyOn(HTMLElement.prototype, "getClientRects").mockImplementation(function (this: HTMLElement) {
    if (this.hasAttribute("hidden") || this.closest("[hidden]")) {
      return [] as unknown as DOMRectList;
    }
    return [
      { width: 100, height: 24, top: 0, left: 0, bottom: 24, right: 100, x: 0, y: 0, toJSON: () => ({}) },
    ] as unknown as DOMRectList;
  });
}

function PrivacySheetHost() {
  const [open, setOpen] = useState(false);
  return (
    <>
      <button type="button" aria-haspopup="dialog" onClick={() => setOpen(true)}>
        Privacy: Solo locale
      </button>
      {open && (
        <MoreSheet onKill={() => {}} focusSection="privacy" onClose={() => setOpen(false)} onOpenPalette={() => {}} />
      )}
    </>
  );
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

    const { user } = renderIn(<PrivacySheetHost />);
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

    const { rerender } = renderIn(<MoreSheet onKill={() => {}} onClose={() => {}} onOpenPalette={() => {}} />);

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
      <MoreSheet
        onKill={() => {}}
        focusSection={"privacy" as MenuSection}
        onClose={() => {}}
        onOpenPalette={() => {}}
      />,
      api,
    );

    const dialog = await screen.findByRole("dialog");
    const privacyPanel = within(dialog).getByTestId("privacy-panel");
    const strictOfflineToggle = within(privacyPanel).getByRole("switch");

    expect(strictOfflineToggle).toBeDisabled();
    expect(document.activeElement).toBe(privacyPanel);
  });
});

describe("MoreSheet effective-layer writes, inline cloud unlock, and workspace ceilings", () => {
  beforeEach(() => {
    setStoredUiMode("simple");
    mockRects();
  });

  afterEach(async () => {
    vi.restoreAllMocks();
    for (let id = 1; id <= 300; id++) dismissToast(id);
    const api = new MockTransport();
    for (const layer of ["device", "workspace"] as const) {
      for (const key of [
        "routing.mode",
        "privacy.allow_cloud_models",
        "privacy.cloud_masking_mode",
        "privacy.cloud_image_policy",
        "search.provider",
        "update.auto_check",
        "update.auto_download",
        "proactive.level",
      ]) {
        await api.setConfig(layer, key, null);
      }
    }
  });

  it("writes to the device layer when device overrides routing, cloud masking, cloud images, proactive, and strict offline keys, and emits one toast for strict offline", async () => {
    const api = new MockTransport();
    await api.setConfig("device", "routing.mode", "local_only");
    await api.setConfig("device", "privacy.cloud_masking_mode", "mask");
    await api.setConfig("device", "privacy.cloud_image_policy", "ask");
    await api.setConfig("device", "privacy.allow_cloud_models", true);
    await api.setConfig("device", "search.provider", "auto");
    await api.setConfig("device", "update.auto_check", true);
    await api.setConfig("device", "update.auto_download", false);
    await api.setConfig("device", "proactive.level", "off");
    const spy = vi.spyOn(api, "setConfig");

    const { user } = renderIn(
      <>
        <MoreSheet onKill={() => {}} onClose={() => {}} onOpenPalette={() => {}} />
        <ToastProbe />
      </>,
      api,
    );

    const dialog = await screen.findByRole("dialog");
    const routingSection = within(dialog).getByTestId("more-routing-section");
    await waitFor(() => expect(within(routingSection).getByRole("button", { name: "Chiedi prima" })).toBeEnabled());

    // Routing mode writes to device layer.
    await user.click(within(routingSection).getByRole("button", { name: "Chiedi prima" }));
    await waitFor(() => expect(spy).toHaveBeenCalledWith("device", "routing.mode", "hybrid_ask"));
    expect((await api.config()).effective["routing.mode"]).toBe("hybrid_ask");

    // Cloud masking writes to device layer.
    const maskingGroup = within(dialog).getByRole("group", { name: "Mascheramento cloud" });
    await user.click(within(maskingGroup).getByRole("button", { name: "Rigoroso" }));
    await waitFor(() => expect(spy).toHaveBeenCalledWith("device", "privacy.cloud_masking_mode", "strict"));
    expect((await api.config()).effective["privacy.cloud_masking_mode"]).toBe("strict");

    // Cloud images writes to device layer.
    const imagesGroup = within(dialog).getByRole("group", { name: "Immagini verso il cloud" });
    await user.click(within(imagesGroup).getByRole("button", { name: "Rimuovi" }));
    await waitFor(() => expect(spy).toHaveBeenCalledWith("device", "privacy.cloud_image_policy", "strip"));
    expect((await api.config()).effective["privacy.cloud_image_policy"]).toBe("strip");

    // Clear previous toasts, then toggle Strict offline mode and verify exactly one summary toast.
    for (let id = 1; id <= 300; id++) dismissToast(id);
    await waitFor(() => expect(screen.getByTestId("toasts").children).toHaveLength(0));

    const strictToggle = within(dialog).getByRole("switch", { name: "Modalità offline rigorosa" });
    await user.click(strictToggle);
    await waitFor(() => expect(strictToggle).toHaveAttribute("aria-checked", "true"));
    expect(spy).toHaveBeenCalledWith("device", "privacy.allow_cloud_models", false);
    expect(spy).toHaveBeenCalledWith("device", "search.provider", "off");
    expect(spy).toHaveBeenCalledWith("device", "update.auto_check", false);
    expect(spy).toHaveBeenCalledWith("device", "routing.mode", "local_only");
    expect(screen.getByTestId("toasts").children).toHaveLength(1);
  });

  it("renders an inline Allow cloud models button when cloud models are disabled outside strict offline mode and unlocks hybrid routing on click", async () => {
    const api = new MockTransport();
    await api.setConfig("device", "privacy.allow_cloud_models", false);
    await api.setConfig("global", "search.provider", "auto");
    await api.setConfig("global", "update.auto_check", true);
    const spy = vi.spyOn(api, "setConfig");

    const { user } = renderIn(<MoreSheet onKill={() => {}} onClose={() => {}} onOpenPalette={() => {}} />, api);

    const dialog = await screen.findByRole("dialog");
    const routingSection = within(dialog).getByTestId("more-routing-section");
    const notice = await within(routingSection).findByTestId("more-routing-privacy-notice");
    const allowBtn = within(notice).getByTestId("more-routing-allow-cloud-btn");
    expect(allowBtn).toHaveTextContent("Consenti modelli cloud");
    expect(within(routingSection).getByRole("button", { name: "Chiedi prima" })).toBeDisabled();
    expect(within(routingSection).getByRole("button", { name: "Automatico" })).toBeDisabled();

    await user.click(allowBtn);
    await waitFor(() => expect(spy).toHaveBeenCalledWith("device", "privacy.allow_cloud_models", true));
    await waitFor(() => {
      expect(within(routingSection).queryByTestId("more-routing-privacy-notice")).toBeNull();
      expect(within(routingSection).getByRole("button", { name: "Chiedi prima" })).toBeEnabled();
      expect(within(routingSection).getByRole("button", { name: "Automatico" })).toBeEnabled();
    });
  });

  it("keeps the scroll-to-toggle notice action (without inline allow button) when strict offline mode is on", async () => {
    const api = new MockTransport();
    await api.setConfig("global", "privacy.allow_cloud_models", false);
    await api.setConfig("global", "search.provider", "off");
    await api.setConfig("global", "update.auto_check", false);
    await api.setConfig("global", "update.auto_download", false);

    renderIn(<MoreSheet onKill={() => {}} onClose={() => {}} onOpenPalette={() => {}} />, api);

    const dialog = await screen.findByRole("dialog");
    const routingSection = within(dialog).getByTestId("more-routing-section");
    const notice = await within(routingSection).findByTestId("more-routing-privacy-notice");
    expect(within(notice).queryByTestId("more-routing-allow-cloud-btn")).toBeNull();
    expect(within(notice).getByRole("button", { name: "Privacy e controllo" })).toBeInTheDocument();
  });

  it("disables looser cloud masking and cloud image options and displays workspace restriction notices", async () => {
    const api = new MockTransport();
    await api.setConfig("workspace", "privacy.cloud_masking_mode", "strict");
    await api.setConfig("workspace", "privacy.cloud_image_policy", "strip");

    renderIn(<MoreSheet onKill={() => {}} onClose={() => {}} onOpenPalette={() => {}} />, api);

    const dialog = await screen.findByRole("dialog");
    const maskingGroup = await within(dialog).findByRole("group", { name: "Mascheramento cloud" });
    expect(within(maskingGroup).getByRole("button", { name: "Rigoroso" })).toBeEnabled();
    expect(within(maskingGroup).getByRole("button", { name: "Maschera" })).toBeDisabled();
    expect(within(maskingGroup).getByRole("button", { name: "Spento" })).toBeDisabled();
    expect(within(dialog).getByTestId("cloud-masking-workspace-notice")).toHaveTextContent("Rigoroso");

    const imagesGroup = within(dialog).getByRole("group", { name: "Immagini verso il cloud" });
    expect(within(imagesGroup).getByRole("button", { name: "Blocca" })).toBeEnabled();
    expect(within(imagesGroup).getByRole("button", { name: "Rimuovi" })).toBeEnabled();
    expect(within(imagesGroup).getByRole("button", { name: "Chiedi" })).toBeDisabled();
    expect(within(imagesGroup).getByRole("button", { name: "Consenti" })).toBeDisabled();
    expect(within(dialog).getByTestId("cloud-images-workspace-notice")).toHaveTextContent("Rimuovi");
  });
});

describe("MoreSheet Quick tools narrowing and mobile overflow", () => {
  beforeEach(() => {
    setStoredUiMode("simple");
    mockRects();
  });

  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("shows only Quick tools, ProactiveControls, Privacy and cloud, and a single All settings link on desktop Simple mode", async () => {
    renderIn(<MoreSheet onKill={() => {}} onClose={() => {}} onOpenPalette={() => {}} />);

    const dialog = await screen.findByRole("dialog", { name: "Strumenti rapidi" });
    expect(within(dialog).getByRole("button", { name: /Dal tuo assistente/ })).toBeInTheDocument();
    expect(within(dialog).getByRole("button", { name: "Documenti" })).toBeInTheDocument();
    expect(within(dialog).getByRole("button", { name: "Lavori in background" })).toBeInTheDocument();
    expect(within(dialog).getByRole("group", { name: "Assistente proattivo" })).toBeInTheDocument();
    expect(within(dialog).getByTestId("privacy-panel")).toBeInTheDocument();

    const links = within(dialog).getAllByRole("link");
    expect(links).toHaveLength(1);
    expect(links[0]).toHaveTextContent("Tutte le impostazioni");
    expect(links[0]).toHaveAttribute("href", "#/settings");

    // Repeated route grid, Theme, Language, Advanced mode switch, and ContainerSetup are absent.
    expect(within(dialog).queryByTestId("more-overflow-routes")).toBeNull();
    expect(within(dialog).queryByRole("group", { name: "Tema" })).toBeNull();
    expect(within(dialog).queryByRole("group", { name: "Lingua" })).toBeNull();
    expect(within(dialog).queryByText("Avanzate")).toBeNull();
    expect(within(dialog).queryByRole("button", { name: "Un computer per i tuoi agenti" })).toBeNull();
  });

  it("shows only non-tabbar overflow routes (Assistants and Settings) when opened from mobile TabBar in Simple mode", async () => {
    renderIn(<MoreSheet showOverflowRoutes onKill={() => {}} onClose={() => {}} onOpenPalette={() => {}} />);

    const dialog = await screen.findByRole("dialog", { name: "Altro" });
    const overflow = within(dialog).getByTestId("more-overflow-routes");
    const overflowLinks = within(overflow)
      .getAllByRole("link")
      .map((a) => a.textContent);
    expect(overflowLinks).toEqual(["Assistenti", "Impostazioni"]);

    // TabBar routes (Home, Chat, Models) are not repeated, nor are Theme/Language/ContainerSetup.
    expect(within(dialog).queryByRole("link", { name: "Panoramica" })).toBeNull();
    expect(within(dialog).queryByRole("link", { name: "Chat" })).toBeNull();
    expect(within(dialog).queryByRole("link", { name: "Modelli" })).toBeNull();
    expect(within(dialog).queryByRole("group", { name: "Tema" })).toBeNull();
    expect(within(dialog).queryByRole("group", { name: "Lingua" })).toBeNull();
    expect(within(dialog).queryByRole("button", { name: "Un computer per i tuoi agenti" })).toBeNull();
  });

  it("retains ContainerSetup, full route grid, and theme/language/mode controls in Developer mode", async () => {
    setStoredUiMode("developer");
    renderIn(<MoreSheet showOverflowRoutes onKill={() => {}} onClose={() => {}} onOpenPalette={() => {}} />);

    const dialog = await screen.findByRole("dialog", { name: "Altre sezioni" });
    expect(within(dialog).getByRole("button", { name: "Un computer per i tuoi agenti" })).toBeInTheDocument();
    expect(within(dialog).getByRole("group", { name: "Tema" })).toBeInTheDocument();
    expect(within(dialog).getByRole("group", { name: "Lingua" })).toBeInTheDocument();
    expect(within(dialog).getByRole("group", { name: "Modalità dell'interfaccia" })).toBeInTheDocument();
  });
});
