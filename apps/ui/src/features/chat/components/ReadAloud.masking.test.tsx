import { screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { MockTransport } from "../../../shared/api/mock";
import { forceLocale } from "../../../shared/i18n/locale";
import { renderIn } from "../../../test-utils/render";
import { ReadAloud } from "./ReadAloud";

/** The label through the real `useReader`: a remote TTS server and the masking mode of the configuration. */
async function remoteServer(masking: "mask" | "strict" | "off"): Promise<MockTransport> {
  const api = new MockTransport();
  await api.setConfig("global", "voice.tts.engine", "openai");
  await api.setConfig("global", "voice.tts.server_url", "http://tts.example.com:8880");
  await api.setConfig("global", "privacy.cloud_masking_mode", masking);
  return api;
}

const button = (name: string) => screen.findByRole("button", { name });

describe("ReadAloud on a remote server", () => {
  beforeEach(() => forceLocale("en"));

  it.each(["mask", "strict"] as const)("says the text is masked when the masking mode is %s", async (mode) => {
    renderIn(<ReadAloud text="Hello" />, await remoteServer(mode));
    expect(await button("Read aloud (remote server · privacy masked)")).toBeInTheDocument();
  });

  it("says the text is not masked when masking is off", async () => {
    renderIn(<ReadAloud text="Hello" />, await remoteServer("off"));
    expect(await button("Read aloud (remote server · text not masked)")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /privacy masked/ })).toBeNull();
  });

  it("claims neither when the configuration cannot be read", async () => {
    const api = await remoteServer("off");
    const config = vi.spyOn(api, "config").mockRejectedValue(new Error("unavailable"));
    renderIn(<ReadAloud text="Hello" />, api);
    expect(await button("Read aloud (remote server)")).toBeInTheDocument();
    expect(config).toHaveBeenCalled();
  });
});
