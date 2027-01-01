import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiError } from "../shared/api/http";
import { MockTransport } from "../shared/api/mock";
import { DEMO_PAIRING_CODE, transportForScenario } from "../shared/api/mock/scenario";
import { createBootTransport } from "../shared/api/transport";
import { setStoredUiMode } from "../shared/lib/uiMode";
import { renderApp } from "../test-utils/render";
import { App } from "./App";
import { Providers } from "./providers";
import { navigate, setQuery } from "./router";

// The shell around the views: the route table, the 5-section simple interface, collapsible developer rail, palette and connection states.
describe("App shell: simple interface", () => {
  it("opens all five simple sections, shows a Developer-view interstitial for Developer-only routes, and redirects unknown routes to /", async () => {
    for (const route of ["/", "/chat", "/agents", "/models/explore", "/settings"]) {
      const { unmount } = await renderApp({ route, mode: "simple" });
      if (route === "/chat") await waitFor(() => expect(location.hash, route).toMatch(/^#\/chat(\/ses_\w+)?$/));
      else await waitFor(() => expect(location.hash, route).toBe(`#${route}`));
      const nav = screen.getByRole("navigation", { name: "Sezioni" });
      expect(
        within(nav)
          .getAllByRole("link")
          .map((a) => a.textContent),
      ).toEqual(["Panoramica", "Chat", "Assistenti", "Modelli", "Impostazioni"]);
      expect(within(nav).getByRole("button", { name: /Kill switch/ })).toBeInTheDocument();
      unmount();
    }
    for (const route of ["/evals", "/runtimes", "tools"]) {
      const { unmount } = await renderApp({ route, mode: "simple" });
      await waitFor(() =>
        expect(screen.getByRole("button", { name: "Passa alla vista Sviluppatore" }), route).toBeInTheDocument(),
      );
      expect(screen.getByRole("link", { name: "Torna alla Panoramica" })).toHaveAttribute("href", "#/");
      unmount();
    }
    {
      const { unmount } = await renderApp({ route: "/questa-pagina-non-esiste", mode: "simple" });
      await waitFor(() => expect(location.hash).toBe("#/"));
      await waitFor(() => expect(screen.queryByText("Pagina non trovata")).toBeNull());
      unmount();
    }
  });

  it("shows the 5-item rail with pinned Kill switch and keeps Simple-mode Quick tools focused without Advanced mode toggle", async () => {
    const { user } = await renderApp({ route: "/chat", mode: "simple" });
    const nav = screen.getByRole("navigation", { name: "Sezioni" });
    expect(within(nav).getAllByRole("link")).toHaveLength(5);
    expect(within(nav).getByRole("button", { name: /Kill switch/ })).toBeInTheDocument();
    const sidebar = screen.getByRole("navigation", { name: "Elenco delle sessioni" }).closest("aside")!;
    await user.click(within(sidebar).getByRole("button", { name: /^Altro\b/ }));
    const sheet = await screen.findByRole("dialog", { name: "Strumenti rapidi" });
    // Quick tools omits the Advanced mode-switch disclosure and links to Settings instead.
    expect(within(sheet).queryByText("Avanzate")).toBeNull();
    expect(within(sheet).getByRole("link", { name: "Tutte le impostazioni" })).toHaveAttribute("href", "#/settings");
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("navigating from Quick tools All settings link to Settings and switching to Developer reveals collapsible rail groups", async () => {
    const { user } = await renderApp({ route: "/chat", mode: "simple" });
    const sidebar = screen.getByRole("navigation", { name: "Elenco delle sessioni" }).closest("aside")!;
    await user.click(within(sidebar).getByRole("button", { name: /^Altro\b/ }));
    const sheet = await screen.findByRole("dialog", { name: "Strumenti rapidi" });
    await user.click(within(sheet).getByRole("link", { name: "Tutte le impostazioni" }));
    await waitFor(() => expect(location.hash).toBe("#/settings"));
    const modeGroup = await screen.findByRole("group", { name: "Modalità dell'interfaccia" });
    await user.click(within(modeGroup).getByRole("button", { name: "Sviluppatore" }));
    const nav = screen.getByRole("navigation", { name: "Sezioni" });
    // In Developer mode, Work (visited first) and Control (active route's group) are expanded; Inference stays collapsed.
    await waitFor(() =>
      expect(within(nav).getByRole("button", { name: /^Controllo/ })).toHaveAttribute("aria-expanded", "true"),
    );
    expect(within(nav).getByRole("button", { name: /^Lavoro/ })).toHaveAttribute("aria-expanded", "true");
    expect(within(nav).getByRole("button", { name: /^Inferenza/ })).toHaveAttribute("aria-expanded", "false");
    expect(location.hash).toBe("#/settings");
  });

  it("shows the Menu button with proposal badge in the left rail on every Simple route and opens MoreSheet from Home and Settings", async () => {
    const api = new MockTransport();
    vi.spyOn(api, "proposals").mockResolvedValue([
      {
        id: "p1",
        kind: "proposal",
        source: "heartbeat",
        title: "Proposta 1",
        noticed: "Nota 1",
        instruction: "Azione 1",
        agent_id: "operator",
        status: "open",
        created_at: "2026-12-14T12:00:00.000Z",
        expires_at: "2026-12-15T12:00:00.000Z",
      },
      {
        id: "p2",
        kind: "proposal",
        source: "heartbeat",
        title: "Proposta 2",
        noticed: "Nota 2",
        instruction: "Azione 2",
        agent_id: "operator",
        status: "open",
        created_at: "2026-12-14T12:00:00.000Z",
        expires_at: "2026-12-15T12:00:00.000Z",
      },
    ]);

    for (const route of ["/", "/chat", "/agents", "/models/explore", "/settings"]) {
      const { user, unmount } = await renderApp({ route, mode: "simple", api });
      const nav = screen.getByRole("navigation", { name: "Sezioni" });
      const menuBtn = await within(nav).findByRole("button", { name: "Strumenti rapidi 2 proposte in attesa" });
      expect(menuBtn).toHaveAttribute("aria-haspopup", "dialog");
      expect(nav.querySelector(".rail-menu-wrap .nav-badge")).toHaveTextContent("2");
      if (route === "/" || route === "/settings") {
        await user.click(menuBtn);
        expect(await screen.findByRole("dialog", { name: "Strumenti rapidi" })).toBeInTheDocument();
        await user.keyboard("{Escape}");
        await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
      }
      unmount();
    }
  });
});

describe("App shell: Developer interface", () => {
  it("collapses Work, Capabilities, and Inference by default on Home, keeps Control expanded, and persists toggles", async () => {
    localStorage.removeItem("aiw.rail.groups");
    const { user, unmount } = await renderApp({ route: "/", mode: "developer" });
    const nav = screen.getByRole("navigation", { name: "Sezioni" });

    expect(within(nav).getByRole("link", { name: "Panoramica" })).toHaveAttribute("aria-current", "page");
    expect(within(nav).getByRole("button", { name: /^Lavoro/ })).toHaveAttribute("aria-expanded", "false");
    expect(within(nav).getByRole("button", { name: /^Capacità/ })).toHaveAttribute("aria-expanded", "false");
    expect(within(nav).getByRole("button", { name: /^Inferenza/ })).toHaveAttribute("aria-expanded", "false");
    expect(within(nav).getByRole("button", { name: /^Controllo/ })).toHaveAttribute("aria-expanded", "true");
    expect(within(nav).getByRole("link", { name: "Sicurezza" })).toBeInTheDocument();
    expect(within(nav).getByRole("link", { name: "Attività" })).toBeInTheDocument();
    expect(within(nav).getByRole("link", { name: "Impostazioni" })).toBeInTheDocument();
    expect(within(nav).getByRole("button", { name: /Kill switch/ })).toBeInTheDocument();

    // Toggling a group expands it and persists in localStorage.
    await user.click(within(nav).getByRole("button", { name: /^Inferenza/ }));
    expect(within(nav).getByRole("button", { name: /^Inferenza/ })).toHaveAttribute("aria-expanded", "true");
    expect(within(nav).getByRole("link", { name: "Runtime" })).toBeInTheDocument();
    expect(JSON.parse(localStorage.getItem("aiw.rail.groups") ?? "{}").inference).toBe(true);
    unmount();

    // Reloading remembers the user's persisted toggle state.
    await renderApp({ route: "/", mode: "developer" });
    const nav2 = screen.getByRole("navigation", { name: "Sezioni" });
    expect(within(nav2).getByRole("button", { name: /^Inferenza/ })).toHaveAttribute("aria-expanded", "true");
    localStorage.removeItem("aiw.rail.groups");
  });

  it("renders distinct group icons, route counts, and a hover/focus flyout tooltip on Developer group toggles without showing the Simple Menu button", async () => {
    localStorage.removeItem("aiw.rail.groups");
    const { user } = await renderApp({ route: "/", mode: "developer" });
    const nav = screen.getByRole("navigation", { name: "Sezioni" });

    // Developer mode does not render the Simple-mode Menu button in the rail.
    expect(nav.querySelector(".rail-menu-wrap")).toBeNull();

    const workToggle = within(nav).getByRole("button", { name: /^Lavoro/ });
    const capToggle = within(nav).getByRole("button", { name: /^Capacità/ });
    const infToggle = within(nav).getByRole("button", { name: /^Inferenza/ });
    const ctrlToggle = within(nav).getByRole("button", { name: /^Controllo/ });

    // Every group toggle has a distinct SVG icon path, and collapsed groups show their route count.
    const toggles = [workToggle, capToggle, infToggle, ctrlToggle];
    const iconPaths = toggles.map((btn) => btn.querySelector(".nav-group-icon path")?.getAttribute("d"));
    expect(iconPaths.every((d) => typeof d === "string" && d.length > 0)).toBe(true);
    expect(new Set(iconPaths).size).toBe(toggles.length);
    expect(workToggle.querySelector(".nav-group-count")?.textContent).toBe("9");
    expect(capToggle.querySelector(".nav-group-count")?.textContent).toBe("2");
    expect(infToggle.querySelector(".nav-group-count")?.textContent).toBe("4");

    // Hovering or focusing a group toggle shows the flyout tooltip label and Escape dismisses it.
    act(() => {
      infToggle.focus();
    });
    const tooltip = nav.querySelector(".rail-group-tooltip");
    expect(tooltip).not.toBeNull();
    expect(tooltip).toHaveTextContent("Inferenza");
    expect(tooltip).toHaveAttribute("aria-hidden", "true");

    await user.keyboard("{Escape}");
    expect(nav.querySelector(".rail-group-tooltip")).toBeNull();

    await user.hover(capToggle);
    expect(nav.querySelector(".rail-group-tooltip")).toHaveTextContent("Capacità");
    await user.unhover(capToggle);
    expect(nav.querySelector(".rail-group-tooltip")).toBeNull();
  });

  it("auto-expands the parent group when navigating directly to /runtimes or /workflows", async () => {
    localStorage.removeItem("aiw.rail.groups");
    const first = await renderApp({ route: "/runtimes", mode: "developer" });
    const nav1 = screen.getByRole("navigation", { name: "Sezioni" });
    expect(within(nav1).getByRole("button", { name: /^Inferenza/ })).toHaveAttribute("aria-expanded", "true");
    expect(within(nav1).getByRole("link", { name: "Runtime" })).toHaveAttribute("aria-current", "page");
    first.unmount();

    await renderApp({ route: "/workflows", mode: "developer" });
    const nav2 = screen.getByRole("navigation", { name: "Sezioni" });
    expect(within(nav2).getByRole("button", { name: /^Lavoro/ })).toHaveAttribute("aria-expanded", "true");
    expect(within(nav2).getByRole("link", { name: "Workflow" })).toHaveAttribute("aria-current", "page");
  });

  it("opens the route that was asked, with its title in the tab and in the page", async () => {
    await renderApp({ route: "/models/explore", mode: "developer" });
    expect(location.hash).toBe("#/models/explore");
    expect(screen.getByRole("heading", { name: "Modelli", level: 1 })).toBeInTheDocument();
    expect(document.title).toBe("Modelli · AI Workspace");
    expect(
      within(screen.getByRole("navigation", { name: "Sezioni" })).getByRole("link", { name: "Modelli" }),
    ).toHaveAttribute("aria-current", "page");
  });

  it("the root is the overview", async () => {
    await renderApp({ route: "/", mode: "developer" });
    expect(location.hash).toBe("#/");
    expect(
      within(screen.getByRole("navigation", { name: "Sezioni" })).getByRole("link", { name: "Panoramica" }),
    ).toHaveAttribute("aria-current", "page");
  });

  it("a page that does not exist is a page, not a crash", async () => {
    await renderApp({ route: "/questa-pagina-non-esiste", mode: "developer" });
    expect(await screen.findByRole("heading", { name: "Pagina non trovata" })).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Vai alla Panoramica" })).toHaveAttribute("href", "#/");
    expect(document.title).toBe("Pagina non trovata · AI Workspace");
  });

  it("the palette opens with Ctrl+K, finds a section and goes there with Enter, and its way back to the simple interface works", async () => {
    const { user } = await renderApp({ route: "/", mode: "developer" });
    await user.keyboard("{Control>}k{/Control}");
    const palette = await screen.findByRole("dialog", { name: "Cerca e comandi" });
    const box = within(palette).getByRole("combobox", { name: "Cerca una sezione o un comando" });
    await user.type(box, "runtime");
    await user.keyboard("{Enter}");
    await waitFor(() => expect(location.hash).toMatch(/^#\/runtimes/));
    expect(screen.queryByRole("dialog", { name: "Cerca e comandi" })).toBeNull();
    await user.keyboard("{Control>}k{/Control}");
    await user.type(
      within(await screen.findByRole("dialog", { name: "Cerca e comandi" })).getByRole("combobox"),
      "semplice",
    );
    await user.keyboard("{Enter}");
    // /runtimes is Developer-only, so switching to simple keeps the route with a Developer-view interstitial and shows the 5-item rail.
    await waitFor(() => expect(location.hash).toBe("#/runtimes"));
    await waitFor(() =>
      expect(screen.getByRole("button", { name: "Passa alla vista Sviluppatore" })).toBeInTheDocument(),
    );
    await waitFor(() =>
      expect(within(screen.getByRole("navigation", { name: "Sezioni" })).getAllByRole("link")).toHaveLength(5),
    );
  });

  it("the skip link puts the focus on the main area", async () => {
    const { user } = await renderApp({ route: "/", mode: "developer" });
    await user.click(screen.getByRole("button", { name: "Vai al contenuto" }));
    expect(document.activeElement).toBe(screen.getByRole("main"));
  });

  it("opens the kill switch confirmation dialog from Rail and CommandPalette with cancel focused, never firing kill until confirmed", async () => {
    const api = new MockTransport();
    const killSpy = vi.spyOn(api, "kill");
    const { user } = await renderApp({ route: "/", mode: "developer", api });

    // 1. Clicking Kill switch in Rail opens confirmation dialog with Cancel focused.
    await user.click(
      within(screen.getByRole("navigation", { name: "Sezioni" })).getByRole("button", { name: /Kill switch/ }),
    );
    let dialog = await screen.findByRole("dialog", { name: "Attivare il kill switch?" });
    expect(killSpy).not.toHaveBeenCalled();
    expect(within(dialog).getByRole("button", { name: "Annulla" })).toHaveFocus();
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Attivare il kill switch?" })).toBeNull());
    expect(killSpy).not.toHaveBeenCalled();

    // 2. Pressing Enter on Kill switch in CommandPalette opens the dialog with Cancel focused so a second Enter cancels safely.
    await user.keyboard("{Control>}k{/Control}");
    const palette = await screen.findByRole("dialog", { name: "Cerca e comandi" });
    await user.type(within(palette).getByRole("combobox"), "kill switch");
    await user.keyboard("{Enter}");
    dialog = await screen.findByRole("dialog", { name: "Attivare il kill switch?" });
    expect(killSpy).not.toHaveBeenCalled();
    expect(within(dialog).getByRole("button", { name: "Annulla" })).toHaveFocus();
    await user.keyboard("{Enter}");
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Attivare il kill switch?" })).toBeNull());
    expect(killSpy).not.toHaveBeenCalled();

    // 3. Confirming fires api.kill() once.
    await user.click(
      within(screen.getByRole("navigation", { name: "Sezioni" })).getByRole("button", { name: /Kill switch/ }),
    );
    dialog = await screen.findByRole("dialog", { name: "Attivare il kill switch?" });
    await user.click(within(dialog).getByRole("button", { name: "Ferma tutto" }));
    await waitFor(() => expect(killSpy).toHaveBeenCalledTimes(1));
  });
});

describe("App shell: the connection", () => {
  it("scenario offline: a banner says the workspace is lost, «Riprova» asks again and the views show a muted offline placeholder", async () => {
    const api = transportForScenario(new MockTransport(), "offline");
    // The configuration cannot be read, so the mode kept on the device decides: this device is the Developer's.
    setStoredUiMode("developer");
    const { user } = await renderApp({ route: "/models", mode: "developer", api });
    const banner = (await screen.findByText("Connessione al workspace persa", {}, { timeout: 8000 })).closest(
      '[role="alert"]',
    ) as HTMLElement;
    expect(banner).not.toBeNull();
    const retry = within(banner).getByRole("button", { name: "Riprova" });
    await user.click(retry);
    // Still offline: after the new try fails the banner is there again, with the single retry button.
    await screen.findByText("Connessione al workspace persa", {}, { timeout: 8000 });
    await waitFor(() => expect(screen.getAllByRole("button", { name: "Riprova" })).toHaveLength(1));
    expect(screen.getByRole("button", { name: "Riprova" })).toBeEnabled();
    expect(screen.getAllByRole("alert").filter((el) => el.textContent?.trim())).toHaveLength(1);
    expect(screen.queryByText("Qualcosa non ha funzionato")).toBeNull();
    expect(screen.getByText("In attesa del workspace")).toBeInTheDocument();
    expect(screen.getByText("Workspace offline")).toBeInTheDocument();
    // The view around it is still the Models page (a failing request is not a crash).
    expect(screen.getByRole("heading", { name: "Modelli", level: 1 })).toBeInTheDocument();
    expect(screen.queryByText("Questa pagina non si è caricata")).toBeNull();
  }, 20_000);

  it("when the workspace comes back the banner goes away on «Riprova»", async () => {
    const api = new MockTransport();
    const system = vi.spyOn(api, "system").mockRejectedValue(new ApiError(503, "non risponde"));
    const { user } = await renderApp({ route: "/", mode: "developer", api });
    const banner = (await screen.findByText("Connessione al workspace persa", {}, { timeout: 8000 })).closest(
      '[role="alert"]',
    ) as HTMLElement;
    system.mockRestore();
    await user.click(within(banner).getByRole("button", { name: "Riprova" }));
    await waitFor(() => expect(screen.queryByText("Connessione al workspace persa")).toBeNull(), { timeout: 8000 });
  }, 20_000);

  it("scenario unpaired: the pairing screen instead of the view; a wrong code stays on it and says why, the right one opens the app", async () => {
    const api = transportForScenario(new MockTransport(), "unpaired");
    const { user } = await renderApp({ route: "/models", mode: "developer", api });
    expect(await screen.findByRole("heading", { name: "Accoppia questo dispositivo" })).toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "Modelli", level: 1 })).toBeNull();
    const code = screen.getByRole("textbox", { name: "Codice di pairing" });
    const send = screen.getByRole("button", { name: "Accoppia" });
    expect(send).toBeDisabled();
    await user.type(code, "000000");
    expect(send).toBeEnabled();
    await user.keyboard("{Enter}");
    expect(await screen.findByText(/codice non valido o scaduto/)).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "Accoppia questo dispositivo" })).toBeInTheDocument();
    await user.clear(code);
    await user.type(code, `${DEMO_PAIRING_CODE.slice(0, 3)} ${DEMO_PAIRING_CODE.slice(3)}`);
    await user.click(screen.getByRole("button", { name: "Accoppia" }));
    expect(await screen.findByRole("heading", { name: "Modelli", level: 1 }, { timeout: 8000 })).toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "Accoppia questo dispositivo" })).toBeNull();
  }, 20_000);
});

describe("App shell: the demo", () => {
  it("says it is a demo, because the transport is one", async () => {
    await renderApp({ route: "/chat", mode: "simple" });
    expect(screen.getByText("Demo interattiva")).toBeInTheDocument();
  });
});

describe("App shell: HTTP boot cache seeding", () => {
  const originalDev = import.meta.env.DEV;

  afterEach(() => {
    import.meta.env.DEV = originalDev;
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });

  it("triggers only one GET /api/system and one GET /api/config before HomeView renders when Providers is seeded from createBootTransport", async () => {
    import.meta.env.DEV = false;
    const mock = new MockTransport();
    const [
      systemData,
      configData,
      runtimesData,
      modelsData,
      catalogData,
      recommendData,
      profilesData,
      agentsData,
      sessionsData,
      approvalsData,
      lessonsData,
    ] = await Promise.all([
      mock.system(),
      mock.config(),
      mock.runtimes(),
      mock.models(),
      mock.catalog(),
      mock.recommend(),
      mock.profiles(),
      mock.agents(),
      mock.sessions(),
      mock.approvals(),
      mock.lessons(),
    ]);

    const responses: Record<string, unknown> = {
      "/api/system": systemData,
      "/api/config": configData,
      "/api/runtimes": runtimesData,
      "/api/models": modelsData,
      "/api/models/catalog": catalogData,
      "/api/recommend": recommendData,
      "/api/downloads": [],
      "/api/profiles": profilesData,
      "/api/agents": agentsData,
      "/api/sessions": sessionsData,
      "/api/approvals": approvalsData,
      "/api/lessons": lessonsData,
      "/api/questions": [],
      "/api/secret-requests": [],
      "/api/mcp/elicitations": [],
      "/api/proposals": [],
      "/api/tasks": [],
      "/api/proactive": { level: "off", running: false, pending_proposals: 0 },
      "/api/update": {
        current: systemData.version,
        channel: "beta",
        configured: "auto",
        state: "up_to_date",
        received: 0,
        total: 0,
      },
      "/api/containers": { state: "not_installed", hint: "install_docker", engines: [], os: "linux" },
      "/api/folders": { supported: false, folders: [] },
      "/api/browser/view/requests": { requests: [] },
    };

    const counts: Record<string, number> = {};
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: string | URL | Request) => {
        const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
        const pathname = new URL(url, location.origin).pathname;
        counts[pathname] = (counts[pathname] ?? 0) + 1;
        const payload = pathname in responses ? responses[pathname] : [];
        return new Response(JSON.stringify(payload), { status: 200, headers: { "Content-Type": "application/json" } });
      }),
    );

    location.hash = "#/";
    const boot = await createBootTransport();
    expect(boot.api.kind).toBe("http");
    expect(boot.initialSystem).toBeDefined();
    expect(boot.initialConfig).toBeDefined();

    render(
      <Providers api={boot.api} initialSystem={boot.initialSystem} initialConfig={boot.initialConfig}>
        <App />
      </Providers>,
    );

    await screen.findByRole("main");
    await waitFor(() => expect(screen.queryByLabelText("Caricamento")).toBeNull(), { timeout: 5000 });
    await screen.findByRole("heading", { level: 1 });

    expect(counts["/api/system"]).toBe(1);
    expect(counts["/api/config"]).toBe(1);
  });
});

describe("App shell: route focus, live announcer, and modal guard", () => {
  it("skips focus move and route announcement on initial load", async () => {
    await renderApp({ route: "/", mode: "developer" });
    const announcer = screen.getByTestId("route-announcer");
    expect(announcer).toHaveAttribute("role", "status");
    expect(announcer).toHaveAttribute("aria-live", "polite");
    expect(announcer).toHaveAttribute("aria-atomic", "true");
    expect(announcer).toHaveClass("sr-only");
    expect(announcer).toHaveTextContent("");
    expect(document.activeElement).not.toBe(screen.getByRole("main"));
  });

  it("moves focus to main#main and announces destination across Rail, TabBar, in-page Link, 404, and Back/Forward", async () => {
    const { user } = await renderApp({ route: "/", mode: "developer" });
    const main = screen.getByRole("main");
    const announcer = screen.getByTestId("route-announcer");

    // 1. Rail link navigation
    const rail = screen.getByRole("navigation", { name: "Sezioni" });
    await user.click(within(rail).getByRole("link", { name: "Impostazioni" }));
    await waitFor(() => expect(location.hash).toBe("#/settings"));
    await waitFor(() => expect(document.activeElement).toBe(main));
    expect(announcer).toHaveTextContent("Impostazioni");

    // 2. TabBar link navigation
    const tabBar = screen.getByRole("navigation", { name: "Sezioni principali" });
    await user.click(within(tabBar).getByRole("link", { name: "Runtime" }));
    await waitFor(() => expect(location.hash).toBe("#/runtimes"));
    await waitFor(() => expect(document.activeElement).toBe(main));
    expect(announcer).toHaveTextContent("Runtime");

    // 3. Unknown route (404) announces not-found and focuses main#main, then in-page Link returns to Home
    act(() => {
      navigate("/non-esiste");
    });
    await waitFor(() => expect(location.hash).toBe("#/non-esiste"));
    await waitFor(() => expect(document.activeElement).toBe(main));
    expect(announcer).toHaveTextContent("Pagina non trovata");

    const homeLink = await screen.findByRole("link", { name: "Vai alla Panoramica" });
    await user.click(homeLink);
    await waitFor(() => expect(location.hash).toBe("#/"));
    await waitFor(() => expect(document.activeElement).toBe(main));
    expect(announcer).toHaveTextContent("Panoramica");

    // 4. Browser Back / Forward navigation (hashchange)
    act(() => {
      location.hash = "#/activity";
      window.dispatchEvent(new HashChangeEvent("hashchange"));
    });
    await waitFor(() => expect(document.activeElement).toBe(main));
    expect(announcer).toHaveTextContent("Attività");

    act(() => {
      location.hash = "#/";
      window.dispatchEvent(new HashChangeEvent("hashchange"));
    });
    await waitFor(() => expect(document.activeElement).toBe(main));
    expect(announcer).toHaveTextContent("Panoramica");
  });

  it("moves focus to main#main and announces on CommandPalette (Ctrl+K and rail button) and MoreSheet navigation", async () => {
    const { user } = await renderApp({ route: "/", mode: "developer" });
    const main = screen.getByRole("main");
    const announcer = screen.getByTestId("route-announcer");
    const rail = screen.getByRole("navigation", { name: "Sezioni" });
    const railSearch = within(rail).getByRole("button", { name: /Cerca/ });

    // 1. CommandPalette opened via rail search button
    await user.click(railSearch);
    const palette1 = await screen.findByRole("dialog", { name: "Cerca e comandi" });
    await user.type(within(palette1).getByRole("combobox"), "runtime");
    await user.keyboard("{Enter}");
    await waitFor(() => expect(location.hash).toMatch(/^#\/runtimes/));
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Cerca e comandi" })).toBeNull());
    await waitFor(() => expect(document.activeElement).toBe(main));
    expect(announcer).toHaveTextContent("Runtime");

    // 2. CommandPalette opened via Ctrl+K
    await user.keyboard("{Control>}k{/Control}");
    const palette2 = await screen.findByRole("dialog", { name: "Cerca e comandi" });
    await user.type(within(palette2).getByRole("combobox"), "impostazioni");
    await user.keyboard("{Enter}");
    await waitFor(() => expect(location.hash).toBe("#/settings"));
    await waitFor(() => expect(document.activeElement).toBe(main));
    expect(announcer).toHaveTextContent("Impostazioni");

    // 3. MoreSheet opened from TabBar More button
    const tabBar = screen.getByRole("navigation", { name: "Sezioni principali" });
    const moreBtn = within(tabBar).getByRole("button", { name: "Altro" });
    await user.click(moreBtn);
    const sheet = await screen.findByRole("dialog", { name: "Altre sezioni" });
    await user.click(within(sheet).getByRole("link", { name: "Sicurezza" }));
    await waitFor(() => expect(location.hash).toBe("#/security"));
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Altre sezioni" })).toBeNull());
    await waitFor(() => expect(document.activeElement).toBe(main));
    expect(document.activeElement).not.toBe(moreBtn);
    expect(announcer).toHaveTextContent("Sicurezza");
  });

  it("restores focus to opener and keeps announcer silent when dismissing CommandPalette or MoreSheet without navigation", async () => {
    const { user } = await renderApp({ route: "/", mode: "developer" });
    const announcer = screen.getByTestId("route-announcer");
    const rail = screen.getByRole("navigation", { name: "Sezioni" });
    const railSearch = within(rail).getByRole("button", { name: /Cerca/ });

    // CommandPalette dismissed with Escape
    railSearch.focus();
    await user.click(railSearch);
    await screen.findByRole("dialog", { name: "Cerca e comandi" });
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(document.activeElement).toBe(railSearch);
    expect(announcer).toHaveTextContent("");

    // CommandPalette dismissed with backdrop click
    railSearch.focus();
    await user.click(railSearch);
    await screen.findByRole("dialog", { name: "Cerca e comandi" });
    const paletteBackdrop = document.querySelector(".overlay-palette .overlay-backdrop") as HTMLElement;
    fireEvent.click(paletteBackdrop);
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(document.activeElement).toBe(railSearch);
    expect(announcer).toHaveTextContent("");

    // CommandPalette non-navigation command (theme toggle)
    railSearch.focus();
    await user.click(railSearch);
    const palette = await screen.findByRole("dialog", { name: "Cerca e comandi" });
    await user.type(within(palette).getByRole("combobox"), "Tema scuro");
    await user.keyboard("{Enter}");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(document.activeElement).toBe(railSearch);
    expect(announcer).toHaveTextContent("");

    // MoreSheet dismissed with Escape and backdrop click
    const tabBar = screen.getByRole("navigation", { name: "Sezioni principali" });
    const moreBtn = within(tabBar).getByRole("button", { name: "Altro" });
    moreBtn.focus();
    await user.click(moreBtn);
    await screen.findByRole("dialog", { name: "Altre sezioni" });
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(document.activeElement).toBe(moreBtn);
    expect(announcer).toHaveTextContent("");

    moreBtn.focus();
    await user.click(moreBtn);
    await screen.findByRole("dialog", { name: "Altre sezioni" });
    const sheetBackdrop = document.querySelector(".overlay-sheet .overlay-backdrop") as HTMLElement;
    fireEvent.click(sheetBackdrop);
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(document.activeElement).toBe(moreBtn);
    expect(announcer).toHaveTextContent("");
  });

  it("keeps focus on active controls and stays silent on setQuery and intra-route tab switches", async () => {
    const { user } = await renderApp({ route: "/models/catalog", mode: "developer" });
    const announcer = screen.getByTestId("route-announcer");
    const main = screen.getByRole("main");

    // Intra-route tab switch in ModelsView (/models/installed -> /models/explore)
    const discoverTab = await screen.findByRole("tab", { name: /Esplora/ });
    await user.click(discoverTab);
    await waitFor(() => expect(location.hash).toBe("#/models/explore"));
    expect(document.activeElement).toBe(discoverTab);
    expect(document.activeElement).not.toBe(main);
    expect(announcer).toHaveTextContent("");

    // Query-only update via setQuery keeps focus on active control
    act(() => {
      setQuery({ q: "qwen" });
    });
    await waitFor(() => expect(location.hash).toBe("#/models/explore?q=qwen"));
    expect(document.activeElement).toBe(discoverTab);
    expect(document.activeElement).not.toBe(main);
    expect(announcer).toHaveTextContent("");
  });
});
