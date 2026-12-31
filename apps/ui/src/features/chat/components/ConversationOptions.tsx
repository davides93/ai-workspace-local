import { type FormEvent, type KeyboardEvent, useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { openMenu } from "../../../app/shell/openMenu";
import {
  type AgentProfile,
  type InferenceProfile,
  type PolicyMode,
  type RoutingMode,
  type RunState,
  type RuntimeInfo,
  type Session,
  type SessionPatchInput,
  TEAM_PREFIX,
  type ThinkingMode,
  type WebSearchMode,
} from "../../../shared/api/types";
import { t, tNode } from "../../../shared/i18n";
import { formatPercent } from "../../../shared/lib/format";
import {
  isRoutingMode,
  isRoutingModeBlocked,
  ROUTING_MODES,
  routingModeHint,
  routingModeLabel,
} from "../../../shared/lib/routing";
import { isThinkingMode, THINKING_HINT, THINKING_LABEL, THINKING_MODES } from "../../../shared/lib/thinking";
import { isWebSearchMode, WEB_SEARCH_HINT, WEB_SEARCH_LABEL, WEB_SEARCH_MODES } from "../../../shared/lib/webSearch";
import { useSystem } from "../../../shared/query/system";
import { Button, Field, Icon, IconButton, Input, Meter, Select, Sheet } from "../../../shared/ui";
import { autoLabel, isAutoProfile } from "../../models/model/adviser";
import { useRenameSession } from "../api";
import { MODE_INFO, modeInfo } from "../model/labels";
import type { MemoryFitNotice } from "../model/memoryFit";
import { canSaveAssistants } from "../model/saveAsAssistant";
import { hasAdvancedOverrides } from "../model/sessionOverrides";
import { MAX_TITLE, validateTitle } from "../model/sessions";
import type { VoiceController } from "../useVoice";
import { DeleteSessionDialog } from "./DeleteSessionDialog";
import { ExportChatMenu } from "./ExportChatMenu";
import { SaveAsAssistantDialog } from "./SaveAsAssistantDialog";
import { SessionOverridesFields, type SessionOverridesHandle } from "./SessionOverridesFields";
import { useSaveFeedback } from "./useSaveFeedback";

const APPROVAL_MODES: readonly PolicyMode[] = ["plan", "ask", "auto-edit", "auto", "yolo"];

/**
 * Simple interface: everything about how this conversation works, in one place behind the header options pill:
 * the model, approval mode, hybrid routing (tighten-only), reasoning, voice, privacy, rename and delete.
 */
export function ConversationOptions({
  session,
  profile,
  runtime = null,
  profileId,
  modelStatus,
  role,
  memoryFit,
  agent,
  usage,
  compactAt = 0.8,
  thinking,
  webSearch,
  voice,
  models,
  chosenProfile,
  onChooseProfile,
  chosenMode,
  onChooseMode,
  routing,
  running = false,
  preparingChat = false,
  initialSection,
  onPatchSession,
  onDeleted,
  onClose,
}: {
  session?: Session | null;
  profile: InferenceProfile | null;
  runtime?: RuntimeInfo | null;
  /** Effective profile id (e.g. `auto:agent`), used when `profile` is unresolved and to decide switcher visibility. */
  profileId?: string;
  /** Unresolved model status text (e.g. from `autoSummary`), shown when `profile` is `null`. */
  modelStatus?: string;
  /** Role of the model («Intelligente»), when known. */
  role?: string;
  /** Set when the model will not run comfortably on this device (not enough free memory). */
  memoryFit?: MemoryFitNotice | null;
  agent: AgentProfile | null;
  /** Live run usage telemetry (speed and context window fullness). */
  usage?: RunState["usage"];
  /** Fraction of the context window at which the backend compacts the history. */
  compactAt?: number;
  thinking?: { value: ThinkingMode; onChange: (mode: ThinkingMode) => void };
  webSearch?: {
    value: WebSearchMode;
    onChange: (mode: WebSearchMode) => void;
    privacyLocked?: boolean;
    lockReason?: "provider_off" | "strict_privacy" | "local_only";
  };
  voice?: VoiceController;
  /** Profiles the conversation can switch to; offered whenever at least one selectable alternative exists. */
  models?: InferenceProfile[];
  /** Profile chosen for this conversation (absent: the agent's own) and what to do when another is picked (`null`: back to the agent's). */
  chosenProfile?: string;
  onChooseProfile?: (id: string | null) => Promise<unknown> | void;
  /** Approval mode override for this conversation (absent: the agent's own). */
  chosenMode?: PolicyMode;
  onChooseMode?: (mode: PolicyMode | null) => Promise<unknown> | void;
  /** Per-conversation cloud model routing override. Looser than the effective mode is disabled. */
  routing?: {
    override?: RoutingMode;
    workspaceDefault: RoutingMode;
    ceiling: RoutingMode | null;
    privacyLocked?: boolean;
    onChange: (mode: RoutingMode | null) => void;
  };
  running?: boolean;
  /** A message is opening a new chat: what that chat takes from these choices stays as it is meanwhile. */
  preparingChat?: boolean;
  /** Optional section to auto-expand when the sheet opens (e.g. clicking the structured reply pill). */
  initialSection?: "technical";
  onPatchSession?: (patch: SessionPatchInput) => Promise<unknown> | void;
  onDeleted?: (id: string) => void;
  onClose: () => void;
}) {
  const effectiveMode = chosenMode ?? agent?.mode;
  const mode = modeInfo(effectiveMode);
  const converse = !!voice && voice.convo !== "off";
  const rename = useRenameSession();
  const [renaming, setRenaming] = useState(false);
  const [title, setTitle] = useState(session?.title ?? "");
  const [renameError, setRenameError] = useState<string | null>(null);
  const [deleting, setDeleting] = useState(false);
  const fieldsRef = useRef<SessionOverridesHandle>(null);
  const feedback = useSaveFeedback<"profile" | "mode" | "reset">(session?.id);
  const [savingAssistant, setSavingAssistant] = useState(false);
  const { data: system } = useSystem();
  const isTeam = !!session?.agent_id.startsWith(TEAM_PREFIX);
  const showSaveAssistant = !isTeam && !!agent && canSaveAssistants(system);
  const renameErrorId = useId();
  const voiceHintId = useId();
  const actionsRef = useRef<HTMLDivElement>(null);
  const advancedDetailsRef = useRef<HTMLDetailsElement>(null);
  const restoreRenameFocusRef = useRef(false);
  useLayoutEffect(() => {
    if (initialSection === "technical" && advancedDetailsRef.current) {
      advancedDetailsRef.current.open = true;
    }
  }, [initialSection]);
  const routingPrivacyLocked = routing?.privacyLocked === true;
  const routingRestricted =
    !routingPrivacyLocked &&
    routing?.ceiling !== null &&
    routing?.ceiling !== undefined &&
    routing.ceiling !== "hybrid_auto";
  const ctxMax = usage?.context_max ?? profile?.params.context;
  const ctxUsed = usage?.context_used ?? 0;
  const ctxPct = ctxMax && ctxMax > 0 ? ctxUsed / ctxMax : 0;
  const showContextSection = !!usage || (!!ctxMax && ctxMax > 0);
  const effectiveProfileId = chosenProfile ?? profileId ?? agent?.inference_profile ?? profile?.id;
  const defaultProfileId = agent?.inference_profile;
  const unresolvedAutoLabel = !profile ? autoLabel(effectiveProfileId) : undefined;
  const canSwitchModel =
    !!onChooseProfile &&
    !!models &&
    models.length > 0 &&
    (models.length > 1 ||
      isAutoProfile(effectiveProfileId) ||
      effectiveProfileId !== models[0].id ||
      (!!chosenProfile && defaultProfileId !== models[0].id));

  useEffect(() => {
    if (!renaming && restoreRenameFocusRef.current) {
      restoreRenameFocusRef.current = false;
      actionsRef.current?.querySelector<HTMLButtonElement>("button")?.focus();
    }
  }, [renaming]);

  const startRename = () => {
    if (!session) return;
    setTitle(session.title);
    setRenameError(null);
    setRenaming(true);
  };
  const cancelRename = () => {
    if (rename.isPending) return;
    restoreRenameFocusRef.current = true;
    setRenameError(null);
    setRenaming(false);
  };
  const onRenameKeyDown = (e: KeyboardEvent<HTMLFormElement>) => {
    if (e.key !== "Escape") return;
    e.preventDefault();
    e.stopPropagation();
    cancelRename();
  };
  const submitRename = (e: FormEvent) => {
    e.preventDefault();
    if (!session) return;
    const v = validateTitle(title);
    if (!v.ok) return setRenameError(v.error);
    if (v.title === session.title) {
      restoreRenameFocusRef.current = true;
      setRenaming(false);
      return;
    }
    rename.mutate(
      { id: session.id, title: v.title },
      {
        onSuccess: () => {
          restoreRenameFocusRef.current = true;
          setRenaming(false);
        },
      },
    );
  };

  const isEphemeral = !!session?.ephemeral;
  const footer = session ? (
    renaming && !isEphemeral ? (
      <form className="ws-options-rename" data-own-keys="" onSubmit={submitRename} onKeyDown={onRenameKeyDown}>
        <div className="ws-rename-row">
          <Input
            aria-label={t("chat.nuovo_titolo_della_sessione")}
            aria-invalid={renameError ? true : undefined}
            aria-describedby={renameError ? renameErrorId : undefined}
            value={title}
            maxLength={MAX_TITLE}
            disabled={rename.isPending}
            autoFocus
            onChange={(e) => {
              setTitle(e.target.value);
              setRenameError(null);
            }}
          />
          <IconButton
            type="submit"
            aria-label={t("chat.salva_il_titolo")}
            icon="check"
            size={16}
            disabled={rename.isPending}
          />
          <IconButton aria-label={t("chat.annulla_la_modifica")} icon="close" size={16} onClick={cancelRename} />
        </div>
        {renameError && (
          <span id={renameErrorId} className="field-error" role="alert">
            {renameError}
          </span>
        )}
      </form>
    ) : (
      <div ref={actionsRef} className="ws-options-actions">
        {!isEphemeral && (
          <Button icon="edit" onClick={startRename}>
            {t("chat.rinomina")}
          </Button>
        )}
        <ExportChatMenu session={session} variant="button" />
        {!isEphemeral && onDeleted && (
          <Button variant="danger" icon="trash" onClick={() => setDeleting(true)}>
            {t("chat.elimina_chat")}
          </Button>
        )}
      </div>
    )
  ) : undefined;

  const statusBadge =
    feedback.status !== "idle" ? (
      <span className={`ws-save-status ${feedback.status}`} role="status" data-testid="conv-save-status">
        {feedback.status === "saving" ? t("chat.salvataggio_in_corso") : t("chat.salvato")}
      </span>
    ) : undefined;

  return (
    <>
      <Sheet title={t("chat.opzioni_conversazione")} titleAside={statusBadge} onClose={onClose} footer={footer}>
        <div className="stack stack-lg ws-options">
          <div className="stack stack-sm" data-testid="conv-model-section">
            <span className="eyebrow">{t("chat.opz_modello")}</span>
            <div className="ws-option-row">
              <Icon name="cube" size={16} />
              {profile ? (
                <>
                  <b>{role ?? profile.name}</b>
                  {profile.model && <span className="mono muted text-xs ellipsis">{profile.model}</span>}
                </>
              ) : (
                <>
                  <b>{t("chat.opz_nessun_modello_attivo")}</b>
                  {unresolvedAutoLabel && <span className="muted text-xs ellipsis">{unresolvedAutoLabel}</span>}
                </>
              )}
            </div>
            {!profile && (
              <p className="muted text-sm" role="status" data-testid="conv-model-unresolved">
                {modelStatus ?? t("chat.opz_nessun_modello_nota")}
              </p>
            )}
            {memoryFit && (
              <p
                className={`text-sm ${memoryFit.fit === "no" ? "field-error" : "muted"}`}
                role="status"
                data-testid="conv-memory-fit"
              >
                <Icon name="alert" size={14} /> <b>{memoryFit.title}</b>
                {memoryFit.detail ? ` ${memoryFit.detail}` : ""} {t("chat.opz_memoria_consiglio")}
              </p>
            )}
            {canSwitchModel && (
              <Field
                label={t("chat.opz_modello_cambia")}
                htmlFor="ws-opt-model"
                labelClassName="eyebrow"
                hint={t("chat.opz_modello_cambia_hint")}
                error={feedback.errors.profile}
              >
                <Select
                  id="ws-opt-model"
                  disabled={preparingChat || running || !!feedback.pending.profile || !!feedback.pending.reset}
                  value={chosenProfile ?? ""}
                  onChange={(e) => {
                    const next = e.target.value || null;
                    void feedback.runAction("profile", () => onChooseProfile(next));
                  }}
                >
                  <option value="">{t("chat.opz_modello_default")}</option>
                  {models.map((m) => (
                    <option key={m.id} value={m.id}>
                      {m.name}
                    </option>
                  ))}
                </Select>
              </Field>
            )}
            {profile && <span className="muted text-sm">{t("chat.opz_modello_hint")}</span>}
          </div>
          {showContextSection && (
            <div className="stack stack-sm ws-options-context" data-testid="conv-context-section">
              <div className="ws-options-context-head">
                <span className="eyebrow">{t("chat.contesto")}</span>
                <span className="mono muted text-xs num">
                  {ctxUsed} / {ctxMax ?? "—"}
                </span>
              </div>
              <Meter
                label={t("chat.contesto_usato")}
                value={ctxUsed}
                max={ctxMax ?? 1}
                tone={ctxPct > 0.85 ? "crit" : ctxPct > 0.7 ? "warn" : undefined}
              />
              <span className="muted text-xs">
                {t("chat.compattazione_automatica_al", { p: formatPercent(compactAt) })}
              </span>
            </div>
          )}
          {routing && (
            <div className="stack stack-sm" data-testid="conv-routing-section">
              <Field
                label={t("chat.opz_routing")}
                htmlFor="ws-opt-routing"
                labelClassName="eyebrow"
                hint={routingModeHint(
                  routingPrivacyLocked ? "local_only" : (routing.override ?? routing.workspaceDefault),
                )}
              >
                <Select
                  id="ws-opt-routing"
                  disabled={preparingChat}
                  value={routingPrivacyLocked ? "" : (routing.override ?? "")}
                  onChange={(e) => {
                    const v = e.target.value;
                    if (v === "") routing.onChange(null);
                    else if (isRoutingMode(v)) routing.onChange(v);
                  }}
                >
                  <option value="">
                    {t("chat.opz_routing_inherit", { mode: routingModeLabel(routing.workspaceDefault) })}
                  </option>
                  {ROUTING_MODES.map((m) => (
                    <option key={m} value={m} disabled={isRoutingModeBlocked(m, routing.ceiling)}>
                      {routingModeLabel(m)}
                    </option>
                  ))}
                </Select>
              </Field>
              {routingPrivacyLocked ? (
                <div className="ws-note ws-note-warn" role="status" data-testid="conv-routing-privacy-notice">
                  <Icon name="lock" size={15} />
                  <span>
                    {tNode("shell.routing_privacy_locked", {
                      link: (
                        <button
                          type="button"
                          className="ws-note-link"
                          onClick={() => {
                            onClose();
                            openMenu("privacy");
                          }}
                        >
                          {t("settings.privacy_e_controllo")}
                        </button>
                      ),
                    })}
                  </span>
                </div>
              ) : (
                routingRestricted &&
                routing.ceiling && (
                  <div className="ws-note ws-note-warn" role="status">
                    <Icon name="lock" size={15} />
                    <span>{t("shell.routing_workspace_restricted", { mode: routingModeLabel(routing.ceiling) })}</span>
                  </div>
                )
              )}
            </div>
          )}
          {onChooseMode ? (
            <Field
              label={t("chat.approvazione")}
              htmlFor="ws-opt-mode"
              labelClassName="eyebrow"
              hint={mode.hint || t("chat.opz_approvazione_hint")}
              error={feedback.errors.mode}
            >
              <Select
                id="ws-opt-mode"
                disabled={preparingChat || running || !!feedback.pending.mode || !!feedback.pending.reset}
                value={chosenMode ?? ""}
                onChange={(e) => {
                  const v = e.target.value;
                  void feedback.runAction("mode", () => onChooseMode(v === "" ? null : (v as PolicyMode)));
                }}
              >
                <option value="">
                  {agent?.mode
                    ? `${t("chat.opz_approvazione_default")} (${modeInfo(agent.mode).label})`
                    : t("chat.opz_approvazione_default")}
                </option>
                {APPROVAL_MODES.map((m) => (
                  <option key={m} value={m}>
                    {MODE_INFO[m].label}
                  </option>
                ))}
              </Select>
            </Field>
          ) : (
            <div className="stack stack-sm">
              <span className="eyebrow">{t("chat.approvazione")}</span>
              <div className="ws-option-row">
                <Icon name="shield" size={16} />
                <b>{mode.label}</b>
              </div>
              <span className="muted text-sm">{mode.hint || t("chat.opz_approvazione_hint")}</span>
            </div>
          )}
          {thinking && (
            <Field
              label={t("chat.ragionamento")}
              htmlFor="ws-opt-thinking"
              labelClassName="eyebrow"
              hint={THINKING_HINT[thinking.value]}
            >
              <Select
                id="ws-opt-thinking"
                value={thinking.value}
                onChange={(e) => isThinkingMode(e.target.value) && thinking.onChange(e.target.value)}
              >
                {THINKING_MODES.map((m) => (
                  <option key={m} value={m}>
                    {THINKING_LABEL[m]}
                  </option>
                ))}
              </Select>
            </Field>
          )}
          {webSearch && (
            <div className="stack stack-sm" data-testid="conv-web-search-section">
              <Field
                label={t("chat.opz_ricerca_web")}
                htmlFor="ws-opt-web-search"
                labelClassName="eyebrow"
                hint={WEB_SEARCH_HINT[webSearch.privacyLocked ? "off" : webSearch.value]}
              >
                <Select
                  id="ws-opt-web-search"
                  value={webSearch.privacyLocked ? "off" : webSearch.value}
                  disabled={webSearch.privacyLocked === true}
                  onChange={(e) => isWebSearchMode(e.target.value) && webSearch.onChange(e.target.value)}
                >
                  {WEB_SEARCH_MODES.map((m) => (
                    <option key={m} value={m}>
                      {WEB_SEARCH_LABEL[m]}
                    </option>
                  ))}
                </Select>
              </Field>
              {webSearch.privacyLocked && (
                <div className="ws-note ws-note-warn" role="status" data-testid="conv-web-search-privacy-notice">
                  <Icon name="lock" size={15} />
                  <span>
                    {tNode(
                      webSearch.lockReason === "strict_privacy"
                        ? "chat.opz_ricerca_web_bloccata_strict"
                        : webSearch.lockReason === "local_only"
                          ? "chat.opz_ricerca_web_bloccata_local_only"
                          : "chat.opz_ricerca_web_bloccata",
                      {
                        link: (
                          <button
                            type="button"
                            className="ws-note-link"
                            onClick={() => {
                              onClose();
                              openMenu("privacy");
                            }}
                          >
                            {t("chat.opz_ricerca_web_privacy_link")}
                          </button>
                        ),
                      },
                    )}
                  </span>
                </div>
              )}
            </div>
          )}
          {voice && voice.supported && (
            <div className="stack stack-sm">
              <span className="eyebrow">{t("chat.opz_voce")}</span>
              <button
                type="button"
                className="btn"
                aria-pressed={converse}
                aria-describedby={voiceHintId}
                disabled={voice.dictation !== "off"}
                onClick={() => {
                  voice.toggleConvo();
                  if (!converse) onClose();
                }}
              >
                <Icon name="wave" size={16} />
                {converse ? t("chat.opz_voce_ferma") : t("chat.opz_voce_avvia")}
              </button>
              <span id={voiceHintId} className="muted text-sm">
                {t("chat.opz_voce_hint")}
              </span>
            </div>
          )}
          {session && onPatchSession && (
            <details ref={advancedDetailsRef} className="ws-advanced-params" data-testid="conv-advanced-params">
              <summary className="ws-advanced-summary">
                <span>{t("chat.parametri_avanzati")}</span>
                {hasAdvancedOverrides(session) && (
                  <span className="ws-customized-pill">{t("chat.personalizzato")}</span>
                )}
              </summary>
              <div className="ws-advanced-body">
                {hasAdvancedOverrides(session) && (
                  <div className="ws-advanced-actions">
                    {showSaveAssistant && (
                      <button
                        type="button"
                        className="ws-save-assistant-btn"
                        disabled={running}
                        onClick={() => setSavingAssistant(true)}
                      >
                        <Icon name="bookmarkPlus" size={14} />
                        {t("chat.salva_come_assistente")}
                      </button>
                    )}
                    <button
                      type="button"
                      className="ws-reset-btn"
                      disabled={running || !!feedback.pending.reset}
                      onClick={() => {
                        const settle = fieldsRef.current?.beginReset();
                        void feedback
                          .runAction("reset", () => onPatchSession({ inference_overrides: null, system_prompt: null }))
                          .then((ok) => settle?.(ok));
                      }}
                    >
                      {feedback.pending.reset ? t("chat.salvataggio_in_corso") : t("chat.ripristina_predefiniti")}
                    </button>
                  </div>
                )}
                {feedback.errors.reset && (
                  <span className="field-error" role="alert">
                    {feedback.errors.reset}
                  </span>
                )}
                <SessionOverridesFields
                  session={session}
                  profile={profile}
                  agent={agent}
                  runtime={runtime}
                  running={running}
                  idPrefix="ws-opt"
                  mode="simple"
                  defaultTechnicalOpen={initialSection === "technical"}
                  ref={fieldsRef}
                  onPatch={onPatchSession}
                  onSaveStateChange={feedback.notifyExternalState}
                />
              </div>
            </details>
          )}
        </div>
      </Sheet>
      {savingAssistant && session && agent && (
        <SaveAsAssistantDialog agent={agent} session={session} onClose={() => setSavingAssistant(false)} />
      )}
      {deleting && session && !isEphemeral && onDeleted && (
        <DeleteSessionDialog
          session={session}
          onClose={() => setDeleting(false)}
          onDeleted={(id) => {
            onDeleted(id);
            onClose();
          }}
        />
      )}
    </>
  );
}
