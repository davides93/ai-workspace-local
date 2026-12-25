import { waitFor } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { MockTransport } from "../../../shared/api/mock";
import type { Lesson } from "../../../shared/api/types";
import { renderIn, screen, within } from "../../../test-utils/render";
import { LessonsPanel } from "./LessonsPanel";

const NOW = "2026-12-14T12:00:00.000Z";

const makeLesson = (id: string, title: string): Lesson => ({
  id,
  agent_id: "operator",
  kind: "skill",
  status: "pending",
  title,
  reason: "Appreso dalla conversazione",
  content: "Contenuto della lezione di esempio.",
  session_id: "ses_1",
  created_at: NOW,
});

describe("LessonsPanel keyboard focus", () => {
  it("moves focus to title input on edit and restores focus to Edit button on cancel", async () => {
    const api = new MockTransport();
    api.lessons = async () => [makeLesson("les_1", "Lezione Uno")];

    const { user } = renderIn(<LessonsPanel />, api);
    const editBtn = await screen.findByRole("button", { name: "Modifica" });
    editBtn.focus();
    await user.keyboard("{Enter}");

    const titleInput = screen.getByRole("textbox", { name: "Titolo" });
    expect(document.activeElement).toBe(titleInput);

    await user.click(screen.getByRole("button", { name: "Annulla le modifiche" }));
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Modifica" }));
  });

  it("moves focus to the next lesson card or empty message when lessons are decided", async () => {
    const api = new MockTransport();
    let list = [makeLesson("les_1", "Lezione Uno"), makeLesson("les_2", "Lezione Due")];
    api.lessons = async () => [...list];
    api.rejectLesson = async (id) => {
      const target = list.find((l) => l.id === id) ?? makeLesson(id, "Scartata");
      list = list.filter((l) => l.id !== id);
      return { ...target, status: "rejected" };
    };

    const { user } = renderIn(<LessonsPanel />, api);
    const firstCard = await screen.findByRole("article", { name: "Lezione Uno" });
    const rejectFirst = within(firstCard).getByRole("button", { name: "Scarta" });
    rejectFirst.focus();
    await user.keyboard("{Enter}");

    await waitFor(() => expect(screen.queryByRole("article", { name: "Lezione Uno" })).toBeNull());
    const secondCard = screen.getByRole("article", { name: "Lezione Due" });
    expect(document.activeElement).toBe(within(secondCard).getByRole("button", { name: "Approva" }));

    // Reject final lesson -> focus moves to the empty message (not document.body)
    await user.click(within(secondCard).getByRole("button", { name: "Scarta" }));
    await waitFor(() => expect(screen.queryByRole("article", { name: "Lezione Due" })).toBeNull());
    expect(document.activeElement).not.toBe(document.body);
    expect(document.activeElement?.textContent).toMatch(/Nessuna lezione in attesa/i);
  });
});
