import type { Accelerator, AcceleratorMemory, DeviceProfile, SystemTelemetry } from "../api/types";
import { formatMb, formatNumber } from "./format";

export type MemoryTone = "ok" | "warn" | "crit";

/** Meter tone for a 0..1 usage ratio: amber above 70%, red above 85%. */
export function memoryTone(ratio: number): MemoryTone {
  return ratio > 0.85 ? "crit" : ratio > 0.7 ? "warn" : "ok";
}

/** RAM in use as a ratio and the tone of its meter (amber above 70%, red above 85%). */
export function memoryUsage(d: Pick<DeviceProfile, "memory_mb" | "available_memory_mb">): {
  used: number;
  ratio: number;
  tone: MemoryTone;
} {
  const used = Math.max(0, d.memory_mb - d.available_memory_mb);
  const ratio = d.memory_mb > 0 ? used / d.memory_mb : 0;
  return { used, ratio, tone: memoryTone(ratio) };
}

/** Live VRAM usage for one accelerator when both total and used counters are available. */
export function vramUsage(a: Pick<Accelerator, "memory_mb" | "memory_used_mb">): {
  used: number;
  total: number;
  ratio: number;
  tone: MemoryTone;
} | null {
  if (!a.memory_mb || a.memory_mb <= 0 || a.memory_used_mb === undefined || a.memory_used_mb === null) return null;
  const used = Math.max(0, Math.min(a.memory_used_mb, a.memory_mb));
  const ratio = used / a.memory_mb;
  return { used, total: a.memory_mb, ratio, tone: memoryTone(ratio) };
}

/** Compact used / total pair in the active locale: "19.4 / 24 GB", "26 / 64 GB", "512 MB / 8 GB". */
export function formatMemoryPair(usedMb: number, totalMb: number): string {
  if (totalMb >= 1024) {
    const totalGb = totalMb / 1024;
    const totalStr = formatNumber(totalGb, totalGb >= 10 ? 0 : 1);
    if (usedMb === 0) return `0 / ${totalStr} GB`;
    if (usedMb >= 1024) {
      const usedGb = usedMb / 1024;
      return `${formatNumber(usedGb, 1)} / ${totalStr} GB`;
    }
    return `${formatMb(usedMb)} / ${totalStr} GB`;
  }
  return `${formatNumber(usedMb, 0)} / ${formatNumber(totalMb, 0)} MB`;
}

/** Overlays live `SystemTelemetry` samples onto a static `DeviceProfile`. */
export function mergeTelemetry(device: DeviceProfile, telemetry?: SystemTelemetry): DeviceProfile {
  if (!telemetry || !Array.isArray(telemetry.accelerators)) return device;
  const remaining = new Map<string, AcceleratorMemory[]>();
  for (const sample of telemetry.accelerators) {
    const key = `${sample.kind}\0${sample.name}`;
    const list = remaining.get(key) ?? [];
    list.push(sample);
    remaining.set(key, list);
  }
  return {
    ...device,
    memory_mb:
      typeof telemetry.memory_mb === "number" && telemetry.memory_mb > 0 ? telemetry.memory_mb : device.memory_mb,
    available_memory_mb:
      typeof telemetry.available_memory_mb === "number" ? telemetry.available_memory_mb : device.available_memory_mb,
    accelerators: device.accelerators.map((a) => {
      const key = `${a.kind}\0${a.name}`;
      const sample = remaining.get(key)?.shift();
      if (!sample) return a;
      return {
        ...a,
        memory_mb: sample.memory_mb ?? a.memory_mb,
        memory_used_mb: sample.memory_used_mb,
        memory_free_mb: sample.memory_free_mb,
      };
    }),
  };
}
