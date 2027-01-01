import { Link } from "../../app/router";
import { t } from "../../shared/i18n";
import { useSystem, useSystemTelemetry } from "../../shared/query/system";
import { Page, PageHeader, PageSkeleton, Panel, QueryState } from "../../shared/ui";
import { HardwarePanel } from "./components/HardwarePanel";
import { MeshSection } from "./components/MeshSection";
import { TierPanel } from "./components/TierPanel";
import "./devices.css";

/** `#/devices` — this device's hardware profile and the mesh of paired devices. */
export function DevicesView() {
  const system = useSystem();
  const telemetry = useSystemTelemetry({ enabled: system.isSuccess });
  return (
    <Page>
      <PageHeader
        eyebrow={t("nav.group_inference")}
        title={t("devices.dispositivi")}
        subtitle={t("devices.il_profilo_hardware_guida_la")}
      />
      <QueryState query={system} skeleton={<PageSkeleton />}>
        {(info) => (
          <>
            <div className="device-hero">
              <HardwarePanel system={info} telemetry={telemetry.data} live={telemetry.isSuccess} />
              <TierPanel tier={info.device.tier} />
            </div>
            <MeshSection />
            <Panel
              icon="shield"
              title={t("devices.accessi_e_sicurezza")}
              actions={
                <Link to="/security/access" className="btn">
                  {t("devices.apri_accessi_e_rete")}
                </Link>
              }
            >
              <p className="muted text-sm">{t("devices.accessi_e_sicurezza_nota")}</p>
            </Panel>
          </>
        )}
      </QueryState>
    </Page>
  );
}
