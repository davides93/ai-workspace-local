import { useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { MockTransport } from "../../../shared/api/mock";
import type { Session } from "../../../shared/api/types";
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
