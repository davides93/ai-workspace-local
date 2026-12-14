import { Icon, Select, Sheet } from "../../../shared/ui";
import type { AgentProfile, InferenceProfile, RoutingMode, ThinkingMode } from "../../../shared/api/types";
import { isThinkingMode, THINKING_HINT, THINKING_LABEL, THINKING_MODES } from "../../../shared/lib/thinking";
import { isRoutingMode, isRoutingModeBlocked, ROUTING_MODES, routingModeHint, routingModeLabel } from "../../../shared/lib/routing";
import { modeInfo } from "../model/labels";
import type { VoiceController } from "../useVoice";

import { t } from "../../../shared/i18n";
/**
 * Simple interface: everything about how this conversation works, in one place behind the model button of the header,
 * so the chat itself carries one control, not a row of chips: the model, the approval mode, the routing override,
 * the reasoning (when the model can reason) and the voice conversation (when the device can do it).
 */
export function ConversationOptions({ profile, role, agent, thinking, voice, models, chosenProfile, onChooseProfile, routing, onClose }: {
  profile: InferenceProfile | null;
  /** Role of the model («Intelligente»), when known. */
  role?: string;
  agent: AgentProfile | null;
  thinking?: { value: ThinkingMode; onChange: (mode: ThinkingMode) => void };
  voice?: VoiceController;
  /** Profiles the conversation can switch to; the choice is offered when there is more than one. */
  models?: InferenceProfile[];
  /** Profile chosen for this conversation (absent: the agent's own) and what to do when another is picked (`null`: back to the agent's). */
  chosenProfile?: string;
  onChooseProfile?: (id: string | null) => void;
  /** Per-conversation hybrid routing override, workspace default, workspace ceiling, and setter. */
  routing?: {
    override?: RoutingMode;
    workspaceDefault: RoutingMode;
    ceiling: RoutingMode | null;
    onChange: (mode: RoutingMode | null) => void;
  };
  onClose: () => void;
}) {
  const mode = modeInfo(agent?.mode);
  const converse = !!voice && voice.convo !== "off";
  const routingRestricted = routing?.ceiling !== null && routing?.ceiling !== undefined && routing.ceiling !== "hybrid_auto";
  return (
    <Sheet title={t("chat.opzioni_conversazione")} onClose={onClose}>
      <div className="stack stack-lg ws-options">
        {profile && (
          <div className="stack stack-sm">
            <span className="eyebrow">{t("chat.opz_modello")}</span>
            <div className="ws-option-row">
              <Icon name="cube" size={16} />
              <b>{role ?? profile.name}</b>
              {profile.model && <span className="mono muted text-xs ellipsis">{profile.model}</span>}
            </div>
            {models && models.length > 1 && onChooseProfile && (
              <>
                <label className="eyebrow" htmlFor="ws-opt-model">{t("chat.opz_modello_cambia")}</label>
                <Select id="ws-opt-model" value={chosenProfile ?? ""} onChange={(e) => onChooseProfile(e.target.value || null)}>
                  <option value="">{t("chat.opz_modello_default")}</option>
                  {models.map((m) => <option key={m.id} value={m.id}>{m.name}</option>)}
                </Select>
                <span className="muted text-sm">{t("chat.opz_modello_cambia_hint")}</span>
              </>
            )}
            <span className="muted text-sm">{t("chat.opz_modello_hint")}</span>
          </div>
        )}
        {routing && (
          <div className="stack stack-sm" data-testid="conv-routing-section">
            <label className="eyebrow" htmlFor="ws-opt-routing">{t("chat.opz_routing")}</label>
            <Select
              id="ws-opt-routing"
              value={routing.override ?? ""}
              onChange={(e) => {
                const v = e.target.value;
                if (v === "") routing.onChange(null);
                else if (isRoutingMode(v)) routing.onChange(v);
              }}
            >
              <option value="">{t("chat.opz_routing_inherit", { mode: routingModeLabel(routing.workspaceDefault) })}</option>
              {ROUTING_MODES.map((m) => (
                <option key={m} value={m} disabled={isRoutingModeBlocked(m, routing.ceiling)}>
                  {routingModeLabel(m)}
                </option>
              ))}
            </Select>
            <span className="muted text-sm">{routingModeHint(routing.override ?? routing.workspaceDefault)}</span>
            {routingRestricted && routing.ceiling && (
              <div className="ws-note ws-note-warn" role="status">
                <Icon name="lock" size={15} />
                <span>{t("shell.routing_workspace_restricted", { mode: routingModeLabel(routing.ceiling) })}</span>
              </div>
            )}
          </div>
        )}
        <div className="stack stack-sm">
          <span className="eyebrow">{t("chat.approvazione")}</span>
          <div className="ws-option-row"><Icon name="shield" size={16} /><b>{mode.label}</b></div>
          <span className="muted text-sm">{mode.hint || t("chat.opz_approvazione_hint")}</span>
        </div>
        {thinking && (
          <div className="stack stack-sm">
            <label className="eyebrow" htmlFor="ws-opt-thinking">{t("chat.ragionamento")}</label>
            <Select id="ws-opt-thinking" value={thinking.value} onChange={(e) => isThinkingMode(e.target.value) && thinking.onChange(e.target.value)}>
              {THINKING_MODES.map((m) => <option key={m} value={m}>{THINKING_LABEL[m]}</option>)}
            </Select>
            <span className="muted text-sm">{THINKING_HINT[thinking.value]}</span>
          </div>
        )}
        {voice && voice.supported && (
          <div className="stack stack-sm">
            <span className="eyebrow">{t("chat.opz_voce")}</span>
            <button type="button" className="btn" aria-pressed={converse} disabled={voice.dictation !== "off"} onClick={() => { voice.toggleConvo(); if (!converse) onClose(); }}>
              <Icon name="wave" size={16} />
              {converse ? t("chat.opz_voce_ferma") : t("chat.opz_voce_avvia")}
            </button>
            <span className="muted text-sm">{t("chat.opz_voce_hint")}</span>
          </div>
        )}
      </div>
    </Sheet>
  );
}
