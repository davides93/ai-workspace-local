import { renderToStaticMarkup } from "react-dom/server";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { en } from "../../../shared/i18n/en";
import { it as itCatalog } from "../../../shared/i18n/it";
import { forceLocale } from "../../../shared/i18n/locale";
import { registerCatalog } from "../../../shared/i18n/t";

const mockUseReader = vi.fn();

vi.mock("../useReader", () => ({
  useReader: () => mockUseReader(),
}));

import { ReadAloud } from "./ReadAloud";

describe("ReadAloud", () => {
  beforeEach(() => {
    registerCatalog("it", itCatalog);
    registerCatalog("en", en);
    forceLocale("en");
    mockUseReader.mockReset();
  });

  it("renders without cloud indicator for local or loopback TTS", () => {
    mockUseReader.mockReturnValue({ read: vi.fn(), stop: vi.fn(), speaking: false, remote: false });
    const html = renderToStaticMarkup(<ReadAloud text="Hello world" />);
    expect(html).not.toContain('data-remote="true"');
    expect(html).not.toContain("ws-read-aloud-cloud");
    expect(html).toContain('aria-label="Read aloud"');
    expect(html).toContain('title="Read aloud"');
  });

  it("renders a distinct cloud indicator and tooltip when the active TTS backend is remote", () => {
    mockUseReader.mockReturnValue({ read: vi.fn(), stop: vi.fn(), speaking: false, remote: true, masked: true });
    const html = renderToStaticMarkup(<ReadAloud text="Hello world" />);
    expect(html).toContain('data-remote="true"');
    expect(html).toContain("ws-read-aloud-cloud");
    expect(html).toContain('aria-label="Read aloud (remote server · privacy masked)"');
    expect(html).toContain('title="Read aloud (remote server · privacy masked)"');
  });

  it("switches to stop label when speaking on a remote backend", () => {
    mockUseReader.mockReturnValue({ read: vi.fn(), stop: vi.fn(), speaking: true, remote: true, masked: true });
    const html = renderToStaticMarkup(<ReadAloud text="Hello world" />);
    expect(html).toContain('aria-pressed="true"');
    expect(html).toContain('aria-label="Stop reading"');
    expect(html).toContain('title="Stop reading (Esc)"');
  });
});
