import { useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { MockTransport } from "../../../shared/api/mock";
import type { ChatExportFile, Session } from "../../../shared/api/types";
import { setLanguageSetting, t } from "../../../shared/i18n";
import { renderIn, screen, waitFor } from "../../../test-utils/render";
import { SessionItem } from "./SessionItem";

const SESSION: Session = {
  id: "ses_1",
  agent_id: "operator",
  title: "Original title",
  created_at: "2026-12-14T10:00:00.000Z",
  updated_at: "2026-12-14T12:00:00.000Z",
};

function SessionItemHarness({ initialSession = SESSION }: { initialSession?: Session }) {
  const [renaming, setRenaming] = useState(false);
  return (
    <div>
      <ul>
        <SessionItem
          session={initialSession}
          agentName="Operator"
          active
          renaming={renaming}
          reflecting={false}
          onSelect={vi.fn()}
          onRename={() => setRenaming(true)}
          onRenamed={() => setRenaming(false)}
          onReflect={vi.fn()}
          onDelete={vi.fn()}
        />
      </ul>
      <button type="button">Outside control</button>
    </div>
  );
}

afterEach(() => {
  setLanguageSetting("it");
});

describe("SessionItem", () => {
  it("restores focus to the rename trigger on submit with a new title", async () => {
    setLanguageSetting("en");
    const api = new MockTransport();
    api.renameSession = vi.fn(async (id: string, title: string) => ({ ...SESSION, id, title }));

    const { user } = renderIn(<SessionItemHarness />, api);

    await user.click(screen.getByRole("button", { name: t("chat.rinomina_la_sessione") }));
    const input = screen.getByRole("textbox", { name: t("chat.nuovo_titolo_della_sessione") });
    expect(input).toHaveFocus();

    await user.clear(input);
    await user.type(input, "Updated title{Enter}");

    await waitFor(() =>
      expect(screen.queryByRole("textbox", { name: t("chat.nuovo_titolo_della_sessione") })).not.toBeInTheDocument(),
    );
    expect(api.renameSession).toHaveBeenCalledWith("ses_1", "Updated title");
    expect(screen.getByRole("button", { name: t("chat.rinomina_la_sessione") })).toHaveFocus();
  });

  it("restores focus to the rename trigger on submit when the title is unchanged", async () => {
    setLanguageSetting("en");
    const api = new MockTransport();
    api.renameSession = vi.fn();

    const { user } = renderIn(<SessionItemHarness />, api);

    await user.click(screen.getByRole("button", { name: t("chat.rinomina_la_sessione") }));
    const input = screen.getByRole("textbox", { name: t("chat.nuovo_titolo_della_sessione") });
    expect(input).toHaveFocus();

    await user.keyboard("{Enter}");

    expect(screen.queryByRole("textbox", { name: t("chat.nuovo_titolo_della_sessione") })).not.toBeInTheDocument();
    expect(api.renameSession).not.toHaveBeenCalled();
    expect(screen.getByRole("button", { name: t("chat.rinomina_la_sessione") })).toHaveFocus();
  });

  it("restores focus to the rename trigger on cancel button click", async () => {
    setLanguageSetting("en");
    const { user } = renderIn(<SessionItemHarness />, new MockTransport());

    await user.click(screen.getByRole("button", { name: t("chat.rinomina_la_sessione") }));
    expect(screen.getByRole("textbox", { name: t("chat.nuovo_titolo_della_sessione") })).toHaveFocus();

    await user.click(screen.getByRole("button", { name: t("chat.annulla_la_modifica") }));

    expect(screen.queryByRole("textbox", { name: t("chat.nuovo_titolo_della_sessione") })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: t("chat.rinomina_la_sessione") })).toHaveFocus();
  });

  it("restores focus to the rename trigger on Escape", async () => {
    setLanguageSetting("en");
    const { user } = renderIn(<SessionItemHarness />, new MockTransport());

    await user.click(screen.getByRole("button", { name: t("chat.rinomina_la_sessione") }));
    expect(screen.getByRole("textbox", { name: t("chat.nuovo_titolo_della_sessione") })).toHaveFocus();

    await user.keyboard("{Escape}");

    expect(screen.queryByRole("textbox", { name: t("chat.nuovo_titolo_della_sessione") })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: t("chat.rinomina_la_sessione") })).toHaveFocus();
  });

  it("keeps focus on the new target on external blur instead of stealing it back", async () => {
    setLanguageSetting("en");
    const { user } = renderIn(<SessionItemHarness />, new MockTransport());

    await user.click(screen.getByRole("button", { name: t("chat.rinomina_la_sessione") }));
    expect(screen.getByRole("textbox", { name: t("chat.nuovo_titolo_della_sessione") })).toHaveFocus();

    const outsideButton = screen.getByRole("button", { name: "Outside control" });
    await user.click(outsideButton);

    expect(screen.queryByRole("textbox", { name: t("chat.nuovo_titolo_della_sessione") })).not.toBeInTheDocument();
    expect(outsideButton).toHaveFocus();
  });

  it("supports keyboard navigation and focus restoration in ExportChatMenu in Developer sidebar actions", async () => {
    setLanguageSetting("en");
    let resolveExport!: (file: ChatExportFile) => void;
    const api = new MockTransport();
    api.exportSession = vi.fn(
      () =>
        new Promise<ChatExportFile>((resolve) => {
          resolveExport = resolve;
        }),
    );

    const { user } = renderIn(<SessionItemHarness />, api);

    const exportBtn = screen.getByRole("button", { name: t("chat.esporta_la_sessione") });
    expect(exportBtn).toHaveAttribute("aria-expanded", "false");
    expect(exportBtn).not.toHaveAttribute("aria-controls");

    // ArrowDown opens and focuses the first item; End/Home/ArrowUp/ArrowDown navigate with wrapping.
    exportBtn.focus();
    await user.keyboard("{ArrowDown}");
    const menu = screen.getByRole("menu", { name: t("chat.esporta_la_sessione") });
    expect(exportBtn).toHaveAttribute("aria-controls", menu.id);
    const items = screen.getAllByRole("menuitem");
    expect(items[0]).toHaveFocus();

    await user.keyboard("{ArrowUp}");
    expect(items[3]).toHaveFocus();
    await user.keyboard("{Home}");
    expect(items[0]).toHaveFocus();
    await user.keyboard("{End}");
    expect(items[3]).toHaveFocus();

    // Tab closes the menu and returns focus to the export trigger.
    await user.keyboard("{Tab}");
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
    expect(exportBtn).toHaveFocus();

    // ArrowUp opens and focuses the last item; Escape restores focus to the trigger.
    await user.keyboard("{ArrowUp}");
    expect(screen.getAllByRole("menuitem")[3]).toHaveFocus();
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
    expect(exportBtn).toHaveFocus();

    // Clicking an outside control closes the menu without stealing focus back.
    await user.keyboard(" ");
    expect(screen.getAllByRole("menuitem")[0]).toHaveFocus();
    const outsideButton = screen.getByRole("button", { name: "Outside control" });
    await user.click(outsideButton);
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
    expect(outsideButton).toHaveFocus();

    // Activating an export item via Enter closes the menu and keeps focus on the busy trigger.
    exportBtn.focus();
    await user.keyboard("{Enter}");
    expect(screen.getAllByRole("menuitem")[0]).toHaveFocus();
    await user.keyboard("{Enter}");

    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
    await waitFor(() => expect(exportBtn).toHaveAttribute("aria-busy", "true"));
    expect(exportBtn).toHaveAttribute("aria-disabled", "true");
    expect(exportBtn).not.toBeDisabled();
    expect(exportBtn).toHaveFocus();

    // Guards prevent opening while busy.
    await user.keyboard("{Enter}");
    await user.keyboard(" ");
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();

    resolveExport({
      format: "json",
      session_count: 1,
      file_name: "chat.json",
      content: "{}",
      mime_type: "application/json",
    });
    await waitFor(() => expect(exportBtn).not.toHaveAttribute("aria-busy"));
    expect(exportBtn).not.toHaveAttribute("aria-disabled");
  });
});

describe("SessionItem RenameForm accessibility", () => {
  it("links empty-title validation error to the rename input via aria-describedby and aria-invalid", async () => {
    const onRenamed = vi.fn();
    const { user } = renderIn(
      <ul>
        <SessionItem
          session={SESSION}
          agentName="Assistente"
          active={false}
          renaming={true}
          reflecting={false}
          onSelect={vi.fn()}
          onRename={vi.fn()}
          onRenamed={onRenamed}
          onReflect={vi.fn()}
          onDelete={vi.fn()}
        />
      </ul>,
    );

    const input = screen.getByRole("textbox");
    expect(input).not.toHaveAttribute("aria-invalid");
    expect(input).not.toHaveAttribute("aria-describedby");

    await user.clear(input);
    await user.keyboard("{Enter}");

    const alert = screen.getByRole("alert");
    expect(alert.id).toBeTruthy();
    expect(input).toHaveAttribute("aria-invalid", "true");
    expect(input).toHaveAttribute("aria-describedby", alert.id);

    // Editing clears the error; Escape cancels rename.
    await user.type(input, "Updated");
    expect(input).not.toHaveAttribute("aria-invalid");
    expect(screen.queryByRole("alert")).toBeNull();

    await user.keyboard("{Escape}");
    expect(onRenamed).toHaveBeenCalledTimes(1);
  });
});
