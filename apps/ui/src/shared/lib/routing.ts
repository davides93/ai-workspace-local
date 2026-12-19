import type { ConfigView, RoutingMode, RuntimeInfo } from "../api/types";
import { t } from "../i18n";

export const ROUTING_MODES: readonly RoutingMode[] = ["local_only", "hybrid_ask", "hybrid_auto"] as const;

export function isRoutingMode(v: unknown): v is RoutingMode {
  return v === "local_only" || v === "hybrid_ask" || v === "hybrid_auto";
}

export function parseRoutingMode(v: unknown): RoutingMode {
  return isRoutingMode(v) ? v : "local_only";
}

export function routingRank(mode: RoutingMode): number {
  return ROUTING_MODES.indexOf(mode);
}

/** Whether `privacy.allow_cloud_models` is explicitly `false` (Solo locale / Local only privacy mode). */
export function isCloudModelsBlocked(config: ConfigView | undefined): boolean {
  return config?.effective["privacy.allow_cloud_models"] === false;
}

/** Strictest `routing.mode` set by the workspace config layer, if any (`WORKSPACE_TIGHTEN_ONLY`). */
export function workspaceRoutingCeiling(config: ConfigView | undefined): RoutingMode | null {
  const ws = config?.layers.find((l) => l.name === "workspace")?.values["routing.mode"];
  return isRoutingMode(ws) ? ws : null;
}

/** Effective ceiling for global/shell routing controls: `local_only` when `privacy.allow_cloud_models` is false, else workspace ceiling. */
export function effectiveRoutingCeiling(config: ConfigView | undefined): RoutingMode | null {
  if (isCloudModelsBlocked(config)) return "local_only";
  return workspaceRoutingCeiling(config);
}

/** Whether `mode` is forbidden by the workspace config ceiling (looser than the workspace allows). */
export function isRoutingModeBlocked(mode: RoutingMode, ceiling: RoutingMode | null): boolean {
  return ceiling !== null && routingRank(mode) > routingRank(ceiling);
}

/**
 * Ceiling for the per-chat routing control. A chat can only tighten the effective mode.
 * A workspace value looser than that effective mode does not raise the ceiling: the raw
 * workspace key is not a permission to go wider than what the engine will actually allow.
 * When `privacy.allow_cloud_models === false`, cloud escalation is blocked (`local_only`).
 * `null` means every mode is allowed (`hybrid_auto`).
 */
export function chatRoutingCeiling(config: ConfigView | undefined): RoutingMode | null {
  if (isCloudModelsBlocked(config)) return "local_only";
  const effective = parseRoutingMode(config?.effective["routing.mode"]);
  const ws = workspaceRoutingCeiling(config);
  const cap = ws !== null && routingRank(ws) < routingRank(effective) ? ws : effective;
  return cap === "hybrid_auto" ? null : cap;
}

/** Effective routing mode for a conversation. A per-chat override can only tighten the effective
 * mode (global, then workspace): it never loosens `local_only` or `privacy.allow_cloud_models === false`. */
export function effectiveRoutingMode(config: ConfigView | undefined, sessionOverride?: RoutingMode): RoutingMode {
  if (isCloudModelsBlocked(config)) return "local_only";
  const base = parseRoutingMode(config?.effective["routing.mode"]);
  const chosen = sessionOverride ?? base;
  return routingRank(chosen) > routingRank(base) ? base : chosen;
}

/** Whether `remote-openai` is configured and reachable as a cloud escalation runtime. */
export function isRemoteOpenAiConfigured(runtimes: readonly Pick<RuntimeInfo, "id" | "status">[] | undefined): boolean {
  if (!runtimes) return false;
  const rt = runtimes.find((r) => r.id === "remote-openai");
  return !!rt && (rt.status === "running" || rt.status === "available" || rt.status === "starting");
}

export function routingModeLabel(mode: RoutingMode): string {
  switch (mode) {
    case "local_only":
      return t("shell.routing_local_only");
    case "hybrid_ask":
      return t("shell.routing_hybrid_ask");
    case "hybrid_auto":
      return t("shell.routing_hybrid_auto");
  }
}

export function routingModeHint(mode: RoutingMode): string {
  switch (mode) {
    case "local_only":
      return t("shell.routing_hint_local_only");
    case "hybrid_ask":
      return t("shell.routing_hint_hybrid_ask");
    case "hybrid_auto":
      return t("shell.routing_hint_hybrid_auto");
  }
}

export function routingPillLabel(mode: RoutingMode): string {
  switch (mode) {
    case "local_only":
      return t("chat.routing_pill_local");
    case "hybrid_ask":
      return t("chat.routing_pill_ask");
    case "hybrid_auto":
      return t("chat.routing_pill_auto");
  }
}
