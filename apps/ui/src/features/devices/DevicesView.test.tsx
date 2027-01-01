import { afterEach, describe, expect, it } from "vitest";
import { MockTransport } from "../../shared/api/mock";
import { setLanguageSetting, t } from "../../shared/i18n";
import { setStoredUiMode } from "../../shared/lib/uiMode";
import { renderIn, screen } from "../../test-utils/render";
import { PairingCard } from "./components/PairingCard";
import { DevicesView } from "./DevicesView";

afterEach(() => {
  setLanguageSetting("it");
  setStoredUiMode("simple");
});

describe("DevicesView", () => {
  it("renders a compact link card to #/security/access instead of duplicate AccessPanel or SecretsPanel", async () => {
    setLanguageSetting("en");
    setStoredUiMode("developer");

    renderIn(<DevicesView />, new MockTransport());

    const link = await screen.findByRole("link", { name: t("devices.apri_accessi_e_rete") });
    expect(link).toHaveAttribute("href", "#/security/access");

    expect(screen.queryByRole("heading", { name: t("security.token_per_le_app") })).not.toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: t("security.segreti_su_questo_computer") })).not.toBeInTheDocument();
  });
});

describe("PairingCard", () => {
  it("links directly to #/security/access when LAN access is off", () => {
    setLanguageSetting("en");

    renderIn(<PairingCard code="123456" address={null} discovery={false} />, new MockTransport());

    const link = screen.getByRole("link", { name: t("devices.sicurezza_accessi_e_rete") });
    expect(link).toHaveAttribute("href", "#/security/access");
  });
});
