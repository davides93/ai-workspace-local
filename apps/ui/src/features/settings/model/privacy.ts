import type { RuntimeInfo } from "../../../shared/api/types";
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

export function cloudMaskingMode(eff: Effective): CloudMaskingMode {
  const v = eff?.["privacy.cloud_masking_mode"];
  return v === "strict" || v === "off" || v === "mask" ? v : "mask";
}

export function cloudImagePolicy(eff: Effective): CloudImagePolicy {
  const v = eff?.["privacy.cloud_image_policy"];
  return v === "strip" || v === "allow" || v === "block" || v === "ask" ? v : "ask";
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

/** True when a runtime sends prompts off this device (any `remote` runtime, or a `sidecar` with a non-loopback endpoint). */
export function isExternalRuntime(r: RuntimeInfo): boolean {
  const ep = (r.endpoint || (typeof r.settings?.base_url === "string" ? r.settings.base_url : "")).trim();
  if (r.kind === "remote") return !ep || !isLoopbackEndpoint(ep);
  if (r.kind === "sidecar") return Boolean(ep) && !isLoopbackEndpoint(ep);
  return false;
}

/** True when privacy masking is active for `runtime` under `eff`. */
export function isMaskingActiveForRuntime(runtime: RuntimeInfo | undefined, eff: Effective): boolean {
  if (!runtime || !isExternalRuntime(runtime)) return false;
  const override = runtime.settings?.privacy_mode;
  if (override === "off") return false;
  if (override === "mask" || override === "strict") return true;
  if (runtime.id === "aiw-peer") return false;
  return cloudMaskingMode(eff) !== "off";
}

/** Short footer label for the active workspace cloud privacy defaults. */
export function cloudPrivacySummary(eff: Effective): string {
  const mask = cloudMaskingMode(eff);
  const img = cloudImagePolicy(eff);
  const maskLabel =
    mask === "strict"
      ? t("settings.privacy_masking_strict")
      : mask === "off"
        ? t("settings.privacy_masking_off")
        : t("settings.privacy_masking_mask");
  const imgLabel =
    img === "strip"
      ? t("settings.privacy_images_strip")
      : img === "allow"
        ? t("settings.privacy_images_allow")
        : img === "block"
          ? t("settings.privacy_images_block")
          : t("settings.privacy_images_ask");
  return t("chat.composer_privacy_summary", { mask: maskLabel, images: imgLabel });
}

/** The proactive assistant may read the web only at «act_readonly»: «Solo locale» lowers it to «propose». */
const readsTheWeb = (eff: Effective) => eff?.["proactive.level"] === "act_readonly";

/** Remote runtimes and non-loopback sidecars that are enabled or configured with an endpoint and can receive prompts when cloud models are allowed. */
export function configuredRemoteRuntimes(runtimes?: readonly RuntimeInfo[]): RuntimeInfo[] {
  if (!runtimes) return [];
  return runtimes.filter((r) => {
    const ep = (r.endpoint || (typeof r.settings?.base_url === "string" ? r.settings.base_url : "")).trim();
    if (r.kind === "remote") {
      return (
        (r.status === "running" || r.status === "available" || r.status === "starting" || Boolean(ep)) &&
        (!ep || !isLoopbackEndpoint(ep))
      );
    }
    if (r.kind === "sidecar") {
      return Boolean(ep) && !isLoopbackEndpoint(ep);
    }
    return false;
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
