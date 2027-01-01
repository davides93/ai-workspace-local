import { lazy, Suspense, useEffect, useRef, useState } from "react";
import { openCollaboratorsSheet } from "../../features/collaborators/openCollaboratorsSheet";
import { openDocumentsDrawer } from "../../features/documents/openDocumentsDrawer";
import { InboxBadge } from "../../features/inbox/components/InboxBadge";
import { ProactiveControls } from "../../features/inbox/components/ProactiveControls";
import { openProactiveDrawer } from "../../features/inbox/openProactiveDrawer";
import { useRuntimes } from "../../features/runtimes/api";
import { useConfig, useSetConfig, useSetConfigBatch } from "../../features/settings/api";
import { CloudPrivacyControls } from "../../features/settings/components/CloudPrivacyControls";
import { activeUserLayer } from "../../features/settings/model/config";
import { isLocalOnly, localOnlyWrites, privacyLines } from "../../features/settings/model/privacy";
import type { RoutingMode } from "../../shared/api/types";
import { areNamespacesLoaded, ensureNamespaces, type I18nNamespace, t, tNode, useLocale } from "../../shared/i18n";
import { useLiveAnnouncement } from "../../shared/lib/liveStatus";
import {
  effectiveRoutingCeiling,
  effectiveRoutingMode,
  isCloudModelsBlocked,
  isRemoteOpenAiConfigured,
  isRoutingModeBlocked,
  ROUTING_MODES,
  routingModeHint,
  routingModeLabel,
} from "../../shared/lib/routing";
import { useTheme } from "../../shared/lib/theme";
import { UI_MODE_LABEL, UI_MODES } from "../../shared/lib/uiMode";
import { useSystem } from "../../shared/query/system";
import { Icon, LiveStatus, Segmented, Sheet, Toggle } from "../../shared/ui";
import { LanguageSelect } from "../LanguageSelect";
import { hasNavigation, navGroups, routeLabel, visibleRoutes, visibleTabRoutes } from "../navigation";
import { Link } from "../router";
import { GROUPS, ROUTES, type RouteId, routeHref } from "../routes";
import { useUiMode } from "../useUiMode";
import { DeviceChip } from "./DeviceChip";
import { ErrorBoundary } from "./ErrorBoundary";
import { KillSwitch } from "./KillSwitch";
import type { MenuSection } from "./openMenu";

const PhoneBrowserView = lazy(() =>
  import("../../features/browser/PhoneBrowserView").then((m) => ({ default: m.PhoneBrowserView })),
);
const ContainerSetup = lazy(() =>
  import("../../features/containers/ContainerSetup").then((m) => ({ default: m.ContainerSetup })),
);

export const MORE_SHEET_NAMESPACES: readonly I18nNamespace[] = [
  "browser",
  "collab",
  "containers",
  "documents",
  "inbox",
  "settings",
];
/**
 * Slide-over drawer for shell utilities:
 * - In Developer mode (mobile "More"): full section grid, device chip, search, ContainerSetup, privacy, interface mode, language, theme, and kill switch.
 * - In Simple mode (desktop "Quick tools"): non-route utilities, proactive controls, Privacy and cloud card with a single All settings link, and kill switch.
 * - In Simple mode from mobile TabBar (`showOverflowRoutes`): also lists overflow links for Simple routes not in the tab bar (`Assistants` and `Settings`).
 */
export function MoreSheet({
  current,
  focusSection,
  showOverflowRoutes = false,
  onClose,
  onOpenPalette,
  onKill,
}: {
  current?: RouteId;
  focusSection?: MenuSection;
  showOverflowRoutes?: boolean;
  onClose: () => void;
  onOpenPalette: () => void;
  onKill: () => void;
}) {
  const locale = useLocale();
  const [namespacesReady, setNamespacesReady] = useState(() => areNamespacesLoaded(locale, MORE_SHEET_NAMESPACES));
  const [theme, setTheme] = useTheme();
  const [mode, setMode] = useUiMode();
  const sections = hasNavigation(ROUTES, mode);
  const [containers, setContainers] = useState(false);
  const [watch, setWatch] = useState(false);
  const privacySectionRef = useRef<HTMLDivElement>(null);
  const privacyPanelRef = useRef<HTMLElement>(null);
  // Talking to another computer (the phone paired with the desktop): it may ask to look at the agent's browser.
  const remote = useSystem().data?.mode === "daemon";
  const simple = mode === "simple";
  const tabRouteIds = simple && showOverflowRoutes ? new Set(visibleTabRoutes(ROUTES, mode).map((r) => r.id)) : null;
  const overflowRoutes =
    simple && showOverflowRoutes && tabRouteIds
      ? visibleRoutes(ROUTES, mode).filter((r) => !tabRouteIds.has(r.id))
      : [];
  const cfg = useConfig();
  const setConfig = useSetConfig();
  const setConfigBatch = useSetConfigBatch();
  const pending = setConfig.isPending || setConfigBatch.isPending;
  const runtimes = useRuntimes();
  const eff = cfg.data?.effective;
  const strictOffline = isLocalOnly(eff);
  const cloudBlocked = isCloudModelsBlocked(cfg.data);
  const lines = eff && namespacesReady ? privacyLines(eff, runtimes.data) : [];

  useEffect(() => {
    if (areNamespacesLoaded(locale, MORE_SHEET_NAMESPACES)) {
      setNamespacesReady(true);
      return;
    }
    let alive = true;
    setNamespacesReady(false);
    void ensureNamespaces(locale, MORE_SHEET_NAMESPACES).then(
      () => {
        if (alive) setNamespacesReady(true);
      },
      () => {
        if (alive) setNamespacesReady(true);
      },
    );
    return () => {
      alive = false;
    };
  }, [locale]);
  const routingMode = effectiveRoutingMode(cfg.data);
  const effectiveCeiling = effectiveRoutingCeiling(cfg.data);
  const workspaceRestricted = !cloudBlocked && effectiveCeiling !== null && effectiveCeiling !== "hybrid_auto";
  const remoteConfigured = isRemoteOpenAiConfigured(runtimes.data);

  useEffect(() => {
    if (focusSection === "privacy") {
      privacySectionRef.current?.scrollIntoView?.({ block: "nearest" });
      privacyPanelRef.current?.focus({ preventScroll: true });
    }
  }, [focusSection]);

  const applyStrictOffline = (next: boolean) => {
    if (!eff) return;
    setConfigBatch.mutate({
      entries: localOnlyWrites(next, eff).map(([key, value]) => ({
        layer: activeUserLayer(cfg.data, key),
        key,
        value,
      })),
      title: t("settings.privacy_solo_locale"),
    });
  };
  const setRoutingMode = (next: RoutingMode) => {
    if (isRoutingModeBlocked(next, effectiveCeiling) || next === routingMode) return;
    setConfig.mutate({
      layer: activeUserLayer(cfg.data, "routing.mode"),
      key: "routing.mode",
      value: next,
      title: t("shell.routing_label"),
    });
  };
  const allowCloudModels = () => {
    setConfig.mutate({
      layer: activeUserLayer(cfg.data, "privacy.allow_cloud_models"),
      key: "privacy.allow_cloud_models",
      value: true,
      title: t("shell.routing_allow_cloud_models"),
    });
  };
  const routingHint = strictOffline
    ? t("shell.routing_strict_offline_reason")
    : cloudBlocked
      ? t("shell.routing_privacy_blocked_reason")
      : routingModeHint(routingMode);
  const routingNoticeText = [
    cloudBlocked ? t("shell.routing_privacy_locked", { link: "" }).trim() : "",
    workspaceRestricted && effectiveCeiling
      ? t("shell.routing_workspace_restricted", { mode: routingModeLabel(effectiveCeiling) })
      : "",
    !cloudBlocked && runtimes.data && !remoteConfigured ? t("shell.routing_remote_unconfigured") : "",
  ]
    .filter(Boolean)
    .join(" ");
  const routingNoticeLive = useLiveAnnouncement(routingNoticeText, { delay: 0 });
  return (
    <>
      <Sheet
        title={
          simple
            ? showOverflowRoutes
              ? t("shell.menu")
              : t("shell.quick_tools")
            : sections
              ? t("shell.altre_sezioni")
              : t("shell.menu")
        }
        onClose={onClose}
        footer={<KillSwitch variant="sheet" onTrigger={onKill} />}
      >
        <div className="stack stack-lg more-sheet">
          {(!simple || showOverflowRoutes) && <DeviceChip onNavigate={onClose} />}
          {simple && (
            <button
              type="button"
              className="rail-search rail-menu"
              aria-haspopup="dialog"
              onClick={() => {
                onClose();
                openProactiveDrawer();
              }}
            >
              <Icon name="bulb" size={16} />
              <span>{t("inbox.dal_tuo_assistente")}</span>
              <InboxBadge />
            </button>
          )}
          {simple && (
            <button
              type="button"
              className="rail-search"
              aria-haspopup="dialog"
              onClick={() => {
                onClose();
                openDocumentsDrawer();
              }}
            >
              <Icon name="folder" size={16} />
              <span>{t("documents.documenti")}</span>
            </button>
          )}
          {simple && (
            <button
              type="button"
              className="rail-search"
              aria-haspopup="dialog"
              onClick={() => openCollaboratorsSheet()}
            >
              <Icon name="sparkle" size={16} />
              <span>{t("collab.open")}</span>
            </button>
          )}
          {simple && remote && (
            <button type="button" className="rail-search" onClick={() => setWatch(true)}>
              <Icon name="globe" size={16} />
              <span>{t("browser.view_title")}</span>
            </button>
          )}
          {(!simple || showOverflowRoutes) && (
            <button
              type="button"
              className="rail-search"
              onClick={() => {
                onClose();
                onOpenPalette();
              }}
            >
              <Icon name="search" size={16} />
              <span>{t("shell.cerca_e_comandi_2")}</span>
            </button>
          )}
          {!simple && (
            <button type="button" className="rail-search" aria-haspopup="dialog" onClick={() => setContainers(true)}>
              <Icon name="chip" size={16} />
              <span>{t("containers.voce_menu")}</span>
            </button>
          )}
          {simple && overflowRoutes.length > 0 && (
            <div className="more-grid" data-testid="more-overflow-routes">
              {overflowRoutes.map((r) => (
                <Link
                  key={r.id}
                  to={routeHref(r)}
                  className="more-item"
                  aria-current={current === r.id ? "page" : undefined}
                  onClick={onClose}
                >
                  <Icon name={r.icon} />
                  <span>{routeLabel(r, mode)}</span>
                </Link>
              ))}
            </div>
          )}
          {!simple &&
            sections &&
            navGroups(GROUPS, ROUTES, mode).map(({ group, label, routes }) => (
              <div key={group.id} className="stack stack-sm">
                {label && <span className="eyebrow">{label}</span>}
                <div className="more-grid">
                  {routes.map((r) => (
                    <Link
                      key={r.id}
                      to={routeHref(r)}
                      className="more-item"
                      aria-current={current === r.id ? "page" : undefined}
                      onClick={onClose}
                    >
                      <Icon name={r.icon} />
                      <span>{routeLabel(r, mode)}</span>
                      {r.id === "inbox" && <InboxBadge />}
                    </Link>
                  ))}
                </div>
              </div>
            ))}
          {simple && namespacesReady && <ProactiveControls />}
          <div ref={privacySectionRef} className="stack stack-sm" data-testid="more-privacy-section">
            <span className="eyebrow" id="more-privacy-heading">
              {t("shell.privacy_and_cloud")}
            </span>
            <section
              ref={privacyPanelRef}
              className="panel set-privacy more-privacy-card"
              aria-labelledby="more-privacy-heading"
              data-testid="privacy-panel"
              tabIndex={-1}
              data-autofocus={focusSection === "privacy" ? "" : undefined}
            >
              <div className="set-privacy-head">
                <div className="set-mode-text">
                  <b>{t("settings.privacy_solo_locale")}</b>
                  <span className="faint text-sm">{t("settings.privacy_solo_locale_dettaglio")}</span>
                </div>
                <Toggle
                  checked={strictOffline}
                  onChange={applyStrictOffline}
                  label={t("settings.privacy_solo_locale")}
                  disabled={pending || !eff}
                />
              </div>
              {eff && namespacesReady && (
                <CloudPrivacyControls config={cfg.data} effective={eff} disabled={pending || !eff} />
              )}
              {lines.length > 0 && (
                <ul className="set-privacy-list more-privacy-list" aria-label={t("settings.privacy_cosa_esce")}>
                  {lines.map((l) => (
                    <li key={l.id} data-leaves={l.leaves ? "yes" : "no"}>
                      {l.text}
                    </li>
                  ))}
                </ul>
              )}
              <hr className="more-privacy-divider" />
              <div className="stack stack-sm" data-testid="more-routing-section">
                <span className="eyebrow">{t("shell.routing_label")}</span>
                <Segmented
                  className="seg-wrap"
                  label={t("shell.routing_label")}
                  value={routingMode}
                  onChange={setRoutingMode}
                  options={ROUTING_MODES.map((m) => ({
                    id: m,
                    label: routingModeLabel(m),
                    title: routingModeHint(m),
                    disabled: pending || isRoutingModeBlocked(m, effectiveCeiling),
                  }))}
                />
                <span className="muted text-sm" data-testid="more-routing-hint">
                  {routingHint}
                </span>
                <LiveStatus message={routingNoticeLive.message} />
                {cloudBlocked && (
                  <div className="ws-note ws-note-warn" data-testid="more-routing-privacy-notice">
                    <Icon name="lock" size={15} />
                    {simple && !strictOffline ? (
                      <div className="ws-note-body more-routing-privacy-body">
                        <span>{t("shell.routing_cloud_disabled_notice")}</span>
                        <div className="more-routing-privacy-actions">
                          <button
                            type="button"
                            className="ws-note-retry"
                            data-testid="more-routing-allow-cloud-btn"
                            disabled={pending}
                            onClick={allowCloudModels}
                          >
                            {t("shell.routing_allow_cloud_models")}
                          </button>
                        </div>
                      </div>
                    ) : (
                      <span>
                        {tNode("shell.routing_privacy_locked", {
                          link: simple ? (
                            <button
                              type="button"
                              className="ws-note-link"
                              onClick={() => {
                                privacySectionRef.current?.scrollIntoView?.({ behavior: "smooth", block: "nearest" });
                                privacyPanelRef.current?.focus({ preventScroll: true });
                              }}
                            >
                              {t("settings.privacy_e_controllo")}
                            </button>
                          ) : (
                            <Link to="/settings" className="ws-note-link" onClick={onClose}>
                              {t("settings.privacy_e_controllo")}
                            </Link>
                          ),
                        })}
                      </span>
                    )}
                  </div>
                )}
                {workspaceRestricted && effectiveCeiling && (
                  <div className="ws-note ws-note-warn" data-testid="more-routing-workspace-notice">
                    <Icon name="lock" size={15} />
                    <span>{t("shell.routing_workspace_restricted", { mode: routingModeLabel(effectiveCeiling) })}</span>
                  </div>
                )}
              </div>
              {simple && !showOverflowRoutes && (
                <div className="more-settings-footer">
                  <Link to="/settings" className="more-settings-link" onClick={onClose}>
                    <span>{t("shell.all_settings")}</span>
                    <Icon name="forward" size={14} />
                  </Link>
                </div>
              )}
            </section>
            {!cloudBlocked && runtimes.data && !remoteConfigured && (
              <div className="ws-note" data-testid="more-routing-remote-notice">
                <Icon name="cloud" size={15} />
                <span>{t("shell.routing_remote_unconfigured")}</span>
              </div>
            )}
          </div>
          {!simple && (
            <>
              <div className="stack stack-sm">
                <span className="eyebrow">{t("shell.modalita_dell_interfaccia")}</span>
                <Segmented
                  label={t("shell.modalita_dell_interfaccia")}
                  value={mode}
                  onChange={setMode}
                  options={UI_MODES.map((m) => ({ id: m, label: UI_MODE_LABEL[m] }))}
                />
              </div>
              <div className="stack stack-sm">
                <span className="eyebrow">{t("common.language")}</span>
                <LanguageSelect />
              </div>
              <div className="stack stack-sm">
                <span className="eyebrow">{t("shell.tema")}</span>
                <Segmented
                  label={t("shell.tema")}
                  value={theme}
                  onChange={setTheme}
                  options={[
                    { id: "system", label: t("shell.sistema") },
                    { id: "light", label: t("shell.chiaro") },
                    { id: "dark", label: t("shell.scuro") },
                  ]}
                />
              </div>
            </>
          )}
        </div>
      </Sheet>
      {watch && namespacesReady && (
        <ErrorBoundary scope="overlay">
          <Suspense fallback={null}>
            <PhoneBrowserView onClose={() => setWatch(false)} />
          </Suspense>
        </ErrorBoundary>
      )}
      {containers && namespacesReady && (
        <ErrorBoundary scope="overlay">
          <Suspense fallback={null}>
            <ContainerSetup onClose={() => setContainers(false)} />
          </Suspense>
        </ErrorBoundary>
      )}
    </>
  );
}
