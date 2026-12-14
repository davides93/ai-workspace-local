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

/** Strictest `routing.mode` set by the workspace config layer, if any (`WORKSPACE_TIGHTEN_ONLY`). */
export function workspaceRoutingCeiling(config: ConfigView | undefined): RoutingMode | null {
  const ws = config?.layers.find((l) => l.name === "workspace")?.values["routing.mode"];
  return isRoutingMode(ws) ? ws : null;
}

/** Whether `mode` is forbidden by the workspace config ceiling (looser than the workspace allows). */
export function isRoutingModeBlocked(mode: RoutingMode, ceiling: RoutingMode | null): boolean {
  return ceiling !== null && routingRank(mode) > routingRank(ceiling);
}

/** Effective routing mode for a conversation: applies session override clamped by the workspace ceiling. */
export function effectiveRoutingMode(config: ConfigView | undefined, sessionOverride?: RoutingMode): RoutingMode {
  const workspaceDefault = parseRoutingMode(config?.effective["routing.mode"]);
  const ceiling = workspaceRoutingCeiling(config);
  const chosen = sessionOverride ?? workspaceDefault;
  if (ceiling !== null && routingRank(chosen) > routingRank(ceiling)) {
    return ceiling;
  }
  return chosen;
}

/** Whether `remote-openai` is configured and reachable as a cloud escalation runtime. */
export function isRemoteOpenAiConfigured(runtimes: readonly Pick<RuntimeInfo, "id" | "status">[] | undefined): boolean {
  if (!runtimes) return false;
  const rt = runtimes.find((r) => r.id === "remote-openai");
  return !!rt && (rt.status === "running" || rt.status === "available" || rt.status === "starting");
}

export function routingModeLabel(mode: RoutingMode): string {
  switch (mode) {
    case "local_only": return t("shell.routing_local_only");
    case "hybrid_ask": return t("shell.routing_hybrid_ask");
    case "hybrid_auto": return t("shell.routing_hybrid_auto");
  }
}

export function routingModeHint(mode: RoutingMode): string {
  switch (mode) {
    case "local_only": return t("shell.routing_hint_local_only");
    case "hybrid_ask": return t("shell.routing_hint_hybrid_ask");
    case "hybrid_auto": return t("shell.routing_hint_hybrid_auto");
  }
}

export function routingPillLabel(mode: RoutingMode): string {
  switch (mode) {
    case "local_only": return t("chat.routing_pill_local");
    case "hybrid_ask": return t("chat.routing_pill_ask");
    case "hybrid_auto": return t("chat.routing_pill_auto");
  }
}
