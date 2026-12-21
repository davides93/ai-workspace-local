import { afterEach, describe, expect, it } from "vitest";
import { MockTransport } from "../../../shared/api/mock";
import { setLanguageSetting, t } from "../../../shared/i18n";
import { renderIn, screen } from "../../../test-utils/render";
import { CloudPrivacyControls } from "./CloudPrivacyControls";

afterEach(() => {
  setLanguageSetting("it");
});

describe("CloudPrivacyControls", () => {
  it("links both Segmented groups to their sibling helper hint spans via aria-describedby", () => {
    setLanguageSetting("en");
    renderIn(<CloudPrivacyControls effective={{}} />, new MockTransport());

    const maskingGroup = screen.getByRole("group", { name: t("settings.privacy_cloud_masking") });
    const maskingHint = screen.getByText(t("settings.privacy_cloud_masking_hint"));
    expect(maskingHint.id).toBeTruthy();
    expect(maskingGroup).toHaveAttribute("aria-describedby", maskingHint.id);

    const imagesGroup = screen.getByRole("group", { name: t("settings.privacy_cloud_images") });
    const imagesHint = screen.getByText(t("settings.privacy_cloud_images_hint"));
    expect(imagesHint.id).toBeTruthy();
    expect(imagesGroup).toHaveAttribute("aria-describedby", imagesHint.id);
    expect(maskingHint.id).not.toBe(imagesHint.id);
  });
});
