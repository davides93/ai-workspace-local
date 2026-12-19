import { useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { MockTransport } from "../../../shared/api/mock";
import type { Feedback } from "../../../shared/api/types";
import { setLanguageSetting, t } from "../../../shared/i18n";
import { renderIn, screen } from "../../../test-utils/render";
import { MessageActions } from "./MessageActions";

function makeFeedback(rating: 1 | -1, note?: string, messageId = "msg_1"): Feedback {
  return {
    id: "fb_1",
    session_id: "ses_1",
    message_id: messageId,
    rating,
    note,
    created_at: "2026-12-14T12:00:00.000Z",
  };
}

function MessageActionsHarness({
  initialRating,
  onRateSpy,
  onClearSpy,
}: {
  initialRating?: Feedback;
  onRateSpy?: (messageId: string, rating: 1 | -1, note?: string) => void;
  onClearSpy?: (messageId: string) => void;
}) {
  const [rating, setRating] = useState<Feedback | undefined>(initialRating);
  return (
    <MessageActions
      messageId="msg_1"
      text="Assistant reply"
      rateable
      rating={rating}
      onRate={(id, r, note) => {
        onRateSpy?.(id, r, note);
        setRating(makeFeedback(r, note, id));
      }}
      onClear={(id) => {
        onClearSpy?.(id);
        setRating(undefined);
      }}
    />
  );
}

afterEach(() => {
  setLanguageSetting("it");
});

describe("MessageActions", () => {
  it("restores focus to the note trigger when submitting the feedback note", async () => {
    setLanguageSetting("en");
    const onRateSpy = vi.fn();
    const { user } = renderIn(<MessageActionsHarness onRateSpy={onRateSpy} />, new MockTransport());

    await user.click(screen.getByRole("button", { name: t("chat.risposta_da_migliorare") }));
    const textarea = screen.getByRole("textbox", { name: t("chat.cosa_non_ha_funzionato_facoltativo") });
    expect(textarea).toHaveFocus();

    await user.type(textarea, "Missed the edge case");
    await user.click(screen.getByRole("button", { name: t("chat.salva_nota") }));

    expect(onRateSpy).toHaveBeenLastCalledWith("msg_1", -1, "Missed the edge case");
    expect(screen.queryByRole("textbox", { name: t("chat.cosa_non_ha_funzionato_facoltativo") })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: t("chat.modifica_la_nota") })).toHaveFocus();
  });

  it("restores focus to the note trigger when clicking Close", async () => {
    setLanguageSetting("en");
    const { user } = renderIn(
      <MessageActionsHarness initialRating={makeFeedback(-1)} />,
      new MockTransport(),
    );

    const noteTrigger = screen.getByRole("button", { name: t("chat.aggiungi_una_nota") });
    await user.click(noteTrigger);
    expect(screen.getByRole("textbox", { name: t("chat.cosa_non_ha_funzionato_facoltativo") })).toHaveFocus();

    await user.click(screen.getByRole("button", { name: t("chat.chiudi") }));

    expect(screen.queryByRole("textbox", { name: t("chat.cosa_non_ha_funzionato_facoltativo") })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: t("chat.aggiungi_una_nota") })).toHaveFocus();
  });

  it("restores focus to the note trigger when pressing Escape inside the note form", async () => {
    setLanguageSetting("en");
    const { user } = renderIn(
      <MessageActionsHarness initialRating={makeFeedback(-1)} />,
      new MockTransport(),
    );

    await user.click(screen.getByRole("button", { name: t("chat.aggiungi_una_nota") }));
    expect(screen.getByRole("textbox", { name: t("chat.cosa_non_ha_funzionato_facoltativo") })).toHaveFocus();

    await user.keyboard("{Escape}");

    expect(screen.queryByRole("textbox", { name: t("chat.cosa_non_ha_funzionato_facoltativo") })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: t("chat.aggiungi_una_nota") })).toHaveFocus();
  });

  it("closes the note without restoring focus when clearing the thumbs-down rating", async () => {
    setLanguageSetting("en");
    const onClearSpy = vi.fn();
    const { user } = renderIn(
      <MessageActionsHarness
        initialRating={makeFeedback(-1)}
        onClearSpy={onClearSpy}
      />,
      new MockTransport(),
    );

    await user.click(screen.getByRole("button", { name: t("chat.aggiungi_una_nota") }));
    expect(screen.getByRole("textbox", { name: t("chat.cosa_non_ha_funzionato_facoltativo") })).toHaveFocus();

    const thumbDown = screen.getByRole("button", { name: t("chat.risposta_da_migliorare") });
    await user.click(thumbDown);

    expect(onClearSpy).toHaveBeenCalledWith("msg_1");
    expect(screen.queryByRole("textbox", { name: t("chat.cosa_non_ha_funzionato_facoltativo") })).not.toBeInTheDocument();
    expect(thumbDown).toHaveFocus();
  });

  it("closes the note without stealing focus when switching to thumbs-up", async () => {
    setLanguageSetting("en");
    const { user } = renderIn(
      <MessageActionsHarness initialRating={makeFeedback(-1)} />,
      new MockTransport(),
    );

    await user.click(screen.getByRole("button", { name: t("chat.aggiungi_una_nota") }));
    expect(screen.getByRole("textbox", { name: t("chat.cosa_non_ha_funzionato_facoltativo") })).toHaveFocus();

    const thumbUp = screen.getByRole("button", { name: t("chat.risposta_utile") });
    await user.click(thumbUp);

    expect(screen.queryByRole("textbox", { name: t("chat.cosa_non_ha_funzionato_facoltativo") })).not.toBeInTheDocument();
    expect(thumbUp).toHaveFocus();
  });
});
