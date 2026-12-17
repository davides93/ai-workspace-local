import { describe, expect, it } from "vitest";
import type { ConfigView, RuntimeInfo } from "../api/types";
import {
  chatRoutingCeiling,
  effectiveRoutingCeiling,
  effectiveRoutingMode,
  isCloudModelsBlocked,
  isRemoteOpenAiConfigured,
  isRoutingModeBlocked,
  workspaceRoutingCeiling,
} from "./routing";

function makeConfig(effectiveMode: string, workspaceMode?: string, allowCloud?: boolean): ConfigView {
  const effective: Record<string, unknown> = { "routing.mode": workspaceMode ?? effectiveMode };
  if (allowCloud !== undefined) effective["privacy.allow_cloud_models"] = allowCloud;
  return {
    layers: [
      { name: "defaults", values: { "routing.mode": "local_only" } },
      { name: "global", values: { "routing.mode": effectiveMode } },
      { name: "device", values: {} },
      { name: "workspace", values: workspaceMode ? { "routing.mode": workspaceMode } : {} },
    ],
    effective,
    schema: { type: "object", properties: {} },
  };
}

describe("routing helpers", () => {
  it("reads workspace tightening ceiling and blocks looser choices", () => {
    const restricted = makeConfig("hybrid_auto", "local_only");
    const ceiling = workspaceRoutingCeiling(restricted);
    expect(ceiling).toBe("local_only");
    expect(isRoutingModeBlocked("local_only", ceiling)).toBe(false);
    expect(isRoutingModeBlocked("hybrid_ask", ceiling)).toBe(true);
    expect(isRoutingModeBlocked("hybrid_auto", ceiling)).toBe(true);
  });

  it("applies session override while clamping against workspace ceiling", () => {
    const open = makeConfig("hybrid_auto");
    expect(effectiveRoutingMode(open, undefined)).toBe("hybrid_auto");
    expect(effectiveRoutingMode(open, "local_only")).toBe("local_only");
    expect(effectiveRoutingMode(open, "hybrid_ask")).toBe("hybrid_ask");

    const askCap = makeConfig("hybrid_auto", "hybrid_ask");
    expect(effectiveRoutingMode(askCap, "hybrid_auto")).toBe("hybrid_ask");
    expect(effectiveRoutingMode(askCap, "local_only")).toBe("local_only");

    const local = makeConfig("local_only");
    expect(effectiveRoutingMode(local, "hybrid_auto")).toBe("local_only");
    expect(effectiveRoutingMode(local, "hybrid_ask")).toBe("local_only");
  });

  it("does not let a looser workspace value raise the per-chat ceiling", () => {
    const local = makeConfig("local_only");
    const workspace = local.layers.find((l) => l.name === "workspace");
    if (workspace) workspace.values["routing.mode"] = "hybrid_auto";
    expect(local.effective["routing.mode"]).toBe("local_only");
    expect(chatRoutingCeiling(local)).toBe("local_only");
    expect(isRoutingModeBlocked("hybrid_ask", chatRoutingCeiling(local))).toBe(true);
    expect(isRoutingModeBlocked("hybrid_auto", chatRoutingCeiling(local))).toBe(true);
    expect(chatRoutingCeiling(makeConfig("hybrid_auto"))).toBeNull();
    expect(chatRoutingCeiling(makeConfig("hybrid_auto", "hybrid_ask"))).toBe("hybrid_ask");
  });

  it("clamps ceiling and effective mode to local_only when privacy.allow_cloud_models is false", () => {
    const blocked = makeConfig("hybrid_auto");
    blocked.effective["privacy.allow_cloud_models"] = false;
    expect(chatRoutingCeiling(blocked)).toBe("local_only");
    expect(isRoutingModeBlocked("hybrid_ask", chatRoutingCeiling(blocked))).toBe(true);
    expect(isRoutingModeBlocked("hybrid_auto", chatRoutingCeiling(blocked))).toBe(true);
    expect(effectiveRoutingMode(blocked, undefined)).toBe("local_only");
    expect(effectiveRoutingMode(blocked, "hybrid_ask")).toBe("local_only");
    expect(effectiveRoutingMode(blocked, "hybrid_auto")).toBe("local_only");
  });

  it("detects whether remote-openai is configured and reachable", () => {
    const rt = (status: RuntimeInfo["status"]) => ({ id: "remote-openai", status });
    expect(isRemoteOpenAiConfigured([])).toBe(false);
    expect(isRemoteOpenAiConfigured([rt("stopped")])).toBe(false);
    expect(isRemoteOpenAiConfigured([rt("available")])).toBe(true);
    expect(isRemoteOpenAiConfigured([rt("running")])).toBe(true);
  });

  it("clamps effective ceiling and mode to local_only when privacy.allow_cloud_models is false", () => {
    const locked = makeConfig("hybrid_auto", undefined, false);
    expect(isCloudModelsBlocked(locked)).toBe(true);
    expect(effectiveRoutingCeiling(locked)).toBe("local_only");
    expect(chatRoutingCeiling(locked)).toBe("local_only");
    expect(effectiveRoutingMode(locked, undefined)).toBe("local_only");
    expect(effectiveRoutingMode(locked, "hybrid_auto")).toBe("local_only");
    expect(effectiveRoutingMode(locked, "hybrid_ask")).toBe("local_only");
    expect(isRoutingModeBlocked("local_only", effectiveRoutingCeiling(locked))).toBe(false);
    expect(isRoutingModeBlocked("hybrid_ask", effectiveRoutingCeiling(locked))).toBe(true);
    expect(isRoutingModeBlocked("hybrid_auto", effectiveRoutingCeiling(locked))).toBe(true);

    // Restoring privacy.allow_cloud_models = true unlocks the saved hybrid_auto preference.
    const unlocked = makeConfig("hybrid_auto", undefined, true);
    expect(isCloudModelsBlocked(unlocked)).toBe(false);
    expect(effectiveRoutingCeiling(unlocked)).toBeNull();
    expect(chatRoutingCeiling(unlocked)).toBeNull();
    expect(effectiveRoutingMode(unlocked, undefined)).toBe("hybrid_auto");
    expect(effectiveRoutingMode(unlocked, "hybrid_ask")).toBe("hybrid_ask");
  });
});
