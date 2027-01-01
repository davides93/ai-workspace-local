import { afterEach, describe, expect, it, vi } from "vitest";
import { MockTransport } from "../../../shared/api/mock";
import { setLanguageSetting, t } from "../../../shared/i18n";
import { renderIn, screen } from "../../../test-utils/render";
import { AccessPanel } from "./AccessPanel";

afterEach(() => {
  setLanguageSetting("it");
});

describe("Integrations AccessPanel", () => {
  it("links LAN-off warning and remote-access setup to #/security/access while pairing links to #/devices", () => {
    setLanguageSetting("en");

    renderIn(<AccessPanel audience="lan" onAudience={vi.fn()} lanAddress={null} />, new MockTransport());

    const securityLinks = screen.getAllByRole("link", { name: t("integrations.sicurezza_accessi_e_rete") });
    expect(securityLinks).toHaveLength(2);
    for (const link of securityLinks) {
      expect(link).toHaveAttribute("href", "#/security/access");
    }

    const devicesLink = screen.getByRole("link", { name: t("integrations.dispositivi") });
    expect(devicesLink).toHaveAttribute("href", "#/devices");
  });
});
