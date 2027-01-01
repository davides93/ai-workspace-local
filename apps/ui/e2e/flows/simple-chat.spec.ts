import { expect, openApp, test } from "../support/app";
import { chatWith, FAKE_TOKEN, whereIs } from "../support/ask";
import {
  appLinks,
  conversation,
  FAKE_KEY,
  goSimpleWithPalette,
  linksOutsideChat,
  messageBox,
  startDownloadThenGoSimple,
} from "../support/simple";

// The simple interface is one chat: every other address leads to it, nothing in it leads to a hidden section, and what used to
// be done in those sections is done from the chat (the assistant) or from its menu. Developer mode stays as it was.

const CHAT_URL = /#\/chat(\/ses_\w+)?$/;

test.describe("addresses", () => {
  // The 5 allowed Simple routes stay on their own address.
  for (const address of ["/", "/chat", "/agents/coder", "/models/explore", "/settings"]) {
    test(`${address} opens in simple mode`, async ({ page }) => {
      await openApp(page, address);
      if (address === "/chat") await expect(page).toHaveURL(CHAT_URL);
      else await expect(page).toHaveURL(new RegExp(`#${address.replace(/\//g, "\\/")}$`));
      await expect(page.getByRole("navigation", { name: "Sezioni" }).locator("a.nav-item")).toHaveCount(5);
    });
  }

  // Known Developer-only routes show the Developer-view interstitial instead of redirecting silently.
  const devOnly = [
    "/runtimes/llama-server",
    "/security/policy",
    "/teach",
    "/documents",
    "/inbox",
    "/devices",
    "/evals",
    "tools",
    "runtimes",
  ];
  for (const address of devOnly) {
    test(`${address} shows Developer-view interstitial`, async ({ page }) => {
      await openApp(page, address);
      await expect(page.getByRole("heading", { name: /è nella vista Sviluppatore$/, level: 1 })).toBeVisible();
      await expect(page.getByRole("button", { name: "Passa alla vista Sviluppatore" })).toBeVisible();
      await expect(page.getByRole("link", { name: "Torna alla Panoramica" })).toBeVisible();
    });
  }

  // Unknown paths still redirect to Home.
  test("/questa-pagina-non-esiste redirects to Home", async ({ page }) => {
    await openApp(page, "/questa-pagina-non-esiste");
    await expect(page).toHaveURL(/#\/$/);
    await expect(page.getByRole("heading", { name: "Il tuo workspace", level: 1 })).toBeVisible();
  });

  test("a session of the chat is kept, also after a reload", async ({ page }) => {
    await openApp(page, "/chat/ses_pdf");
    await expect(page).toHaveURL(/#\/chat\/ses_pdf$/);
    await page.reload();
    await expect(messageBox(page)).toBeVisible();
    await expect(page).toHaveURL(/#\/chat\/ses_pdf$/);
  });
});

test.describe("the mode is the configuration's, not the one kept on the device", () => {
  /** Records every change of the address, so that a redirect that lasts a moment is seen too. */
  const recordHashes = (page: import("@playwright/test").Page, stored?: "simple" | "developer") =>
    page.addInitScript((value) => {
      const w = window as unknown as { __hashes: string[]; __stored: string | null };
      w.__hashes = [];
      if (value) localStorage.setItem("aiw.ui.mode", value);
      w.__stored = localStorage.getItem("aiw.ui.mode");
      window.addEventListener("hashchange", () => w.__hashes.push(location.hash));
    }, stored);
  const hashes = (page: import("@playwright/test").Page) =>
    page.evaluate(() => (window as unknown as { __hashes: string[] }).__hashes);

  test("Developer in the configuration and no mode kept on the device: #/runtimes opens and is never redirected", async ({
    page,
  }) => {
    await recordHashes(page);
    await openApp(page, "/runtimes", { mode: "developer" });
    await expect(page.getByRole("heading", { name: "Runtime", level: 1 })).toBeVisible();
    expect(
      await page.evaluate(() => (window as unknown as { __stored: string | null }).__stored),
      "nothing was kept on the device",
    ).toBeNull();
    expect(await hashes(page), "the address never changed").toEqual([]);
    await expect(page).toHaveURL(/#\/runtimes$/);
    // The shell follows the configuration: the device now keeps the mode.
    await expect.poll(() => page.evaluate(() => localStorage.getItem("aiw.ui.mode"))).toBe("developer");
  });

  test("Developer in the configuration and `simple` kept on the device (stale): still opens, never redirected", async ({
    page,
  }) => {
    await recordHashes(page, "simple");
    await openApp(page, "/security/hooks", { mode: "developer" });
    await expect(page.getByRole("heading", { name: "Sicurezza", level: 1 })).toBeVisible();
    expect(await hashes(page)).toEqual([]);
    await expect(page).toHaveURL(/#\/security\/hooks$/);
  });

  test("Simple in the configuration and `developer` kept on the device (changed elsewhere): the hidden address shows the Developer-view interstitial", async ({
    page,
  }) => {
    await recordHashes(page, "developer");
    await openApp(page, "/runtimes");
    await expect(page).toHaveURL(/#\/runtimes$/);
    await expect(page.getByRole("heading", { name: /Runtime.*è nella vista Sviluppatore/, level: 1 })).toBeVisible();
    await expect.poll(() => page.evaluate(() => localStorage.getItem("aiw.ui.mode"))).toBe("simple");
  });

  test("all 19 routes of the developer interface are reachable via the collapsible rail groups", async ({ page }) => {
    await openApp(page, "/", { mode: "developer" });
    const nav = page.getByRole("navigation", { name: "Sezioni" });
    // Default on Home: Control is expanded; Work, Capabilities, Inference are collapsed with item counts.
    await expect(nav.getByRole("button", { name: /^Controllo/ })).toHaveAttribute("aria-expanded", "true");
    for (const group of [/^Lavoro/, /^Capacità/, /^Inferenza/]) {
      const btn = nav.getByRole("button", { name: group });
      await expect(btn).toHaveAttribute("aria-expanded", "false");
      await btn.click();
      await expect(btn).toHaveAttribute("aria-expanded", "true");
    }
    // Every section of the rail, by its name in developer mode.
    for (const name of [
      "Panoramica",
      "Workspace",
      "Proposte",
      "Agenti",
      "Insegna",
      "Documenti",
      "Canali",
      "Team",
      "Workflow",
      "Valutazioni",
      "Tool, MCP e browser",
      "Integrazioni",
      "Modelli",
      "Runtime",
      "Dispositivi",
      "Addestramento",
      "Sicurezza",
      "Attività",
      "Impostazioni",
    ]) {
      // A badge (the count of proposals) can follow the name.
      await expect(nav.getByRole("link", { name: new RegExp(`^${name}`) }), name).toBeVisible();
    }
    await expect(nav.locator("a.nav-item")).toHaveCount(19);
    // The device is a link to its page, as it always was in this mode.
    await expect(nav.getByRole("link", { name: /^Dispositivo corrente/ })).toBeVisible();
  });
});

test.describe("nothing leads to a hidden section", () => {
  test("the conversation, the menu, the palette and the notes of a failed session link to the chat only", async ({
    page,
  }) => {
    await openApp(page, "/chat/ses_bug");
    await expect(conversation(page).getByText("Errore del runtime", { exact: true })).toBeVisible();
    expect(linksOutsideChat(await appLinks(page))).toEqual([]);

    await page.getByRole("complementary", { name: "Sessioni" }).getByRole("button", { name: "Altro" }).click();
    await expect(page.getByRole("dialog", { name: "Strumenti rapidi" })).toBeVisible();
    expect(linksOutsideChat(await appLinks(page)), "menu").toEqual([]);
    await page.keyboard.press("Escape");

    await page.keyboard.press("Control+k");
    await expect(page.getByRole("dialog", { name: "Cerca e comandi" })).toBeVisible();
    expect(linksOutsideChat(await appLinks(page)), "palette").toEqual([]);
  });

  test("the desktop rail shows the 5 simple sections with pinned kill switch and the sidebar footer hosts the menu", async ({
    page,
  }) => {
    await openApp(page, "/chat");
    const nav = page.getByRole("navigation", { name: "Sezioni" });
    await expect(nav.locator("a.nav-item")).toHaveCount(5);
    await expect(nav.getByRole("button", { name: /Kill switch/ })).toBeVisible();
    const sidebar = page.getByRole("complementary", { name: "Sessioni" });
    await expect(sidebar.locator(".device-chip")).toHaveCount(0);
    await expect(sidebar.getByRole("button", { name: "Kill switch" })).toHaveCount(0);
    await expect(sidebar.getByRole("button", { name: "Altro" })).toBeVisible();
    await sidebar.getByRole("button", { name: "Altro" }).click();
    const menu = page.getByRole("dialog", { name: "Strumenti rapidi" });
    await expect(menu.getByRole("link", { name: "Tutte le impostazioni" })).toBeVisible();
    await expect(menu.getByRole("button", { name: /Kill switch/ })).toBeVisible();
  });

  test("the first-run panel is in the chat and leads nowhere else", async ({ page }) => {
    await openApp(page, "/chat", { scenario: "first-run" });
    await expect(page.getByRole("heading", { name: "Per iniziare" })).toBeVisible();
    await expect(page.getByRole("button", { name: "Prepara tutto" })).toBeVisible();
    expect(linksOutsideChat(await appLinks(page))).toEqual([]);
    // Even without an open session, the message box stays enabled so the first message lazily creates a thread.
    await expect(messageBox(page)).toBeEnabled();
  });
});

test.describe("notes of the conversation", () => {
  test("a failed run: «Riprova» retries in place, with no developer escape hatch", async ({ page }) => {
    await openApp(page, "/chat/ses_bug");
    const log = conversation(page);
    // The session is the Coder's: its name is in the header (the Assistente's is not, it is the one chat).
    await expect(page.getByRole("list", { name: "Come lavora questa sessione" }).getByText("Coder")).toBeVisible();
    const retry = log.getByRole("button", { name: "Riprova" });
    await expect(retry).toBeVisible();
    await expect(log.getByRole("button", { name: /^Chiedi all'assistente/ })).toHaveCount(0);
    await expect(log.getByRole("button", { name: /^Mostra tutte le sezioni/ })).toHaveCount(0);
    await expect(log.getByRole("link", { name: /Apri i runtime/ })).toHaveCount(0);
    await retry.click();
    await expect(log.getByText(/memoria video esaurita/)).toHaveCount(0);
  });

  test("a lesson to review opens in a side panel, not in the Panoramica", async ({ page }) => {
    await openApp(page, "/chat/ses_bug");
    const open = page.getByRole("button", { name: /^Rivedi la lezione/ });
    await expect(open).toBeVisible();
    await expect(page.getByRole("link", { name: /Rivedila nella Panoramica/ })).toHaveCount(0);
    await open.click();
    const panel = page.getByRole("dialog", { name: "Lezioni da rivedere" });
    await expect(panel.getByRole("heading", { name: "Correggere un test del parser GGUF" })).toBeVisible();
    expect(linksOutsideChat(await appLinks(page))).toEqual([]);
    await page.keyboard.press("Escape");
    await expect(panel).toBeHidden();
    await expect(open).toBeFocused();
  });

  test("«Rifletti» from the list: the toast sends to the conversation, not to the Panoramica that is not there", async ({
    page,
  }) => {
    await openApp(page, "/chat/ses_pdf");
    const sessions = page.getByRole("navigation", { name: "Elenco delle sessioni" });
    await sessions
      .getByRole("listitem")
      .filter({ hasText: "Riordino PDF in Downloads" })
      .getByRole("button", { name: "Rifletti su questa conversazione" })
      .click();
    const toast = page.getByRole("status").filter({ hasText: "Ho proposto una lezione" });
    await expect(toast).toHaveText("Ho proposto una lezione: la trovi nella conversazione, con «Vuoi che lo ricordi?»");
    await expect(toast).not.toContainText("Panoramica");
    // …and the conversation does have it: the card of the memory.
    await expect(page.getByRole("group", { name: "Vuoi che lo ricordi?" })).toBeVisible();
  });

  test("«Rifletti» in Sviluppatore: the toast still points to the Panoramica", async ({ page }) => {
    await openApp(page, "/chat/ses_pdf", { mode: "developer" });
    const sessions = page.getByRole("navigation", { name: "Elenco delle sessioni" });
    await sessions
      .getByRole("listitem")
      .filter({ hasText: "Riordino PDF in Downloads" })
      .getByRole("button", { name: "Rifletti su questa conversazione" })
      .click();
    await expect(page.getByRole("status").filter({ hasText: "Ho proposto una lezione" })).toHaveText(
      "Ho proposto una lezione: la trovi nella Panoramica",
    );
  });

  test("the session is the Assistente's: no agent in the header, the model as text", async ({ page }) => {
    await openApp(page, "/chat");
    await page.getByRole("button", { name: "Nuova", exact: true }).click();
    const meta = page.getByRole("list", { name: "Come lavora questa sessione" });
    // One control in the header, the model; the approval mode and the rest are in its options.
    await expect(meta.getByText("Approvazione")).toHaveCount(0);
    await expect(meta.getByText("Assistente")).toHaveCount(0);
    await expect(meta.getByRole("link")).toHaveCount(0);
    await meta.getByRole("button", { name: /^Opzioni della conversazione/ }).click();
    const options = page.getByRole("dialog", { name: "Opzioni della conversazione" });
    const approval = options.getByRole("combobox", { name: "Approvazione" });
    await expect(approval).toBeVisible();
    await expect(approval).toContainText("Chiedi");
  });
});

test.describe("the assistant from the chat", () => {
  test("«Scarica un modello» from the palette opens /models/explore directly in Simple mode", async ({ page }) => {
    await openApp(page, "/chat");
    await page.keyboard.press("Control+k");
    await page.getByRole("combobox", { name: "Cerca una sezione o un comando" }).fill("scarica");
    await page.keyboard.press("Enter");
    await expect(page).toHaveURL(/#\/models\/explore$/);
    await expect(page.getByRole("navigation", { name: "Sezioni" }).locator("a.nav-item")).toHaveCount(5);
  });

  test("a new session is the Assistente's and the scripted requests work from it: the question, and the protected field for a token", async ({
    page,
  }) => {
    // «Nuova» in the sessions list: no agent is chosen, the session is the Assistente's.
    await chatWith(page, "Scarica un modello");
    const list = page.getByRole("navigation", { name: "Elenco delle sessioni" });
    // (Its title is the first message once the list is refreshed; the agent's name is in the row either way.)
    await expect(list.getByRole("button", { name: /^(Nuova sessione|Scarica un modello).*Assistente/ })).toBeVisible();
    const card = conversation(page).getByRole("form", { name: "Quale modello?" });
    await expect(card).toBeVisible();
    // The cards of the assistant (and the run panel) lead to the chat only, like everything else here.
    expect(linksOutsideChat(await appLinks(page)), "question").toEqual([]);
    await card.getByRole("button", { name: "Non ora" }).click();
    await expect(conversation(page).getByText("Va bene, non scarico nulla.")).toBeVisible();
    // The closing text arrives before the end of the run, and a message sent while the run is still going is dropped without
    // a word (`ChatView.send`): wait until the run is over (no «Ferma», «Invia» is back) before writing the next one.
    await expect(page.getByRole("button", { name: "Ferma" })).toBeHidden();
    await expect(page.getByRole("button", { name: "Invia" })).toBeVisible();

    await messageBox(page).fill("Aggiungi il token di Hugging Face");
    await messageBox(page).press("Enter");
    const secret = conversation(page).getByRole("form", { name: "Token di Hugging Face" });
    await expect(secret).toBeVisible();
    expect(linksOutsideChat(await appLinks(page)), "secret request").toEqual([]);
    const field = secret.getByLabel("Valore di «Token di Hugging Face»");
    await expect(field).toHaveAttribute("type", "password");
    await field.fill(FAKE_TOKEN);
    await field.press("Enter");
    await expect(conversation(page).getByText("Salvato: Token di Hugging Face")).toBeVisible();
    await expect(secret).toBeHidden();
    // The value is nowhere: not in the page, the storage, the caches, the messages of the demo (the detector is proved in ask.spec).
    expect(await whereIs(page, [FAKE_TOKEN])).toEqual([]);
  });

  for (const size of [
    { name: "1440", width: 1440, height: 900 },
    { name: "390", width: 390, height: 844 },
  ]) {
    test(`${size.name}: the simple interface has no run panel and leads to the chat only`, async ({ page }) => {
      await page.setViewportSize({ width: size.width, height: size.height });
      await openApp(page, "/chat/ses_pdf");
      await expect(page.getByRole("button", { name: "Pannello del run" })).toHaveCount(0);
      await expect(page.getByRole("complementary", { name: "Pannello del run" })).toHaveCount(0);
      expect(linksOutsideChat(await appLinks(page))).toEqual([]);
    });
  }

  test("a suggestion for looking after the app types its sentence in the message box", async ({ page }) => {
    await openApp(page, "/chat");
    await page.getByRole("button", { name: "Nuova", exact: true }).click();
    const ideas = page.getByRole("list", { name: "Idee per iniziare" });
    await expect(ideas.getByRole("button")).toHaveCount(6);
    await ideas.getByRole("button", { name: "Che cosa sai di me?" }).click();
    await expect(messageBox(page)).toHaveValue("Che cosa sai di me?");
  });
});

test.describe("structured reply", () => {
  for (const size of [
    { width: 1440, height: 900 },
    { width: 390, height: 844 },
  ]) {
    test(`the pill of the header opens the options on the control, at ${size.width} px`, async ({ page }) => {
      await page.setViewportSize(size);
      await openApp(page, "/chat/ses_pdf");
      const options = page.getByRole("dialog", { name: "Opzioni della conversazione" });
      const control = options.getByRole("group", { name: "Output strutturato" });
      await page.getByRole("button", { name: /^Opzioni della conversazione/ }).click();
      await options.getByText("Parametri avanzati").click();
      await options.getByText(/^Parametri tecnici/).click();
      await control.getByRole("button", { name: "Oggetto JSON" }).click();
      await page.keyboard.press("Escape");
      await expect(options).toBeHidden();

      await page.getByTestId("chat-schema-pill").click();
      await expect(control.getByRole("button", { name: "Oggetto JSON" })).toBeInViewport({ ratio: 1 });
    });
  }
});

test.describe("email drafts of the assistant", () => {
  test("a strip above the message box opens the drafts to review, which are the same cards as in Canali, and sends nothing by itself", async ({
    page,
  }) => {
    await openApp(page, "/chat", { scenario: "mail" });
    await page.getByRole("button", { name: "Nuova", exact: true }).click();
    const strip = page.getByRole("region", { name: "Bozze di posta da rivedere" });
    // Two drafts wait for the owner and one failed to send: three need a decision, the sent one does not.
    await expect(strip.getByRole("button", { name: /3 bozze di posta da rivedere/ })).toBeVisible();
    await strip.getByRole("button", { name: /bozze di posta da rivedere/ }).click();
    const sheet = page.getByRole("dialog", { name: "Bozze di posta da rivedere" });
    await expect(sheet).toBeVisible();
    await expect(sheet.getByText("Nulla è partito").or(sheet.getByText("non è partito nulla")).first()).toBeVisible();
    await expect(sheet.getByRole("article", { name: /Preventivo per il cantiere/ })).toBeVisible();
    await expect(sheet.getByRole("button", { name: "Approva e invia" }).first()).toBeVisible();
    expect(linksOutsideChat(await appLinks(page)), "drafts").toEqual([]);
    await page.keyboard.press("Escape");
    await expect(sheet).toBeHidden();
  });

  test("with no draft waiting there is no strip", async ({ page }) => {
    await openApp(page, "/chat");
    await page.getByRole("button", { name: "Nuova", exact: true }).click();
    await expect(messageBox(page)).toBeVisible();
    await expect(page.getByRole("region", { name: "Bozze di posta da rivedere" })).toHaveCount(0);
  });
});

test.describe("a secret typed in the message box", () => {
  test("raises a warning that is announced, offers the protected field and never blocks sending", async ({ page }) => {
    // The protected field is a tool of the Assistente: in its session (a new one) the button is there.
    await openApp(page, "/chat");
    await page.getByRole("button", { name: "Nuova", exact: true }).click();
    // The new session is on screen (its empty state): typing before that goes into the box of the session that was open,
    // and the draft is reset when the view switches to the new one.
    await expect(page.getByRole("list", { name: "Idee per iniziare" })).toBeVisible();
    const box = messageBox(page);
    await expect(box).toBeEnabled();
    const warning = page.getByRole("status").filter({ hasText: "Sembra una chiave o un token" });
    await expect(warning).toHaveCount(0);

    await box.fill(`Usa questa chiave ${FAKE_KEY} per il servizio`);
    await expect(warning).toBeVisible();
    await expect(warning).toContainText("Chiedi all'assistente di usare il campo protetto");
    await expect(page.getByRole("button", { name: "Invia" })).toBeEnabled();

    // It follows the text: gone as soon as the key is.
    await box.fill("Usa la chiave del servizio");
    await expect(warning).toHaveCount(0);

    // The button takes the secret out and puts a request for the protected field in its place.
    await box.fill(FAKE_KEY);
    await page.getByRole("button", { name: "Togli il testo e chiedi il campo protetto" }).click();
    await expect(box).toHaveValue(/chiedimelo con il campo protetto/);
    await expect(warning).toHaveCount(0);
    await expect(box).not.toHaveValue(new RegExp(FAKE_KEY));

    // Not blocked: the same text goes out when the person decides so.
    await box.fill(`Ecco la chiave ${FAKE_KEY}`);
    await expect(warning).toBeVisible();
    await box.press("Enter");
    await expect(conversation(page).getByText(`Ecco la chiave ${FAKE_KEY}`)).toBeVisible();
  });

  for (const session of [
    { id: "ses_pdf", agent: "Operatore" },
    { id: "ses_bug", agent: "Coder" },
  ]) {
    test(`in a session of the ${session.agent}, which cannot ask for the protected field: the warning stays, the button does not come`, async ({
      page,
    }) => {
      await openApp(page, `/chat/${session.id}`);
      await expect(
        page.getByRole("list", { name: "Come lavora questa sessione" }).getByText(session.agent),
      ).toBeVisible();
      const box = messageBox(page);
      const warning = page.getByRole("status").filter({ hasText: "Sembra una chiave o un token" });
      await box.fill(`Usa questa chiave ${FAKE_KEY} per il servizio`);
      await expect(warning).toBeVisible();
      await expect(warning).toContainText("Chiedi all'assistente di usare il campo protetto");
      await expect(page.getByRole("button", { name: "Togli il testo e chiedi il campo protetto" })).toHaveCount(0);
      // Not blocked either.
      await expect(page.getByRole("button", { name: "Invia" })).toBeEnabled();
    });
  }

  test("developer mode also warns without blocking sending, and omits the protected-field button when the agent cannot request one", async ({
    page,
  }) => {
    await openApp(page, "/chat/ses_pdf", { mode: "developer" });
    const box = messageBox(page);
    const warning = page.getByRole("status").filter({ hasText: "Sembra una chiave o un token" });
    await box.fill(`Usa questa chiave ${FAKE_KEY} per il servizio`);
    await expect(warning).toBeVisible();
    await expect(warning).toContainText("Chiedi all'assistente di usare il campo protetto");
    await expect(page.getByRole("button", { name: "Togli il testo e chiedi il campo protetto" })).toHaveCount(0);
    // Nothing blocks sending either.
    await expect(page.getByRole("button", { name: "Invia" })).toBeEnabled();
    // Gone as soon as the key is removed.
    await box.fill("Usa la chiave del servizio");
    await expect(warning).toHaveCount(0);
  });

  test("an ordinary message raises nothing", async ({ page }) => {
    await openApp(page, "/chat/ses_pdf");
    await messageBox(page).fill("Riordina i PDF in Downloads, ho pulito il disk-usage-analyzer-tool-vecchio");
    await expect(page.getByRole("status").filter({ hasText: "Sembra una chiave o un token" })).toHaveCount(0);
  });
});

test.describe("downloads", () => {
  test("a download going on shows in a strip above the message box, with its progress, and the strip goes away when it is done", async ({
    page,
  }) => {
    await openApp(page, "/models/explore", { mode: "developer" });
    await startDownloadThenGoSimple(page);
    const strip = page.getByRole("region", { name: "Download in corso" });
    await expect(strip).toBeVisible();
    await expect(strip.getByText(/^Scarico /)).toBeVisible();
    const meter = strip.getByRole("meter", { name: /^Download di / });
    const now = async () => Number(await meter.getAttribute("aria-valuenow"));
    const first = await now();
    await expect.poll(now).toBeGreaterThan(first);
    // Nothing in the strip is a live region: a percentage read out at every step would drown the chat.
    await expect(strip.locator("[aria-live], [role=status], [role=alert]")).toHaveCount(0);
    await expect(strip).toBeHidden({ timeout: 30_000 });
    // The toast that says it is done is plain text: nothing to follow to the Modelli page.
    await expect(page.locator(".toast-text", { hasText: /Download completato/ })).toBeVisible();
    expect(linksOutsideChat(await appLinks(page))).toEqual([]);
  });

  test("with no download there is no strip", async ({ page }) => {
    await openApp(page, "/chat");
    await expect(page.getByRole("region", { name: "Download in corso" })).toHaveCount(0);
  });
});

test.describe("update notice", () => {
  test("in the rail it opens the updater in a dialog (the settings page is not there); in developer mode it is a link to the settings", async ({
    page,
  }) => {
    // The demo finds a new version when asked to check; the notice is in the rail as soon as there is one.
    await openApp(page, "/settings", { mode: "developer" });
    await page.locator(".upd").getByRole("button", { name: "Controlla ora" }).click();
    const rail = page.getByRole("navigation", { name: "Sezioni" });
    await expect(rail.getByRole("link", { name: /^Aggiornamento .*disponibile/ })).toHaveAttribute(
      "href",
      "#/settings",
    );

    await goSimpleWithPalette(page);
    const sidebar = page.getByRole("complementary", { name: "Sessioni" });
    const notice = sidebar.getByRole("button", { name: /^Aggiornamento .*disponibile/ });
    await expect(sidebar.getByRole("link", { name: /^Aggiornamento .*disponibile/ })).toHaveCount(0);
    await notice.click();
    const dialog = page.getByRole("dialog", { name: "Aggiornamento disponibile" });
    await expect(dialog.getByText("Versione 0.5.0-beta.3")).toBeVisible();
    await expect(dialog.getByRole("button", { name: "Controlla ora" })).toBeVisible();
    // Still the chat behind it, and Esc gives the focus back to the notice.
    await expect(page).toHaveURL(CHAT_URL);
    await page.keyboard.press("Escape");
    await expect(dialog).toBeHidden();
    await expect(notice).toBeFocused();
  });
});

test.describe("proactive assistant in simple chat", () => {
  test("shows the ambient strip and rail badge, opens the slide-over drawer, and keeps every link inside /chat", async ({
    page,
  }) => {
    await openApp(page, "/chat/ses_pdf");
    const sidebar = page.getByRole("complementary", { name: "Sessioni" });
    await expect(sidebar.getByRole("button", { name: "Altro 2 proposte in attesa", exact: true })).toBeVisible();
    await expect(sidebar.locator(".nav-badge")).toHaveText("2");

    const strip = page.getByRole("region", { name: "Aggiornamenti dall'assistente" });
    await expect(strip).toBeVisible();
    await expect(strip).toContainText("Riepilogo del mattino pronto");
    await expect(strip).toContainText("2 proposte in attesa");

    await strip.getByRole("button", { name: "Rivedi" }).click();
    const drawer = page.getByRole("dialog", { name: "Dal tuo assistente" });
    await expect(drawer).toBeVisible();
    await expect(drawer.getByRole("button", { name: "Controlla adesso" })).toBeVisible();
    await expect(drawer.getByText("Il riepilogo di oggi")).toBeVisible();
    await expect(drawer.getByText("Riordinare le fatture in Scaricati")).toBeVisible();
    expect(linksOutsideChat(await appLinks(page)), "drawer").toEqual([]);

    // Trigger manual check and dismiss the briefing without leaving /chat.
    await drawer.getByRole("button", { name: "Controlla adesso" }).click();
    await expect(page.getByRole("status").filter({ hasText: "Niente di nuovo" })).toBeVisible();
    await drawer.getByRole("button", { name: "Fatto" }).click();
    await expect(drawer.getByText("Il riepilogo di oggi")).toBeHidden();

    // Edit and approve one proposal, dismiss the other: Background tasks and Done stay visible with chat links.
    const firstCard = drawer.locator("article.ib-card").first();
    await firstCard.getByRole("button", { name: "Modifica" }).click();
    await firstCard.getByRole("button", { name: "Approva" }).click();
    await expect(drawer.locator("article.ib-card")).toHaveCount(1);
    await drawer.locator("article.ib-card").first().getByRole("button", { name: "Scarta" }).click();
    await expect(drawer.locator("article.ib-card")).toHaveCount(0);
    await expect(drawer.getByRole("region", { name: "Lavori in background" })).toBeVisible();
    await expect(drawer.getByRole("region", { name: "Fatte" })).toBeVisible();
    await expect(
      drawer.getByRole("region", { name: "Fatte" }).getByRole("link", { name: "Apri la chat" }).first(),
    ).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(drawer).toBeHidden();
    await expect(strip).toContainText("1 lavoro in corso");
    await expect(page).toHaveURL(CHAT_URL);
  });

  test("mobile header menu trigger shows the unread badge at 390 px", async ({ page }) => {
    await page.setViewportSize({ width: 390, height: 844 });
    await openApp(page, "/chat/ses_pdf");
    const menuWrap = page.locator(".ws-menu-wrap");
    await expect(menuWrap.getByRole("button", { name: "Altro · 2 proposte in attesa", exact: true })).toBeVisible();
    await expect(menuWrap.locator(".nav-badge")).toHaveText("2");
  });

  test("MoreSheet toggles proactive level, recovers from Kill Switch, and empty chat offers one-click opt-in when off", async ({
    page,
  }) => {
    await openApp(page, "/chat/ses_pdf");
    const sidebar = page.getByRole("complementary", { name: "Sessioni" });
    await sidebar.getByRole("button", { name: "Altro" }).click();
    const menu = page.getByRole("dialog", { name: "Strumenti rapidi" });
    const group = menu.getByRole("group", { name: "Assistente proattivo" });
    await expect(group.getByRole("button", { name: "Propone", exact: true })).toHaveAttribute("aria-pressed", "true");
    await expect(menu.getByText(/di 15 min usati oggi/)).toBeVisible();

    // Trigger Kill Switch via confirmation modal and verify halted banner in both MoreSheet and ProactiveStrip, then Resume.
    await menu.getByRole("button", { name: /Kill switch/ }).click();
    const killDialog = page.getByRole("dialog", { name: "Attivare il kill switch?" });
    await expect(killDialog).toBeVisible();
    await killDialog.getByRole("button", { name: "Ferma tutto" }).click();
    await expect(killDialog).toHaveCount(0);
    await expect(menu.getByText("Assistente proattivo fermato dal Kill switch", { exact: true })).toBeVisible();
    await page.keyboard.press("Escape");

    const strip = page.getByRole("region", { name: "Aggiornamenti dall'assistente" });
    await expect(strip.getByText("Assistente proattivo fermato dal Kill switch")).toBeVisible();
    await strip.getByRole("button", { name: "Riprendi" }).click();
    await expect(strip.getByText("Assistente proattivo fermato dal Kill switch")).toHaveCount(0);
    await expect(strip.getByText("Riepilogo del mattino pronto")).toBeVisible();

    // Turn proactive off in MoreSheet, then open a new chat to see the opt-in prompt.
    await sidebar.getByRole("button", { name: "Altro" }).click();
    await menu.getByRole("group", { name: "Assistente proattivo" }).getByRole("button", { name: "Spento" }).click();
    await page.keyboard.press("Escape");

    await page.getByRole("button", { name: "Nuova", exact: true }).click();
    const optin = page.getByRole("region", { name: "Vuoi il riepilogo del mattino?" });
    await expect(optin).toBeVisible();
    await optin.getByRole("button", { name: "Attiva «Propone»" }).click();
    await expect(optin).toHaveCount(0);
  });
});
