import { afterEach, describe, expect, it } from "vitest";
import { MockTransport } from "../../../shared/api/mock";
import { setLanguageSetting, t } from "../../../shared/i18n";
import { setStoredUiMode } from "../../../shared/lib/uiMode";
import { renderIn, screen } from "../../../test-utils/render";
import { AccessPanel } from "./AccessPanel";

afterEach(() => {
  setLanguageSetting("it");
  setStoredUiMode("simple");
});

describe("AccessPanel NewTokenDialog", () => {
  it("groups MCP and A2A scope checkboxes inside a FieldGroup fieldset with a localized legend", async () => {
    setStoredUiMode("developer");

    for (const locale of ["it", "en"] as const) {
      setLanguageSetting(locale);
      const { user, unmount } = renderIn(<AccessPanel />, new MockTransport());

      await user.click(await screen.findByRole("button", { name: t("security.nuovo_token_per_un_app") }));

      const group = screen.getByRole("group", { name: t("security.permessi_aggiuntivi") });
      expect(group.tagName).toBe("FIELDSET");
      const legend = group.querySelector("legend");
      expect(legend?.textContent?.trim()).toBe(t("security.permessi_aggiuntivi"));

      const mcpCheckbox = screen.getByRole("checkbox", { name: t("security.anche_il_server_mcp") });
      const a2aCheckbox = screen.getByRole("checkbox", { name: t("security.anche_gli_agenti_a2a") });
      expect(group.contains(mcpCheckbox)).toBe(true);
      expect(group.contains(a2aCheckbox)).toBe(true);

      unmount();
    }
  });
});
