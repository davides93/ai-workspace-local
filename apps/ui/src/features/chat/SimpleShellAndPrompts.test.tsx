import { screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { MockTransport } from "../../shared/api/mock";
import type { AgEvent } from "../../shared/api/types";
import { renderApp } from "../../test-utils/render";

const SLOW = 30_000;
const box = () => screen.getByRole("textbox", { name: "Messaggio" });

describe("Simple shell unification, ConversationOptions, and hook gating", () => {
  it("opens the command palette from the unified Simple sidebar Ctrl K button", async () => {
    const { user } = await renderApp({ route: "/chat/ses_pdf", mode: "simple" });
    expect(within(screen.getByRole("navigation", { name: "Sezioni" })).getAllByRole("link")).toHaveLength(5);
    const sidebar = screen.getByRole("navigation", { name: "Elenco delle sessioni" }).closest("aside")!;
    expect(within(sidebar).getByText("AI Workspace")).toBeInTheDocument();
    const sessionsHeading = within(sidebar).getByRole("heading", { level: 2, name: "Sessioni" });
    expect(sessionsHeading).toHaveClass("sr-only");
    await user.click(within(sidebar).getByRole("button", { name: /Cerca Ctrl K/ }));
    expect(await screen.findByRole("dialog", { name: "Cerca e comandi" })).toBeInTheDocument();
  });

  it("unifies Privacy and cloud in MoreSheet from the composer footer, syncs routing, and keeps ConversationOptions focused on per-chat options", async () => {
    const api = new MockTransport();
    const setConfig = vi.spyOn(api, "setConfig");
    const setMode = vi.spyOn(api, "setSessionMode");
    const rename = vi.spyOn(api, "renameSession");
    const { user } = await renderApp({ route: "/chat/ses_pdf", mode: "simple", api });

    // Clicking the composer footer privacy button opens MoreSheet with the unified Privacy and cloud card and Documents entry.
    const privacyBtn = await screen.findByRole("button", { name: "Privacy: Maschera · Immagini: Chiedi" });
    await user.click(privacyBtn);
    const more = await screen.findByRole("dialog", { name: "Strumenti rapidi" });
    const privacyCard = within(more).getByTestId("privacy-panel");
    expect(privacyCard).toBeInTheDocument();
    expect(within(more).getByRole("button", { name: "Documenti" })).toBeInTheDocument();
    expect(within(more).queryByText("Avanzate")).toBeNull();
    // No raw runtime identifier in Simple mode notice.
    expect(within(more).getByTestId("more-routing-remote-notice").textContent).not.toContain("remote-openai");

    // Cloud masking and image policy controls are editable directly inside MoreSheet and update the composer footer.
    const maskingGroup = within(privacyCard).getByRole("group", { name: "Mascheramento cloud" });
    const imagesGroup = within(privacyCard).getByRole("group", { name: "Immagini verso il cloud" });
    expect(within(maskingGroup).getByRole("button", { name: "Maschera" })).toHaveAttribute("aria-pressed", "true");
    expect(within(imagesGroup).getByRole("button", { name: "Chiedi" })).toHaveAttribute("aria-pressed", "true");

    await user.click(within(maskingGroup).getByRole("button", { name: "Rigoroso" }));
    await waitFor(() => expect(setConfig).toHaveBeenCalledWith("global", "privacy.cloud_masking_mode", "strict"));
    await user.click(within(imagesGroup).getByRole("button", { name: "Rimuovi" }));
    await waitFor(() => expect(setConfig).toHaveBeenCalledWith("global", "privacy.cloud_image_policy", "strip"));

    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Strumenti rapidi" })).toBeNull());
    const updatedPrivacyBtn = await screen.findByRole("button", { name: "Privacy: Rigoroso · Immagini: Rimuovi" });
    await user.click(updatedPrivacyBtn);
    const reopenedMore = await screen.findByRole("dialog", { name: "Strumenti rapidi" });
    const reopenedPrivacyCard = within(reopenedMore).getByTestId("privacy-panel");

    // Toggling Strict offline mode on writes all 5 keys, disables cloud routing options, and updates the composer footer.
    await user.click(within(reopenedPrivacyCard).getByRole("switch", { name: "Modalità offline rigorosa" }));
    await waitFor(() => expect(setConfig).toHaveBeenCalledWith("global", "routing.mode", "local_only"));
    expect(setConfig).toHaveBeenCalledWith("global", "privacy.allow_cloud_models", false);
    expect(setConfig).toHaveBeenCalledWith("global", "search.provider", "off");
    expect(setConfig).toHaveBeenCalledWith("global", "update.auto_check", false);
    expect(setConfig).toHaveBeenCalledWith("global", "update.auto_download", false);

    const routingGroup = within(reopenedPrivacyCard).getByRole("group", { name: "Routing modelli cloud" });
    await waitFor(() => {
      expect(within(routingGroup).getByRole("button", { name: "Chiedi prima" })).toBeDisabled();
      expect(within(routingGroup).getByRole("button", { name: "Automatico" })).toBeDisabled();
    });

    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Strumenti rapidi" })).toBeNull());
    expect(await screen.findByRole("button", { name: "Offline rigorosa: attiva" })).toBeInTheDocument();

    // ConversationOptions keeps per-chat routing + approval mode + Rename/Delete and omits global PrivacyPanel.
    const meta = screen.getByRole("list", { name: "Come lavora questa sessione" });
    await user.click(within(meta).getByRole("button", { name: /^Opzioni della conversazione/ }));
    const options = await screen.findByRole("dialog", { name: "Opzioni della conversazione" });

    // Editable approval mode
    const approval = within(options).getByRole("combobox", { name: "Approvazione" });
    await user.selectOptions(approval, "auto");
    await waitFor(() => expect(setMode).toHaveBeenCalledWith("ses_pdf", "auto"));

    // No global PrivacyPanel inside ConversationOptions; per-chat routing explains global privacy ceiling.
    expect(within(options).queryByTestId("privacy-panel")).toBeNull();
    expect(within(options).getByTestId("conv-routing-privacy-notice")).toBeInTheDocument();

    // Active-thread Rename & Delete actions
    expect(within(options).getByRole("button", { name: "Elimina chat" })).toBeInTheDocument();
    await user.click(within(options).getByRole("button", { name: "Rinomina" }));
    const renameInput = within(options).getByRole("textbox", { name: "Nuovo titolo della sessione" });
    await user.clear(renameInput);
    await user.type(renameInput, "PDF riordinati{Enter}");
    await waitFor(() => expect(rename).toHaveBeenCalledWith("ses_pdf", "PDF riordinati"));
  });

  it("does not fetch teams in Simple mode for a normal session, but does in Developer mode", async () => {
    const simpleApi = new MockTransport();
    const simpleTeams = vi.spyOn(simpleApi, "teams");
    const { unmount } = await renderApp({ route: "/chat/ses_pdf", mode: "simple", api: simpleApi });
    await waitFor(() => expect(screen.getByRole("textbox", { name: "Messaggio" })).toBeEnabled());
    expect(simpleTeams).not.toHaveBeenCalled();
    unmount();

    const devApi = new MockTransport();
    const devTeams = vi.spyOn(devApi, "teams");
    await renderApp({ route: "/chat/ses_pdf", mode: "developer", api: devApi });
    await waitFor(() => expect(devTeams).toHaveBeenCalled());
  });
});

describe("Interruptible interactive prompts", () => {
  it("keeps the composer unlocked during a choice question with allow_other and answers directly via free text", async () => {
    const api = new MockTransport();
    let emitEvent: ((ev: AgEvent) => void) | null = null;
    vi.spyOn(api, "startRun").mockResolvedValue({ run_id: "run_q1" });
    vi.spyOn(api, "subscribeRun").mockImplementation((_runId, onEvent) => {
      emitEvent = onEvent;
      setTimeout(() => {
        onEvent({ type: "RUN_STARTED", threadId: "ses_pdf", runId: "run_q1" });
        onEvent({
          type: "CUSTOM",
          name: "aiw.question",
          value: {
            id: "q_1",
            run_id: "run_q1",
            kind: "choice",
            title: "Quale cartella preferisci?",
            message: "Scegli una cartella o scrivine un'altra.",
            options: [{ id: "docs", label: "Documenti", description: null }],
            multiple: false,
            allow_other: true,
            fields: [],
            confirm_label: null,
            deny_label: null,
            expires_at: null,
          },
        });
      }, 0);
      return () => true;
    });
    const answerQuestion = vi.spyOn(api, "answerQuestion").mockImplementation(async () => {
      emitEvent?.({
        type: "CUSTOM",
        name: "aiw.question_resolved",
        value: {
          id: "q_1",
          outcome: "answered",
          answer: { selected: [], other: "Scrivania/Archivio", confirmed: null, values: null },
        },
      });
      emitEvent?.({ type: "RUN_FINISHED", threadId: "ses_pdf", runId: "run_q1" });
    });

    const { user } = await renderApp({ route: "/chat/ses_pdf", mode: "simple", api });
    await user.type(box(), "Aiutami con i file{Enter}");

    await screen.findByText("Quale cartella preferisci?", {}, { timeout: SLOW });
    // Composer stays unlocked with Send button available while paused on the question.
    expect(box()).toBeEnabled();
    expect(
      within(box().closest(".ws-composer") as HTMLElement).getByRole("button", { name: "Invia" }),
    ).toBeInTheDocument();

    await user.type(box(), "Scrivania/Archivio{Enter}");
    await waitFor(() =>
      expect(answerQuestion).toHaveBeenCalledWith("q_1", {
        action: "answer",
        selected: null,
        other: "Scrivania/Archivio",
        confirmed: null,
        values: null,
      }),
    );
    expect(api.startRun).toHaveBeenCalledTimes(1);
  });

  it("supersedes an open secret request via startRun when the user sends a normal message, never providing a secret", async () => {
    const api = new MockTransport();
    let runCount = 0;
    const startRun = vi.spyOn(api, "startRun").mockImplementation(async () => {
      runCount += 1;
      return { run_id: `run_s${runCount}` };
    });
    vi.spyOn(api, "subscribeRun").mockImplementation((runId, onEvent) => {
      setTimeout(() => {
        onEvent({ type: "RUN_STARTED", threadId: "ses_pdf", runId });
        if (runId === "run_s1") {
          onEvent({
            type: "CUSTOM",
            name: "aiw.secret_request",
            value: {
              id: "sec_1",
              run_id: "run_s1",
              target: "setting:search.brave_api_key",
              label: "Chiave Brave Search",
              reason: "Serve per la ricerca web",
              destination: "Brave Search (api.search.brave.com)",
              expires_at: null,
            },
          });
        } else {
          onEvent({ type: "TEXT_MESSAGE_CONTENT", messageId: "m_2", delta: "Va bene, parliamo d'altro." });
          onEvent({ type: "RUN_FINISHED", threadId: "ses_pdf", runId });
        }
      }, 0);
      return () => true;
    });
    const answerSecret = vi.spyOn(api, "answerSecretRequest").mockResolvedValue({ stored: false });

    const { user } = await renderApp({ route: "/chat/ses_pdf", mode: "simple", api });
    await user.type(box(), "Cerca sul web{Enter}");

    await screen.findByText("Chiave Brave Search", {}, { timeout: SLOW });
    expect(box()).toBeEnabled();
    expect(screen.getByRole("button", { name: "Invia" })).toBeInTheDocument();

    await user.type(box(), "Lascia stare, riassumi i miei PDF{Enter}");
    await waitFor(() => expect(startRun).toHaveBeenCalledTimes(2));
    expect(startRun).toHaveBeenLastCalledWith(
      "ses_pdf",
      "Lascia stare, riassumi i miei PDF",
      undefined,
      "auto",
      undefined,
    );
    expect(answerSecret).not.toHaveBeenCalled();
    expect(await screen.findByText("Va bene, parliamo d'altro.", {}, { timeout: SLOW })).toBeInTheDocument();
  });
});
