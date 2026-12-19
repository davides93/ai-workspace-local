import { describe, expect, it } from "vitest";
import type { RuntimeInfo } from "../../../shared/api/types";
import {
  cloudImagePolicy,
  cloudMaskingMode,
  cloudPrivacySummary,
  isExternalRuntime,
  isLocalOnly,
  isLoopbackEndpoint,
  isMaskingActiveForRuntime,
  localOnlyWrites,
  privacyLines,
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
        { ...remote, settings: { privacy_mode: "strict" } },
        { "privacy.cloud_masking_mode": "off" },
      ),
    ).toBe(true);
    expect(
      isMaskingActiveForRuntime(remoteRuntime({ id: "aiw-peer", endpoint: "http://192.168.1.42:7777/v1" }), eff),
    ).toBe(false);
  });
});
