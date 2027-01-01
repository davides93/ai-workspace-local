import { useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { MockTransport } from "../../../shared/api/mock";
import { setLanguageSetting, t } from "../../../shared/i18n";
import { renderIn, screen } from "../../../test-utils/render";
import type { Item } from "../model/items";
import { ItemView } from "./ItemView";

const noop = () => {};

function UserMessageHarness({
  includeBranch = true,
  busyOnEdit = false,
  editResult = true,
  onEditSpy,
}: {
  includeBranch?: boolean;
  busyOnEdit?: boolean;
  editResult?: boolean;
  onEditSpy?: (messageId: string, content: string) => void;
}) {
  const [text, setText] = useState("Original prompt");
  const [busy, setBusy] = useState(false);
  const item: Extract<Item, { kind: "user" }> = {
    kind: "user",
    id: "msg_user_1",
    text,
  };
  return (
    <ItemView
      it={item}
      busy={busy}
      onRespond={noop}
      onAction={noop}
      onBranch={includeBranch ? noop : undefined}
      onEdit={async (messageId, content) => {
        onEditSpy?.(messageId, content);
        if (!editResult) return false;
        setText(content);
        if (busyOnEdit) setBusy(true);
        return true;
      }}
    />
  );
}

afterEach(() => {
  setLanguageSetting("it");
});

describe("ItemView UserMessageRow inline edit focus", () => {
  it("restores focus to the edit button when clicking Cancel", async () => {
    setLanguageSetting("en");
    const { user } = renderIn(<UserMessageHarness />, new MockTransport());

    await user.click(screen.getByRole("button", { name: t("chat.modifica_messaggio") }));
    const textarea = screen.getByRole("textbox", { name: t("chat.modifica_messaggio") });
    expect(textarea).toHaveFocus();

    await user.click(screen.getByRole("button", { name: t("chat.annulla") }));

    expect(screen.queryByRole("textbox", { name: t("chat.modifica_messaggio") })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: t("chat.modifica_messaggio") })).toHaveFocus();
  });

  it("restores focus to the edit button when pressing Escape", async () => {
    setLanguageSetting("en");
    const { user } = renderIn(<UserMessageHarness />, new MockTransport());

    await user.click(screen.getByRole("button", { name: t("chat.modifica_messaggio") }));
    expect(screen.getByRole("textbox", { name: t("chat.modifica_messaggio") })).toHaveFocus();

    await user.keyboard("{Escape}");

    expect(screen.queryByRole("textbox", { name: t("chat.modifica_messaggio") })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: t("chat.modifica_messaggio") })).toHaveFocus();
  });

  it("restores focus to the edit button when submitting edit while idle", async () => {
    setLanguageSetting("en");
    const onEditSpy = vi.fn();
    const { user } = renderIn(<UserMessageHarness onEditSpy={onEditSpy} />, new MockTransport());

    await user.click(screen.getByRole("button", { name: t("chat.modifica_messaggio") }));
    const textarea = screen.getByRole("textbox", { name: t("chat.modifica_messaggio") });
    await user.clear(textarea);
    await user.type(textarea, "Updated prompt");
    await user.click(screen.getByRole("button", { name: t("chat.salva_e_invia") }));

    expect(onEditSpy).toHaveBeenCalledWith("msg_user_1", "Updated prompt");
    expect(screen.queryByRole("textbox", { name: t("chat.modifica_messaggio") })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: t("chat.modifica_messaggio") })).toHaveFocus();
  });

  it("falls back to the branch button when submitting edit sets busy and disables the edit button", async () => {
    setLanguageSetting("en");
    const { user } = renderIn(<UserMessageHarness busyOnEdit includeBranch />, new MockTransport());

    await user.click(screen.getByRole("button", { name: t("chat.modifica_messaggio") }));
    await user.click(screen.getByRole("button", { name: t("chat.salva_e_invia") }));

    expect(screen.queryByRole("textbox", { name: t("chat.modifica_messaggio") })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: t("chat.modifica_messaggio") })).toBeDisabled();
    expect(screen.getByRole("button", { name: t("chat.branch_da_qui") })).toHaveFocus();
  });

  it("falls back to the user message row container when busy disables edit and no branch button exists", async () => {
    setLanguageSetting("en");
    const { user, container } = renderIn(<UserMessageHarness busyOnEdit includeBranch={false} />, new MockTransport());

    await user.click(screen.getByRole("button", { name: t("chat.modifica_messaggio") }));
    await user.click(screen.getByRole("button", { name: t("chat.salva_e_invia") }));

    expect(screen.queryByRole("textbox", { name: t("chat.modifica_messaggio") })).not.toBeInTheDocument();
    const row = container.querySelector<HTMLElement>(".ws-msg.ws-user");
    expect(row).not.toBeNull();
    expect(row).toHaveAttribute("tabindex", "-1");
    expect(row).toHaveFocus();
  });

  it("keeps the edit form open when onEdit returns false", async () => {
    setLanguageSetting("en");
    const { user } = renderIn(<UserMessageHarness editResult={false} />, new MockTransport());

    await user.click(screen.getByRole("button", { name: t("chat.modifica_messaggio") }));
    await user.click(screen.getByRole("button", { name: t("chat.salva_e_invia") }));

    expect(screen.getByRole("textbox", { name: t("chat.modifica_messaggio") })).toBeInTheDocument();
  });
});
