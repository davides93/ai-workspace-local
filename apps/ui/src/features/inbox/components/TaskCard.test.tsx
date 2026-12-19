import { screen, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { BackgroundTask } from "../../../shared/api/types";
import { renderIn } from "../../../test-utils/render";
import { type TaskActions, TaskCard } from "./TaskCard";

const pausedTask: BackgroundTask = {
  id: "tsk_1",
  title: "Riordina i documenti",
  instruction: "Riordina i PDF",
  agent_id: "default",
  session_id: "ses_1",
  origin: "user",
  status: "paused",
  pause_reason: "quiet_hours",
  pause_text: "In pausa per orario di silenzio",
  auto_resume: true,
  stopping: false,
  forced: false,
  segments: 1,
  run_ids: ["run_1"],
  limits: {
    max_turns: 10,
    max_seconds: 600,
    max_tokens: 40_000,
  },
  progress: {
    turns: 2,
    tokens: 1200,
    seconds: 30,
  },
  instructions: [],
  notes: [],
  created_at: new Date().toISOString(),
  updated_at: new Date().toISOString(),
};

describe("TaskCard refusal alert live region", () => {
  it("keeps role=alert mounted and announces HTTP 409 refusal without stealing focus", async () => {
    const actions: TaskActions = {
      pause: vi.fn(),
      resume: vi.fn((_v, done) => {
        done?.onError?.({ status: 409, message: "Orario di silenzio attivo: usa Riprendi comunque." });
      }),
      cancel: vi.fn(),
      send: vi.fn(),
      respond: vi.fn(),
    };

    const { user } = renderIn(<TaskCard task={pausedTask} busy={false} actions={actions} />);

    // Alert region is mounted before any refusal occurs.
    const alertRegion = screen.getByRole("alert");
    expect(alertRegion).toBeEmptyDOMElement();

    const resumeBtn = screen.getByRole("button", { name: "Riprendi" });
    resumeBtn.focus();
    expect(resumeBtn).toHaveFocus();

    await user.click(resumeBtn);

    // Same mounted alert container now holds the HTTP 409 refusal message.
    expect(screen.getByRole("alert")).toBe(alertRegion);
    expect(within(alertRegion).getByText("Orario di silenzio attivo: usa Riprendi comunque.")).toBeInTheDocument();
    // Focus stays intact and is not stolen onto the alert.
    expect(alertRegion.contains(document.activeElement)).toBe(false);
  });
});
