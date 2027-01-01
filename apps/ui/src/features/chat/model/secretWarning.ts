import type { InferenceProfile, RuntimeInfo } from "../../../shared/api/types";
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

/**
 * Computes pre-send `SecretWarning` props across the primary profile and any selected compare
 * profiles (`compareProfileIds`).
 *
 * - When any selected profile targets an external runtime, `remote` is `true` and `maskingActive`
 *   is `true` only when every external profile in the compare set has active masking (worst-case).
 * - Otherwise falls back to single-profile hybrid/local routing semantics.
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

  const hybridMaskingActive = () => {
    const remotes = configuredRemoteRuntimes(runtimes);
    if (remotes.length > 0) return remotes.every((r) => isMaskingActiveForRuntime(r, effectiveConfig));
    return cloudMaskingMode(effectiveConfig) !== "off";
  };

  if (compareProfileIds.length === 0) {
    const remote = !!activeRuntime && isExternalRuntime(activeRuntime);
    const hybrid = !remote && effectiveChatRouting !== "local_only";
    const maskingActive = remote
      ? isMaskingActiveForRuntime(activeRuntime, effectiveConfig)
      : hybrid
        ? hybridMaskingActive()
        : false;
    return { remote, hybrid, maskingActive };
  }

  const seenProfileIds = new Set<string>([primaryProfile.id]);
  const externalRuntimes: RuntimeInfo[] = [];
  if (activeRuntime && isExternalRuntime(activeRuntime)) {
    externalRuntimes.push(activeRuntime);
  }
  for (const id of compareProfileIds) {
    if (seenProfileIds.has(id)) continue;
    seenProfileIds.add(id);
    const p = profiles?.find((prof) => prof.id === id);
    if (!p || p.runtime_id === "auto") continue;
    const rt = runtimes?.find((r) => r.id === p.runtime_id);
    if (rt && isExternalRuntime(rt)) {
      externalRuntimes.push(rt);
    }
  }

  if (externalRuntimes.length > 0) {
    return {
      remote: true,
      hybrid: false,
      maskingActive: externalRuntimes.every((r) => isMaskingActiveForRuntime(r, effectiveConfig)),
    };
  }

  const hybrid = effectiveChatRouting !== "local_only";
  return {
    remote: false,
    hybrid,
    maskingActive: hybrid ? hybridMaskingActive() : false,
  };
}
