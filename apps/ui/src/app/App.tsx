import { Suspense, useCallback, useEffect, useRef, useState } from "react";
import { ApprovalsCenter } from "../features/approvals/ApprovalsCenter";
import { AskCenter } from "../features/ask/AskCenter";
import { ViewRequestPrompt } from "../features/browser/ViewRequestPrompt";
import { McpElicitationCenter } from "../features/mcp/McpElicitationCenter";
import { useDownloadsWatcher } from "../features/models/api";
import { PairingScreen } from "../features/pairing/PairingScreen";
import { t, useLocale } from "../shared/i18n";
import { rememberChatSession } from "../shared/lib/navMemory";
import { useHotkey } from "../shared/lib/useHotkey";
import { useConnection } from "../shared/query/system";
import { useWorkspaceEvents } from "../shared/query/workspaceEvents";
import { EmptyState, PageSkeleton, ToastHost } from "../shared/ui";
import { hasNavigation, routeLabel } from "./navigation";
import { CommandPalette } from "./palette/CommandPalette";
import { onOpenPalette } from "./palette/openPalette";
import { useCommands } from "./palette/useCommands";
import { routeGate, SIMPLE_HOME } from "./routeGate";
import { Link, navigate, RouteProvider, useRoute } from "./router";
import { ROUTES } from "./routes";
import { ConnectionBanner, DemoBanner } from "./shell/Banners";
import { ErrorBoundary } from "./shell/ErrorBoundary";
import { KillSwitchDialog } from "./shell/KillSwitchDialog";
import { MoreSheet } from "./shell/MoreSheet";
import { type MenuSection, onOpenMenu } from "./shell/openMenu";
import { Rail } from "./shell/Rail";
import { TabBar } from "./shell/TabBar";
import { useLanguage } from "./useLanguage";
import { useUiMode } from "./useUiMode";
export function App() {
  const resolved = useRoute(ROUTES);
  const { needsPairing } = useConnection();
  useWorkspaceEvents(!needsPairing);
  const [mode, , configMode] = useUiMode();
  const locale = useLocale();
  useLanguage();
  const [moreOpen, setMoreOpen] = useState(false);
  const [moreSection, setMoreSection] = useState<MenuSection | undefined>(undefined);
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [killDialogOpen, setKillDialogOpen] = useState(false);
  const openKillDialog = useCallback(() => {
    setPaletteOpen(false);
    setKillDialogOpen(true);
  }, []);
  const commands = useCommands(openKillDialog);
  const mainRef = useRef<HTMLElement>(null);
  const current = resolved?.route.id;
  // Simple mode has one route: any other address goes to the chat, but only once the configuration confirms the mode.
  const gate = routeGate({ routeId: current, mode, configMode });
  useEffect(() => {
    if (gate === "redirect") navigate(SIMPLE_HOME, { replace: true });
  }, [gate]);
  // Remember the open chat before the rail renders, so its Workspace link always points at it.
  if (resolved?.route.id === "chat" && resolved.params.sessionId) rememberChatSession(resolved.params.sessionId);
  useDownloadsWatcher();

  useHotkey({ key: "k", mod: true }, (e) => {
    e.preventDefault();
    setMoreOpen(false);
    setPaletteOpen((o) => !o);
  });

  // Anything in the app can ask for the palette (`openPalette()`), e.g. the tile of the Panoramica.
  useEffect(
    () =>
      onOpenPalette(() => {
        setMoreOpen(false);
        setPaletteOpen(true);
      }),
    [],
  );

  // The chat header's «Menu» button (phones, simple mode) and composer privacy link open the sheet the same way.
  useEffect(
    () =>
      onOpenMenu((section) => {
        setPaletteOpen(false);
        setMoreSection(section);
        setMoreOpen(true);
      }),
    [],
  );

  // The sheet is about the section you were in: close it whenever the section changes.
  useEffect(() => {
    setMoreOpen(false);
    setMoreSection(undefined);
  }, [resolved?.path]);

  // Announce the page to assistive tech and in the tab title.
  useEffect(() => {
    document.title = resolved
      ? t("shell.page_title", { section: routeLabel(resolved.route, mode) })
      : t("shell.page_title_not_found");
  }, [resolved, mode, locale]);

  const View = resolved?.route.View;
  const showNav = hasNavigation(ROUTES, mode);
  return (
    <div className={showNav ? "shell" : "shell is-simple"} data-ui-mode={mode}>
      <button type="button" className="skip-link" onClick={() => mainRef.current?.focus()}>
        {t("shell.vai_al_contenuto")}
      </button>
      {showNav && (
        <Rail
          current={current}
          onOpenPalette={() => setPaletteOpen(true)}
          onOpenMenu={() => {
            setMoreSection(undefined);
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
          setMoreOpen(true);
        }}
      />
      {moreOpen && (
        <MoreSheet
          current={current}
          focusSection={moreSection}
          onClose={() => {
            setMoreOpen(false);
            setMoreSection(undefined);
          }}
          onOpenPalette={() => setPaletteOpen(true)}
          onKill={openKillDialog}
        />
      )}
      {paletteOpen && <CommandPalette commands={commands} onClose={() => setPaletteOpen(false)} />}
      {killDialogOpen && <KillSwitchDialog onClose={() => setKillDialogOpen(false)} />}
      <ViewRequestPrompt />
      <ToastHost />
    </div>
  );
}
