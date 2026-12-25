import { Link } from "../../../app/router";
import type { Accelerator, SystemInfo, SystemTelemetry } from "../../../shared/api/types";
import { t, t as tr } from "../../../shared/i18n";
import { formatMb } from "../../../shared/lib/format";
import { formatMemoryPair, mergeTelemetry, vramUsage } from "../../../shared/lib/memory";
import { Chip, Chips, type Column, DataTable, Icon, KeyValue, Led, Meter, Pill } from "../../../shared/ui";
import { budgetRule, memoryUsage, modelBudgetMb, vramMb } from "../model/hardware";

const ACCEL_COLUMNS: Column<Accelerator>[] = [
  {
    key: "kind",
    get header() {
      return tr("devices.tipo");
    },
    nowrap: true,
    render: (a) => <Chip hot>{a.kind}</Chip>,
  },
  {
    key: "name",
    get header() {
      return tr("devices.dispositivo");
    },
    render: (a) => (
      <>
        <div>{a.name}</div>
        {[a.vendor, a.driver, a.details].some(Boolean) && (
          <div className="faint mono text-xs">{[a.vendor, a.driver, a.details].filter(Boolean).join(" · ")}</div>
        )}
      </>
    ),
  },
  {
    key: "mem",
    get header() {
      return tr("devices.memoria");
    },
    className: "num mono",
    nowrap: true,
    render: (a) => {
      const vram = vramUsage(a);
      if (vram) {
        return (
          <div className="dev-vram-cell">
            <span className="mono num text-xs">{formatMemoryPair(vram.used, vram.total)}</span>
            <Meter
              label={tr("devices.vram_in_uso", { kind: a.kind.toUpperCase() })}
              value={vram.used}
              max={vram.total}
              tone={vram.tone}
            />
          </div>
        );
      }
      return a.memory_mb ? formatMb(a.memory_mb) : "—";
    },
  },
];

/** Memory of this device and the share of it that models can use. */
function MemoryBudget({ device: d, live }: { device: SystemInfo["device"]; live?: boolean }) {
  const mem = memoryUsage(d);
  const budget = modelBudgetMb(d);
  return (
    <section className="stack stack-lg" aria-label={t("devices.memoria")}>
      <div className="stack stack-sm">
        <div className="row row-between">
          <div className="row dev-ram-heading">
            <b className="text-sm">{t("devices.ram_in_uso")}</b>
            {live && <span className="dev-live-badge">{t("devices.live")}</span>}
          </div>
          <span className="mono faint num text-xs">
            {t("devices.usati_di", { p: formatMb(mem.used), p2: formatMb(d.memory_mb) })}
          </span>
        </div>
        <Meter label={t("devices.ram_in_uso")} value={mem.used} max={d.memory_mb} tone={mem.tone} />
      </div>
      <div className="stack stack-sm">
        <div className="row row-between">
          <b className="text-sm">{t("devices.budget_per_i_modelli")}</b>
          <span className="mono num text-xs">{formatMb(budget)}</span>
        </div>
        <Meter
          label={t("devices.budget_per_i_modelli")}
          value={budget}
          max={Math.max(d.memory_mb, vramMb(d), budget)}
        />
        <p className="faint text-xs">
          {budgetRule(d)}{" "}
          <Link to="/models/explore?compat=1" className="link-more">
            {t("devices.modelli_che_ci_stanno")} <Icon name="forward" size={13} />
          </Link>
        </p>
      </div>
    </section>
  );
}

/** This device: CPU and paths, memory budget and the accelerators table. */
export function HardwarePanel({
  system,
  telemetry,
  live,
}: {
  system: SystemInfo;
  telemetry?: SystemTelemetry;
  live?: boolean;
}) {
  const d = mergeTelemetry(system.device, telemetry);
  return (
    <div className="panel">
      <div className="panel-head">
        <Icon name="device" />
        <div className="grow">
          <h2>{d.name}</h2>
          <span className="muted text-sm">
            {d.os_version} · {d.arch} · {d.form_factor}
          </span>
        </div>
        <Pill tone="ok">
          <Led tone="ok" small decorative /> {t("devices.questo_device")}
        </Pill>
      </div>
      <div className="panel-body stack stack-lg">
        <KeyValue
          items={[
            ["CPU", tr("devices.core_thread", { brand: d.cpu.brand, cores: d.cpu.cores, threads: d.cpu.threads })],
            [
              tr("devices.istruzioni"),
              <Chips label={t("devices.istruzioni_della_cpu")}>
                {d.cpu.features.map((f) => (
                  <Chip key={f}>{f}</Chip>
                ))}
              </Chips>,
            ],
            [tr("devices.dati"), <span className="mono">{system.data_dir}</span>],
            [tr("devices.workspace"), <span className="mono">{system.workspace_root}</span>],
            system.sandboxed && [tr("devices.versione"), tr("devices.mac_app_store_sandbox_nessun")],
          ]}
        />
        <MemoryBudget device={d} live={live ?? Boolean(telemetry)} />
        <div className="stack stack-sm">
          <h3 className="text-sm">{t("devices.acceleratori")}</h3>
          <DataTable
            label={t("devices.acceleratori")}
            columns={ACCEL_COLUMNS}
            rows={d.accelerators}
            rowKey={(a) => `${a.kind}-${a.name}`}
            empty={t("devices.nessun_acceleratore_rilevato_i_modelli")}
          />
        </div>
      </div>
    </div>
  );
}
