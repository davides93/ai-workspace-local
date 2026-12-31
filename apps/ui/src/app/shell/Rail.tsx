import { useEffect, useState } from "react";
import { useOpenProposalCount } from "../../features/inbox/api";
import { InboxBadge } from "../../features/inbox/components/InboxBadge";
import { useUpdateStatus } from "../../features/settings/updateApi";
import { t } from "../../shared/i18n";
import { useSystem } from "../../shared/query/system";
import { Icon } from "../../shared/ui";
import { navGroups, routeLabel } from "../navigation";
import { Link } from "../router";
import { GROUPS, type GroupId, ROUTES, type RouteId, routeHref } from "../routes";
import { useUiMode } from "../useUiMode";
import { DeviceChip } from "./DeviceChip";
import { KillSwitch } from "./KillSwitch";
import { UpdateDialog } from "./UpdateDialog";

const RAIL_GROUPS_KEY = "aiw.rail.groups";

type ExpandedGroups = Record<GroupId, boolean>;

const DEFAULT_EXPANDED: ExpandedGroups = {
  overview: true,
  work: false,
  capabilities: false,
  inference: false,
  control: true,
};

function groupOfRoute(id: RouteId | undefined): GroupId | undefined {
  return id ? ROUTES.find((r) => r.id === id)?.group : undefined;
}

function readStoredGroups(): Partial<ExpandedGroups> {
  try {
    const raw = localStorage.getItem(RAIL_GROUPS_KEY);
    if (!raw) return {};
    const parsed = JSON.parse(raw) as Record<string, unknown>;
    const out: Partial<ExpandedGroups> = {};
    for (const g of GROUPS) {
      if (typeof parsed[g.id] === "boolean") out[g.id] = parsed[g.id] as boolean;
    }
    return out;
  } catch {
    return {};
  }
}

function writeStoredGroups(next: ExpandedGroups): void {
  try {
    localStorage.setItem(RAIL_GROUPS_KEY, JSON.stringify(next));
  } catch {
    /* storage unavailable */
  }
}

/**
 * Left navigation on desktop; icon-only between 701 and 1100 px (labels stay as tooltips and accessible names).
 * Three flex regions: fixed top header (brand, update notice, device chip, search), independently scrolling
 * middle navigation list (with collapsible Developer groups persisted in localStorage), and a pinned footer
 * keeping KillSwitch always reachable without scrolling.
 */
export function Rail({
  current,
  onOpenPalette,
  onOpenMenu,
  onKill,
}: {
  current?: RouteId;
  onOpenPalette: () => void;
  onOpenMenu: () => void;
  onKill: () => void;
}) {
  const { data: system } = useSystem();
  const update = useUpdateStatus().data?.available;
  const [mode] = useUiMode();
  const [updating, setUpdating] = useState(false);
  const simple = mode === "simple";
  const [groupTooltip, setGroupTooltip] = useState<{ id: GroupId; label: string; top: number } | null>(null);
  const openProposals = useOpenProposalCount();
  const proposalCountLabel =
    openProposals > 0
      ? openProposals === 1
        ? t("inbox.1_proposta_in_attesa")
        : t("inbox.proposte_in_attesa", { n: openProposals })
      : null;
  const quickToolsLabel = proposalCountLabel
    ? `${t("shell.quick_tools")} · ${proposalCountLabel}`
    : t("shell.quick_tools");
  const [expanded, setExpanded] = useState<ExpandedGroups>(() => {
    const initial: ExpandedGroups = { ...DEFAULT_EXPANDED, ...readStoredGroups() };
    const activeGroup = groupOfRoute(current);
    if (activeGroup) initial[activeGroup] = true;
    return initial;
  });

  // Keep the active route visible by auto-expanding its parent group on navigation.
  useEffect(() => {
    const activeGroup = groupOfRoute(current);
    if (!activeGroup) return;
    setExpanded((prev) => (prev[activeGroup] ? prev : { ...prev, [activeGroup]: true }));
  }, [current]);

  useEffect(() => {
    if (!groupTooltip) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") setGroupTooltip(null);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [groupTooltip]);

  const toggleGroup = (id: GroupId) => {
    setExpanded((prev) => {
      const next = { ...prev, [id]: !prev[id] };
      writeStoredGroups(next);
      return next;
    });
  };

  const showGroupTooltip = (id: GroupId, label: string, el: HTMLElement) => {
    const rect = el.getBoundingClientRect();
    setGroupTooltip({ id, label, top: rect.top + rect.height / 2 });
  };

  const hideGroupTooltip = (id: GroupId) => {
    setGroupTooltip((prev) => (prev?.id === id ? null : prev));
  };

  return (
    <nav className="rail" aria-label={t("shell.sezioni")}>
      <div className="rail-top">
        <div className="brand">
          <div className="brand-mark">
            <Icon name="bolt" size={18} />
          </div>
          <div className="brand-text">
            <div className="brand-name">{t("shell.ai_workspace")}</div>
            <div className="brand-sub">{t("shell.locale", { p: system?.version ?? "…" })}</div>
          </div>
        </div>
        {update && (
          <Link
            to="/settings"
            className="rail-update"
            title={t("shell.disponibile_la_versione", { version: update.version })}
          >
            <Icon name="download" size={15} />
            <span className="nav-text">{t("shell.aggiornamento", { version: update.version })}</span>{" "}
            <span className="sr-only">{`— ${t("shell.disponibile")}`}</span>
          </Link>
        )}
        <DeviceChip />
        <button
          type="button"
          className="rail-search"
          onClick={onOpenPalette}
          title={t("shell.cerca_e_comandi_ctrl_k")}
          aria-label={t("shell.cerca_nome_accessibile")}
        >
          <Icon name="search" size={16} />
          <span className="nav-text">{t("shell.cerca")}</span>
          <kbd className="nav-text">Ctrl K</kbd>
        </button>
        {simple && (
          <div className="rail-menu-wrap">
            <button
              type="button"
              className="rail-search rail-menu"
              aria-haspopup="dialog"
              onClick={onOpenMenu}
              title={quickToolsLabel}
            >
              <Icon name="sliders" size={16} />
              <span className="nav-text">{t("shell.quick_tools")}</span>
              {proposalCountLabel && (
                <>
                  {" "}
                  <span className="sr-only">{proposalCountLabel}</span>
                </>
              )}
            </button>
            <InboxBadge decorative />
          </div>
        )}
      </div>

      <div className="rail-nav" onScroll={() => setGroupTooltip(null)}>
        {navGroups(GROUPS, ROUTES, mode).map(({ group, label, routes }) => {
          const collapsible = !simple && !!label;
          const isExpanded = !collapsible || expanded[group.id];
          const panelId = `rail-group-${group.id}`;
          const hasInbox = routes.some((r) => r.id === "inbox");
          return (
            <div className="nav-group" key={group.id}>
              {collapsible ? (
                <button
                  type="button"
                  className="nav-group-toggle"
                  aria-expanded={isExpanded}
                  aria-controls={isExpanded ? panelId : undefined}
                  title={label}
                  onClick={() => toggleGroup(group.id)}
                  onMouseEnter={(e) => showGroupTooltip(group.id, label, e.currentTarget)}
                  onMouseLeave={() => hideGroupTooltip(group.id)}
                  onFocus={(e) => showGroupTooltip(group.id, label, e.currentTarget)}
                  onBlur={() => hideGroupTooltip(group.id)}
                >
                  <Icon name={group.icon} size={15} className="nav-group-icon" />
                  <span className="nav-group-title eyebrow">{label}</span>
                  <span className="nav-group-meta">
                    {!isExpanded && hasInbox && <InboxBadge />}
                    {!isExpanded && <span className="nav-group-count">{routes.length}</span>}
                    <Icon name="forward" size={14} className="nav-group-chevron" />
                  </span>
                </button>
              ) : label ? (
                <div className="nav-label eyebrow">{label}</div>
              ) : (
                <div className="nav-label-spacer" />
              )}
              {isExpanded && (
                <div className="nav-group-items" id={collapsible ? panelId : undefined}>
                  {routes.map((r) => (
                    <Link
                      key={r.id}
                      to={routeHref(r)}
                      className="nav-item"
                      aria-current={current === r.id ? "page" : undefined}
                      title={routeLabel(r, mode)}
                    >
                      <Icon name={r.icon} />
                      <span className="nav-text">{routeLabel(r, mode)}</span>
                      {r.id === "inbox" && <InboxBadge />}
                    </Link>
                  ))}
                </div>
              )}
            </div>
          );
        })}
      </div>

      {!simple && groupTooltip && (
        <div
          className="rail-group-tooltip"
          aria-hidden="true"
          style={{ top: `${groupTooltip.top}px` }}
          data-group={groupTooltip.id}
        >
          {groupTooltip.label}
        </div>
      )}

      <div className="rail-foot">
        <KillSwitch onTrigger={onKill} />
      </div>
      {updating && <UpdateDialog onClose={() => setUpdating(false)} />}
    </nav>
  );
}
