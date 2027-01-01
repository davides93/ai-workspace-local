import type { InferenceProfile, RuntimeInfo } from "../../../shared/api/types";
import { isAutoProfile } from "../../models/model/adviser";
import {
  cloudMaskingMode,
  configuredRemoteRuntimes,
  isExternalRuntime,
  isMaskingActiveForRuntime,
} from "../../settings/model/privacy";

export interface SecretWarningState {
  remote: boolean;
  hybrid: boolean;
  maskingActive: boolean;
}

/** Where the text of one profile can end up outside this device. */
interface Destinations {
  /** The runtime the profile itself targets, when it is external. */
  own?: RuntimeInfo;
  /** Runtimes the engine may turn to instead: the fallback of the profile and, in hybrid routing, any configured one. */
  others: RuntimeInfo[];
  /** A profile, a runtime or a setting that is not known (also because it is still loading): nothing can be promised. */
  uncertain: boolean;
}

/**
 * Computes pre-send `SecretWarning` props across the primary profile and any selected compare
 * profiles (`compareProfileIds`).
 *
 * - `remote` is `true` when a selected profile targets an external runtime.
 * - `maskingActive` is `true` only when every runtime the text can reach has active masking: the
 *   selected ones and, unless routing is `local_only`, their fallbacks and the escalations of local
 *   and automatic profiles. A destination that cannot be resolved counts as not masked.
 */
export function resolveSecretWarningState(opts: {
  primaryProfile: InferenceProfile | null | undefined;
  activeRuntime: RuntimeInfo | undefined;
  compareProfileIds: readonly string[];
  profiles: readonly InferenceProfile[] | undefined;
  runtimes: readonly RuntimeInfo[] | undefined;
  effectiveChatRouting: "local_only" | "hybrid_ask" | "hybrid_auto";
  effectiveConfig: Record<string, unknown> | undefined;
}): SecretWarningState {
  const {
    primaryProfile,
    activeRuntime,
    compareProfileIds,
    profiles,
    runtimes,
    effectiveChatRouting,
    effectiveConfig,
  } = opts;
  if (!primaryProfile) {
    return { remote: false, hybrid: false, maskingActive: false };
  }

  const hybridRouting = effectiveChatRouting !== "local_only";
  const findProfile = (id: string) => profiles?.find((p) => p.id === id);
  const findRuntime = (id: string) => runtimes?.find((r) => r.id === id);

  const destinationsOf = (profile: InferenceProfile, runtime: RuntimeInfo | undefined): Destinations => {
    // The chat shows an automatic choice with the runtime it would pick now: the engine can still pick another.
    const auto = profile.runtime_id === "auto" || isAutoProfile(profile.id);
    const own = runtime && isExternalRuntime(runtime) ? runtime : undefined;
    const unresolved = !runtime && profile.runtime_id !== "auto";
    const found: Destinations = { own, others: [], uncertain: !runtimes || !effectiveConfig || unresolved };
    if (!hybridRouting) return found;
    // Only a profile that names an external runtime stays there: the others can escalate to any configured one.
    if (auto || !own || own.id !== profile.runtime_id) found.others.push(...configuredRemoteRuntimes(runtimes));
    const explicit = profile.params.fallback_profile_id?.trim();
    const configured = effectiveConfig?.["routing.cloud_fallback_profile"];
    const fallbackId = explicit || (auto && typeof configured === "string" ? configured.trim() : "");
    // The engine ignores these two as a fallback.
    if (!fallbackId || fallbackId === profile.id || fallbackId.startsWith("auto:")) return found;
    const fallback = findProfile(fallbackId);
    if (fallback?.runtime_id === "auto") return found;
    const target = fallback && findRuntime(fallback.runtime_id);
    if (!target) found.uncertain = true;
    else if (isExternalRuntime(target)) found.others.push(target);
    return found;
  };

  const selected = [destinationsOf(primaryProfile, activeRuntime)];
  for (const id of new Set(compareProfileIds)) {
    if (id === primaryProfile.id) continue;
    const profile = findProfile(id);
    selected.push(profile ? destinationsOf(profile, findRuntime(profile.runtime_id)) : { others: [], uncertain: true });
  }

  const remote = selected.some((d) => d.own);
  const hybrid = !remote && hybridRouting;
  const reachable = selected.flatMap((d) => (d.own ? [d.own, ...d.others] : d.others));
  const masked =
    reachable.length > 0
      ? reachable.every((r) => isMaskingActiveForRuntime(r, effectiveConfig))
      : cloudMaskingMode(effectiveConfig) !== "off";
  return { remote, hybrid, maskingActive: (remote || hybrid) && masked && !selected.some((d) => d.uncertain) };
}
