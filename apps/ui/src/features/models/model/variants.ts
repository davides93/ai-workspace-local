import type { DownloadProgress, LocalModel, ModelVariant, RemoteFile, RuntimeCompat } from "../../../shared/api/types";
import { t } from "../../../shared/i18n";
import { isActiveJob } from "./downloads";
/**
 * Recommended variant first, then the rest from the smallest to the largest download
 * (which is also the order of quality for quantizations). Never mutates its input.
 */
export function sortVariants(variants: ModelVariant[]): ModelVariant[] {
  return variants
    .map((v, i) => ({ v, i }))
    .sort((a, b) => Number(b.v.recommended) - Number(a.v.recommended) || a.v.size_bytes - b.v.size_bytes || a.i - b.i)
    .map((x) => x.v);
}

export interface VariantGroup {
  format: string;
  variants: ModelVariant[];
}

/**
 * Variants grouped by format. The group that holds the recommended variant comes first, the others
 * keep the order in which the provider listed them; inside a group see `sortVariants`.
 */
export function groupVariants(variants: ModelVariant[]): VariantGroup[] {
  const order: string[] = [];
  const by = new Map<string, ModelVariant[]>();
  for (const v of variants) {
    if (!by.has(v.format)) {
      by.set(v.format, []);
      order.push(v.format);
    }
    by.get(v.format)!.push(v);
  }
  const groups = order.map((format) => ({ format, variants: sortVariants(by.get(format)!) }));
  return groups
    .map((g, i) => ({ g, i }))
    .sort(
      (a, b) =>
        Number(b.g.variants.some((v) => v.recommended)) - Number(a.g.variants.some((v) => v.recommended)) || a.i - b.i,
    )
    .map((x) => x.g);
}

/** Optionally hides the variants that cannot run on this device (the installed and recommended ones always stay). */
export function visibleVariants(variants: ModelVariant[], fitOnly: boolean): ModelVariant[] {
  if (!fitOnly) return variants;
  return variants.filter((v) => v.fit !== "no" || v.recommended || v.installed);
}

export interface FileSummary {
  count: number;
  weights: number;
  hasMmproj: boolean;
}

export function summarizeFiles(files: RemoteFile[]): FileSummary {
  return {
    count: files.length,
    weights: files.filter((f) => f.role === "weights").length,
    hasMmproj: files.some((f) => f.role === "mmproj"),
  };
}

/** "1 file", "3 file", "2 file, con mmproj" — the projector of a vision model counts as a file. */
export function fileCountLabel(files: RemoteFile[]): string {
  const s = summarizeFiles(files);
  if (s.count === 0) return t("models.nessun_file");
  return t(s.hasMmproj ? "models.n_files_mmproj" : "models.n_files", { n: s.count });
}

export const FILE_ROLE_LABEL: Record<RemoteFile["role"], string> = {
  weights: "pesi",
  mmproj: "mmproj",
  config: "config",
  tokenizer: "tokenizer",
  other: "altro",
};

export interface RuntimeSplit {
  available: RuntimeCompat[];
  unavailable: RuntimeCompat[];
}

/** Splits the compatible runtimes into the ones ready on this device and the ones that are not (with their reason). */
export function splitRuntimes(runtimes: RuntimeCompat[]): RuntimeSplit {
  return {
    available: runtimes.filter((r) => r.available),
    unavailable: runtimes.filter((r) => !r.available),
  };
}

/**
 * The runtimes of a group of variants when every variant lists exactly the same ones with the same
 * availability: the drawer then says it once above the list instead of repeating it on every row.
 */
export function sharedRuntimes(variants: ModelVariant[]): RuntimeCompat[] | null {
  if (variants.length < 2) return null;
  const key = (v: ModelVariant) =>
    v.runtimes
      .map((r) => `${r.id}:${r.available ? 1 : 0}`)
      .sort()
      .join("|");
  const first = key(variants[0]);
  return variants.every((v) => key(v) === first) ? variants[0].runtimes : null;
}

/** The active job downloading `(provider, model, variant)`, if any; the job of the recommended variant may carry an empty `variant`. */
export function findJob(
  jobs: DownloadProgress[],
  ref: { provider: string; model: string; variant: string },
): DownloadProgress | undefined {
  return jobs.find(
    (d) =>
      isActiveJob(d) &&
      d.provider === ref.provider &&
      d.model_ref === ref.model &&
      (d.variant === ref.variant || d.variant === ""),
  );
}

function fileNameOf(path: string | undefined): string | null {
  if (!path) return null;
  const name = path.split(/[\\/]/).pop();
  return name ? name.toLowerCase() : null;
}

/** Matches an installed remote variant `(provider, model, variant)` to its corresponding `LocalModel`. */
export function findInstalledVariant(
  models: LocalModel[],
  ref: { provider: string; model: string; variant: Pick<ModelVariant, "id" | "format" | "quant" | "files"> },
): LocalModel | undefined {
  const provider = ref.provider.toLowerCase();
  const model = ref.model.toLowerCase();
  const variantId = ref.variant.id.toLowerCase();
  const targetBase = `${provider}:${model}`;

  // 1. Exact sidecar source (`provider:model[@rev]#variant`) recorded by AIW downloads.
  const bySourceExact = models.find((m) => {
    if (!m.source) return false;
    const hash = m.source.lastIndexOf("#");
    if (hash < 0) return false;
    const srcVariant = m.source.slice(hash + 1).toLowerCase();
    const srcBase = m.source.slice(0, hash).split("@")[0].toLowerCase();
    return srcBase === targetBase && srcVariant === variantId;
  });
  if (bySourceExact) return bySourceExact;

  // 2. Weights file basename match (single-file GGUF / manual installs; skip generic Ollama `model.gguf`).
  const wantedFiles = new Set(
    ref.variant.files
      .filter((f) => f.role === "weights")
      .map((f) => fileNameOf(f.path))
      .filter((n): n is string => !!n && n !== "model.gguf"),
  );
  if (wantedFiles.size > 0) {
    const byFile = models.find((m) => {
      const name = fileNameOf(m.path);
      return !!name && wantedFiles.has(name);
    });
    if (byFile) return byFile;
  }

  // 3. Ollama tag match (`model:variant` or `ollama:model:variant`).
  if (provider === "ollama") {
    const tag = variantId === "latest" ? model : `${model}:${variantId}`;
    const byOllama = models.find((m) => {
      const id = m.id.toLowerCase();
      return id === tag || id === `ollama:${tag}`;
    });
    if (byOllama) return byOllama;
  }

  // 4. Fallback for sources without `#variant` (e.g. demo/mock installs).
  return models.find((m) => {
    if (!m.source || m.source.includes("#")) return false;
    const srcBase = m.source.split("@")[0].toLowerCase();
    if (srcBase !== targetBase) return false;
    if (ref.variant.quant && m.quant) return m.quant.toLowerCase() === ref.variant.quant.toLowerCase();
    return m.id.toLowerCase().endsWith(`-${variantId}`) || (variantId === "repo" && m.format === ref.variant.format);
  });
}
