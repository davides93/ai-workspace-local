import { screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { ApprovalRequest } from "../../../shared/api/types";
import { renderIn } from "../../../test-utils/render";
import { ApprovalCard, type ApprovalCardProps } from "./ApprovalCard";

// The card as a person uses it (the markup without a DOM is in ApprovalCard.test.ts; the flow in the browser in e2e/flows/approvals.spec.ts).
const request = (over: Partial<ApprovalRequest> = {}): ApprovalRequest => ({
  id: "ap_1",
  run_id: "run_1",
  tool: "shell",
  args: { command: "mkdir 2024 2025", cwd: "~/Downloads" },
  reason: "Il comando sposta file nella cartella Downloads.",
  risk: "medium",
  ...over,
});
const show = (props: Partial<ApprovalCardProps> = {}) => {
  const onRespond = vi.fn();
  const view = renderIn(<ApprovalCard request={request()} onRespond={onRespond} allowRemember {...props} />);
  return { ...view, onRespond };
};

describe("ApprovalCard", () => {
  it("is an article named by its tool, with the risk, the reason and the three decisions", () => {
    show();
    const card = screen.getByRole("article", { name: "shell" });
    expect(within(card).getByText("rischio medio")).toBeInTheDocument();
    expect(within(card).getByText("Il comando sposta file nella cartella Downloads.")).toBeInTheDocument();
    expect(within(card).getByRole("button", { name: "Consenti" })).toBeEnabled();
    expect(within(card).getByRole("button", { name: "Consenti per la sessione" })).toBeEnabled();
    expect(within(card).getByRole("button", { name: "Nega" })).toBeEnabled();
  });

  it("each button reports its decision, and only «Consenti per la sessione» asks to remember", async () => {
    const { user, onRespond } = show();
    await user.click(screen.getByRole("button", { name: "Consenti" }));
    await user.click(screen.getByRole("button", { name: "Consenti per la sessione" }));
    await user.click(screen.getByRole("button", { name: "Nega" }));
    expect(onRespond.mock.calls).toEqual([["allow"], ["allow", true], ["deny"]]);
  });

  it("while the answer is on its way every button is off", () => {
    show({ pending: true });
    for (const name of ["Consenti", "Consenti per la sessione", "Nega"])
      expect(screen.getByRole("button", { name })).toBeDisabled();
  });

  it("the simple interface does not offer «per la sessione»: the caller does not ask for it", () => {
    show({ allowRemember: false });
    expect(screen.queryByRole("button", { name: "Consenti per la sessione" })).toBeNull();
    expect(screen.getByRole("button", { name: "Consenti" })).toBeInTheDocument();
  });

  it("the arguments are one line, and the JSON opens on demand with its colours", async () => {
    const { user } = show();
    const details = document.querySelector<HTMLElement>(".apv-summary")!.closest("details")!;
    expect(details.querySelector(".apv-summary")).toHaveTextContent("mkdir 2024 2025");
    expect(details).not.toHaveAttribute("open");
    await user.click(within(details).getByText("Argomenti", { selector: ".apv-more" }));
    expect(details).toHaveAttribute("open");
    await waitFor(() => expect(details.querySelector(".tok-attr")).not.toBeNull());
    expect(details.querySelector("pre code")?.textContent).toBe(
      JSON.stringify({ command: "mkdir 2024 2025", cwd: "~/Downloads" }, null, 2),
    );
  });

  it("a decided card shows the decision and no buttons", () => {
    const { rerender } = show({ resolved: true });
    expect(screen.getByText("Consentito")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Consenti" })).toBeNull();
    rerender(<ApprovalCard request={request()} resolved={false} onRespond={vi.fn()} />);
    expect(screen.getByText("Negato")).toBeInTheDocument();
  });

  it("the shortcut hints (Alt+Shift+A, Alt+Shift+N) show only when asked, and are not read out as part of the name", () => {
    show({ showShortcuts: true });
    const allow = screen.getByRole("button", { name: "Consenti" });
    expect(allow).toHaveAttribute("aria-keyshortcuts", "Alt+Shift+A");
    expect(within(allow).getByText("Alt+Shift+A")).toHaveAttribute("aria-hidden", "true");
    const deny = screen.getByRole("button", { name: "Nega" });
    expect(deny).toHaveAttribute("aria-keyshortcuts", "Alt+Shift+N");
    expect(within(deny).getByText("Alt+Shift+N")).toHaveAttribute("aria-hidden", "true");
  });

  it("a selectable card reports being selected when it is clicked or focused", async () => {
    const onSelect = vi.fn();
    const { user, rerender } = show({ onSelect, selected: true });
    const card = screen.getByRole("article", { name: "shell" });
    expect(card).toHaveAttribute("aria-current", "true");
    expect(card).toHaveAttribute("tabindex", "-1");
    expect(card).toHaveAttribute("data-approval-card", "");
    await user.click(screen.getByRole("button", { name: "Nega" }));
    expect(onSelect).toHaveBeenCalled();

    // Inline cards without onSelect stay non-focusable.
    rerender(<ApprovalCard request={request()} onRespond={vi.fn()} />);
    const inlineCard = screen.getByRole("article", { name: "shell" });
    expect(inlineCard).not.toHaveAttribute("tabindex");
    expect(inlineCard).not.toHaveAttribute("data-approval-card");
  });

  it("after reading outside content a waiting card says so (and a management tool never offers «per la sessione»)", () => {
    show({ afterExternal: true, request: request({ tool: "aiw_model_download" }) });
    expect(screen.getByText("Richiesta arrivata dopo la lettura di contenuti esterni.")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Consenti per la sessione" })).toBeNull();
  });

  it("renders cloud_image_consent with one-click Allow image once and Keep stripped actions", async () => {
    const { user, onRespond } = show({
      request: request({
        tool: "cloud_image_consent",
        args: { runtime: "remote-openai", runtime_name: "OpenAI", model: "gpt-4o", image_count: 1 },
        reason: "1 attached image held",
      }),
    });
    expect(screen.getByText("Privacy cloud · Immagine in attesa")).toBeInTheDocument();
    expect(screen.getByText(/OpenAI \(gpt-4o\)/)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Consenti per la sessione" })).toBeNull();
    await user.click(screen.getByRole("button", { name: "Consenti immagine una volta" }));
    await user.click(screen.getByRole("button", { name: "Mantieni rimossa" }));
    expect(onRespond.mock.calls).toEqual([["allow"], ["deny"]]);
  });

  it("renders a dedicated CloudEscalationCard for cloud_escalation with structured fields and no raw tool name", async () => {
    const { user, onRespond } = show({
      request: request({
        tool: "cloud_escalation",
        args: {
          runtime: "remote-openai",
          runtime_name: "OpenAI Remote",
          model: "gpt-4o",
          reason: "Nessun modello locale supporta le immagini",
          privacy_mode: "mask",
          image_policy: "ask",
        },
        reason: "Invio al cloud",
      }),
    });
    const card = screen.getByTestId("cloud-escalation-card");
    expect(within(card).getByText("Inviare questa richiesta a un modello cloud?")).toBeInTheDocument();
    expect(within(card).getByText("gpt-4o")).toBeInTheDocument();
    expect(within(card).getByText("OpenAI Remote")).toBeInTheDocument();
    expect(within(card).getByText("Nessun modello locale supporta le immagini")).toBeInTheDocument();
    expect(within(card).getByText("Mascheramento")).toBeInTheDocument();
    expect(within(card).getByText("Attivo — segreti e dati personali mascherati prima dell'invio")).toBeInTheDocument();
    expect(within(card).getByText("Immagini")).toBeInTheDocument();
    expect(within(card).getByText("Chiedi prima di inviare immagini")).toBeInTheDocument();
    expect(
      within(card).getByText("Questo messaggio e il suo contesto lasceranno il tuo dispositivo."),
    ).toBeInTheDocument();
    expect(within(card).queryByText("cloud_escalation")).toBeNull();
    // Raw JSON details stay collapsed by default.
    const details = card.querySelector("details")!;
    expect(details).not.toHaveAttribute("open");
    await user.click(within(card).getByRole("button", { name: "Invia una volta" }));
    await user.click(within(card).getByRole("button", { name: "Consenti per questa chat" }));
    await user.click(within(card).getByRole("button", { name: "Resta in locale" }));
    expect(onRespond.mock.calls).toEqual([["allow"], ["allow", true], ["deny"]]);
  });

  it("hides policy rows in CloudEscalationCard when privacy_mode or image_policy are absent or unrecognized", () => {
    show({
      request: request({
        tool: "cloud_escalation",
        args: {
          runtime: "remote-openai",
          runtime_name: "OpenAI Remote",
          model: "gpt-4o",
          reason: "Contesto lungo",
          privacy_mode: "unknown_mode",
        },
        reason: "Invio al cloud",
      }),
    });
    const card = screen.getByTestId("cloud-escalation-card");
    expect(within(card).queryByText("Mascheramento")).toBeNull();
    expect(within(card).queryByText("Immagini")).toBeNull();
    expect(
      within(card).getByText("Questo messaggio e il suo contesto lasceranno il tuo dispositivo."),
    ).toBeInTheDocument();
  });

  it("exposes Alt+Shift+A and Alt+Shift+N shortcuts on cloud_image_consent when showShortcuts is true", () => {
    show({
      showShortcuts: true,
      request: request({
        tool: "cloud_image_consent",
        args: { runtime: "remote-openai", runtime_name: "OpenAI", model: "gpt-4o", image_count: 1 },
        reason: "1 attached image held",
      }),
    });
    const allow = screen.getByRole("button", { name: "Consenti immagine una volta" });
    expect(allow).toHaveAttribute("aria-keyshortcuts", "Alt+Shift+A");
    expect(within(allow).getByText("Alt+Shift+A")).toHaveAttribute("aria-hidden", "true");
    const deny = screen.getByRole("button", { name: "Mantieni rimossa" });
    expect(deny).toHaveAttribute("aria-keyshortcuts", "Alt+Shift+N");
    expect(within(deny).getByText("Alt+Shift+N")).toHaveAttribute("aria-hidden", "true");
  });

  it("exposes Alt+Shift+A and Alt+Shift+N shortcuts and a visible aria-describedby chat hint on CloudEscalationCard", () => {
    const cloudReq = request({
      tool: "cloud_escalation",
      args: {
        runtime: "remote-openai",
        runtime_name: "OpenAI Remote",
        model: "gpt-4o",
        reason: "Nessun modello locale supporta le immagini",
      },
      reason: "Invio al cloud",
    });
    const { rerender } = show({ showShortcuts: true, allowRemember: true, request: cloudReq });
    const card = screen.getByTestId("cloud-escalation-card");
    const sendOnce = within(card).getByRole("button", { name: "Invia una volta" });
    expect(sendOnce).toHaveAttribute("aria-keyshortcuts", "Alt+Shift+A");
    expect(within(sendOnce).getByText("Alt+Shift+A")).toHaveAttribute("aria-hidden", "true");

    const keepLocal = within(card).getByRole("button", { name: "Resta in locale" });
    expect(keepLocal).toHaveAttribute("aria-keyshortcuts", "Alt+Shift+N");
    expect(within(keepLocal).getByText("Alt+Shift+N")).toHaveAttribute("aria-hidden", "true");

    const allowChat = within(card).getByRole("button", { name: "Consenti per questa chat" });
    const hintText = "Non chiedere più conferma per l'invio al cloud in questa conversazione";
    const hint = within(card).getByText(hintText);
    expect(hint).toBeVisible();
    expect(allowChat).not.toHaveAttribute("title");
    expect(allowChat).toHaveAttribute("aria-describedby", hint.id);
    expect(allowChat).toHaveAccessibleDescription(hintText);

    // When allowRemember is false, neither the button nor the helper note is rendered.
    rerender(<ApprovalCard request={cloudReq} onRespond={vi.fn()} allowRemember={false} showShortcuts />);
    expect(within(card).queryByRole("button", { name: "Consenti per questa chat" })).toBeNull();
    expect(within(card).queryByText(hintText)).toBeNull();

    // When resolved is defined, neither action buttons nor helper note is rendered.
    rerender(<ApprovalCard request={cloudReq} onRespond={vi.fn()} allowRemember resolved={true} showShortcuts />);
    expect(within(card).queryByRole("button", { name: "Consenti per questa chat" })).toBeNull();
    expect(within(card).queryByText(hintText)).toBeNull();
  });
});
