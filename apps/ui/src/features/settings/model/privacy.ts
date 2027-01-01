import type { ConfigView, RuntimeInfo } from "../../../shared/api/types";
import { t } from "../../../shared/i18n";

/** What «Strict offline mode» changes, in the configuration. */
export const LOCAL_ONLY_ON: ReadonlyArray<readonly [key: string, value: unknown]> = [
  ["privacy.allow_cloud_models", false],
  ["search.provider", "off"],
  ["update.auto_check", false],
  ["update.auto_download", false],
  ["routing.mode", "local_only"],
];

/** What switching it off gives back: the defaults of those settings (the level of the proactive assistant is left as it is). */
export const LOCAL_ONLY_OFF: ReadonlyArray<readonly [key: string, value: unknown]> = [
  ["privacy.allow_cloud_models", true],
  ["search.provider", "auto"],
  ["update.auto_check", true],
];

type Effective = Record<string, unknown> | undefined;

export type CloudMaskingMode = "mask" | "strict" | "off";
export type CloudImagePolicy = "ask" | "strip" | "allow" | "block";

/** Strictest to loosest order, matching `WORKSPACE_TIGHTEN_ONLY` in `crates/aiw-core/src/config.rs`. */
export const CLOUD_MASKING_ORDER: readonly CloudMaskingMode[] = ["strict", "mask", "off"] as const;
export const CLOUD_IMAGE_ORDER: readonly CloudImagePolicy[] = ["block", "strip", "ask", "allow"] as const;

export function cloudMaskingMode(eff: Effective): CloudMaskingMode {
  const v = eff?.["privacy.cloud_masking_mode"];
  return v === "strict" || v === "off" || v === "mask" ? v : "mask";
}

export function cloudImagePolicy(eff: Effective): CloudImagePolicy {
  const v = eff?.["privacy.cloud_image_policy"];
  return v === "strip" || v === "allow" || v === "block" || v === "ask" ? v : "ask";
}

/** Strictest `privacy.cloud_masking_mode` set by the workspace layer, if any (`WORKSPACE_TIGHTEN_ONLY`). */
export function workspaceCloudMaskingCeiling(config: ConfigView | undefined): CloudMaskingMode | null {
  const ws = config?.layers.find((l) => l.name === "workspace")?.values["privacy.cloud_masking_mode"];
  return ws === "strict" || ws === "mask" || ws === "off" ? ws : null;
}

/** Whether `mode` is looser than the workspace ceiling for `privacy.cloud_masking_mode`. */
export function isCloudMaskingBlocked(mode: CloudMaskingMode, ceiling: CloudMaskingMode | null): boolean {
  return ceiling !== null && CLOUD_MASKING_ORDER.indexOf(mode) > CLOUD_MASKING_ORDER.indexOf(ceiling);
}

/** Strictest `privacy.cloud_image_policy` set by the workspace layer, if any (`WORKSPACE_TIGHTEN_ONLY`). */
export function workspaceCloudImageCeiling(config: ConfigView | undefined): CloudImagePolicy | null {
  const ws = config?.layers.find((l) => l.name === "workspace")?.values["privacy.cloud_image_policy"];
  return ws === "block" || ws === "strip" || ws === "ask" || ws === "allow" ? ws : null;
}

/** Whether `policy` is looser than the workspace ceiling for `privacy.cloud_image_policy`. */
export function isCloudImagePolicyBlocked(policy: CloudImagePolicy, ceiling: CloudImagePolicy | null): boolean {
  return ceiling !== null && CLOUD_IMAGE_ORDER.indexOf(policy) > CLOUD_IMAGE_ORDER.indexOf(ceiling);
}

export function cloudMaskingLabel(mode: CloudMaskingMode): string {
  return mode === "strict"
    ? t("settings.privacy_masking_strict")
    : mode === "off"
      ? t("settings.privacy_masking_off")
      : t("settings.privacy_masking_mask");
}

export function cloudImageLabel(policy: CloudImagePolicy): string {
  return policy === "strip"
    ? t("settings.privacy_images_strip")
    : policy === "allow"
      ? t("settings.privacy_images_allow")
      : policy === "block"
        ? t("settings.privacy_images_block")
        : t("settings.privacy_images_ask");
}

/** True when `endpoint` targets loopback (`localhost`, `127.0.0.0/8`, `::1`). */
export function isLoopbackEndpoint(endpoint?: string | null): boolean {
  const raw = endpoint?.trim();
  if (!raw) return false;
  try {
    const url = new URL(raw.includes("://") ? raw : `http://${raw}`);
    const host = url.hostname.toLowerCase().replace(/^\[|\]$/g, "");
    if (host === "localhost" || host.endsWith(".localhost") || host === "::1") return true;
    const parts = host.split(".");
    if (parts.length === 4 && parts[0] === "127" && parts.every((p) => /^\d+$/.test(p) && Number(p) <= 255)) {
      return true;
    }
    return false;
  } catch {
    return false;
  }
}

const endpointOf = (r: RuntimeInfo): string =>
  (r.endpoint || (typeof r.settings?.base_url === "string" ? r.settings.base_url : "")).trim();

/**
 * True when a runtime sends prompts off this device, as the engine says it (`is_external`). A paired device
 * always does: a loopback address there is a tunnel. Without the field: any `remote` runtime, or a `sidecar`,
 * with a non-loopback endpoint.
 */
export function isExternalRuntime(r: RuntimeInfo): boolean {
  if (r.id === "aiw-peer") return true;
  if (typeof r.is_external === "boolean") return r.is_external;
  const ep = endpointOf(r);
  if (r.kind === "remote") return !ep || !isLoopbackEndpoint(ep);
  if (r.kind === "sidecar") return Boolean(ep) && !isLoopbackEndpoint(ep);
  return false;
}

/**
 * True when privacy masking is active for `runtime`, as the engine resolves it (`cloud_masking`). `settings`
 * also holds defaults nobody chose, so without the field masking is promised only when nothing turns it off.
 */
export function isMaskingActiveForRuntime(runtime: RuntimeInfo | undefined, eff: Effective): boolean {
  if (!runtime || !isExternalRuntime(runtime)) return false;
  if (runtime.cloud_masking) return runtime.cloud_masking === "mask" || runtime.cloud_masking === "strict";
  return runtime.id !== "aiw-peer" && runtime.settings?.privacy_mode !== "off" && cloudMaskingMode(eff) !== "off";
}

/** Short footer label for the active workspace cloud privacy defaults. */
export function cloudPrivacySummary(eff: Effective): string {
  return t("chat.composer_privacy_summary", {
    mask: cloudMaskingLabel(cloudMaskingMode(eff)),
    images: cloudImageLabel(cloudImagePolicy(eff)),
  });
}

/** The proactive assistant may read the web only at «act_readonly»: «Solo locale» lowers it to «propose». */
const readsTheWeb = (eff: Effective) => eff?.["proactive.level"] === "act_readonly";

/** Remote runtimes and non-loopback sidecars that are enabled or configured with an endpoint and can receive prompts when cloud models are allowed. */
export function configuredRemoteRuntimes(runtimes?: readonly RuntimeInfo[]): RuntimeInfo[] {
  if (!runtimes) return [];
  return runtimes.filter((r) => {
    if (!isExternalRuntime(r)) return false;
    return r.kind !== "remote" || ["running", "available", "starting"].includes(r.status) || endpointOf(r) !== "";
  });
}

/** True when remote cloud models are blocked, web search is off, updates are not checked or downloaded by themselves and the proactive assistant does not read the web. */
export function isLocalOnly(eff: Effective): boolean {
  if (!eff) return false;
  return (
    eff["privacy.allow_cloud_models"] === false &&
    eff["search.provider"] === "off" &&
    eff["update.auto_check"] === false &&
    eff["update.auto_download"] !== true &&
    !readsTheWeb(eff)
  );
}

/** The writes that turn «Solo locale» on (`on`) or off, given the configuration as it is now. */
export function localOnlyWrites(on: boolean, eff: Effective): Array<readonly [string, unknown]> {
  if (!on) return [...LOCAL_ONLY_OFF];
  const writes = [...LOCAL_ONLY_ON];
  if (readsTheWeb(eff)) writes.push(["proactive.level", "propose"]);
  return writes;
}

export interface PrivacyLine {
  id: string;
  text: string;
  leaves: boolean;
}

/** One line per thing that can leave the device, as the configuration stands. `leaves` says whether something is sent out. */
export function privacyLines(eff: Effective, runtimes?: readonly RuntimeInfo[]): PrivacyLine[] {
  const allowCloud = eff?.["privacy.allow_cloud_models"] !== false;
  const remote = configuredRemoteRuntimes(runtimes);
  const data: PrivacyLine =
    allowCloud && remote.length > 0
      ? {
          id: "data",
          text: t("settings.privacy_dati_cloud", { runtimes: remote.map((r) => r.name || r.id).join(", ") }),
          leaves: true,
        }
      : { id: "data", text: t("settings.privacy_dati_locali"), leaves: false };
  const provider = String(eff?.["search.provider"] ?? "auto");
  const search: PrivacyLine =
    provider === "off"
      ? { id: "search", text: t("settings.privacy_ricerca_spenta"), leaves: false }
      : { id: "search", text: t("settings.privacy_ricerca_attiva"), leaves: true };
  const updates: PrivacyLine =
    eff?.["update.auto_check"] === false
      ? { id: "updates", text: t("settings.privacy_aggiornamenti_spenti"), leaves: false }
      : { id: "updates", text: t("settings.privacy_aggiornamenti_attivi"), leaves: true };
  const web: PrivacyLine = readsTheWeb(eff)
    ? { id: "proactive", text: t("settings.privacy_proattivo_web"), leaves: true }
    : { id: "proactive", text: t("settings.privacy_proattivo_locale"), leaves: false };
  return [data, search, updates, web];
}
