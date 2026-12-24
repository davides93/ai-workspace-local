import { t } from "../../shared/i18n";
import { formatMb } from "../../shared/lib/format";
import { formatMemoryPair, memoryUsage, mergeTelemetry, vramUsage } from "../../shared/lib/memory";
import { useConnection, useSystemTelemetry } from "../../shared/query/system";
import { Led, Meter } from "../../shared/ui";
import { Link } from "../router";
import { useUiMode } from "../useUiMode";
/**
 * Current device with live RAM and VRAM telemetry; opens the Devices page. In the simple interface that page is not there,
 * so it is plain information.
 */
export function DeviceChip({ onNavigate }: { onNavigate?: () => void }) {
  const { system, lost, needsPairing } = useConnection();
  const telemetry = useSystemTelemetry({ enabled: Boolean(system) && !lost && !needsPairing });
  const [mode] = useUiMode();
  const device = system ? mergeTelemetry(system.device, telemetry.data) : undefined;
  const accel =
    device?.accelerators.find((a) => a.kind !== "cpu" && a.memory_used_mb !== undefined) ??
    device?.accelerators.find((a) => a.kind !== "cpu" && a.memory_mb !== undefined) ??
    device?.accelerators.find((a) => a.kind !== "cpu");
  const vram = accel ? vramUsage(accel) : null;
  const ram = device && device.memory_mb > 0 ? memoryUsage(device) : null;
  const tone = lost ? "crit" : system ? "ok" : "off";

  // The accessible name must contain the visible text (WCAG 2.5.3): build it from the same
  // strings rendered in the chip so it remains valid in the compact rail too.
  const name = lost ? t("shell.workspace_offline") : (device?.name ?? t("shell.rilevamento"));
  const vramText = vram ? formatMemoryPair(vram.used, vram.total) : accel?.memory_mb ? formatMb(accel.memory_mb) : null;
  const ramText = ram && device ? formatMemoryPair(ram.used, device.memory_mb) : null;
  const detailParts: string[] = [];
  if (lost) {
    detailParts.push(t("shell.backend_non_raggiungibile"));
  } else if (device) {
    if (vramText) detailParts.push(`${t("shell.vram")} ${vramText}`);
    if (ramText) detailParts.push(`${t("shell.ram_label")} ${ramText}`);
  }
  const summaryText = [name, ...detailParts].filter(Boolean).join(" ");

  const content = (
    <>
      <div className="device-chip-head">
        <Led tone={tone} decorative />
        <b className="ellipsis chip-text">{name}</b>
      </div>
      {lost ? (
        <>
          {" "}
          <span className="muted mono ellipsis chip-text text-xs">{t("shell.backend_non_raggiungibile")}</span>
        </>
      ) : device ? (
        <>
          {" "}
          <div className="device-chip-meters chip-text">
            {vramText && (
              <div className="device-chip-metric">
                <div className="device-chip-metric-row">
                  <span className="device-chip-metric-label mono">{t("shell.vram")}</span>{" "}
                  <span className="device-chip-metric-val mono num">{vramText}</span>
                </div>
                {vram && <Meter label={t("shell.vram_usage")} value={vram.used} max={vram.total} tone={vram.tone} />}
              </div>
            )}
            {vramText && ram && ramText ? " " : null}
            {ram && ramText && (
              <div className="device-chip-metric">
                <div className="device-chip-metric-row">
                  <span className="device-chip-metric-label mono">{t("shell.ram_label")}</span>{" "}
                  <span className="device-chip-metric-val mono num">{ramText}</span>
                </div>
                <Meter label={t("shell.ram_usage")} value={ram.used} max={device.memory_mb} tone={ram.tone} />
              </div>
            )}
          </div>
        </>
      ) : null}
    </>
  );

  if (mode === "simple") {
    return (
      <div className="device-chip is-static" title={t("shell.dispositivo_corrente")}>
        {content}
      </div>
    );
  }
  return (
    <Link
      to="/devices"
      className="device-chip"
      title={t("shell.dispositivo_corrente")}
      aria-label={t("shell.dispositivo_corrente_2", { p: summaryText })}
      onClick={onNavigate}
    >
      {content}
    </Link>
  );
}
