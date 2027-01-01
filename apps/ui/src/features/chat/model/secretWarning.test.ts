import { describe, expect, it } from "vitest";
import type { InferenceProfile, RuntimeInfo } from "../../../shared/api/types";
import { resolveSecretWarningState } from "./secretWarning";

const BASE_PARAMS = { temperature: 0.7, max_tokens: 2048, context: 8192 };

function makeRuntime(partial: Pick<RuntimeInfo, "id" | "name" | "kind"> & Partial<RuntimeInfo>): RuntimeInfo {
  return {
    description: "",
    platforms: [],
    accelerators: [],
    formats: [],
    api: "openai",
    capabilities: [],
    status: "running",
    loaded_models: [],
    settings_schema: { type: "object", properties: {} },
    settings: {},
    ...partial,
  };
}

const LOCAL_RT: RuntimeInfo = makeRuntime({
  id: "llama-embedded",
  name: "Local",
  kind: "embedded",
});

const OPENAI_RT: RuntimeInfo = makeRuntime({
  id: "remote-openai",
  name: "OpenAI",
  kind: "remote",
});

const PEER_UNMASKED_RT: RuntimeInfo = makeRuntime({
  id: "aiw-peer",
  name: "LAN Peer",
  kind: "remote",
  endpoint: "https://peer.lan:9400",
  settings: { privacy_mode: "off" },
});

const PROFILES: InferenceProfile[] = [
  { id: "p-local", name: "Local", runtime_id: "llama-embedded", model: "qwen2.5-7b", params: BASE_PARAMS },
  { id: "p-openai", name: "OpenAI", runtime_id: "remote-openai", model: "gpt-4o", params: BASE_PARAMS },
  { id: "p-peer", name: "LAN Peer", runtime_id: "aiw-peer", model: "qwen-peer", params: BASE_PARAMS },
];

const RUNTIMES: RuntimeInfo[] = [LOCAL_RT, OPENAI_RT, PEER_UNMASKED_RT];

describe("resolveSecretWarningState", () => {
  it("keeps single-profile local-only semantics when no compare profiles are selected", () => {
    expect(
      resolveSecretWarningState({
        primaryProfile: PROFILES[0],
        activeRuntime: LOCAL_RT,
        compareProfileIds: [],
        profiles: PROFILES,
        runtimes: RUNTIMES,
        effectiveChatRouting: "local_only",
        effectiveConfig: { "privacy.cloud_masking_mode": "mask" },
      }),
    ).toEqual({ remote: false, hybrid: false, maskingActive: false });
  });

  it("marks remote=true and maskingActive=true when comparing a local primary with a masked cloud profile", () => {
    expect(
      resolveSecretWarningState({
        primaryProfile: PROFILES[0],
        activeRuntime: LOCAL_RT,
        compareProfileIds: ["p-openai"],
        profiles: PROFILES,
        runtimes: RUNTIMES,
        effectiveChatRouting: "local_only",
        effectiveConfig: { "privacy.cloud_masking_mode": "mask" },
      }),
    ).toEqual({ remote: true, hybrid: false, maskingActive: true });
  });

  it("marks remote=true and maskingActive=false when any external compare profile has privacy_mode=off", () => {
    // Primary local + masked OpenAI + unmasked aiw-peer => worst-case maskingActive=false.
    expect(
      resolveSecretWarningState({
        primaryProfile: PROFILES[0],
        activeRuntime: LOCAL_RT,
        compareProfileIds: ["p-openai", "p-peer"],
        profiles: PROFILES,
        runtimes: RUNTIMES,
        effectiveChatRouting: "hybrid_ask",
        effectiveConfig: { "privacy.cloud_masking_mode": "mask" },
      }),
    ).toEqual({ remote: true, hybrid: false, maskingActive: false });
  });

  it("marks remote=true and maskingActive=false when primary is masked cloud and compare includes an unmasked peer", () => {
    expect(
      resolveSecretWarningState({
        primaryProfile: PROFILES[1],
        activeRuntime: OPENAI_RT,
        compareProfileIds: ["p-peer"],
        profiles: PROFILES,
        runtimes: RUNTIMES,
        effectiveChatRouting: "hybrid_ask",
        effectiveConfig: { "privacy.cloud_masking_mode": "mask" },
      }),
    ).toEqual({ remote: true, hybrid: false, maskingActive: false });
  });

  it("returns inactive state when primaryProfile is missing", () => {
    expect(
      resolveSecretWarningState({
        primaryProfile: null,
        activeRuntime: undefined,
        compareProfileIds: ["p-openai"],
        profiles: PROFILES,
        runtimes: RUNTIMES,
        effectiveChatRouting: "hybrid_ask",
        effectiveConfig: {},
      }),
    ).toEqual({ remote: false, hybrid: false, maskingActive: false });
  });

  describe("destinations the engine can turn to by itself", () => {
    const MASK = { "privacy.cloud_masking_mode": "mask" };
    const withFallback = (fallback_profile_id: string): InferenceProfile => ({
      ...PROFILES[0],
      params: { ...BASE_PARAMS, fallback_profile_id },
    });
    const resolve = (
      opts: Partial<Parameters<typeof resolveSecretWarningState>[0]> & { primaryProfile: InferenceProfile },
    ) =>
      resolveSecretWarningState({
        activeRuntime: LOCAL_RT,
        compareProfileIds: [],
        profiles: PROFILES,
        runtimes: RUNTIMES,
        effectiveChatRouting: "hybrid_auto",
        effectiveConfig: MASK,
        ...opts,
      });

    it("does not promise masking when the local profile falls back to an unmasked runtime", () => {
      const primaryProfile = withFallback("p-peer");
      const compare = { primaryProfile, compareProfileIds: ["p-openai"] };
      expect(resolve(compare)).toEqual({ remote: true, hybrid: false, maskingActive: false });
      // In `local_only` the engine never takes the fallback.
      expect(resolve({ ...compare, effectiveChatRouting: "local_only" })).toEqual({
        remote: true,
        hybrid: false,
        maskingActive: true,
      });
    });

    it("counts the fallback of a compare profile and of a cloud profile alone", () => {
      const cloud: InferenceProfile = { ...PROFILES[1], params: { ...BASE_PARAMS, fallback_profile_id: " p-peer " } };
      const alone = { primaryProfile: cloud, activeRuntime: OPENAI_RT };
      expect(resolve(alone).maskingActive).toBe(false);
      expect(resolve({ ...alone, primaryProfile: PROFILES[1] }).maskingActive).toBe(true);
      const profiles = [PROFILES[0], cloud, PROFILES[2]];
      const runtimes = [LOCAL_RT, OPENAI_RT, { ...PEER_UNMASKED_RT, cloud_masking: "mask" as const }];
      const compare = { primaryProfile: PROFILES[0], compareProfileIds: ["p-openai"], profiles };
      expect(resolve(compare).maskingActive).toBe(false);
      expect(resolve({ ...compare, runtimes }).maskingActive).toBe(true);
    });

    it("counts every configured runtime for automatic profiles", () => {
      const auto: InferenceProfile = { ...PROFILES[0], id: "auto:chat", runtime_id: "auto" };
      const compare = { primaryProfile: auto, activeRuntime: undefined, compareProfileIds: ["p-openai"] };
      expect(resolve(compare)).toEqual({ remote: true, hybrid: false, maskingActive: false });
      const runtimes = [LOCAL_RT, OPENAI_RT];
      expect(resolve({ ...compare, runtimes }).maskingActive).toBe(true);
      const effectiveConfig = { ...MASK, "routing.cloud_fallback_profile": "p-peer" };
      expect(resolve({ ...compare, runtimes, effectiveConfig }).maskingActive).toBe(false);
    });

    it("does not promise masking when a destination is unknown", () => {
      const runtimes = [LOCAL_RT, OPENAI_RT];
      const primaryProfile = PROFILES[0];
      expect(resolve({ primaryProfile, runtimes }).maskingActive).toBe(true);
      expect(resolve({ primaryProfile, runtimes, activeRuntime: undefined }).maskingActive).toBe(false);
      expect(resolve({ primaryProfile: withFallback("gone"), runtimes }).maskingActive).toBe(false);
      for (const compareProfileIds of [
        ["p-openai", "gone"],
        ["p-openai", "p-peer"],
      ]) {
        expect(resolve({ primaryProfile, runtimes, compareProfileIds }).maskingActive).toBe(false);
      }
    });

    it("does not promise masking while the runtimes or the settings are not known", () => {
      const auto: InferenceProfile = { ...PROFILES[0], id: "auto:chat", runtime_id: "auto" };
      const loaded = { primaryProfile: auto, activeRuntime: undefined, runtimes: [LOCAL_RT, OPENAI_RT] };
      expect(resolve(loaded).maskingActive).toBe(true);
      expect(resolve({ ...loaded, runtimes: undefined }).maskingActive).toBe(false);
      expect(resolve({ ...loaded, effectiveConfig: undefined }).maskingActive).toBe(false);
    });

    it("treats an automatic choice shown with its current runtime as automatic", () => {
      const runtimes = [LOCAL_RT, OPENAI_RT];
      const shown: InferenceProfile = { ...PROFILES[0], id: "auto:chat" };
      expect(resolve({ primaryProfile: shown, runtimes }).maskingActive).toBe(true);
      const effectiveConfig = { ...MASK, "routing.cloud_fallback_profile": "gone" };
      expect(resolve({ primaryProfile: shown, runtimes, effectiveConfig }).maskingActive).toBe(false);
      // Also when the runtime shown is a masked cloud one: the engine can pick the paired device instead.
      const cloud = { primaryProfile: { ...PROFILES[1], id: "auto:chat" }, activeRuntime: OPENAI_RT };
      expect(resolve(cloud)).toEqual({ remote: true, hybrid: false, maskingActive: false });
    });

    it("counts a paired device reached through a local tunnel", () => {
      const tunnel: RuntimeInfo = { ...PEER_UNMASKED_RT, endpoint: "http://127.0.0.1:7777/v1" };
      const primaryProfile = withFallback("p-peer");
      expect(resolve({ primaryProfile, runtimes: [LOCAL_RT, OPENAI_RT, tunnel] }).maskingActive).toBe(false);
      const masked: RuntimeInfo = { ...tunnel, cloud_masking: "mask" };
      expect(resolve({ primaryProfile, runtimes: [LOCAL_RT, OPENAI_RT, masked] }).maskingActive).toBe(true);
    });
  });
});
