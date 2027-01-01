import { Link } from "../../../app/router";
import { useApi } from "../../../shared/api/context";
import { t, tNode, t as tr } from "../../../shared/i18n";
import { currentLocaleTag } from "../../../shared/lib/format";
import { toast } from "../../../shared/lib/toast";
import { useAction } from "../../../shared/lib/useAction";
import { Button, CopyField, KeyValue, Panel, Segmented, Toggle } from "../../../shared/ui";
import { useConfig, useSetConfig } from "../../settings/api";
import { useTlsStatus } from "../api";

const MODES = [
  {
    id: "off",
    get label() {
      return tr("security.nessuna");
    },
  },
  {
    id: "self_signed",
    get label() {
      return tr("security.certificato_di_aiw");
    },
  },
  {
    id: "files",
    get label() {
      return tr("security.il_mio_certificato");
    },
  },
] as const;

/** Where the server listens, whether it is encrypted, and what to compare when pairing. */
export function NetworkPanel() {
  const api = useApi();
  const status = useTlsStatus();
  const cfg = useConfig();
  const setConfig = useSetConfig();
  const s = status.data;
  const download = useAction(async () => {
    const { pem } = await api.tlsCa();
    const url = URL.createObjectURL(new Blob([pem], { type: "application/x-pem-file" }));
    const a = document.createElement("a");
    a.href = url;
    a.download = "aiw-ca.pem";
    a.click();
    URL.revokeObjectURL(url);
    toast(t("security.certificato_scaricato"));
  });
  if (!s) return <p className="faint">{t("security.caricamento")}</p>;
  const configuredLan =
    typeof cfg.data?.effective["server.lan"] === "boolean" ? cfg.data.effective["server.lan"] : s.lan;
  const lanPendingRestart = configuredLan !== s.lan;
  // TLS is loaded only by the LAN listener.
  const lanOff = !s.lan && !configuredLan;
  const formatListening = (lan: boolean) =>
    lan
      ? tr("security.tutta_la_rete_locale_porta", { port: s.port })
      : tr("security.solo_questo_computer_127_0", { port: s.port });
  return (
    <div className="stack">
      {s.warning && (
        <div className="notice warn" role="alert">
          {tNode("security.questo_computer_e_raggiungibile_dalla", { b: <b>{t("security.rete_in_chiaro")}</b> })}
        </div>
      )}
      {s.error && (
        <div className="notice danger" role="alert">
          {t("security.tls_non_disponibile", { error: s.error })}
        </div>
      )}
      <Panel icon="shield" title={t("security.rete_e_cifratura")}>
        <div className="stack">
          <KeyValue
            items={[
              [t("security.ascolto"), formatListening(s.lan)],
              [t("security.cifratura"), s.active ? t("security.attiva_https") : t("security.spenta_http")],
            ]}
          />
          <div className="net-lan-row">
            <div className="net-lan-control">
              <Toggle
                checked={configuredLan}
                aria-labelledby="sec-lan-label"
                disabled={setConfig.isPending}
                onChange={(next) =>
                  setConfig.mutate(
                    { layer: "global", key: "server.lan", value: next, title: t("security.accesso_dalla_lan") },
                    { onSuccess: () => void status.refetch() },
                  )
                }
              />
              <span id="sec-lan-label" className="net-lan-title">
                {t("security.accesso_dalla_lan")}
              </span>
            </div>
            <Link to="/settings" className="text-sm">
              {t("security.cambia_porta_o_pem_in_impostazioni")}
            </Link>
          </div>
          {lanPendingRestart && (
            <div className="notice warn net-notice" role="status">
              {t("security.lan_riavvio_necessario", { current: formatListening(s.lan) })}
            </div>
          )}
          <div className="net-enc-block">
            <span className="muted text-sm">{t("security.cifratura_della_rete")}</span>
            <Segmented
              label={t("security.cifratura_della_rete")}
              value={s.mode}
              options={MODES.map((m) => ({ id: m.id, label: m.label }))}
              onChange={(mode) =>
                setConfig.mutate(
                  { layer: "global", key: "server.tls", value: mode, title: t("security.cifratura_della_rete") },
                  { onSuccess: () => void status.refetch() },
                )
              }
            />
          </div>
          {lanOff ? (
            <p className="faint text-sm">
              {tNode("security.network_address_note", {
                link: <Link to="/settings">{t("security.impostazioni")}</Link>,
              })}
            </p>
          ) : (
            (s.mode !== "off") !== s.active && (
              <div className="notice warn net-notice" role="status">
                {s.active ? t("security.tolta_ma_ancora_attiva") : t("security.scelta_ma_non_ancora_attiva")}
              </div>
            )
          )}
          {s.mode === "files" && (
            <p className="faint text-sm">
              {tNode("security.indica_il_certificato_e_la", {
                link: <Link to="/settings">{t("security.impostazioni")}</Link>,
              })}
            </p>
          )}
          {s.fingerprint && (
            <div className="stack net-cert-section">
              <div className="net-cert-row">
                <div className="grow min-w-0">
                  <CopyField
                    label={
                      s.fingerprint_of === "ca"
                        ? t("security.impronta_sha_256_dell_autorita")
                        : t("security.impronta_sha_256_del_certificato")
                    }
                    value={s.fingerprint}
                  />
                </div>
                {s.ca_available && (
                  <Button icon="download" disabled={download.pending} onClick={() => void download.run()}>
                    {t("security.scarica_il_certificato")}
                  </Button>
                )}
              </div>
              <p className="faint text-sm">{t("security.fingerprint_pairing_note")}</p>
              {s.names.length > 0 && (
                <p className="faint text-xs">
                  {t(s.expires_at ? "security.valid_for_renewed" : "security.valid_for", {
                    names: s.names.join(", "),
                    date: s.expires_at ? new Date(s.expires_at).toLocaleDateString(currentLocaleTag()) : "",
                  })}
                </p>
              )}
              {s.ca_available && (
                <p className="faint text-sm">
                  <b>{t("security.browser_su_un_altro_dispositivo")}</b> {t("security.browser_cannot_pin_note")}
                </p>
              )}
            </div>
          )}
        </div>
      </Panel>
    </div>
  );
}
