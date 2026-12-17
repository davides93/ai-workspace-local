import { useEffect, useId, useLayoutEffect, useMemo, useRef, useState, type ClipboardEvent, type CSSProperties, type DragEvent } from "react";
import { Button, Icon, IconButton, Pill, Select } from "../../../shared/ui";
import type { KbCollection, ThinkingMode } from "../../../shared/api/types";
import { isThinkingMode, THINKING_HINT, THINKING_LABEL, THINKING_MODES } from "../../../shared/lib/thinking";
import type { VoiceController } from "../useVoice";
import type { PendingFile } from "../model/pending";
import { PendingAttachments } from "./Attachments";
import { VoiceBar } from "./VoiceBar";

import { t, t as tr, tNode as trNode } from "../../../shared/i18n";
const MAX_HEIGHT = 200;

const finePointer = () => typeof window !== "undefined" && !!window.matchMedia?.("(pointer: fine)").matches;

/** Finds an active `#query` trigger immediately before the caret (at start of text or after whitespace). */
function detectHashTrigger(text: string, caret: number): { start: number; end: number; query: string } | null {
  const before = text.slice(0, caret);
  const match = /(?:^|\s)#([^\s#]*)$/.exec(before);
  if (!match) return null;
  const hashIndex = before.lastIndexOf("#");
  if (hashIndex < 0) return null;
  return { start: hashIndex, end: caret, query: match[1] ?? "" };
}

/**
 * Message box. Enter sends, Shift+Enter adds a line, Esc stops a run that is going on. The focus
 * ring is drawn on the box (`:focus-within`), the textarea grows with its text, and the box takes
 * the focus back when a session opens or a run ends (on touch screens it never pops the keyboard).
 */
export function Composer({ value, onChange, onSend, onBranchSend, onStop, running, waitingPrompt = false, disabled, placeholder, modelLabel, routing, cloudMasked = false, localOnly, privacySummary, onOpenPrivacy, focusKey, voice, thinking, attachments, kb, onMcpPrompt, simple }: {
  value: string;
  onChange: (v: string) => void;
  onSend: () => void;
  /** Sends the current draft in a new linked child branch without stopping an active run. */
  onBranchSend?: () => void;
  onStop: () => void;
  running: boolean;
  /** Active run is paused on an open interactive prompt (`aiw.question` or `aiw.secret_request`): composer stays unlocked. */
  waitingPrompt?: boolean;
  /** No session to write to. */
  disabled: boolean;
  placeholder: string;
  /** `runtime · model` of the session, shown under the box. */
  modelLabel?: string;
  /** Whether the active runtime runs locally or in the cloud. */
  routing?: "local" | "cloud";
  /** Whether local privacy masking is active for the cloud runtime. */
  cloudMasked?: boolean;
  /** Whether Local only mode is currently active (shown in the quiet Simple UI footer). */
  localOnly?: boolean;
  /** Compact summary of workspace cloud privacy defaults (`Privacy: Mask · Ask images`). */
  privacySummary?: string;
  /** Opens privacy settings from the Simple UI footer indicator. */
  onOpenPrivacy?: () => void;
  /** Changes when another conversation opens: the box is focused again. */
  focusKey: string | null;
  /** Dictation and voice conversation; without it the box has no microphone. */
  voice?: VoiceController;
  /** "Ragionamento" of the conversation; only given when the model can reason. */
  thinking?: { value: ThinkingMode; onChange: (mode: ThinkingMode) => void };
  /** Files for the message: chosen with the paperclip, dropped on the box or pasted. Without it the box takes text only. */
  attachments?: { items: PendingFile[]; onAdd: (files: File[], opts?: { pasted?: boolean }) => void; onRemove: (key: string) => void };
  /** Per-turn Knowledge Base collection scoping (works in Simple and Developer modes). */
  kb?: { collections: KbCollection[]; selected: string[]; onChange: (ids: string[]) => void };
  /** Opens the «Prompt MCP» picker (developer mode, when a connected server has prompts). */
  onMcpPrompt?: () => void;
  /** Simple interface: dictation is a labelled button, not a bare icon. */
  simple?: boolean;
}) {
  const ref = useRef<HTMLTextAreaElement>(null);
  const root = useRef<HTMLDivElement>(null);
  const hintId = useId();
  const kbListId = useId();
  const wasRunning = useRef(false);
  const picker = useRef<HTMLInputElement>(null);
  const [dragging, setDragging] = useState(false);
  const [kbMenuOpen, setKbMenuOpen] = useState(false);
  const [hashTrigger, setHashTrigger] = useState<{ start: number; end: number; query: string } | null>(null);
  const [kbActiveIdx, setKbActiveIdx] = useState(0);

  const kbCollections = kb?.collections ?? [];
  const kbSelected = kb?.selected ?? [];
  const hasKb = !!kb && kbCollections.length > 0;
  const kbPopoverOpen = hasKb && !disabled && (kbMenuOpen || hashTrigger !== null);
  const kbFilter = hashTrigger?.query.trim().toLowerCase() ?? "";
  const kbFiltered = useMemo(() => {
    if (!kbPopoverOpen) return [];
    if (!kbFilter) return kbCollections;
    return kbCollections.filter((c) =>
      c.name.toLowerCase().includes(kbFilter) || (c.description ?? "").toLowerCase().includes(kbFilter),
    );
  }, [kbPopoverOpen, kbFilter, kbCollections]);

  const selectedCollectionObjects = useMemo(
    () => kbSelected.map((id) => kbCollections.find((c) => c.id === id)).filter((c): c is KbCollection => !!c),
    [kbSelected, kbCollections],
  );

  // Close the KB popover when clicking outside the composer or when disabled.
  useEffect(() => {
    if (!kbPopoverOpen) return;
    const onPointerDown = (e: PointerEvent) => {
      if (root.current && !root.current.contains(e.target as Node)) {
        setKbMenuOpen(false);
        setHashTrigger(null);
      }
    };
    document.addEventListener("pointerdown", onPointerDown);
    return () => document.removeEventListener("pointerdown", onPointerDown);
  }, [kbPopoverOpen]);

  useEffect(() => {
    setKbActiveIdx(0);
  }, [kbFilter, kbPopoverOpen]);

  const selectKbCollection = (col: KbCollection) => {
    if (!kb) return;
    if (hashTrigger) {
      if (!kbSelected.includes(col.id)) kb.onChange([...kbSelected, col.id]);
      const before = value.slice(0, hashTrigger.start);
      const after = value.slice(hashTrigger.end);
      const next = `${before}${after.startsWith(" ") ? after.slice(1) : after}`;
      onChange(next);
      setHashTrigger(null);
      setKbMenuOpen(false);
      requestAnimationFrame(() => {
        const el = ref.current;
        if (!el) return;
        el.focus({ preventScroll: true });
        el.setSelectionRange(before.length, before.length);
      });
    } else {
      const next = kbSelected.includes(col.id)
        ? kbSelected.filter((id) => id !== col.id)
        : [...kbSelected, col.id];
      kb.onChange(next);
      setKbMenuOpen(false);
      ref.current?.focus({ preventScroll: true });
    }
  };

  const removeKbCollection = (id: string) => {
    if (!kb) return;
    kb.onChange(kbSelected.filter((x) => x !== id));
  };

  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${Math.min(el.scrollHeight, MAX_HEIGHT)}px`;
  }, [value]);

  useEffect(() => {
    if (!disabled && finePointer()) ref.current?.focus({ preventScroll: true });
  }, [focusKey, disabled]);

  // The Stop button disappears when the run ends: do not leave the focus nowhere.
  useEffect(() => {
    if (wasRunning.current && !running && finePointer()) {
      const a = document.activeElement;
      if (!a || a === document.body || root.current?.contains(a)) ref.current?.focus({ preventScroll: true });
    }
    wasRunning.current = running;
  }, [running]);

  const converse = !!voice && voice.convo !== "off";
  const hasFiles = (attachments?.items.length ?? 0) > 0;
  const hasPayload = value.trim() !== "" || hasFiles;
  const canSend = !disabled && (!running || waitingPrompt) && hasPayload;
  const canBranchSend = !disabled && !!onBranchSend && running && !waitingPrompt && hasPayload;

  const carriesFiles = (e: DragEvent) => Array.from(e.dataTransfer?.types ?? []).includes("Files");
  const onDragOver = (e: DragEvent) => {
    if (!attachments || disabled || !carriesFiles(e)) return;
    e.preventDefault();
    setDragging(true);
  };
  const onDrop = (e: DragEvent) => {
    if (!attachments || !carriesFiles(e)) return;
    e.preventDefault();
    setDragging(false);
    if (!disabled) attachments.onAdd(Array.from(e.dataTransfer.files));
  };
  // Pasted pictures (a screenshot) become attachments; pasted text goes in as usual.
  const onPaste = (e: ClipboardEvent) => {
    const files = Array.from(e.clipboardData?.files ?? []);
    if (!attachments || disabled || files.length === 0) return;
    if (!e.clipboardData.getData("text/plain")) e.preventDefault();
    attachments.onAdd(files, { pasted: true });
  };
  return (
    <div
      className={`ws-composer${simple ? " is-simple" : ""}${waitingPrompt ? " is-prompt" : ""}${dragging ? " is-dragging" : ""}`} ref={root}
      onDragOver={onDragOver} onDragLeave={(e) => { if (!e.currentTarget.contains(e.relatedTarget as Node | null)) setDragging(false); }} onDrop={onDrop}
    >
      {selectedCollectionObjects.length > 0 && (
        <ul className="ws-kb-chips" aria-label={t("chat.kb_chips_label")}>
          {selectedCollectionObjects.map((col) => (
            <li key={col.id} className="ws-kb-chip">
              <Icon name="book" size={13} className="ws-kb-chip-icon" />
              <span className="ws-kb-chip-name" title={col.name}>#{col.name}</span>
              <IconButton
                icon="close"
                size={12}
                className="ws-kb-chip-remove"
                aria-label={t("chat.kb_remove_collection", { name: col.name })}
                onClick={() => removeKbCollection(col.id)}
              />
            </li>
          ))}
        </ul>
      )}
      {attachments && <PendingAttachments items={attachments.items} onRemove={attachments.onRemove} />}
      {voice && voice.convo !== "off" && (
        <VoiceBar convo={voice.convo} level={voice.level} waiting={voice.waitingApproval} backend={voice.status?.backend} onStop={voice.stopConvo} />
      )}
      <div className="ws-composer-box-wrap">
        {kbPopoverOpen && (
          <div className="ws-kb-popover" role="listbox" id={kbListId} aria-label={t("chat.kb_popover_label")}>
            {kbFiltered.length === 0 ? (
              <div className="ws-kb-empty">{t("chat.kb_popover_empty")}</div>
            ) : (
              kbFiltered.map((col, idx) => {
                const chosen = kbSelected.includes(col.id);
                const active = idx === kbActiveIdx;
                return (
                  <button
                    key={col.id}
                    type="button"
                    role="option"
                    aria-selected={chosen}
                    className={`ws-kb-option${active ? " is-active" : ""}${chosen ? " is-selected" : ""}`}
                    onMouseDown={(e) => e.preventDefault()}
                    onMouseEnter={() => setKbActiveIdx(idx)}
                    onClick={() => selectKbCollection(col)}
                  >
                    <Icon name="book" size={14} className="ws-kb-option-icon" />
                    <span className="ws-kb-option-main">
                      <span className="ws-kb-option-name">{col.name}</span>
                      {col.description && <span className="ws-kb-option-desc">{col.description}</span>}
                    </span>
                    <span className="ws-kb-option-count">{t("chat.kb_docs_count", { n: col.documents })}</span>
                    {chosen && <Icon name="check" size={14} className="ws-kb-option-check" />}
                  </button>
                );
              })
            )}
          </div>
        )}
      <div className="ws-composer-box">
        {attachments && (
          <>
            <input
              ref={picker} type="file" multiple hidden tabIndex={-1} aria-hidden="true"
              onChange={(e) => {
                attachments.onAdd(Array.from(e.target.files ?? []));
                e.target.value = ""; // the same file can be chosen again
              }}
            />
            <IconButton
              icon="paperclip" className="ws-attach" aria-label={t("chat.allega_un_file_o_un")}
              title={t("chat.allega_un_file_o_un_2")} disabled={disabled} onClick={() => picker.current?.click()}
            />
          </>
        )}
        {hasKb && (
          <IconButton
            icon="book"
            className={`ws-kb-btn${kbSelected.length > 0 || kbPopoverOpen ? " is-on" : ""}`}
            aria-label={t("chat.kb_picker_label")}
            aria-haspopup="listbox"
            aria-expanded={kbPopoverOpen}
            aria-controls={kbPopoverOpen ? kbListId : undefined}
            title={t("chat.kb_picker_title")}
            disabled={disabled}
            onClick={() => {
              setHashTrigger(null);
              setKbMenuOpen((o) => !o);
            }}
          />
        )}
        {onMcpPrompt && (
          <IconButton icon="plug" aria-label={t("chat.prompt_mcp")} title={t("chat.inserisci_un_prompt_di_un")} disabled={disabled} onClick={onMcpPrompt} />
        )}
        <textarea
          ref={ref}
          id="composer"
          aria-label={t("chat.messaggio")}
          aria-describedby={hintId}
          aria-controls={kbPopoverOpen ? kbListId : undefined}
          rows={1}
          placeholder={placeholder}
          value={value}
          disabled={disabled}
          onChange={(e) => {
            const next = e.target.value;
            onChange(next);
            if (hasKb) {
              const trig = detectHashTrigger(next, e.target.selectionStart ?? next.length);
              setHashTrigger(trig);
              if (trig) setKbMenuOpen(false);
            }
          }}
          onPaste={onPaste}
          onKeyDown={(e) => {
            if (e.nativeEvent.isComposing) return;
            if (kbPopoverOpen) {
              if (e.key === "ArrowDown" && kbFiltered.length > 0) {
                e.preventDefault();
                setKbActiveIdx((i) => (i + 1) % kbFiltered.length);
                return;
              }
              if (e.key === "ArrowUp" && kbFiltered.length > 0) {
                e.preventDefault();
                setKbActiveIdx((i) => (i - 1 + kbFiltered.length) % kbFiltered.length);
                return;
              }
              if ((e.key === "Enter" || e.key === "Tab") && kbFiltered.length > 0) {
                e.preventDefault();
                const target = kbFiltered[kbActiveIdx] ?? kbFiltered[0];
                if (target) selectKbCollection(target);
                return;
              }
              if (e.key === "Escape") {
                e.preventDefault();
                setKbMenuOpen(false);
                setHashTrigger(null);
                return;
              }
            }
            if (e.key === "Enter" && !e.shiftKey && !e.ctrlKey && !e.metaKey && !e.altKey) {
              e.preventDefault();
              if (canSend) onSend();
              else if (running && canBranchSend) onBranchSend?.();
            } else if (e.key === "Escape" && running && !converse) {
              e.preventDefault();
              onStop();
            }
          }}
        />
        {voice && voice.supported && (
          <>
            {simple ? (
              <Button
                variant="default" icon={voice.dictation === "busy" ? "more" : "mic"}
                className={`ws-mic ws-mic-labelled ${voice.dictation}`}
                aria-pressed={voice.dictation === "rec"}
                title={!voice.available ? t("chat.voce_non_disponibile", { p: voice.status?.detail ?? "" }) : undefined}
                disabled={disabled || voice.dictation === "busy" || converse}
                style={voice.dictation === "rec" ? { "--mic-level": voice.level } as CSSProperties : undefined}
                onClick={voice.toggleDictation}
              >{voice.dictation === "rec" ? t("chat.dettatura_ferma") : t("chat.dettatura_detta")}</Button>
            ) : (
              <IconButton
              icon={voice.dictation === "busy" ? "more" : "mic"}
              className={`ws-mic ${voice.dictation}`}
              aria-label={voice.dictation === "rec" ? t("chat.ferma_la_dettatura") : t("chat.detta_il_messaggio")}
              aria-pressed={voice.dictation === "rec"}
              title={!voice.available ? t("chat.voce_non_disponibile", { p: voice.status?.detail ?? "" }) : voice.dictation === "rec" ? t("chat.ferma_la_dettatura") : t("chat.detta", { p: voice.status?.backend ?? "trascrizione locale" })}
              disabled={disabled || voice.dictation === "busy" || converse}
              style={voice.dictation === "rec" ? { "--mic-level": voice.level } as CSSProperties : undefined}
              onClick={voice.toggleDictation}
            />
            )}
            {!simple && <IconButton
              icon="wave"
              className={`ws-talk ${converse ? "on" : ""}`}
              aria-label={converse ? t("chat.termina_la_conversazione_a_voce") : t("chat.conversazione_a_voce")}
              aria-pressed={converse}
              title={converse ? t("chat.termina_la_conversazione_a_voce_2") : t("chat.conversazione_a_voce_parli_l")}
              disabled={disabled || voice.dictation !== "off"}
              onClick={voice.toggleConvo}
            />}
          </>
        )}
        {onBranchSend && (
          <Button
            variant="default"
            icon="branch"
            className="ws-branch-send"
            onClick={onBranchSend}
            disabled={!canBranchSend}
            title={t("chat.chiedi_in_nuovo_branch")}
          >
            <span className="ws-branch-send-label">{t("chat.chiedi_in_nuovo_branch")}</span>
          </Button>
        )}
        {running && (
          <Button variant="danger" icon="stop" onClick={onStop} aria-keyshortcuts="Escape">{t("chat.ferma")}</Button>
        )}
        {(!running || waitingPrompt) && (
          <Button variant="primary" icon="send" onClick={onSend} disabled={!canSend}>{t("chat.invia")}</Button>
        )}
      </div>
      </div>
      <div className="ws-composer-meta">
        {thinking && !simple && (
          <label className="ws-think" title={THINKING_HINT[thinking.value]}>
            <span>{tr("chat.ragionamento_2")}</span>
            <Select
              aria-label={t("chat.ragionamento")} value={thinking.value}
              onChange={(e) => isThinkingMode(e.target.value) && thinking.onChange(e.target.value)}
            >
              {THINKING_MODES.map((m) => <option key={m} value={m}>{THINKING_LABEL[m]}</option>)}
            </Select>
          </label>
        )}
        {(routing || modelLabel) && (
          <span className="ws-composer-route">
            {routing && (
              <Pill
                tone={routing === "cloud" ? "warn" : "ok"}
                className="ws-composer-badge"
                title={t(
                  routing === "cloud"
                    ? (cloudMasked ? "chat.badge_cloud_masked_hint" : "chat.badge_cloud_hint")
                    : "chat.badge_locale_hint",
                )}
              >
                {routing === "cloud" && cloudMasked && <Icon name="shield" size={12} />}
                {t(routing === "cloud" ? (cloudMasked ? "chat.badge_cloud_masked" : "chat.badge_cloud") : "chat.badge_locale")}
              </Pill>
            )}
            {modelLabel && <span className="mono ws-composer-model" title={t("chat.runtime_e_modello_della_sessione")}>{modelLabel}</span>}
          </span>
        )}
        {simple && (localOnly !== undefined || privacySummary) && (
          onOpenPrivacy ? (
            <button type="button" className="ws-composer-privacy" onClick={onOpenPrivacy}>
              {localOnly ? t("settings.privacy_solo_locale_attivo") : (privacySummary ?? t("settings.privacy_solo_locale_spento"))}
            </button>
          ) : (
            <span className="ws-composer-privacy">
              {localOnly ? t("settings.privacy_solo_locale_attivo") : (privacySummary ?? t("settings.privacy_solo_locale_spento"))}
            </span>
          )
        )}
        <span id={hintId} className={simple ? "sr-only" : "ws-composer-hint"}>
          {running ? (
            <>{trNode("chat.risposta_in_corso_per_fermarla", { kbd: <kbd>{tr("chat.esc")}</kbd> })}</>
          ) : (
            <>{trNode("chat.per_inviare_per_andare_a", { kbd: <kbd>{tr("chat.invio")}</kbd>, kbd2: <kbd>{tr("chat.maiusc")}</kbd>, kbd3: <kbd>{tr("chat.invio")}</kbd> })}</>
          )}
        </span>
      </div>
    </div>
  );
}
