import { memo, type ReactNode, useEffect, useRef, useState } from "react";
import type { AgentProfile, InferenceProfile, RoutingMode, RunState, Session } from "../../../shared/api/types";
import { t, t as tr } from "../../../shared/i18n";
import { SIMPLE_AGENT_ID } from "../../../shared/lib/agents";
import { cx } from "../../../shared/lib/cx";
import { formatPercent } from "../../../shared/lib/format";
import { routingModeHint, routingPillLabel } from "../../../shared/lib/routing";
import { Button, Icon, IconButton, Led, Pill, type PillTone } from "../../../shared/ui";
import { useOpenProposalCount } from "../../inbox/api";
import { InboxBadge } from "../../inbox/components/InboxBadge";
import { modeInfo, RUN_STATUS_LABEL, sandboxInfo } from "../model/labels";
import { effectiveStructuredOutputMode, hasSessionOverrides } from "../model/sessionOverrides";
/** Id of the «Browser» button: the chat gives the focus back to it when the panel closes. */
export const BROWSER_BUTTON_ID = "ws-browser-btn";
/** One fact about the session: icon, text, a tooltip and a spoken label so the icon is not the only cue. */
function Meta({
  icon,
  label,
  tone = "neutral",
  title,
  children,
}: {
  icon: string;
  label: string;
  tone?: PillTone;
  title?: string;
  children: ReactNode;
}) {
  return (
    <li>
      <Pill tone={tone} title={title ?? label}>
        <Icon name={icon} size={13} />
        <span className="sr-only">{label}: </span>
        {children}
      </Pill>
    </li>
  );
}

/**
 * Header of the conversation: title and controls, then who works on it (agent, profile and model,
 * approval mode, sandbox, worktree) so the safety setup is never out of sight.
 * The simple interface keeps the title, the state, the model (as text: the profiles page is not there) and the
 * approval mode; the agent only when it is not the Assistente, no run panel, neither sandbox nor worktree. On a phone it
 * has a «Menu» button, since there is no tab bar.
 */
export const ChatHeader = memo(function ChatHeader({
  session,
  agent,
  profile,
  role,
  routing,
  cloudMasked = false,
  localRuntimeState,
  onEjectLocal,
  ejectPending = false,
  idleTtlMinutes,
  routingMode,
  usage,
  running,
  simple = false,
  temporary,
  sessionsButton,
  onOpenOptions,
  onOpenStructuredOutput,
  onOpenModelControls,
  inspectorOpen,
  onToggleInspector,
  onOpenWorktree,
  onOpenBrowser,
  browserLive,
  onOpenMenu,
  compare,
}: {
  session: Session | null;
  agent: AgentProfile | null;
  profile: InferenceProfile | null;
  /** Simple interface: the role of the model («Intelligente»), shown before the model's own name; absent when unknown. */
  role?: string;
  /** Whether the active runtime runs locally, can escalate via hybrid routing, or sends prompts to a remote cloud runtime. */
  routing?: "local" | "hybrid" | "cloud";
  /** Whether local privacy masking is active for the remote runtime. */
  cloudMasked?: boolean;
  /** Whether the active local runtime currently has a model loaded in RAM/VRAM or has been unloaded. */
  localRuntimeState?: "loaded" | "unloaded";
  /** One-click handler to unload the active local runtime from RAM/VRAM. */
  onEjectLocal?: () => void;
  /** True while the unload request is in flight. */
  ejectPending?: boolean;
  /** Configured idle auto-unload timeout in minutes (0 = disabled). */
  idleTtlMinutes?: number;
  /** Effective hybrid routing state for this chat; shown when it is not the default local-only policy. */
  routingMode?: { effective: RoutingMode; overridden: boolean; locked?: boolean };
  /** Live run usage telemetry; used to show a compact context fullness pill in simple mode. */
  usage?: RunState["usage"];
  running: boolean;
  /** The simple interface: fewer details, nothing that leads to a hidden section. */
  simple?: boolean;
  /** Present when the current conversation is an in-memory temporary chat (draft or active). */
  temporary?: {
    canSave: boolean;
    saving: boolean;
    onSave: () => void;
    onClose: () => void;
  };
  /** Simple interface: opens the options of the conversation (model, approval, reasoning, voice); the model button of the header. */
  onOpenOptions?: () => void;
  /** Simple interface: opens conversation options directly at the technical parameters / structured output section. */
  onOpenStructuredOutput?: () => void;
  /** Developer interface: opens the right-hand Inspector and focuses the model selector. */
  onOpenModelControls?: () => void;
  /** Present when the session list is off-canvas. */
  sessionsButton?: { onClick: () => void; expanded: boolean };
  inspectorOpen: boolean;
  onToggleInspector: () => void;
  onOpenWorktree: () => void;
  /** Present on devices whose agent browser is a panel that can be closed (iPhone, iPad, Android). */
  onOpenBrowser?: () => void;
  /**
   * The «Browser» button of the live view (a browser runs, or the agent asks for help): opens and closes the panel. `status` is read after the name;
   * `attention`: the agent is waiting for the person to step in; `overlay`: the panel opens as a dialog.
   */
  browserLive?: { open: boolean; onToggle: () => void; status: string; attention: boolean; overlay: boolean };
  /** Simple interface: opens the menu (shown on phones only, where there is no rail). */
  onOpenMenu?: () => void;
  /** Side-by-side multi-model comparison controls next to the model pill. */
  compare?: {
    activeIds: string[];
    profiles: InferenceProfile[];
    primaryProfileId?: string;
    disabled?: boolean;
    onToggleProfile: (id: string) => void;
    onClear: () => void;
  };
}) {
  const [compareOpen, setCompareOpen] = useState(false);
  const compareWrapRef = useRef<HTMLLIElement>(null);
  useEffect(() => {
    if (!compareOpen) return;
    const onPointerDown = (e: MouseEvent) => {
      if (compareWrapRef.current && !compareWrapRef.current.contains(e.target as Node)) setCompareOpen(false);
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") setCompareOpen(false);
    };
    document.addEventListener("mousedown", onPointerDown);
    document.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("mousedown", onPointerDown);
      document.removeEventListener("keydown", onKeyDown);
    };
  }, [compareOpen]);
  useEffect(() => {
    if (compare?.disabled) setCompareOpen(false);
  }, [compare?.disabled]);
  const mode = modeInfo(session?.mode ?? agent?.mode);
  const sandbox = sandboxInfo(agent?.sandbox);
  const structuredMode = effectiveStructuredOutputMode(session, agent);
  const structuredLabel =
    structuredMode === "json_schema"
      ? t("chat.output_strutturato_json_schema")
      : structuredMode === "json_object"
        ? t("chat.output_strutturato_json_object")
        : null;
  const openProposals = useOpenProposalCount();
  const ctxMax = usage?.context_max ?? profile?.params.context;
  const ctxUsed = usage?.context_used;
  const hasCtx = simple && ctxUsed !== undefined && !!ctxMax && ctxMax > 0;
  const ctxPct = hasCtx ? ctxUsed / ctxMax : 0;
  const ctxTone: PillTone = ctxPct > 0.85 ? "crit" : ctxPct > 0.7 ? "warn" : "neutral";
  const ctxPctLabel = formatPercent(Math.min(1, ctxPct));
  const ctxTitle = hasCtx ? tr("chat.contesto_pill_hint", { used: ctxUsed, max: ctxMax, pct: ctxPctLabel }) : undefined;
  const menuLabel =
    openProposals > 0
      ? `${t("shell.menu")} · ${openProposals === 1 ? t("inbox.1_proposta_in_attesa") : t("inbox.proposte_in_attesa", { n: openProposals })}`
      : t("shell.menu");
  return (
    <header className="ws-head">
      <div className="ws-head-top">
        {sessionsButton && (
          <IconButton
            aria-label={t("chat.sessioni")}
            icon="list"
            aria-haspopup="dialog"
            aria-expanded={sessionsButton.expanded}
            onClick={sessionsButton.onClick}
          />
        )}
        <h2 className="ws-title" title={session?.title ?? (temporary ? t("chat.chat_temporanea_badge") : undefined)}>
          {session?.title ?? (temporary ? t("chat.chat_temporanea_badge") : t("chat.workspace"))}
        </h2>
        {temporary && (
          <Pill tone="warn" title={t("chat.chat_temporanea_badge_hint")} className="ws-temp-pill">
            <Icon name="clock" size={13} />
            {t("chat.chat_temporanea_badge")}
          </Pill>
        )}
        {temporary && (
          <div className="ws-temp-actions">
            {temporary.canSave && (
              <>
                <Button
                  size="sm"
                  variant="primary"
                  icon="download"
                  className="ws-temp-save-btn"
                  disabled={temporary.saving || running}
                  onClick={temporary.onSave}
                >
                  {temporary.saving ? t("chat.salvataggio_in_corso") : t("chat.salva_nella_cronologia")}
                </Button>
                <span className="ws-temp-divider" aria-hidden="true" />
              </>
            )}
            <IconButton
              icon="close"
              className="ws-temp-close-btn"
              aria-label={t("chat.chiudi_chat_temporanea")}
              title={t("chat.chiudi_chat_temporanea")}
              onClick={temporary.onClose}
            />
          </div>
        )}
        {running && (
          <Pill tone="run">
            <Led tone="run" small decorative />
            {tr("chat.in_esecuzione")}
          </Pill>
        )}
        {!running && session?.last_status && session.last_status !== "succeeded" && (
          <Pill tone={session.last_status === "failed" ? "crit" : "neutral"} title={t("chat.esito_dell_ultimo_run")}>
            {RUN_STATUS_LABEL[session.last_status] ?? session.last_status}
          </Pill>
        )}
        {browserLive && (
          <Button
            id={BROWSER_BUTTON_ID}
            size="sm"
            icon="globe"
            className={browserLive.open ? "ws-browser-btn is-on" : "ws-browser-btn"}
            title={browserLive.open ? t("browser.chiudi_vista") : t("browser.apri_vista")}
            aria-label={`${t("browser.pulsante")}: ${browserLive.status}`}
            aria-expanded={browserLive.open}
            aria-haspopup={browserLive.overlay ? "dialog" : undefined}
            onClick={browserLive.onToggle}
          >
            <span className="ws-browser-label">{t("browser.pulsante")}</span>
            {browserLive.attention && <Led tone="warn" small decorative />}
          </Button>
        )}
        {onOpenBrowser && (
          <IconButton
            aria-label={t("chat.browser_dell_agente")}
            title={t("chat.apri_il_browser_dell_agente")}
            icon="globe"
            onClick={onOpenBrowser}
          />
        )}
        {!simple && (
          <IconButton
            aria-label={t("chat.pannello_del_run")}
            aria-pressed={inspectorOpen}
            icon="panel"
            onClick={onToggleInspector}
            className={inspectorOpen ? "is-on" : undefined}
          />
        )}
        {onOpenMenu && (
          <span className="ws-menu-wrap">
            <button
              type="button"
              className="icon-btn ws-menu-btn"
              aria-label={menuLabel}
              title={menuLabel}
              aria-haspopup="dialog"
              onClick={onOpenMenu}
            >
              <Icon name="more" size={18} />
            </button>
            <InboxBadge decorative />
          </span>
        )}
      </div>
      {session && agent && (
        <ul className="ws-head-meta" aria-label={t("chat.come_lavora_questa_sessione")}>
          {(!simple || agent.id !== SIMPLE_AGENT_ID) && (
            <Meta icon="agent" label={t("chat.agente")} title={agent.description || agent.name}>
              {agent.name}
            </Meta>
          )}
          {simple && onOpenOptions && (
            <li>
              <button
                type="button"
                className="pill neutral pill-btn ws-model-btn"
                aria-haspopup="dialog"
                onClick={onOpenOptions}
                title={t("chat.opzioni_conversazione")}
              >
                <Icon name="cube" size={13} />
                <span className="sr-only">{t("chat.opzioni_conversazione")}: </span>
                <span className="ws-meta-text">{profile ? (role ?? profile.name) : t("chat.opz_nessun_modello")}</span>
                <Icon name="settings" size={13} />
              </button>
            </li>
          )}
          {profile &&
            !(simple && onOpenOptions) &&
            (!simple && onOpenModelControls ? (
              <li>
                <button
                  type="button"
                  className="pill neutral pill-btn ws-model-btn"
                  onClick={onOpenModelControls}
                  title={t("chat.apri_controlli_modello")}
                  data-testid="chat-model-pill"
                >
                  <Icon name="settings" size={13} />
                  <span className="sr-only">{t("chat.modello")}: </span>
                  <span className="ws-meta-text">{profile.name}</span>
                  {profile.model && <span className="mono ws-meta-model">{profile.model}</span>}
                  {hasSessionOverrides(session) && (
                    <>
                      <span className="ws-customized-dot" aria-hidden="true" title={t("chat.personalizzato")} />
                      <span className="sr-only"> ({t("chat.personalizzato")})</span>
                    </>
                  )}
                </button>
              </li>
            ) : (
              <Meta
                icon="cube"
                label={t("chat.modello")}
                title={t("chat.profilo", {
                  name: profile.name,
                  runtime_id: profile.runtime_id,
                  p: profile.model || t("chat.nessun_modello"),
                })}
              >
                <span className="ws-meta-text">{role ?? profile.name}</span>
                {!simple && profile.model && <span className="mono ws-meta-model">{profile.model}</span>}
              </Meta>
            ))}
          {profile &&
            compare &&
            (() => {
              const primaryId = compare.primaryProfileId ?? profile.id;
              const extraCount = compare.activeIds.length;
              const totalCount = 1 + extraCount;
              const otherProfiles = compare.profiles.filter((p) => p.id !== primaryId);
              const activeLabels = [
                profile.model || profile.name,
                ...compare.activeIds.map((id) => {
                  const p = compare.profiles.find((x) => x.id === id);
                  return p?.model || p?.name || id;
                }),
              ];
              return (
                <li className="ws-compare-wrap" ref={compareWrapRef}>
                  <button
                    type="button"
                    className={cx("pill pill-btn ws-compare-pill", extraCount > 0 ? "is-active" : "neutral")}
                    aria-haspopup="dialog"
                    aria-expanded={compareOpen}
                    disabled={compare.disabled}
                    onClick={() => setCompareOpen((v) => !v)}
                    title={t("chat.confronta_titolo")}
                    data-testid="chat-compare-pill"
                  >
                    <Icon name="columns" size={13} />
                    <span>{extraCount > 0 ? tr("chat.confronta_attivo", { n: totalCount }) : t("chat.confronta")}</span>
                    {extraCount > 0 && <span className="ws-compare-pill-vs">· {activeLabels.join(" vs ")}</span>}
                  </button>
                  {compareOpen && (
                    <div className="ws-compare-pop" role="dialog" aria-label={t("chat.confronta_titolo")}>
                      <div className="ws-compare-pop-head">
                        <strong>{t("chat.confronta_titolo")}</strong>
                        <p className="faint text-xs">{t("chat.confronta_scegli_modelli")}</p>
                      </div>
                      <div className="ws-compare-pop-list">
                        <label className="ws-compare-opt is-primary">
                          <input type="checkbox" checked disabled />
                          <span className="ws-compare-opt-name">
                            <span>{profile.name}</span>
                            {profile.model && <span className="mono faint text-xs">{profile.model}</span>}
                          </span>
                          <span className="ws-compare-primary-tag">{t("chat.confronta_modello_principale")}</span>
                        </label>
                        {otherProfiles.length === 0 ? (
                          <p className="faint text-xs ws-compare-empty">{t("chat.confronta_nessun_altro_profilo")}</p>
                        ) : (
                          otherProfiles.map((p) => {
                            const checked = compare.activeIds.includes(p.id);
                            const limitReached = !checked && extraCount >= 2;
                            return (
                              <label key={p.id} className={cx("ws-compare-opt", limitReached && "is-disabled")}>
                                <input
                                  type="checkbox"
                                  checked={checked}
                                  disabled={limitReached}
                                  onChange={() => compare.onToggleProfile(p.id)}
                                />
                                <span className="ws-compare-opt-name">
                                  <span>{p.name}</span>
                                  {p.model && <span className="mono faint text-xs">{p.model}</span>}
                                </span>
                              </label>
                            );
                          })
                        )}
                      </div>
                      {extraCount > 0 && (
                        <div className="ws-compare-pop-foot">
                          <Button
                            size="sm"
                            variant="ghost"
                            onClick={() => {
                              compare.onClear();
                              setCompareOpen(false);
                            }}
                          >
                            {t("chat.confronta_pulisci")}
                          </Button>
                        </div>
                      )}
                    </div>
                  )}
                </li>
              );
            })()}
          {profile && routing && (
            <Meta
              icon={
                routing === "cloud" ? (cloudMasked ? "shield" : "cloud") : routing === "hybrid" ? "cloud" : "device"
              }
              label={t("chat.destinazione_modello")}
              tone={
                routing === "cloud"
                  ? "warn"
                  : routing === "hybrid" || localRuntimeState === "unloaded"
                    ? "neutral"
                    : "ok"
              }
              title={t(
                routing === "cloud"
                  ? cloudMasked
                    ? "chat.badge_cloud_masked_hint"
                    : "chat.badge_cloud_hint"
                  : routing === "hybrid"
                    ? "chat.badge_ibrido_hint"
                    : localRuntimeState === "unloaded"
                      ? "chat.badge_locale_unloaded_hint"
                      : "chat.badge_locale_hint",
              )}
            >
              {t(
                routing === "cloud"
                  ? cloudMasked
                    ? "chat.badge_cloud_masked"
                    : "chat.badge_cloud"
                  : routing === "hybrid"
                    ? "chat.badge_ibrido"
                    : localRuntimeState === "unloaded"
                      ? "chat.badge_locale_unloaded"
                      : "chat.badge_locale",
              )}
            </Meta>
          )}
          {profile && localRuntimeState === "loaded" && onEjectLocal && (
            <li>
              <button
                type="button"
                className="pill neutral pill-btn ws-eject-btn"
                disabled={running || ejectPending}
                onClick={onEjectLocal}
                title={running ? t("chat.eject_disabled_running") : t("chat.eject_hint")}
                data-testid="chat-eject-btn"
              >
                <Icon name="eject" size={13} />
                <span>{t("chat.eject")}</span>
              </button>
            </li>
          )}
          {profile &&
            routing === "local" &&
            localRuntimeState === "loaded" &&
            idleTtlMinutes !== undefined &&
            idleTtlMinutes > 0 && (
              <li className="ws-auto-unload-item">
                <span className="ws-auto-unload" data-testid="chat-auto-unload">
                  {t("chat.auto_unload_label", { m: idleTtlMinutes })}
                </span>
              </li>
            )}
          {routingMode &&
            !routingMode.locked &&
            (routingMode.effective !== "local_only" || routingMode.overridden) &&
            (simple && onOpenOptions ? (
              <li>
                <button
                  type="button"
                  className="pill neutral pill-btn ws-routing-btn"
                  aria-haspopup="dialog"
                  onClick={onOpenOptions}
                  title={routingModeHint(routingMode.effective)}
                  data-testid="chat-routing-pill"
                >
                  <Icon name="cloud" size={13} />
                  <span className="sr-only">{t("chat.routing_pill_label")}: </span>
                  <span>{routingPillLabel(routingMode.effective)}</span>
                </button>
              </li>
            ) : (
              <Meta icon="cloud" label={t("chat.routing_pill_label")} title={routingModeHint(routingMode.effective)}>
                <span data-testid="chat-routing-pill">{routingPillLabel(routingMode.effective)}</span>
              </Meta>
            ))}
          {!(simple && onOpenOptions) && (
            <Meta icon="shield" label={t("chat.approvazione")} tone={mode.tone} title={`${mode.label}: ${mode.hint}`}>
              {mode.label}
            </Meta>
          )}
          {hasCtx &&
            (onOpenOptions ? (
              <li>
                <button
                  type="button"
                  className={cx("pill pill-btn ws-ctx-btn", ctxTone)}
                  aria-haspopup="dialog"
                  onClick={onOpenOptions}
                  title={ctxTitle}
                  data-testid="chat-context-pill"
                >
                  <Icon name="activity" size={13} />
                  <span className="sr-only">{t("chat.contesto")}: </span>
                  <span className="num">{ctxPctLabel}</span>
                </button>
              </li>
            ) : (
              <Meta icon="activity" label={t("chat.contesto")} tone={ctxTone} title={ctxTitle}>
                <span className="num" data-testid="chat-context-pill">
                  {ctxPctLabel}
                </span>
              </Meta>
            ))}
          {!simple && (
            <Meta icon="lock" label={t("chat.sandbox")} tone={sandbox.tone} title={`${sandbox.label}: ${sandbox.hint}`}>
              {sandbox.label}
            </Meta>
          )}
          {session.topic && (
            <li>
              <span className="pill ws-topic-pill" title={`${t("chat.argomento")}: ${session.topic}`}>
                <span className="sr-only">{t("chat.argomento")}: </span>
                {session.topic}
              </span>
            </li>
          )}
          {structuredLabel &&
            (simple && onOpenOptions ? (
              <li>
                <button
                  type="button"
                  className="pill pill-btn ws-schema-pill"
                  aria-haspopup="dialog"
                  data-testid="chat-schema-pill"
                  title={t("chat.output_strutturato_simple_pill_hint")}
                  onClick={onOpenStructuredOutput ?? onOpenOptions}
                >
                  <Icon name="braces" size={13} />
                  <span>{t("chat.output_strutturato_simple_pill")}</span>
                  <Icon name="down" size={12} />
                </button>
              </li>
            ) : (
              <li>
                <span
                  className="pill ws-schema-pill"
                  data-testid="chat-schema-pill"
                  title={t("chat.output_strutturato_pill_hint", { mode: structuredLabel })}
                >
                  <Icon name="braces" size={13} />
                  <span className="sr-only">{t("chat.output_strutturato")}: </span>
                  {structuredLabel}
                </span>
              </li>
            ))}
          {!simple && session.worktree && (
            <li>
              <button
                type="button"
                className="pill neutral mono pill-btn"
                onClick={onOpenWorktree}
                title={t("chat.worktree_isolato", { path: session.worktree.path })}
              >
                <Icon name="branch" size={13} />
                <span className="sr-only">{tr("chat.worktree_3")} </span>
                {session.worktree.branch}
              </button>
            </li>
          )}
        </ul>
      )}
    </header>
  );
});
