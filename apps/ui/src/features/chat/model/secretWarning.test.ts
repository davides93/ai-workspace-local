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
});
