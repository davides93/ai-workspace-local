import { act, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { MockTransport } from "../../shared/api/mock";
import type { AgEvent, DownloadProgress, EmailDraft, Session } from "../../shared/api/types";
import { renderApp } from "../../test-utils/render";
import { seedComposer, takeComposerSeed } from "./model/composerSeed";
import { setDraft } from "./model/drafts";

class EmptySessionsMock extends MockTransport {
  private created: Session[] = [];
  private activeDownloads: DownloadProgress[];
  private pendingDrafts: EmailDraft[];

  constructor(opts?: { downloads?: DownloadProgress[]; emailDrafts?: EmailDraft[] }) {
    super();
    this.activeDownloads = opts?.downloads ?? [];
    this.pendingDrafts = opts?.emailDrafts ?? [];
  }

  override async sessions() {
    return structuredClone(this.created);
  }

  override async createSession(input: { agent_id: string; title?: string; isolation?: "none" | "worktree" }) {
    const s = await super.createSession(input);
    this.created.unshift(s);
    return s;
  }

  override async downloads() {
    return structuredClone(this.activeDownloads);
  }

  override async emailDrafts() {
    return structuredClone(this.pendingDrafts);
  }
}

// The chat view inside the whole shell, against the demo transport, in both interface modes. What the browser does with the layout
// (scrolling, the phone sheet) is in the Playwright tests; here the structure, the rules of each mode and the run of a message.
const SLOW = 30_000;
const log = () => screen.getByRole("log", { name: "Conversazione" });
const box = () => screen.getByRole("textbox", { name: "Messaggio" });

describe("chat, simple interface", () => {
  it("shows the Assistente's chat with the 5-section simple rail and no technical chat controls", async () => {
    await renderApp({ route: "/chat", mode: "simple" });
    // The address of the last chat is filled in, like the browser would.
    await waitFor(() => expect(location.hash).toBe("#/chat/ses_pdf"));
    expect(within(log()).getByText(/Quanti PDF ci sono in Downloads/)).toBeInTheDocument();
    expect(box()).toBeEnabled();
    expect(screen.getByRole("button", { name: "Invia" })).toBeInTheDocument();
    const nav = screen.getByRole("navigation", { name: "Sezioni" });
    expect(within(nav).getAllByRole("link")).toHaveLength(5);
    expect(screen.getByRole("navigation", { name: "Elenco delle sessioni" })).toBeInTheDocument();
    // Simple mode lets users choose an assistant, while hiding developer-only controls (teams, worktree, Prompt MCP).
    const assistantPicker = screen.getByLabelText("Assistente della nuova chat");
    expect(assistantPicker).toBeInTheDocument();
    expect(within(assistantPicker).queryByText("Squadre")).toBeNull();
    expect(screen.queryByText("Isola in un worktree git")).toBeNull();
    expect(screen.queryByRole("button", { name: "Prompt MCP" })).toBeNull();
    // Every link of the page stays within the 5 allowed simple sections.
    const hrefs = [...document.querySelectorAll("a[href]")]
      .map((a) => a.getAttribute("href") ?? "")
      .filter((h) => h.startsWith("#/"));
    expect(
      hrefs.filter((h) => !/^#\/($|chat(\/|\?|$)|agents(\/|\?|$)|models(\/|\?|$)|settings(\/|\?|$))/.test(h)),
    ).toEqual([]);
    // Idle Simple chat hides raw model IDs, duplicate composer routing, and the idle branch button; uses concise search placeholder.
    const meta = screen.getByRole("list", { name: "Come lavora questa sessione" });
    expect(meta).not.toHaveTextContent("qwen3.5-35b-a3b-q4_k_m");
    expect(within(meta).getByText("Locale")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Chiedi in un nuovo branch" })).toBeNull();
    const composer = box().closest(".ws-composer") as HTMLElement;
    expect(within(composer).queryByText("Locale")).toBeNull();
    expect(composer).not.toHaveTextContent("qwen3.5-35b-a3b-q4_k_m");
    expect(screen.getByRole("searchbox", { name: "Cerca nelle sessioni" })).toHaveAttribute(
      "placeholder",
      "Cerca chat",
    );
  });

  it("shows a Developer-view interstitial for a Developer-only section while keeping Settings accessible in simple mode", async () => {
    const first = await renderApp({ route: "/settings", mode: "simple" });
    await waitFor(() => expect(location.hash).toBe("#/settings"));
    expect(await screen.findByRole("heading", { name: "Impostazioni", level: 1 })).toBeInTheDocument();
    first.unmount();

    await renderApp({ route: "/evals", mode: "simple" });
    await waitFor(() => expect(location.hash).toBe("#/evals"));
    expect(
      await screen.findByRole("heading", { name: "«Valutazioni» è nella vista Sviluppatore" }),
    ).toBeInTheDocument();
  });

  it("a new chat is the Assistente's and says how it works in words: the approval mode, no sandbox, the model as text", async () => {
    const { user } = await renderApp({ route: "/chat/ses_pdf", mode: "simple" });
    await user.click(screen.getByRole("button", { name: "Nuova" }));
    await screen.findByRole("heading", { name: "Cosa vuoi fare?" });
    expect(
      within(screen.getByRole("navigation", { name: "Elenco delle sessioni" })).getByRole("button", {
        name: /^Nuova sessione.*Assistente/,
      }),
    ).toBeInTheDocument();
    const meta = screen.getByRole("list", { name: "Come lavora questa sessione" });
    // The header carries one control, the model; the approval mode is in its options.
    expect(within(meta).queryByText("Sandbox")).toBeNull();
    expect(within(meta).queryAllByRole("link")).toHaveLength(0);
    expect(within(meta).queryByText("Approvazione")).toBeNull();
    await user.click(within(meta).getByRole("button", { name: /^Opzioni della conversazione/ }));
    const options = await screen.findByRole("dialog", { name: "Opzioni della conversazione" });
    expect(options).toHaveTextContent("Approvazione");
    expect(options).toHaveTextContent("Chiedi");
    expect(meta).not.toHaveTextContent("Qwen3-8B");
    expect(options).toHaveTextContent("hf-cache:Qwen/Qwen3-8B-GGUF/Qwen3-8B-Q4_K_M.gguf");
    await user.keyboard("{Escape}");
    // The model of this conversation can be switched from the same options.
    await user.click(within(meta).getByRole("button", { name: /^Opzioni della conversazione/ }));
    const again = await screen.findByRole("dialog", { name: "Opzioni della conversazione" });
    const picker = within(again).getByRole("combobox", { name: "Cambia modello" });
    expect(picker).toHaveValue("");
    const other = within(picker)
      .getAllByRole("option")
      .find((o) => (o as HTMLOptionElement).value !== "") as HTMLOptionElement;
    await user.selectOptions(picker, other.value);
    await waitFor(() =>
      expect(
        within(screen.getByRole("dialog", { name: "Opzioni della conversazione" })).getByRole("combobox", {
          name: "Cambia modello",
        }),
      ).toHaveValue(other.value),
    );
    await user.keyboard("{Escape}");
    // It starts from tasks of everyday life: a card puts its sentence in the message box without sending it.
    const ideas = screen.getByRole("list", { name: "Idee per iniziare" });
    expect(within(ideas).getAllByRole("button")).toHaveLength(6);
    await user.click(within(ideas).getByRole("button", { name: /Prepara la mia giornata/ }));
    expect(box()).toHaveValue("Guarda il mio calendario di oggi e preparami un piano della giornata.");
  });

  it("a failed run ends the history with a note that offers inline retry, not ask-the-assistant or the runtime page", async () => {
    await renderApp({ route: "/chat/ses_bug", mode: "simple" });
    expect(await within(log()).findByText(/memoria video esaurita/)).toBeInTheDocument();
    expect(within(log()).getByRole("button", { name: "Riprova" })).toBeInTheDocument();
    expect(within(log()).queryByRole("button", { name: /^Chiedi all'assistente/ })).toBeNull();
    expect(within(log()).queryByRole("link", { name: /Apri i runtime/ })).toBeNull();
  });

  it("a message starts a run: the reply streams in, a confirmation asks, and allowing lets the run finish", async () => {
    const { user } = await renderApp({ route: "/chat/ses_ui", mode: "simple" });
    await user.type(box(), "Ordina i PDF in Downloads{Enter}");
    expect(
      await within(log()).findByText("Inizio guardando cosa c'è nella cartella Downloads.", {}, { timeout: SLOW }),
    ).toBeInTheDocument();
    // While it works the message box says so and offers to stop.
    expect(screen.getByRole("button", { name: "Ferma" })).toBeInTheDocument();
    const card = await screen.findByRole("article", { name: "shell" }, { timeout: SLOW });
    expect(within(card).getByText("Serve la tua conferma")).toBeInTheDocument();
    await user.click(within(card).getByRole("button", { name: "Consenti" }));
    await waitFor(() => expect(screen.queryByRole("button", { name: "Ferma" })).toBeNull(), { timeout: SLOW });
    expect(within(log()).getByText("Consentito")).toBeInTheDocument();
  }, 60_000);

  it("refusing the confirmation ends the run with the agent's own words", async () => {
    const { user } = await renderApp({ route: "/chat/ses_pdf", mode: "simple" });
    await user.type(box(), "Ordina i PDF in Downloads{Enter}");
    const card = await screen.findByRole("article", { name: "shell" }, { timeout: SLOW });
    await user.click(within(card).getByRole("button", { name: "Nega" }));
    expect(await within(log()).findByText(/Ok, non sposto nulla/, {}, { timeout: SLOW })).toBeInTheDocument();
    expect(within(screen.getAllByRole("article", { name: "shell" }).at(-1)!).getByText("Negato")).toBeInTheDocument();
  }, 60_000);

  it("shows the proactive strip and rail badge, opens the drawer to review briefing and proposals, and hides the strip when calm", async () => {
    const { user } = await renderApp({ route: "/chat/ses_pdf", mode: "simple" });
    const strip = await screen.findByRole("region", { name: "Aggiornamenti dall'assistente" });
    expect(within(strip).getByText("Riepilogo del mattino pronto")).toBeInTheDocument();
    expect(within(strip).getByText("2 proposte in attesa")).toBeInTheDocument();
    const sidebar = screen.getByRole("complementary", { name: "Sessioni" });
    expect(within(sidebar).getByRole("button", { name: "Altro 2 proposte in attesa" })).toBeInTheDocument();
    expect(sidebar.querySelector(".ws-foot-menu-wrap .nav-badge")).toHaveTextContent("2");

    await user.click(within(strip).getByRole("button", { name: "Rivedi" }));
    const drawer = await screen.findByRole("dialog", { name: "Dal tuo assistente" });
    expect(within(drawer).getByRole("button", { name: "Controlla adesso" })).toBeInTheDocument();
    expect(within(drawer).getByRole("region", { name: "Sicurezza in background" })).toBeInTheDocument();
    expect(within(drawer).getByRole("region", { name: "Routine programmate" })).toBeInTheDocument();
    expect(within(drawer).getByText("Il riepilogo di oggi")).toBeInTheDocument();
    expect(within(drawer).getByText("Riordinare le fatture in Scaricati")).toBeInTheDocument();

    // Dismiss the briefing and both proposals: active demo tasks and decided proposals stay visible in the drawer
    // instead of an empty state, and the strip keeps surfacing the running background task.
    await user.click(within(drawer).getByRole("button", { name: "Fatto" }));
    await waitFor(() => expect(within(drawer).queryByText("Il riepilogo di oggi")).toBeNull());
    while (within(drawer).queryAllByRole("button", { name: "Scarta" }).length > 0) {
      await user.click(within(drawer).getAllByRole("button", { name: "Scarta" })[0]);
      await waitFor(() => expect(within(drawer).queryAllByRole("button", { name: "Scarta" }).length).toBeLessThan(2));
    }
    await waitFor(() => expect(within(drawer).queryByRole("button", { name: "Scarta" })).toBeNull());
    expect(within(drawer).queryByText("Nessuna proposta per ora")).toBeNull();
    expect(within(drawer).getByRole("region", { name: "Lavori in background" })).toBeInTheDocument();
    expect(within(drawer).getByRole("region", { name: "Fatte" })).toBeInTheDocument();
    await user.keyboard("{Escape}");
    const runningStrip = await screen.findByRole("region", { name: "Aggiornamenti dall'assistente" });
    expect(within(runningStrip).getByText("1 lavoro in corso")).toBeInTheDocument();
  });

  it("manages proactive level and Kill Switch recovery from MoreSheet and offers one-click opt-in on empty chat when off", async () => {
    const { user } = await renderApp({ route: "/chat/ses_pdf", mode: "simple" });
    const sidebar = screen.getByRole("complementary", { name: "Sessioni" });
    await user.click(within(sidebar).getByRole("button", { name: /^Altro/ }));
    const menu = await screen.findByRole("dialog", { name: "Strumenti rapidi" });
    const proactiveGroup = within(menu).getByRole("group", { name: "Assistente proattivo" });
    expect(within(proactiveGroup).getByRole("button", { name: "Propone" })).toHaveAttribute("aria-pressed", "true");

    // Trigger Kill Switch: confirmation modal opens, confirming shows halted banner in MoreSheet, and Resume clears it.
    await user.click(within(menu).getByRole("button", { name: /Kill switch/ }));
    const confirmDialog = await screen.findByRole("dialog", { name: "Attivare il kill switch?" });
    await user.click(within(confirmDialog).getByRole("button", { name: "Ferma tutto" }));
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Attivare il kill switch?" })).toBeNull());
    expect(await within(menu).findByText("Assistente proattivo fermato dal Kill switch")).toBeInTheDocument();
    await user.click(within(menu).getByRole("button", { name: "Riprendi" }));
    await waitFor(() => expect(within(menu).queryByText("Assistente proattivo fermato dal Kill switch")).toBeNull());

    // Turn proactive off, then open a new empty chat to see the dismissible opt-in card.
    await user.click(within(proactiveGroup).getByRole("button", { name: "Spento" }));
    await waitFor(() =>
      expect(within(proactiveGroup).getByRole("button", { name: "Spento" })).toHaveAttribute("aria-pressed", "true"),
    );
    await user.keyboard("{Escape}");

    await user.click(screen.getByRole("button", { name: "Nuova" }));
    const optin = await screen.findByRole("region", { name: "Vuoi il riepilogo del mattino?" });
    await user.click(within(optin).getByRole("button", { name: "Attiva «Propone»" }));
    await waitFor(() => expect(screen.queryByRole("region", { name: "Vuoi il riepilogo del mattino?" })).toBeNull());
  });
});

describe("chat, Developer interface", () => {
  it("has collapsible sections next to the chat, the choice of the agent for a new chat and the prompts of the MCP servers", async () => {
    const { user } = await renderApp({ route: "/chat/ses_pdf", mode: "developer" });
    const nav = screen.getByRole("navigation", { name: "Sezioni" });
    // Control is expanded by default; expanding Inference reveals Models and Runtimes.
    for (const name of ["Sicurezza", "Attività", "Impostazioni"])
      expect(within(nav).getByRole("link", { name })).toBeInTheDocument();
    const infBtn = within(nav).getByRole("button", { name: /^Inferenza/ });
    if (infBtn.getAttribute("aria-expanded") === "false") await user.click(infBtn);
    for (const name of ["Runtime", "Modelli"]) expect(within(nav).getByRole("link", { name })).toBeInTheDocument();
    expect(screen.getByRole("combobox", { name: "Agente della nuova sessione" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Prompt MCP" })).toBeInTheDocument();
    expect(location.hash).toBe("#/chat/ses_pdf");
    // Developer mode preserves raw model ID in header, composer footer routing/model metadata, and full search placeholder.
    const meta = screen.getByRole("list", { name: "Come lavora questa sessione" });
    expect(meta).toHaveTextContent("qwen3.5-35b-a3b-q4_k_m");
    const composer = box().closest(".ws-composer") as HTMLElement;
    expect(within(composer).getByText("Locale")).toBeInTheDocument();
    expect(composer).toHaveTextContent("qwen3.5-35b-a3b-q4_k_m");
    expect(screen.getByRole("searchbox", { name: "Cerca nelle sessioni" })).toHaveAttribute(
      "placeholder",
      "Cerca chat e messaggi",
    );
  });

  it("a failed run offers inline retry alongside the link to the runtime, not a question to the Assistente", async () => {
    const { user } = await renderApp({ route: "/chat/ses_bug", mode: "developer" });
    expect(await within(log()).findByText(/memoria video esaurita/)).toBeInTheDocument();
    expect(within(log()).queryByRole("button", { name: /^Chiedi all'assistente/ })).toBeNull();
    const retry = within(log()).getByRole("button", { name: "Riprova" });
    expect(retry).toBeInTheDocument();
    expect(within(log()).getByRole("link", { name: /Apri i runtime/ })).toHaveAttribute("href", "#/runtimes");
    await user.click(retry);
    await waitFor(() => expect(within(log()).queryByText(/memoria video esaurita/)).toBeNull(), { timeout: SLOW });
  }, 60_000);

  it("warns about pasted credentials in Developer mode without blocking sending and omits the protected-field button when the agent lacks aiw_secret_request", async () => {
    const { user } = await renderApp({ route: "/chat/ses_pdf", mode: "developer" });
    const fakeKey = ["sk", "TEST_ONLY_not_a_real_key_0000"].join("-");
    await user.type(box(), `Usa ${fakeKey}`);
    expect(await screen.findByText(/Sembra una chiave o un token/)).toBeInTheDocument();
    // `operator` does not expose `aiw_secret_request`, so the shortcut button is omitted while the warning stays visible.
    expect(screen.queryByRole("button", { name: "Togli il testo e chiedi il campo protetto" })).toBeNull();
    expect(screen.getByRole("button", { name: "Invia" })).toBeEnabled();
  });

  it("the confirmation offers «Consenti per la sessione», and the session keeps what it was told", async () => {
    const { user } = await renderApp({ route: "/chat/ses_ui", mode: "developer" });
    await user.type(box(), "Ordina i PDF in Downloads{Enter}");
    const card = await screen.findByRole("article", { name: "shell" }, { timeout: SLOW });
    await user.click(within(card).getByRole("button", { name: "Consenti per la sessione" }));
    await waitFor(() => expect(screen.queryByRole("button", { name: "Ferma" })).toBeNull(), { timeout: SLOW });
    expect(within(log()).getByText("Consentito")).toBeInTheDocument();
  }, 60_000);

  it("allows typing and sending immediately when zero sessions exist", async () => {
    setDraft("__new__", "");
    const { user } = await renderApp({ route: "/chat", mode: "simple", api: new EmptySessionsMock() });
    await screen.findByRole("button", { name: "Inizia una chat" });
    expect(box()).toBeEnabled();
    await user.type(box(), "Ciao dal workspace vuoto{Enter}");
    await waitFor(() => expect(location.hash).toMatch(/^#\/chat\/ses_/));
    expect(await within(log()).findByText("Ciao dal workspace vuoto", {}, { timeout: SLOW })).toBeInTheDocument();
  }, 60_000);

  it("consumes queued composer seeds in zero-session chat without leaking into newly created sessions", async () => {
    takeComposerSeed();
    setDraft("__new__", "");
    seedComposer("Scarica il modello di embedding");

    const { user } = await renderApp({ route: "/chat", mode: "simple", api: new EmptySessionsMock() });
    await screen.findByRole("button", { name: "Inizia una chat" });
    await waitFor(() => expect(box()).toHaveValue("Scarica il modello di embedding"));

    // Queuing another seed while zero-session draft text exists appends instead of overwriting.
    act(() => seedComposer("Controlla i documenti locali"));
    await waitFor(() => expect(box()).toHaveValue("Scarica il modello di embedding\nControlla i documenti locali"));

    // Creating a new session afterward must not receive a stale leaked seed.
    await user.click(screen.getByRole("button", { name: "Nuova" }));
    await waitFor(() => expect(location.hash).toMatch(/^#\/chat\/ses_/));
    expect(box()).toHaveValue("");
    expect(takeComposerSeed()).toBeNull();
    setDraft("__new__", "");
  });

  it("renders DownloadsStrip, DraftsStrip, and ProactiveStrip in zero-session Simple mode and hides them in Developer mode", async () => {
    const activeDownload: DownloadProgress = {
      id: "dl_zero",
      model_id: "qwen3-embed",
      file: "qwen3-embedding.gguf",
      received: 50,
      total: 100,
      status: "running",
      provider: "hf",
      model_ref: "Qwen/Qwen3-Embedding-0.6B-GGUF",
      variant: "Q8_0",
      files_total: 1,
      files_done: 0,
      speed_bps: 1_000_000,
      dest: "/tmp/models",
    };
    const pendingDraft: EmailDraft = {
      id: "draft_zero",
      status: "draft",
      channel_id: "ch_mail",
      from: "assistant@example.com",
      to: ["owner@example.com"],
      cc: [],
      bcc: [],
      subject: "Riepilogo",
      body: "Bozza pronta per la revisione.",
      attachments: [],
      created_by: "assistant",
      source: "chat",
      content_hash: "a".repeat(64),
      revision: 1,
      created_at: "2026-12-19T08:00:00Z",
      updated_at: "2026-12-19T08:00:00Z",
    };

    const simpleView = await renderApp({
      route: "/chat",
      mode: "simple",
      api: new EmptySessionsMock({ downloads: [activeDownload], emailDrafts: [pendingDraft] }),
    });
    await screen.findByRole("button", { name: "Inizia una chat" });
    expect(await screen.findByRole("region", { name: "Download in corso" })).toBeInTheDocument();
    expect(await screen.findByRole("region", { name: "Bozze di posta da rivedere" })).toBeInTheDocument();
    expect(await screen.findByRole("region", { name: "Aggiornamenti dall'assistente" })).toBeInTheDocument();
    simpleView.unmount();

    await renderApp({
      route: "/chat",
      mode: "developer",
      api: new EmptySessionsMock({ downloads: [activeDownload], emailDrafts: [pendingDraft] }),
    });
    await screen.findByRole("button", { name: "Nuova sessione" });
    expect(screen.queryByRole("region", { name: "Download in corso" })).toBeNull();
    expect(screen.queryByRole("region", { name: "Bozze di posta da rivedere" })).toBeNull();
    expect(screen.queryByRole("region", { name: "Aggiornamenti dall'assistente" })).toBeNull();
  });

  it("pins a chat into the top Pinned group and hides archived chats behind the Archived toggle", async () => {
    const { user } = await renderApp({ route: "/chat/ses_pdf", mode: "simple" });
    const nav = screen.getByRole("navigation", { name: "Elenco delle sessioni" });
    const pdfRow = within(nav)
      .getByRole("button", { name: /^Riordino PDF in Downloads/ })
      .closest("li")!;
    await user.click(within(pdfRow).getByRole("button", { name: "Fissa in alto" }));
    const pinnedHeading = await within(nav).findByRole("heading", { name: "Fissate" });
    expect(pinnedHeading).toBeInTheDocument();

    const pinnedRow = within(nav)
      .getByRole("button", { name: /^Riordino PDF in Downloads/ })
      .closest("li")!;
    await user.click(within(pinnedRow).getByRole("button", { name: "Archivia la chat" }));
    await waitFor(() => expect(within(nav).queryByRole("button", { name: /^Riordino PDF in Downloads/ })).toBeNull());

    await user.click(screen.getByRole("button", { name: "Archiviate" }));
    expect(await within(nav).findByRole("button", { name: /^Riordino PDF in Downloads/ })).toBeInTheDocument();
  });

  it("sends a drafted message in a linked branch while a run is active in developer mode, and hides branching in simple mode", async () => {
    const simpleApp = await renderApp({ route: "/chat/ses_pdf", mode: "simple" });
    await simpleApp.user.type(box(), "Ordina i PDF in Downloads{Enter}");
    expect(await screen.findByRole("button", { name: "Ferma" }, { timeout: SLOW })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Chiedi in un nuovo branch" })).toBeNull();
    const simpleHash = location.hash;
    await simpleApp.user.type(box(), "Nota durante lo streaming{Enter}");
    expect(location.hash).toBe(simpleHash);
    simpleApp.unmount();

    const { user } = await renderApp({ route: "/chat/ses_pdf", mode: "developer" });
    await user.type(box(), "Ordina i PDF in Downloads{Enter}");
    expect(await screen.findByRole("button", { name: "Ferma" }, { timeout: SLOW })).toBeInTheDocument();
    expect(box()).toBeEnabled();
    await user.type(box(), "Quante fatture ci sono in Documenti?");
    const sendNew = screen.getByRole("button", { name: "Chiedi in un nuovo branch" });
    expect(sendNew).toBeEnabled();
    const prevHash = location.hash;
    await user.click(sendNew);
    await waitFor(() => expect(location.hash).not.toBe(prevHash));
    expect(
      await within(log()).findByText("Quante fatture ci sono in Documenti?", {}, { timeout: SLOW }),
    ).toBeInTheDocument();
  }, 60_000);

  it("renders per-message inference stats under live replies and surfaces the context meter in simple mode", async () => {
    class TelemetryMock extends MockTransport {
      private pendingSession = new Map<string, string>();
      override async startRun(sessionId: string, _input: string) {
        const runId = "run_telemetry";
        this.pendingSession.set(runId, sessionId);
        return { run_id: runId };
      }
      override subscribeRun(runId: string, onEvent: (e: AgEvent) => void) {
        const sessionId = this.pendingSession.get(runId);
        if (sessionId) {
          this.pendingSession.delete(runId);
          queueMicrotask(() => {
            onEvent({ type: "RUN_STARTED", threadId: sessionId, runId });
            onEvent({
              type: "STATE_SNAPSHOT",
              snapshot: {
                runtime: "llama-server",
                model: "qwen3.5-35b-a3b-q4_k_m",
                usage: {
                  prompt_tokens: 1200,
                  completion_tokens: 42,
                  tokens_per_s: 52.4,
                  context_used: 24576,
                  context_max: 32768,
                },
              },
            });
            onEvent({ type: "TEXT_MESSAGE_START", messageId: "msg_live_1", role: "assistant" });
            onEvent({ type: "TEXT_MESSAGE_CONTENT", messageId: "msg_live_1", delta: "Ecco il riepilogo richiesto." });
            onEvent({ type: "TEXT_MESSAGE_END", messageId: "msg_live_1" });
            onEvent({
              type: "CUSTOM",
              name: "aiw.message_stats",
              value: {
                message_id: "msg_live_1",
                prompt_tokens: 1200,
                completion_tokens: 42,
                tokens_per_s: 52.4,
                ttft_ms: 280,
                finish_reason: "stop",
              },
            });
            onEvent({ type: "RUN_FINISHED", threadId: sessionId, runId });
          });
          return () => true;
        }
        return super.subscribeRun(runId, onEvent);
      }
    }

    const { user } = await renderApp({ route: "/chat/ses_pdf", mode: "simple", api: new TelemetryMock() });
    // Stored history messages have no live stats strip, and before a run there is no header context pill.
    expect(within(log()).queryByTestId("message-stats")).toBeNull();
    expect(screen.queryByTestId("chat-context-pill")).toBeNull();

    await user.type(box(), "Fammi un riepilogo{Enter}");
    expect(await within(log()).findByText("Ecco il riepilogo richiesto.")).toBeInTheDocument();

    // Per-message stats strip appears under the live assistant reply.
    const stats = await within(log()).findByTestId("message-stats");
    expect(stats).toHaveTextContent("52,4 tok/s");
    expect(stats).toHaveTextContent("TTFT 280 ms");
    expect(stats).toHaveTextContent("42 tok");
    expect(stats).toHaveTextContent("stop");

    // Simple-mode header shows the context fullness pill (75% -> warn tone > 70%).
    const ctxPill = await screen.findByTestId("chat-context-pill");
    expect(ctxPill).toHaveTextContent("75%");
    expect(ctxPill.className).toContain("warn");

    // Clicking the context pill opens ConversationOptions with the context meter section (and no raw tok/s).
    await user.click(ctxPill);
    const options = await screen.findByRole("dialog", { name: "Opzioni della conversazione" });
    const ctxSection = within(options).getByTestId("conv-context-section");
    expect(ctxSection).not.toHaveTextContent("tok/s");
    expect(ctxSection).toHaveTextContent("24576 / 32768");
    expect(ctxSection).toHaveTextContent("Compattazione automatica al 85%");
    expect(within(ctxSection).getByRole("meter", { name: "Contesto usato" })).toBeInTheDocument();
  });

  it("splits a detected topic shift via suffix_extract with the suggested topic", async () => {
    const calls: Array<{ id: string; input: import("../../shared/api/types").BranchSessionInput | undefined }> = [];
    class TopicShiftMock extends MockTransport {
      private shifted = false;
      override async sessions(query?: import("../../shared/api/types").SessionsQuery) {
        const list = await super.sessions(query);
        if (!this.shifted) {
          const target = list.find((s) => s.id === "ses_ui");
          const msgs = await super.messages("ses_ui");
          const lastUser = [...msgs].reverse().find((m) => m.role === "user");
          if (target && lastUser) {
            target.topic_suggestion = {
              topic: "Preventivi fornitori",
              message_id: lastUser.id,
              reason: "Shifted from UI",
            };
          }
        }
        return list;
      }
      override async branchSession(id: string, input?: import("../../shared/api/types").BranchSessionInput) {
        calls.push({ id, input });
        this.shifted = true;
        return super.branchSession(id, input);
      }
    }
    const api = new TopicShiftMock();
    const { user } = await renderApp({ route: "/chat/ses_ui", mode: "simple", api });
    const splitBtn = await screen.findByRole("button", { name: "Separa thread" });
    await user.click(splitBtn);
    await waitFor(() => expect(calls).toHaveLength(1));
    expect(calls[0].id).toBe("ses_ui");
    expect(calls[0].input).toMatchObject({
      mode: "suffix_extract",
      topic: "Preventivi fornitori",
      title: "Preventivi fornitori",
    });
    expect(calls[0].input?.fork_message_id).toBeTruthy();
  });

  it("opens Inspector from the Developer model pill, edits session overrides with validation, and resets to defaults", async () => {
    const api = new MockTransport();
    const ses = await api.createSession({ agent_id: "operator", title: "Inspector overrides test" });
    const { user } = await renderApp({ route: `/chat/${ses.id}`, mode: "developer", api });
    const modelPill = await screen.findByTestId("chat-model-pill");
    await user.click(modelPill);
    // Does not navigate away to /models/profiles.
    expect(location.hash).toBe(`#/chat/${ses.id}`);

    const modelSelect = await screen.findByRole("combobox", { name: "Profilo modello" });
    await waitFor(() => expect(document.activeElement).toBe(modelSelect));
    expect(screen.getByRole("link", { name: "Gestisci profili" })).toHaveAttribute("href", "#/models/profiles");

    // Invalid temperature shows inline field error and does not persist.
    const tempInput = screen.getByRole("spinbutton", { name: "Temperatura" });
    await user.clear(tempInput);
    await user.type(tempInput, "3.5");
    const tempErr = await screen.findByText(/0\.0.*2\.0/);
    expect(tempErr).toHaveAttribute("role", "alert");

    // Valid overrides persist and show the Customized badge.
    await user.clear(tempInput);
    await user.type(tempInput, "0.3");
    await user.tab();

    const promptBox = screen.getByRole("textbox", { name: "Prompt di sistema" });
    await user.type(promptBox, "Rispondi in tabelle Markdown.");
    await user.tab();

    await waitFor(async () => {
      const s = await api.getSession(ses.id);
      expect(s.inference_overrides?.temperature).toBe(0.3);
      expect(s.system_prompt).toBe("Rispondi in tabelle Markdown.");
    });
    expect(screen.getByTestId("session-customized-badge")).toHaveTextContent("Personalizzato");

    // Reset to defaults clears overrides and hides the badge.
    await user.click(screen.getByRole("button", { name: "Ripristina predefiniti" }));
    await waitFor(async () => {
      const s = await api.getSession(ses.id);
      expect(s.inference_overrides).toBeUndefined();
      expect(s.system_prompt).toBeUndefined();
    });
    await waitFor(() => expect(screen.queryByTestId("session-customized-badge")).toBeNull());
  });

  it("disables model switching with an inline explanation on team sessions", async () => {
    const api = new MockTransport();
    const teams = await api.teams();
    const teamSes = await api.createSession({ agent_id: `team:${teams[0].id}`, title: "Team chat" });
    const { user } = await renderApp({ route: `/chat/${teamSes.id}`, mode: "developer", api });
    const modelPill = await screen.findByTestId("chat-model-pill");
    await user.click(modelPill);
    const modelSelect = await screen.findByRole("combobox", { name: "Profilo modello" });
    expect(modelSelect).toBeDisabled();
    expect(screen.getByTestId("team-model-locked-note")).toBeInTheDocument();
  });

  it("allows Simple mode users to expand Advanced parameters in ConversationOptions and persist overrides", async () => {
    const api = new MockTransport();
    const ses = await api.createSession({ agent_id: "operator", title: "Simple overrides test" });
    const { user } = await renderApp({ route: `/chat/${ses.id}`, mode: "simple", api });
    const meta = screen.getByRole("list", { name: "Come lavora questa sessione" });
    await user.click(within(meta).getByRole("button", { name: /^Opzioni della conversazione/ }));
    const dialog = await screen.findByRole("dialog", { name: "Opzioni della conversazione" });
    const disclosure = within(dialog).getByTestId("conv-advanced-params");
    expect(disclosure).not.toHaveAttribute("open");
    await user.click(within(disclosure).getByText("Parametri avanzati"));
    expect(disclosure).toHaveAttribute("open");

    const techDisclosure = within(disclosure).getByTestId("conv-technical-params");
    expect(techDisclosure).not.toHaveAttribute("open");
    await user.click(within(techDisclosure).getByText("Parametri tecnici (campionamento e formato risposta)"));
    expect(techDisclosure).toHaveAttribute("open");

    const topP = within(techDisclosure).getByRole("spinbutton", { name: "Top P" });
    await user.type(topP, "0.85");
    await user.tab();
    await waitFor(async () => {
      const s = await api.getSession(ses.id);
      expect(s.inference_overrides?.top_p).toBe(0.85);
    });
  });

  it("opens ConversationOptions with Technical parameters expanded when clicking chat-schema-pill in Simple mode", async () => {
    const api = new MockTransport();
    const ses = await api.createSession({ agent_id: "operator", title: "Simple schema pill test" });
    await api.patchSession(ses.id, { inference_overrides: { response_format: { type: "json_object" } } });
    const { user } = await renderApp({ route: `/chat/${ses.id}`, mode: "simple", api });

    const schemaPill = await screen.findByTestId("chat-schema-pill");
    expect(schemaPill.tagName).toBe("BUTTON");
    expect(schemaPill).toHaveAttribute("aria-haspopup", "dialog");
    expect(schemaPill).toHaveTextContent("Risposta strutturata");

    await user.click(schemaPill);
    const dialog = await screen.findByRole("dialog", { name: "Opzioni della conversazione" });
    const advanced = within(dialog).getByTestId("conv-advanced-params");
    const technical = within(dialog).getByTestId("conv-technical-params");
    expect(advanced).toHaveAttribute("open");
    expect(technical).toHaveAttribute("open");

    // Disable structured output in one additional click.
    await user.click(within(technical).getByRole("button", { name: "Disattivo" }));
    await waitFor(async () => {
      const s = await api.getSession(ses.id);
      expect(s.inference_overrides?.response_format).toBeUndefined();
    });
  });

  it("edits a persisted user message in place, regenerates an assistant reply, and switches turn versions", async () => {
    const { user } = await renderApp({ route: "/chat/ses_ui", mode: "developer" });
    expect(await within(log()).findByText(/Prenotami una sala/)).toBeInTheDocument();

    // Open inline editor on the user message and cancel without changing text.
    const editButtons = within(log()).getAllByRole("button", { name: "Modifica messaggio" });
    await user.click(editButtons[0]);
    const editor = within(log()).getByRole("textbox", { name: "Modifica messaggio" });
    expect(editor).toBeInTheDocument();
    await user.click(within(editor.closest("form")!).getByRole("button", { name: "Annulla" }));
    expect(within(log()).queryByRole("textbox", { name: "Modifica messaggio" })).toBeNull();

    // Edit in place and save & send.
    await user.click(within(log()).getAllByRole("button", { name: "Modifica messaggio" })[0]);
    const editBox = within(log()).getByRole("textbox", { name: "Modifica messaggio" });
    await user.clear(editBox);
    await user.type(editBox, "Prenotami una sala per venerdì mattina");
    await user.click(within(editBox.closest("form")!).getByRole("button", { name: "Salva e invia" }));

    expect(
      await within(log()).findByText("Prenotami una sala per venerdì mattina", {}, { timeout: SLOW }),
    ).toBeInTheDocument();
    await waitFor(() => expect(screen.queryByRole("button", { name: "Ferma" })).toBeNull(), { timeout: SLOW });

    // Version switcher appears with 2 / 2; switching back restores the original prompt.
    await waitFor(() => expect(within(log()).getByText("2 / 2")).toBeInTheDocument(), { timeout: SLOW });
    await user.click(within(log()).getByRole("button", { name: "Versione precedente" }));
    await waitFor(() => expect(within(log()).getByText("1 / 2")).toBeInTheDocument(), { timeout: SLOW });
    expect(within(log()).getByText(/Prenotami una sala per la riunione/)).toBeInTheDocument();
    // The switcher in use survives the change of message ids: focus and announcement stay there.
    expect(within(log()).getByRole("button", { name: "Versione successiva" })).toHaveFocus();
    expect(within(log()).getByText(/^Versione 1 di 2/)).toBeInTheDocument();

    // Regenerate the assistant reply to create a 3rd version.
    const regenButtons = within(log()).getAllByRole("button", { name: "Rigenera" });
    await user.click(regenButtons[0]);
    await waitFor(() => expect(screen.queryByRole("button", { name: "Ferma" })).toBeNull(), { timeout: SLOW });
    await waitFor(() => expect(within(log()).getByText("3 / 3")).toBeInTheDocument(), { timeout: SLOW });
  }, 60_000);

  it("lets simple-mode users pick a custom assistant for new and temporary chats", async () => {
    const { user, api } = await renderApp({ route: "/chat/ses_pdf", mode: "simple" });
    const picker = screen.getByLabelText("Assistente della nuova chat");
    await user.selectOptions(picker, "coder");
    await user.click(screen.getByRole("button", { name: "Nuova" }));
    await waitFor(async () => {
      const list = await api.sessions();
      expect(list[0]?.agent_id).toBe("coder");
    });

    // Temporary chat also honors the selected assistant.
    await user.click(screen.getByRole("button", { name: "Temporanea" }));
    await waitFor(() => expect(location.hash).toBe("#/chat?temporary-chat=true"));
    expect(screen.getByRole("textbox", { name: "Messaggio" })).toBeEnabled();
  });

  it("keeps Simple-mode options pill and model switcher accessible when auto:agent resolves to null with one stored profile", async () => {
    class NoLocalModelMock extends MockTransport {
      override async agents() {
        const list = await super.agents();
        return list.map((a) => (a.id === "assistant" ? { ...a, inference_profile: "auto:agent" } : a));
      }
      override async profiles() {
        const list = await super.profiles();
        return list.slice(0, 1);
      }
      override async recommend() {
        const rec = await super.recommend();
        return {
          ...rec,
          agent: { ...rec.agent, installed: null },
        };
      }
    }
    const api = new NoLocalModelMock();
    const [onlyProfile] = await api.profiles();
    const ses = await api.createSession({ agent_id: "assistant", title: "Cloud-first chat" });
    const { user } = await renderApp({ route: `/chat/${ses.id}`, mode: "simple", api });

    const meta = await screen.findByRole("list", { name: "Come lavora questa sessione" });
    const optionsBtn = within(meta).getByRole("button", { name: /^Opzioni della conversazione/ });
    expect(optionsBtn).toHaveClass("ws-model-btn");
    expect(optionsBtn).toHaveTextContent("Nessun modello");

    await user.click(optionsBtn);
    const dialog = await screen.findByRole("dialog", { name: "Opzioni della conversazione" });
    expect(within(dialog).getByTestId("conv-model-section")).toHaveTextContent("Nessun modello attivo");
    expect(within(dialog).getByTestId("conv-model-unresolved")).toHaveTextContent(/Nessun modello/i);

    const modelSelect = within(dialog).getByLabelText("Cambia modello");
    expect(modelSelect).toHaveValue("");
    await user.selectOptions(modelSelect, onlyProfile.id);

    await waitFor(async () => {
      const updated = await api.getSession(ses.id);
      expect(updated.profile).toBe(onlyProfile.id);
    });
    expect(within(dialog).getByLabelText("Cambia modello")).toHaveValue(onlyProfile.id);

    // Reverting to the assistant default clears the session profile override while keeping the selector accessible.
    await user.selectOptions(within(dialog).getByLabelText("Cambia modello"), "");
    await waitFor(async () => {
      const reverted = await api.getSession(ses.id);
      expect(reverted.profile).toBeUndefined();
    });
  });
});
