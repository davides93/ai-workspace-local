import { useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { MockTransport } from "../../../shared/api/mock";
import type { Feedback, TurnVersionsResponse } from "../../../shared/api/types";
import { setLanguageSetting, t } from "../../../shared/i18n";
import { renderIn, screen, within } from "../../../test-utils/render";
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

function makeVersions(activeIndex: number, total: number): TurnVersionsResponse {
  return {
    anchor_message_id: "user_1",
    active_index: activeIndex,
    total,
    versions: Array.from({ length: total }, (_, i) => ({
      id: `ver_${i + 1}`,
      index: i + 1,
      created_at: "2026-12-14T12:00:00.000Z",
      active: i + 1 === activeIndex,
    })),
  };
}

function VersionSwitcherHarness({
  initialIndex = 2,
  total = 2,
  onSwitchSpy,
}: {
  initialIndex?: number;
  total?: number;
  onSwitchSpy?: (messageId: string, versionId: string) => void;
}) {
  const [activeIndex, setActiveIndex] = useState(initialIndex);
  const versions = makeVersions(activeIndex, total);
  return (
    <div>
      <button type="button" onClick={() => setActiveIndex(activeIndex === 1 ? total : 1)}>
        External switch
      </button>
      <MessageActions
        messageId="msg_1"
        text="Assistant reply"
        rateable={false}
        onRate={() => {}}
        onClear={() => {}}
        versions={versions}
        onSwitchVersion={async (id, versionId) => {
          onSwitchSpy?.(id, versionId);
          const next = versions.versions.find((v) => v.id === versionId);
          if (next) setActiveIndex(next.index);
          return !!next;
        }}
      />
    </div>
  );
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
    expect(
      screen.queryByRole("textbox", { name: t("chat.cosa_non_ha_funzionato_facoltativo") }),
    ).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: t("chat.modifica_la_nota") })).toHaveFocus();
  });

  it("restores focus to the note trigger when clicking Close", async () => {
    setLanguageSetting("en");
    const { user } = renderIn(<MessageActionsHarness initialRating={makeFeedback(-1)} />, new MockTransport());

    const noteTrigger = screen.getByRole("button", { name: t("chat.aggiungi_una_nota") });
    await user.click(noteTrigger);
    expect(screen.getByRole("textbox", { name: t("chat.cosa_non_ha_funzionato_facoltativo") })).toHaveFocus();

    await user.click(screen.getByRole("button", { name: t("chat.chiudi") }));

    expect(
      screen.queryByRole("textbox", { name: t("chat.cosa_non_ha_funzionato_facoltativo") }),
    ).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: t("chat.aggiungi_una_nota") })).toHaveFocus();
  });

  it("restores focus to the note trigger when pressing Escape inside the note form", async () => {
    setLanguageSetting("en");
    const { user } = renderIn(<MessageActionsHarness initialRating={makeFeedback(-1)} />, new MockTransport());

    await user.click(screen.getByRole("button", { name: t("chat.aggiungi_una_nota") }));
    expect(screen.getByRole("textbox", { name: t("chat.cosa_non_ha_funzionato_facoltativo") })).toHaveFocus();

    await user.keyboard("{Escape}");

    expect(
      screen.queryByRole("textbox", { name: t("chat.cosa_non_ha_funzionato_facoltativo") }),
    ).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: t("chat.aggiungi_una_nota") })).toHaveFocus();
  });

  it("closes the note without restoring focus when clearing the thumbs-down rating", async () => {
    setLanguageSetting("en");
    const onClearSpy = vi.fn();
    const { user } = renderIn(
      <MessageActionsHarness initialRating={makeFeedback(-1)} onClearSpy={onClearSpy} />,
      new MockTransport(),
    );

    await user.click(screen.getByRole("button", { name: t("chat.aggiungi_una_nota") }));
    expect(screen.getByRole("textbox", { name: t("chat.cosa_non_ha_funzionato_facoltativo") })).toHaveFocus();

    const thumbDown = screen.getByRole("button", { name: t("chat.risposta_da_migliorare") });
    await user.click(thumbDown);

    expect(onClearSpy).toHaveBeenCalledWith("msg_1");
    expect(
      screen.queryByRole("textbox", { name: t("chat.cosa_non_ha_funzionato_facoltativo") }),
    ).not.toBeInTheDocument();
    expect(thumbDown).toHaveFocus();
  });

  it("closes the note without stealing focus when switching to thumbs-up", async () => {
    setLanguageSetting("en");
    const { user } = renderIn(<MessageActionsHarness initialRating={makeFeedback(-1)} />, new MockTransport());

    await user.click(screen.getByRole("button", { name: t("chat.aggiungi_una_nota") }));
    expect(screen.getByRole("textbox", { name: t("chat.cosa_non_ha_funzionato_facoltativo") })).toHaveFocus();

    const thumbUp = screen.getByRole("button", { name: t("chat.risposta_utile") });
    await user.click(thumbUp);

    expect(
      screen.queryByRole("textbox", { name: t("chat.cosa_non_ha_funzionato_facoltativo") }),
    ).not.toBeInTheDocument();
    expect(thumbUp).toHaveFocus();
  });

  it("exposes a descriptive localized group label and announces version changes without initial mount chatter", async () => {
    setLanguageSetting("en");
    const { user } = renderIn(<VersionSwitcherHarness initialIndex={2} total={2} />, new MockTransport());

    const group = screen.getByRole("group", { name: t("chat.versioni_risposta") });
    const status = within(group).getByRole("status");
    expect(status).toHaveAttribute("aria-live", "polite");
    expect(status).toHaveAttribute("aria-atomic", "true");
    expect(status).toHaveTextContent("");

    await user.click(within(group).getByRole("button", { name: t("chat.versione_precedente") }));
    expect(status).toHaveTextContent(t("chat.versione_stato", { current: 1, total: 2 }));

    await user.click(within(group).getByRole("button", { name: t("chat.versione_successiva") }));
    expect(status).toHaveTextContent(t("chat.versione_stato", { current: 2, total: 2 }));
  });

  it("moves focus to the opposite enabled button when reaching version boundaries in both directions", async () => {
    setLanguageSetting("en");
    const onSwitchSpy = vi.fn();
    const { user } = renderIn(
      <VersionSwitcherHarness initialIndex={2} total={2} onSwitchSpy={onSwitchSpy} />,
      new MockTransport(),
    );

    const group = screen.getByRole("group", { name: t("chat.versioni_risposta") });
    const prevBtn = within(group).getByRole("button", { name: t("chat.versione_precedente") });
    const nextBtn = within(group).getByRole("button", { name: t("chat.versione_successiva") });

    // Switching from 2/2 -> 1/2 disables Previous and moves focus to Next.
    await user.click(prevBtn);
    expect(onSwitchSpy).toHaveBeenLastCalledWith("msg_1", "ver_1");
    expect(prevBtn).toBeDisabled();
    expect(nextBtn).toBeEnabled();
    expect(nextBtn).toHaveFocus();

    // Switching from 1/2 -> 2/2 disables Next and moves focus to Previous.
    await user.click(nextBtn);
    expect(onSwitchSpy).toHaveBeenLastCalledWith("msg_1", "ver_2");
    expect(nextBtn).toBeDisabled();
    expect(prevBtn).toBeEnabled();
    expect(prevBtn).toHaveFocus();
  });

  it("keeps focus on the clicked button when switching to a non-boundary version", async () => {
    setLanguageSetting("en");
    const { user } = renderIn(<VersionSwitcherHarness initialIndex={3} total={3} />, new MockTransport());

    const group = screen.getByRole("group", { name: t("chat.versioni_risposta") });
    const prevBtn = within(group).getByRole("button", { name: t("chat.versione_precedente") });

    await user.click(prevBtn);
    expect(prevBtn).toBeEnabled();
    expect(prevBtn).toHaveFocus();
  });

  it("does not steal focus when versions.active_index changes externally", async () => {
    setLanguageSetting("en");
    const { user } = renderIn(<VersionSwitcherHarness initialIndex={2} total={2} />, new MockTransport());

    const externalBtn = screen.getByRole("button", { name: "External switch" });
    await user.click(externalBtn);

    expect(externalBtn).toHaveFocus();
    const group = screen.getByRole("group", { name: t("chat.versioni_risposta") });
    expect(within(group).getByRole("status")).toHaveTextContent(t("chat.versione_stato", { current: 1, total: 2 }));
  });

  it("does not take the focus at the end of a later run when the switch failed", async () => {
    setLanguageSetting("en");
    const actions = (busy: boolean) => (
      <MessageActions
        messageId="msg_1"
        text="Assistant reply"
        rateable={false}
        busy={busy}
        onRate={() => {}}
        onClear={() => {}}
        versions={makeVersions(2, 2)}
        onSwitchVersion={async () => false}
      />
    );
    const { user, rerender } = renderIn(actions(false), new MockTransport());
    const prevBtn = screen.getByRole("button", { name: t("chat.versione_precedente") });
    await user.click(prevBtn);
    prevBtn.blur();

    rerender(actions(true));
    rerender(actions(false));
    expect(prevBtn).toBeEnabled();
    expect(document.body).toHaveFocus();
  });

  it("closes the note when the row shows another version of the reply", async () => {
    setLanguageSetting("en");
    const actions = (id: string) => (
      <MessageActions
        messageId={id}
        text="Assistant reply"
        rateable
        rating={makeFeedback(-1, undefined, id)}
        onRate={() => {}}
        onClear={() => {}}
      />
    );
    const { user, rerender } = renderIn(actions("msg_1"), new MockTransport());
    await user.click(screen.getByRole("button", { name: t("chat.aggiungi_una_nota") }));
    expect(screen.getByRole("textbox")).toBeInTheDocument();
    rerender(actions("msg_2"));
    expect(screen.queryByRole("textbox")).not.toBeInTheDocument();
  });
});
