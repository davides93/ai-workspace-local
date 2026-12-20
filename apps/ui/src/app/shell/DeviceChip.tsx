import { t } from "../../shared/i18n";
import { formatMb } from "../../shared/lib/format";
import { useConnection } from "../../shared/query/system";
import { Led } from "../../shared/ui";
import { Link } from "../router";
import { useUiMode } from "../useUiMode";
/**
 * Current device with its main accelerator; opens the Devices page. In the simple interface that page is not there,
 * so it is plain information.
 */
export function DeviceChip({ onNavigate }: { onNavigate?: () => void }) {
  const { system, lost } = useConnection();
  const [mode] = useUiMode();
  const accel = system?.device.accelerators.find((a) => a.kind !== "cpu");
  const tone = lost ? "crit" : system ? "ok" : "off";
  // Il nome accessibile deve contenere il testo visibile (WCAG 2.5.3): lo componiamo
  // dalle stesse stringhe mostrate, cosi' resta valido anche a rail compatta.
  const name = lost ? t("shell.workspace_offline") : (system?.device.name ?? t("shell.rilevamento"));
  const detail = lost
    ? t("shell.backend_non_raggiungibile")
    : t("shell.ram", {
        accel: accel ? `${accel.kind.toUpperCase()} ${formatMb(accel.memory_mb)}` : system ? "CPU" : "",
        mem: formatMb(system?.device.memory_mb),
      });
  if (mode === "simple") {
    return (
      <div className="device-chip is-static" title={t("shell.dispositivo_corrente")}>
        <Led tone={tone} decorative />
        <b className="ellipsis chip-text">{name}</b>{" "}
        <span className="muted mono ellipsis chip-text text-xs">{detail}</span>
      </div>
    );
  }
  return (
    <Link
      to="/devices"
      className="device-chip"
      title={t("shell.dispositivo_corrente")}
      aria-label={t("shell.dispositivo_corrente_2", { p: `${name} ${detail}` })}
      onClick={onNavigate}
    >
      <Led tone={tone} decorative />
      <b className="ellipsis chip-text">{name}</b>{" "}
      <span className="muted mono ellipsis chip-text text-xs">{detail}</span>
    </Link>
  );
}
