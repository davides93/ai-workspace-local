import { lazy, Suspense, useCallback, useEffect, useRef, useState } from "react";
import { ApprovalsCenter } from "../features/approvals/ApprovalsCenter";
import { AskCenter } from "../features/ask/AskCenter";
import { ViewRequestPrompt } from "../features/browser/ViewRequestPrompt";
import { hasTemporaryChatParam, isMarkedEphemeral, openTemporaryChat } from "../features/chat/openTemporaryChat";
import { onOpenCollaboratorsSheet } from "../features/collaborators/openCollaboratorsSheet";
import { McpElicitationCenter } from "../features/mcp/McpElicitationCenter";
import { useDownloadsWatcher } from "../features/models/api";
import { t, useLocale } from "../shared/i18n";
import { rememberChatSession } from "../shared/lib/navMemory";
import { useHotkey } from "../shared/lib/useHotkey";
import { useConnection } from "../shared/query/system";
import { useWorkspaceEvents } from "../shared/query/workspaceEvents";
import { Button, EmptyState, PageSkeleton, ToastHost } from "../shared/ui";
import { hasNavigation, routeLabel } from "./navigation";
import { onOpenPalette } from "./palette/openPalette";
import { useCommands } from "./palette/useCommands";
import { routeGate, SIMPLE_HOME } from "./routeGate";
import { Link, navigate, RouteProvider, useRoute } from "./router";
import { ROUTES } from "./routes";
import { ConnectionBanner, DemoBanner } from "./shell/Banners";
import { ErrorBoundary } from "./shell/ErrorBoundary";
import { type MenuSection, onOpenMenu } from "./shell/openMenu";
import { preloadSafetyOverlays } from "./shell/preloadSafetyOverlays";
import { Rail } from "./shell/Rail";
import { TabBar } from "./shell/TabBar";
import { useLanguage } from "./useLanguage";
import { useUiMode } from "./useUiMode";

const PairingScreen = lazy(() =>
  import("../features/pairing/PairingScreen").then((m) => ({ default: m.PairingScreen })),
);
const MoreSheet = lazy(() => import("./shell/MoreSheet").then((m) => ({ default: m.MoreSheet })));
const CollaboratorsSheet = lazy(() =>
  import("../features/collaborators/CollaboratorsSheet").then((m) => ({ default: m.CollaboratorsSheet })),
);
const CommandPalette = lazy(() => import("./palette/CommandPalette").then((m) => ({ default: m.CommandPalette })));
const KillSwitchDialog = lazy(() => import("./shell/KillSwitchDialog").then((m) => ({ default: m.KillSwitchDialog })));
export function App() {
  const resolved = useRoute(ROUTES);
  const { needsPairing } = useConnection();
  useWorkspaceEvents(!needsPairing);
  const [mode, setMode, configMode] = useUiMode();
  const locale = useLocale();
  useLanguage();
  const [moreOpen, setMoreOpen] = useState(false);
  const [moreSection, setMoreSection] = useState<MenuSection | undefined>(undefined);
  const [moreShowOverflow, setMoreShowOverflow] = useState(false);
  const [collabOpen, setCollabOpen] = useState(false);
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [killDialogOpen, setKillDialogOpen] = useState(false);
  const openKillDialog = useCallback(() => {
    setPaletteOpen(false);
    setKillDialogOpen(true);
  }, []);
  const commands = useCommands(openKillDialog);
  const [announcement, setAnnouncement] = useState("");
  const mainRef = useRef<HTMLElement>(null);
  const current = resolved?.route.id;
  const routeKey = current ?? "404";
  const prevRouteKeyRef = useRef(routeKey);
  const pendingFocusRef = useRef(false);
  // Simple mode allows its five sections; known Developer-only routes show an interstitial, unknown paths redirect to Home.
  const gate = routeGate({ routeId: current, mode, configMode });
  useEffect(() => {
    if (gate === "redirect") navigate(SIMPLE_HOME, { replace: true });
  }, [gate]);
  // Remember the open chat before the rail renders, so its Workspace link always points at it.
  // Never persist ephemeral (temporary) session IDs in navigation memory.
  if (resolved?.route.id === "chat" && resolved.params.sessionId && !isMarkedEphemeral(resolved.params.sessionId)) {
    rememberChatSession(resolved.params.sessionId);
  }
  useDownloadsWatcher();
  useEffect(preloadSafetyOverlays, []);

  // Deep-link support: `?temporary-chat=true` opens directly into a temporary chat.
  useEffect(() => {
    if (hasTemporaryChatParam(location.search, location.hash) && current !== "chat") {
      openTemporaryChat();
      navigate("/chat?temporary-chat=true", { replace: true });
    }
  }, [current]);

  useHotkey({ key: "k", mod: true }, (e) => {
    e.preventDefault();
    setMoreOpen(false);
    setPaletteOpen((o) => !o);
  });

  // Global shortcut: Ctrl+Shift+' / Cmd+Shift+' starts a new temporary chat.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!(e.ctrlKey || e.metaKey) || !e.shiftKey || e.altKey) return;
      if (e.key !== "'" && e.key !== '"' && e.code !== "Quote") return;
      e.preventDefault();
      setMoreOpen(false);
      setPaletteOpen(false);
      openTemporaryChat();
      if (!/^#\/chat(\/|\?|$)/.test(location.hash)) navigate("/chat?temporary-chat=true");
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  // Anything in the app can ask for the palette (`openPalette()`), e.g. the tile of the Panoramica.
  useEffect(
    () =>
      onOpenPalette(() => {
        setMoreOpen(false);
        setCollabOpen(false);
        setPaletteOpen(true);
      }),
    [],
  );

  // The chat header's «Menu» button (phones, simple mode) and composer privacy link open the sheet the same way.
  useEffect(
    () =>
      onOpenMenu((section) => {
        setPaletteOpen(false);
        setCollabOpen(false);
        setMoreSection(section);
        setMoreShowOverflow(false);
        setMoreOpen(true);
      }),
    [],
  );

  // Simple mode opens the single Background tasks sheet from either MoreSheet (stacked) or ProactiveDrawer.
  useEffect(
    () =>
      onOpenCollaboratorsSheet(() => {
        setPaletteOpen(false);
        setCollabOpen(true);
      }),
    [],
  );

  // The sheet and palette are about the section you were in: close them whenever the section changes.
  useEffect(() => {
    setMoreOpen(false);
    setMoreSection(undefined);
    setMoreShowOverflow(false);
    setCollabOpen(false);
    setPaletteOpen(false);
  }, [resolved?.path]);

  // Announce the page in the tab title.
  useEffect(() => {
    document.title = resolved
      ? t("shell.page_title", { section: routeLabel(resolved.route, mode) })
      : t("shell.page_title_not_found");
  }, [resolved, mode, locale]);

  // Move focus to <main> and announce the destination on top-level route changes (skipping initial load,
  // query-only updates via setQuery, and intra-route param/tab changes).
  useEffect(() => {
    if (needsPairing || gate !== "show") return;
    if (prevRouteKeyRef.current === routeKey) return;
    prevRouteKeyRef.current = routeKey;
    const label = resolved ? routeLabel(resolved.route, mode) : t("shell.pagina_non_trovata");
    setAnnouncement((prev) => (prev === label ? `${label} ` : label));
    pendingFocusRef.current = true;
  }, [routeKey, gate, needsPairing, resolved, mode, locale]);

  // Apply the pending focus move once no shell overlay is isolating #root with `inert`.
  useEffect(() => {
    if (
      !pendingFocusRef.current ||
      needsPairing ||
      gate !== "show" ||
      moreOpen ||
      collabOpen ||
      paletteOpen ||
      killDialogOpen
    )
      return;
    pendingFocusRef.current = false;
    mainRef.current?.focus({ preventScroll: true });
  }, [routeKey, gate, needsPairing, moreOpen, collabOpen, paletteOpen, killDialogOpen]);

  const View = resolved?.route.View;
  const showNav = hasNavigation(ROUTES, mode);
  return (
    <div className={showNav ? "shell" : "shell is-simple"} data-ui-mode={mode}>
      <button type="button" className="skip-link" onClick={() => mainRef.current?.focus()}>
        {t("shell.vai_al_contenuto")}
      </button>
      <div className="sr-only" role="status" aria-live="polite" aria-atomic="true" data-testid="route-announcer">
        {announcement}
      </div>
      {showNav && (
        <Rail
          current={current}
          onOpenPalette={() => setPaletteOpen(true)}
          onOpenMenu={() => {
            setMoreSection(undefined);
            setMoreShowOverflow(false);
            setMoreOpen(true);
          }}
          onKill={openKillDialog}
        />
      )}

      <main className="main" ref={mainRef} tabIndex={-1} id="main">
        <DemoBanner />
        <ConnectionBanner />
        <ApprovalsCenter />
        <McpElicitationCenter />
        <AskCenter />
        <ErrorBoundary key={resolved?.route.id ?? "404"}>
          <Suspense fallback={<PageSkeleton />}>
            {needsPairing ? (
              <PairingScreen />
            ) : gate === "interstitial" && resolved ? (
              <div className="page">
                <EmptyState
                  icon={resolved.route.icon}
                  headingLevel={1}
                  title={t("shell.developer_route_title", { section: routeLabel(resolved.route, "developer") })}
                  description={t("shell.developer_route_desc")}
                  action={
                    <>
                      <Button variant="primary" onClick={() => setMode("developer")}>
                        {t("shell.switch_to_developer_view")}
                      </Button>
                      <Link to={SIMPLE_HOME} className="btn">
                        {t("shell.return_to_home")}
                      </Link>
                    </>
                  }
                />
              </div>
            ) : gate !== "show" ? (
              <PageSkeleton />
            ) : View && resolved ? (
              <RouteProvider value={{ params: resolved.params, query: resolved.query }}>
                <View />
              </RouteProvider>
            ) : (
              <div className="page">
                <EmptyState
                  icon="search"
                  headingLevel={1}
                  title={t("shell.pagina_non_trovata")}
                  description={t("shell.questo_indirizzo_non_corrisponde_a")}
                  action={
                    <Link to="/" className="btn primary">
                      {t("shell.vai_alla_panoramica")}
                    </Link>
                  }
                />
              </div>
            )}
          </Suspense>
        </ErrorBoundary>
      </main>

      <TabBar
        current={current}
        moreOpen={moreOpen}
        onMore={() => {
          setMoreSection(undefined);
          setMoreShowOverflow(true);
          setMoreOpen(true);
        }}
      />
      {moreOpen && (
        <ErrorBoundary scope="overlay">
          <Suspense fallback={null}>
            <MoreSheet
              current={current}
              focusSection={moreSection}
              showOverflowRoutes={moreShowOverflow}
              onClose={() => {
                setMoreOpen(false);
                setMoreSection(undefined);
                setMoreShowOverflow(false);
              }}
              onOpenPalette={() => setPaletteOpen(true)}
              onKill={openKillDialog}
            />
          </Suspense>
        </ErrorBoundary>
      )}
      {collabOpen && (
        <ErrorBoundary scope="overlay">
          <Suspense fallback={null}>
            <CollaboratorsSheet onClose={() => setCollabOpen(false)} />
          </Suspense>
        </ErrorBoundary>
      )}
      {paletteOpen && (
        <ErrorBoundary scope="overlay">
          <Suspense fallback={null}>
            <CommandPalette commands={commands} onClose={() => setPaletteOpen(false)} />
          </Suspense>
        </ErrorBoundary>
      )}
      {killDialogOpen && (
        <ErrorBoundary scope="overlay">
          <Suspense fallback={null}>
            <KillSwitchDialog onClose={() => setKillDialogOpen(false)} />
          </Suspense>
        </ErrorBoundary>
      )}
      <ViewRequestPrompt />
      <ToastHost />
    </div>
  );
}
