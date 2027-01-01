import { afterEach, describe, expect, it, vi } from "vitest";
import { RouteProvider } from "../../../app/router";
import { MockTransport } from "../../../shared/api/mock";
import type { TlsStatus } from "../../../shared/api/types";
import { setLanguageSetting, t } from "../../../shared/i18n";
import { setStoredUiMode } from "../../../shared/lib/uiMode";
import { renderIn, screen, waitFor, within } from "../../../test-utils/render";
import { SecurityView } from "../SecurityView";
import { NetworkPanel } from "./NetworkPanel";

afterEach(async () => {
  setLanguageSetting("it");
  setStoredUiMode("simple");
  const api = new MockTransport();
  await api.setConfig("global", "server.lan", true);
});

describe("NetworkPanel", () => {
  it("toggles server.lan inline via useSetConfig, shows restart notice, and links to Settings", async () => {
    setLanguageSetting("en");
    const api = new MockTransport();
    const setConfigSpy = vi.spyOn(api, "setConfig");

    const { user } = renderIn(<NetworkPanel />, api);

    const lanSwitch = await screen.findByRole("switch", { name: t("security.accesso_dalla_lan") });
    expect(lanSwitch).toHaveAttribute("aria-checked", "true");

    const settingsLink = screen.getByRole("link", { name: t("security.cambia_porta_o_pem_in_impostazioni") });
    expect(settingsLink).toHaveAttribute("href", "#/settings");

    await user.click(lanSwitch);

    await waitFor(() => {
      expect(setConfigSpy).toHaveBeenCalledWith("global", "server.lan", false);
    });
    await waitFor(() => {
      expect(lanSwitch).toHaveAttribute("aria-checked", "false");
    });
    expect(screen.getByRole("status")).toHaveTextContent(/restart the service/i);
  });

  it("persists server.tls changes via useSetConfig and updates certificate fingerprint display", async () => {
    setLanguageSetting("en");
    const api = new MockTransport();
    const setConfigSpy = vi.spyOn(api, "setConfig");

    const { user } = renderIn(<NetworkPanel />, api);

    const aiwCertBtn = await screen.findByRole("button", { name: t("security.certificato_di_aiw") });
    await user.click(aiwCertBtn);

    await waitFor(() => {
      expect(setConfigSpy).toHaveBeenCalledWith("global", "server.tls", "self_signed");
    });
    expect(await screen.findByRole("button", { name: t("security.scarica_il_certificato") })).toBeInTheDocument();
  });
});

describe("NetworkPanel when the saved settings and the running listener differ", () => {
  const FINGERPRINT = "3A:9F:C2:11";

  async function renderWith(savedLan: boolean, status: Partial<TlsStatus>) {
    setLanguageSetting("en");
    const api = new MockTransport();
    await api.setConfig("global", "server.lan", savedLan);
    const base = await api.tlsStatus();
    vi.spyOn(api, "tlsStatus").mockResolvedValue({
      ...base,
      mode: "off",
      active: false,
      fingerprint: undefined,
      warning: false,
      ...status,
    });
    renderIn(<NetworkPanel />, api);
    await screen.findByText(t("security.ascolto"));
  }

  it("shows the whole network when `aiw serve --lan` overrides a saved off", async () => {
    await renderWith(false, { lan: true });
    await waitFor(() =>
      expect(screen.getByRole("switch", { name: t("security.accesso_dalla_lan") })).toHaveAttribute(
        "aria-checked",
        "false",
      ),
    );
    const lan = t("security.tutta_la_rete_locale_porta", { port: 7777 });
    expect(screen.getByText(lan)).toBeInTheDocument();
    expect(screen.queryByText(t("security.solo_questo_computer_127_0", { port: 7777 }))).not.toBeInTheDocument();
    const notice = screen.getByRole("status");
    expect(notice).toHaveTextContent(t("security.lan_riavvio_necessario", { current: lan }));
    expect(notice).toHaveTextContent(/differs from what is running/i);
  });

  it("explains that encryption needs the LAN instead of asking for a restart that would not help", async () => {
    await renderWith(false, { lan: false, mode: "self_signed" });
    expect(await screen.findByText(/Encryption only applies when LAN access is on/)).toBeInTheDocument();
    expect(screen.queryByRole("status")).not.toBeInTheDocument();
  });

  it("says that HTTPS is still served after encryption is turned off", async () => {
    await renderWith(true, { lan: true, mode: "off", active: true });
    expect(screen.getByText(t("security.attiva_https"))).toBeInTheDocument();
    expect(screen.getByRole("status")).toHaveTextContent(t("security.tolta_ma_ancora_attiva"));
  });

  it("shows the fingerprint before the restart that activates the encryption", async () => {
    await renderWith(true, { lan: true, mode: "self_signed", fingerprint: FINGERPRINT, fingerprint_of: "ca" });
    expect(screen.getByText(t("security.spenta_http"))).toBeInTheDocument();
    expect(screen.getByText(t("security.scelta_ma_non_ancora_attiva"))).toBeInTheDocument();
    expect(screen.getByDisplayValue(FINGERPRINT)).toBeInTheDocument();
  });

  const NEXT = "B0:5D:E9:34";
  const nextCa = { fingerprint: NEXT, fingerprint_of: "ca" as const, names: ["studio-pc"] };
  const cert = (fingerprint: string) =>
    screen.getByDisplayValue(fingerprint).closest<HTMLElement>(".net-cert-section")!;

  it("offers the CA next to its own fingerprint, not next to the certificate still in use", async () => {
    await renderWith(true, {
      lan: true,
      mode: "self_signed",
      active: true,
      fingerprint: FINGERPRINT,
      fingerprint_of: "certificate",
      ca_available: true,
      pending: nextCa,
    });
    expect(screen.getByText(t("security.certificato_cambiato_riavvia"))).toBeInTheDocument();
    const download = { name: t("security.scarica_il_certificato") };
    expect(within(cert(FINGERPRINT)).queryByRole("button", download)).not.toBeInTheDocument();
    expect(cert(FINGERPRINT)).toHaveTextContent(t("security.in_uso_adesso"));
    expect(within(cert(NEXT)).getByRole("button", download)).toBeInTheDocument();
    expect(cert(NEXT)).toHaveTextContent(t("security.dopo_il_riavvio"));
  });

  it("asks for the restart also when the chosen certificate cannot be read yet", async () => {
    await renderWith(true, {
      lan: true,
      mode: "files",
      active: true,
      fingerprint: FINGERPRINT,
      fingerprint_of: "ca",
      ca_available: false,
    });
    expect(screen.getByText(t("security.certificato_cambiato_riavvia"))).toBeInTheDocument();
  });

  it("says that the saved certificate does not load instead of asking for a restart", async () => {
    const error = "certificato non leggibile (/x/missing.pem)";
    const saved = { lan: true, mode: "files" as const, fingerprint_of: "certificate" as const, error };
    await renderWith(true, { ...saved, active: true, fingerprint: FINGERPRINT });
    expect(screen.getByRole("alert")).toHaveTextContent(t("security.certificato_salvato_non_valido", { error }));
    expect(screen.getByDisplayValue(FINGERPRINT)).toBeInTheDocument();
    expect(screen.queryByText(t("security.certificato_cambiato_riavvia"))).not.toBeInTheDocument();
  });

  it("does not ask for a restart that would fail when the encryption is not active yet", async () => {
    const error = "chiave PEM non valida";
    await renderWith(true, { lan: true, mode: "files", active: false, error });
    expect(screen.getByText(t("security.tls_non_disponibile", { error }))).toBeInTheDocument();
    expect(screen.queryByText(t("security.scelta_ma_non_ancora_attiva"))).not.toBeInTheDocument();
  });

  it("says nothing when the saved certificate is the one in use", async () => {
    await renderWith(true, {
      lan: true,
      mode: "self_signed",
      active: true,
      fingerprint: FINGERPRINT,
      fingerprint_of: "ca",
      ca_available: true,
    });
    expect(screen.queryByText(t("security.certificato_cambiato_riavvia"))).not.toBeInTheDocument();
    expect(screen.getAllByRole("button", { name: t("security.scarica_il_certificato") })).toHaveLength(1);
  });
});

describe("SecurityView consolidated Access & network tab", () => {
  it("renders a single Access & network tab with NetworkPanel above AccessPanel and SecretsPanel", async () => {
    setLanguageSetting("en");
    setStoredUiMode("developer");

    renderIn(
      <RouteProvider value={{ params: { tab: "access" }, query: {} }}>
        <SecurityView />
      </RouteProvider>,
      new MockTransport(),
    );

    const tabs = screen.getAllByRole("tab");
    expect(tabs.map((el) => el.textContent)).toEqual(["Policy", "Hooks", "Sandbox", "Access & network"]);

    const netHeading = await screen.findByRole("heading", { name: t("security.rete_e_cifratura") });
    const devicesHeading = screen.getByRole("heading", {
      name: t("security.dispositivi_accoppiati_a_questo_computer"),
    });
    const appsHeading = screen.getByRole("heading", { name: t("security.token_per_le_app") });
    const secretsHeading = await screen.findByRole("heading", { name: t("security.segreti_su_questo_computer") });

    expect(netHeading.compareDocumentPosition(devicesHeading) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(devicesHeading.compareDocumentPosition(appsHeading) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(appsHeading.compareDocumentPosition(secretsHeading) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });
});
