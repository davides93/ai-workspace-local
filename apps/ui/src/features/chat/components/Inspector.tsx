import { memo, type ReactNode, useEffect, useMemo, useRef, useState } from "react";
import { Link } from "../../../app/router";
import {
  type AgentProfile,
  type ApprovalRequest,
  type InferenceProfile,
  type PolicyMode,
  type RunState,
  type RuntimeInfo,
  type Session,
  type SessionPatchInput,
  TEAM_PREFIX,
} from "../../../shared/api/types";
import { t, t as tr } from "../../../shared/i18n";
import { formatNumber, formatPercent } from "../../../shared/lib/format";
import { useSystem } from "../../../shared/query/system";
import { Icon, KeyValue, Led, Meter, Pill, Select } from "../../../shared/ui";
import { ApprovalCard } from "../../approvals/components/ApprovalCard";
import type { ApprovalItem } from "../model/items";
import { MODE_INFO, modeInfo } from "../model/labels";
import { canSaveAssistants } from "../model/saveAsAssistant";
import { hasSessionOverrides } from "../model/sessionOverrides";
import { CheckpointPanel } from "./CheckpointPanel";
import { SaveAsAssistantDialog } from "./SaveAsAssistantDialog";
import { SessionOverridesFields, type SessionOverridesHandle } from "./SessionOverridesFields";
import { useSaveFeedback } from "./useSaveFeedback";
import { WorktreePanel } from "./WorktreePanel";

export const INSPECTOR_MODEL_SELECT_ID = "ws-insp-model-profile";
const APPROVAL_MODES: readonly PolicyMode[] = ["plan", "ask", "auto-edit", "auto", "yolo"];
const tokens = (n: number) => (n >= 1000 ? `${formatNumber(n / 1000, 1)}k` : String(n));

function Section({
  title,
  aside,
  children,
  className,
}: {
  title: string;
  aside?: ReactNode;
  children: ReactNode;
  className?: string;
}) {
  return (
    <section className={className ? `ws-insp-section ${className}` : "ws-insp-section"}>
      <div className="ws-insp-head">
        <h3>{title}</h3>
        {aside}
      </div>
      {children}
    </section>
  );
}

/**
 * Content of the run panel: pending confirmations first, then editable session controls
 * (model profile, approval mode, sampling parameters, and system prompt), followed by
 * read-only performance, context, plan, shared state, worktree, and checkpoints.
 * Rendered inline on desktop, in a drawer on tablets and in a sheet on phones.
 */
export const InspectorBody = memo(function InspectorBody({
  runState,
  agent,
  profile,
  profiles = [],
  runtime = null,
  session,
  pending,
  running,
  respondingId,
  compactAt,
  focusModelTick = 0,
  compareIds = [],
  onToggleCompareProfile,
  onPatchSession,
  onRespond,
}: {
  runState: RunState;
  agent: AgentProfile | null;
  profile: InferenceProfile | null;
  profiles?: InferenceProfile[];
  runtime?: RuntimeInfo | null;
  session: Session | null;
  pending: ApprovalItem[];
  running: boolean;
  respondingId?: string | null;
  /** Fraction of the context window at which the backend compacts the history. */
  compactAt: number;
  /** Incremented when the header model pill requests focus on the model selector. */
  focusModelTick?: number;
  /** Additional profile IDs selected for side-by-side comparison. */
  compareIds?: string[];
  onToggleCompareProfile?: (profileId: string) => void;
  onPatchSession?: (patch: SessionPatchInput) => Promise<unknown> | void;
  onRespond: (r: ApprovalRequest, d: "allow" | "deny", remember?: boolean) => void;
}) {
  const modelSelectRef = useRef<HTMLSelectElement>(null);
  useEffect(() => {
    if (focusModelTick > 0) {
      requestAnimationFrame(() => {
        modelSelectRef.current?.focus({ preventScroll: false });
      });
    }
  }, [focusModelTick]);

  const [savingAssistant, setSavingAssistant] = useState(false);
  const { data: system } = useSystem();
  const u = runState.usage;
  const ctxMax =
    u?.context_max ??
    session?.inference_overrides?.context ??
    agent?.inference_overrides?.context ??
    profile?.params.context;
  const ctxPct = u?.context_used && ctxMax ? u.context_used / ctxMax : 0;
  const todos = useMemo(() => runState.todos ?? [], [runState.todos]);
  const shared = useMemo(() => Object.entries(runState.shared ?? {}), [runState.shared]);
  const doneCount = todos.filter((todo) => todo.status === "completed").length;

  const fieldsRef = useRef<SessionOverridesHandle>(null);
  const feedback = useSaveFeedback<"profile" | "mode" | "reset">(session?.id);

  const isTeam = !!session?.agent_id.startsWith(TEAM_PREFIX);
  const showSaveAssistant = !isTeam && !!agent && canSaveAssistants(system);
  const customized = hasSessionOverrides(session);
  const agentDefaultProfile = agent ? profiles.find((p) => p.id === agent.inference_profile) : undefined;
  const chosenProfile = session?.profile ?? "";
  const extraProfileOption = chosenProfile && !profiles.some((p) => p.id === chosenProfile) ? chosenProfile : null;

  const handleReset = () => {
    if (!session || !onPatchSession || running || feedback.pending.reset) return;
    const settle = fieldsRef.current?.beginReset();
    void feedback
      .runAction("reset", () =>
        onPatchSession({
          ...(isTeam ? {} : { profile: null }),
          mode: null,
          inference_overrides: null,
          system_prompt: null,
        }),
      )
      .then((ok) => settle?.(ok));
  };

  return (
    <div className="ws-insp">
      {pending.length > 0 && (
        <Section title={tr("chat.conferme_in_attesa")} aside={<Pill tone="warn">{pending.length}</Pill>}>
          {pending.map((p) => (
            <ApprovalCard
              key={p.req.id}
              request={p.req}
              variant="compact"
              pending={respondingId === p.req.id}
              onRespond={(d, remember) => onRespond(p.req, d, remember)}
            />
          ))}
        </Section>
      )}

      {session && onPatchSession && (
        <section className="ws-insp-section ws-session-controls" aria-label={tr("chat.controlli_sessione")}>
          <div className="ws-insp-head ws-ctrl-header">
            <div className="ws-ctrl-title-group">
              <h3>{tr("chat.controlli_sessione")}</h3>
              {customized && (
                <span className="ws-customized-pill" data-testid="session-customized-badge">
                  {t("chat.personalizzato")}
                </span>
              )}
              {feedback.status !== "idle" && (
                <span className={`ws-save-status ${feedback.status}`} role="status" data-testid="inspector-save-status">
                  {feedback.status === "saving" ? t("chat.salvataggio_in_corso") : t("chat.salvato")}
                </span>
              )}
            </div>
          </div>
          {customized && (
            <div className="ws-ctrl-actions">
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
                onClick={handleReset}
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

          <div className="ws-ctrl-field">
            <label className="ws-ctrl-label" htmlFor={INSPECTOR_MODEL_SELECT_ID}>
              {t("chat.profilo_modello")}
            </label>
            <Select
              ref={modelSelectRef}
              id={INSPECTOR_MODEL_SELECT_ID}
              value={chosenProfile}
              disabled={isTeam || running || !!feedback.pending.profile || !!feedback.pending.reset}
              onChange={(e) => {
                const next = e.target.value;
                void feedback.runAction("profile", () => onPatchSession({ profile: next || null }));
              }}
            >
              <option value="">
                {agentDefaultProfile
                  ? `${agentDefaultProfile.name}${agentDefaultProfile.model ? ` · ${agentDefaultProfile.model}` : ""}`
                  : profile
                    ? `${profile.name}${profile.model ? ` · ${profile.model}` : ""}`
                    : t("chat.opz_modello_default")}
              </option>
              {extraProfileOption && <option value={extraProfileOption}>{extraProfileOption}</option>}
              {profiles
                .filter((p) => p.id !== agentDefaultProfile?.id)
                .map((p) => (
                  <option key={p.id} value={p.id}>
                    {p.name}
                    {p.model ? ` · ${p.model}` : ""}
                  </option>
                ))}
            </Select>
            {feedback.errors.profile && (
              <span className="field-error" role="alert">
                {feedback.errors.profile}
              </span>
            )}
            {isTeam ? (
              <p className="faint text-xs ws-ctrl-hint" role="note" data-testid="team-model-locked-note">
                {t("chat.team_modello_bloccato")}
              </p>
            ) : (
              <Link className="ws-manage-profiles-link" to="/models/profiles">
                {t("chat.gestisci_profili")}
              </Link>
            )}
          </div>

          {!isTeam && onToggleCompareProfile && profiles.length > 1 && (
            <fieldset className="ws-ctrl-field ws-compare-fieldset" data-testid="inspector-compare-picker">
              <legend className="ws-ctrl-label">{t("chat.confronta_titolo")}</legend>
              <p className="faint text-xs ws-ctrl-hint">{t("chat.confronta_scegli_modelli")}</p>
              <div className="ws-compare-insp-list">
                {profiles
                  .filter((p) => p.id !== (profile?.id ?? agentDefaultProfile?.id))
                  .map((p) => {
                    const checked = compareIds.includes(p.id);
                    const disabled = running || (!checked && compareIds.length >= 2);
                    return (
                      <label key={p.id} className={disabled ? "ws-compare-opt is-disabled" : "ws-compare-opt"}>
                        <input
                          type="checkbox"
                          checked={checked}
                          disabled={disabled}
                          onChange={() => onToggleCompareProfile(p.id)}
                        />
                        <span className="ws-compare-opt-name">
                          <span>{p.name}</span>
                          {p.model && <span className="mono faint text-xs">{p.model}</span>}
                        </span>
                      </label>
                    );
                  })}
              </div>
            </fieldset>
          )}

          <div className="ws-ctrl-field">
            <label className="ws-ctrl-label" htmlFor="ws-insp-approval-mode">
              {t("chat.approvazione")}
            </label>
            <Select
              id="ws-insp-approval-mode"
              value={session.mode ?? ""}
              disabled={running || !!feedback.pending.mode || !!feedback.pending.reset}
              onChange={(e) => {
                const v = e.target.value;
                void feedback.runAction("mode", () => onPatchSession({ mode: v === "" ? null : (v as PolicyMode) }));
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
            {feedback.errors.mode && (
              <span className="field-error" role="alert">
                {feedback.errors.mode}
              </span>
            )}
          </div>

          <SessionOverridesFields
            session={session}
            profile={profile}
            agent={agent}
            runtime={runtime}
            running={running}
            idPrefix="ws-insp"
            ref={fieldsRef}
            onPatch={onPatchSession}
            onSaveStateChange={feedback.notifyExternalState}
          />
        </section>
      )}

      {session && onPatchSession && <hr className="ws-insp-divider" />}

      <Section
        title={tr("chat.prestazioni")}
        aside={
          running ? (
            <Pill tone="run">
              <Led tone="run" small decorative />
              {t("chat.in_esecuzione")}
            </Pill>
          ) : undefined
        }
      >
        <div className="ws-stats">
          <div className="ws-stat">
            <b>{u?.tokens_per_s !== undefined ? formatNumber(u.tokens_per_s, 1) : "—"}</b>
            <span>tok/s</span>
          </div>
          <div className="ws-stat">
            <b>{u ? tokens(u.prompt_tokens) : "—"}</b>
            <span>{tr("chat.prompt")}</span>
          </div>
          <div className="ws-stat">
            <b>{u ? tokens(u.completion_tokens) : "—"}</b>
            <span>{tr("chat.output")}</span>
          </div>
        </div>
      </Section>

      <Section
        title={tr("chat.contesto")}
        aside={
          <span className="mono faint text-xs num">
            {u?.context_used ?? 0} / {ctxMax ?? "—"}
          </span>
        }
      >
        <Meter
          label={tr("chat.contesto_usato")}
          value={u?.context_used ?? 0}
          max={ctxMax ?? 1}
          tone={ctxPct > 0.85 ? "crit" : ctxPct > 0.7 ? "warn" : undefined}
        />
        <span className="faint text-xs">{tr("chat.compattazione_automatica_al", { p: formatPercent(compactAt) })}</span>
      </Section>

      <Section
        title={tr("chat.piano")}
        aside={
          todos.length > 0 ? (
            <span className="faint text-xs num">{tr("chat.di", { doneCount, length: todos.length })}</span>
          ) : undefined
        }
      >
        {todos.length === 0 ? (
          <span className="faint text-sm">{tr("chat.l_agente_pubblica_qui_i")}</span>
        ) : (
          <ul className="ws-todos">
            {todos.map((todo, i) => (
              <li key={i} className={`ws-todo ${todo.status}`}>
                {todo.status === "completed" ? (
                  <Icon name="check" size={15} />
                ) : (
                  <Led tone={todo.status === "in_progress" ? "run" : "off"} className="ws-todo-led" decorative />
                )}
                <span>{todo.content}</span>
                <span className="sr-only">
                  {todo.status === "completed"
                    ? tr("chat.completato")
                    : todo.status === "in_progress"
                      ? tr("chat.in_corso")
                      : tr("chat.da_fare")}
                </span>
              </li>
            ))}
          </ul>
        )}
      </Section>

      {shared.length > 0 && (
        <Section
          title={tr("chat.stato_condiviso")}
          aside={
            <span className="faint text-xs num">
              {shared.length} {shared.length === 1 ? tr("chat.chiave") : tr("chat.chiavi")}
            </span>
          }
        >
          <KeyValue
            items={shared.map(([k, v]): [string, ReactNode] => [
              k,
              <span className="mono text-xs" title={JSON.stringify(v, null, 2)}>
                {typeof v === "string" ? v : JSON.stringify(v)}
              </span>,
            ])}
          />
        </Section>
      )}

      {session?.worktree && <WorktreePanel key={session.id} session={session} running={running} />}
      {session && <CheckpointPanel key={`ck-${session.id}`} sessionId={session.id} running={running} />}
      {savingAssistant && session && agent && (
        <SaveAsAssistantDialog agent={agent} session={session} onClose={() => setSavingAssistant(false)} />
      )}
    </div>
  );
});
