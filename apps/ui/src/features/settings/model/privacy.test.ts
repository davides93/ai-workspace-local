import { describe, expect, it } from "vitest";
import type { ConfigView, RuntimeInfo } from "../../../shared/api/types";
import {
  cloudImagePolicy,
  cloudMaskingMode,
  cloudPrivacySummary,
  isCloudImagePolicyBlocked,
  isCloudMaskingBlocked,
  isExternalRuntime,
  isLocalOnly,
  isLoopbackEndpoint,
  isMaskingActiveForRuntime,
  localOnlyWrites,
  privacyLines,
  workspaceCloudImageCeiling,
  workspaceCloudMaskingCeiling,
} from "./privacy";

const local = {
  "privacy.allow_cloud_models": false,
  "search.provider": "off",
  "update.auto_check": false,
  "update.auto_download": false,
  "proactive.level": "propose",
};

const remoteRuntime = (overrides: Partial<RuntimeInfo> = {}): RuntimeInfo => ({
  id: "remote-openai",
  name: "Endpoint compatibile OpenAI",
  kind: "remote",
  description: "",
  platforms: ["linux"],
  accelerators: [],
  formats: [],
  api: "openai",
  capabilities: ["chat"],
  status: "running",
  loaded_models: [],
  settings_schema: { type: "object", properties: {} },
  settings: {},
  ...overrides,
});

describe("Solo locale", () => {
  it("is on only when cloud models, search, update checks and the proactive web reading are all off", () => {
    expect(isLocalOnly(undefined)).toBe(false);
    expect(isLocalOnly(local)).toBe(true);
    expect(isLocalOnly({ ...local, "privacy.allow_cloud_models": true })).toBe(false);
    expect(isLocalOnly({ ...local, "privacy.allow_cloud_models": undefined })).toBe(false);
    expect(isLocalOnly({ ...local, "search.provider": "auto" })).toBe(false);
    expect(isLocalOnly({ ...local, "update.auto_check": true })).toBe(false);
    expect(isLocalOnly({ ...local, "update.auto_download": true })).toBe(false);
    expect(isLocalOnly({ ...local, "proactive.level": "act_readonly" })).toBe(false);
    expect(isLocalOnly({ ...local, "proactive.level": "off" })).toBe(true);
  });

  it("turning it on writes the five settings including routing.mode, and lowers a proactive assistant that reads the web", () => {
    expect(localOnlyWrites(true, { "proactive.level": "propose" })).toEqual([
      ["privacy.allow_cloud_models", false],
      ["search.provider", "off"],
      ["update.auto_check", false],
      ["update.auto_download", false],
      ["routing.mode", "local_only"],
    ]);
    expect(localOnlyWrites(true, { "proactive.level": "act_readonly" })).toContainEqual(["proactive.level", "propose"]);
  });

  it("turning it off restores cloud models, search and update checks defaults", () => {
    expect(localOnlyWrites(false, local)).toEqual([
      ["privacy.allow_cloud_models", true],
      ["search.provider", "auto"],
      ["update.auto_check", true],
    ]);
  });

  it("lists what can leave the device, including active remote runtimes when cloud models are allowed", () => {
    const off = privacyLines(local, [remoteRuntime()]);
    expect(off.map((l) => l.leaves)).toEqual([false, false, false, false]);

    const stoppedRemote = privacyLines(
      { "privacy.allow_cloud_models": true, "search.provider": "off", "update.auto_check": false },
      [remoteRuntime({ status: "stopped", endpoint: "" })],
    );
    expect(stoppedRemote.find((l) => l.id === "data")?.leaves).toBe(false);

    const activeRemote = privacyLines(
      {
        "privacy.allow_cloud_models": true,
        "search.provider": "auto",
        "update.auto_check": true,
        "proactive.level": "act_readonly",
      },
      [remoteRuntime({ status: "running" })],
    );
    expect(activeRemote.map((l) => [l.id, l.leaves])).toEqual([
      ["data", true],
      ["search", true],
      ["updates", true],
      ["proactive", true],
    ]);
    expect(activeRemote[0].text).toContain("Endpoint compatibile OpenAI");
  });

  it("includes non-loopback sidecar endpoints in egress summary and ignores loopback sidecars", () => {
    expect(isLoopbackEndpoint("http://127.0.0.1:11434")).toBe(true);
    expect(isLoopbackEndpoint("http://localhost:8000/v1")).toBe(true);
    expect(isLoopbackEndpoint("http://[::1]:8000/v1")).toBe(true);
    expect(isLoopbackEndpoint("https://gpu.example.com/v1")).toBe(false);

    const localSidecar = remoteRuntime({
      id: "ollama",
      name: "Ollama",
      kind: "sidecar",
      endpoint: "http://127.0.0.1:11434",
    });
    const remoteSidecar = remoteRuntime({
      id: "vllm",
      name: "vLLM Cluster",
      kind: "sidecar",
      endpoint: "https://gpu.example.com/v1",
    });
    expect(isExternalRuntime(localSidecar)).toBe(false);
    expect(isExternalRuntime(remoteSidecar)).toBe(true);

    const lines = privacyLines(
      { "privacy.allow_cloud_models": true, "search.provider": "off", "update.auto_check": false },
      [localSidecar, remoteSidecar],
    );
    expect(lines[0].leaves).toBe(true);
    expect(lines[0].text).toContain("vLLM Cluster");
    expect(lines[0].text).not.toContain("Ollama");
  });

  it("resolves workspace cloud masking/image defaults and per-runtime overrides", () => {
    const eff = { "privacy.cloud_masking_mode": "mask", "privacy.cloud_image_policy": "ask" };
    expect(cloudMaskingMode(eff)).toBe("mask");
    expect(cloudImagePolicy(eff)).toBe("ask");
    expect(cloudPrivacySummary(eff)).toBe("Privacy: Maschera · Immagini: Chiedi");

    const remote = remoteRuntime({ endpoint: "https://api.openai.com/v1" });
    expect(isMaskingActiveForRuntime(remote, eff)).toBe(true);
    expect(isMaskingActiveForRuntime(remote, { "privacy.cloud_masking_mode": "off" })).toBe(false);
    expect(isMaskingActiveForRuntime({ ...remote, settings: { privacy_mode: "off" } }, eff)).toBe(false);
    expect(
      isMaskingActiveForRuntime(
        { ...remote, settings: { privacy_mode: "strict" }, cloud_masking: "strict" },
        { "privacy.cloud_masking_mode": "off" },
      ),
    ).toBe(true);
    expect(
      isMaskingActiveForRuntime(remoteRuntime({ id: "aiw-peer", endpoint: "http://192.168.1.42:7777/v1" }), eff),
    ).toBe(false);
  });

  it("believes the engine on what leaves the device and on the masking applied", () => {
    const off = { "privacy.cloud_masking_mode": "off" };
    const mask = { "privacy.cloud_masking_mode": "mask" };
    // `settings` shows the default of the manifest although masking is off for everything.
    const inherited = remoteRuntime({
      endpoint: "https://api.openai.com/v1",
      settings: { privacy_mode: "mask" },
      is_external: true,
    });
    expect(isMaskingActiveForRuntime({ ...inherited, cloud_masking: "off" }, mask)).toBe(false);
    expect(isMaskingActiveForRuntime({ ...inherited, cloud_masking: "mask" }, off)).toBe(true);
    // Written and not read again yet.
    expect(isMaskingActiveForRuntime({ ...inherited, cloud_masking: "unknown" }, mask)).toBe(false);
    // A server that does not say it: no promise when the general setting is off.
    expect(isMaskingActiveForRuntime(inherited, off)).toBe(false);

    expect(isExternalRuntime({ ...inherited, is_external: false })).toBe(false);
    const tunnel = remoteRuntime({ id: "aiw-peer", name: "Studio", endpoint: "http://127.0.0.1:7777/v1" });
    expect(isExternalRuntime(tunnel)).toBe(true);
    expect(isMaskingActiveForRuntime(tunnel, mask)).toBe(false);
    expect(privacyLines({ "privacy.allow_cloud_models": true }, [tunnel])[0].text).toContain("Studio");
  });

  it("enforces workspace tighten-only ceilings for cloud masking and cloud image policy", () => {
    const makeCfg = (ws: Record<string, unknown>): ConfigView => ({
      layers: [
        { name: "defaults", values: {} },
        { name: "global", values: {} },
        { name: "device", values: {} },
        { name: "workspace", values: ws },
      ],
      effective: {},
      schema: { type: "object", properties: {} },
    });

    expect(workspaceCloudMaskingCeiling(undefined)).toBeNull();
    expect(workspaceCloudMaskingCeiling(makeCfg({}))).toBeNull();
    expect(workspaceCloudMaskingCeiling(makeCfg({ "privacy.cloud_masking_mode": "strict" }))).toBe("strict");
    expect(isCloudMaskingBlocked("strict", "strict")).toBe(false);
    expect(isCloudMaskingBlocked("mask", "strict")).toBe(true);
    expect(isCloudMaskingBlocked("off", "strict")).toBe(true);
    expect(isCloudMaskingBlocked("strict", "mask")).toBe(false);
    expect(isCloudMaskingBlocked("mask", "mask")).toBe(false);
    expect(isCloudMaskingBlocked("off", "mask")).toBe(true);
    expect(isCloudMaskingBlocked("off", "off")).toBe(false);

    expect(workspaceCloudImageCeiling(makeCfg({}))).toBeNull();
    expect(workspaceCloudImageCeiling(makeCfg({ "privacy.cloud_image_policy": "strip" }))).toBe("strip");
    expect(isCloudImagePolicyBlocked("block", "strip")).toBe(false);
    expect(isCloudImagePolicyBlocked("strip", "strip")).toBe(false);
    expect(isCloudImagePolicyBlocked("ask", "strip")).toBe(true);
    expect(isCloudImagePolicyBlocked("allow", "strip")).toBe(true);
    expect(isCloudImagePolicyBlocked("strip", "block")).toBe(true);
    expect(isCloudImagePolicyBlocked("allow", "ask")).toBe(true);
    expect(isCloudImagePolicyBlocked("ask", "ask")).toBe(false);
    expect(isCloudImagePolicyBlocked("allow", "allow")).toBe(false);
  });
});
