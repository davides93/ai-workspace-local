import {
  type ClipboardEvent,
  type CSSProperties,
  type DragEvent,
  memo,
  useCallback,
  useEffect,
  useId,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import type { KbCollection, ThinkingMode, WebSearchMode } from "../../../shared/api/types";
import { t, t as tr, tNode as trNode } from "../../../shared/i18n";
import { isThinkingMode, THINKING_HINT, THINKING_LABEL, THINKING_MODES } from "../../../shared/lib/thinking";
import { useListRemovalFocus } from "../../../shared/lib/useListRemovalFocus";
import { isWebSearchMode, WEB_SEARCH_HINT, WEB_SEARCH_LABEL, WEB_SEARCH_MODES } from "../../../shared/lib/webSearch";
import { Button, Icon, IconButton, Pill, Select } from "../../../shared/ui";
import { activeHashQuery, extractHashUrl, type HashMatch, stripHashToken } from "../model/knowledge";
import type { PendingFile } from "../model/pending";
import { detectSlashCommand, type SlashTrigger } from "../model/prompts";
import { useDraft } from "../useLayout";
import type { VoiceController } from "../useVoice";
import { PendingAttachments } from "./Attachments";
import { PROMPTS_PANEL_ID } from "./PromptLibraryDrawer";
import { QueuedMessagesTray, type QueuedMessagesTrayProps } from "./QueuedMessagesTray";
import { SlashCommandPopover, type SlashPromptItem, slashOptionId } from "./SlashCommandPopover";
import { VoiceBar } from "./VoiceBar";

/** Id of the Prompts toggle button: ChatView restores focus here when the inline panel closes. */
export const PROMPTS_BUTTON_ID = "ws-prompts-btn";

const MAX_HEIGHT = 200;

const finePointer = () => typeof window !== "undefined" && !!window.matchMedia?.("(pointer: fine)").matches;

/**
 * Message box. Enter sends, Shift+Enter adds a line, Esc stops a run that is going on. The focus
 * ring is drawn on the box (`:focus-within`), the textarea grows with its text, and the box takes
 * the focus back when a session opens or a run ends (on touch screens it never pops the keyboard).
 */
export const Composer = memo(function Composer({
  draftKey = null,
  value: valueProp,
  onChange: onChangeProp,
  onSend,
  onQueue,
  onBranchSend,
  onStop,
  running,
  waitingPrompt = false,
  disabled,
  placeholder,
  modelLabel,
  routing,
  cloudMasked = false,
  localOnly,
  privacySummary,
  onOpenPrivacy,
  focusKey,
  voice,
  thinking,
  webSearch,
  attachments,
  knowledge,
  queue,
  onMcpPrompt,
  onOpenPrompts,
  promptsOpen = false,
  slashPrompts,
  onSelectSlashPrompt,
  simple,
}: {
  /** Key into the external draft store (`drafts.ts`). Ignored when controlled via `value`. */
  draftKey?: string | null;
  value?: string;
  onChange?: (v: string) => void;
  onSend: (text: string) => void;
  /** Enqueues the current draft in the session's FIFO queue while a run is active. */
  onQueue?: (text: string) => void;
  /** Sends the current draft in a new linked child branch without stopping an active run. */
  onBranchSend?: (text: string) => void;
  onStop: () => void;
  running: boolean;
  /** Active run is paused on an open interactive prompt (`aiw.question` or `aiw.secret_request`): composer stays unlocked. */
  waitingPrompt?: boolean;
  /** No session to write to. */
  disabled: boolean;
  placeholder: string;
  /** `runtime · model` of the session, shown under the box. */
  modelLabel?: string;
  /** Whether the active runtime runs locally, can escalate via hybrid routing, or runs in the cloud. */
  routing?: "local" | "hybrid" | "cloud";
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
  /** Per-chat web search toggle (`auto` | `on` | `off`), disabled when global search.provider is off. */
  webSearch?: {
    value: WebSearchMode;
    onChange: (mode: WebSearchMode) => void;
    disabled?: boolean;
    disabledReason?: string;
  };
  /** Files for the message: chosen with the paperclip, dropped on the box or pasted. Without it the box takes text only. */
  attachments?: {
    items: PendingFile[];
    onAdd: (files: File[], opts?: { pasted?: boolean }) => void;
    onRemove: (key: string) => void;
  };
  /** Knowledge Base collections (and inline `#url` webpages) attached via the folder button or `#` in the textarea. */
  knowledge?: {
    collections: KbCollection[];
    selected: KbCollection[];
    onToggle: (collection: KbCollection) => void;
    onRemove: (collectionId: string) => void;
    onAttachUrl?: (url: string) => Promise<void> | void;
    attachingUrl?: boolean;
    onManage?: () => void;
    pickerOpen?: boolean;
    onPickerOpenChange?: (open: boolean) => void;
  };
  /** Docked per-session FIFO queue tray shown directly above the composer box when items are queued. */
  queue?: Omit<QueuedMessagesTrayProps, "fallbackRef">;
  /** Opens the «Prompt MCP» picker (developer mode, when a connected server has prompts). */
  onMcpPrompt?: () => void;
  /** Opens the saved Prompt Library drawer/panel. */
  onOpenPrompts?: () => void;
  /** Whether the Prompt Library drawer/panel is currently open. */
  promptsOpen?: boolean;
  /** Saved + MCP prompt items available for `/` slash-command autocomplete. */
  slashPrompts?: SlashPromptItem[];
  /** Called when the user picks a slash-command suggestion. */
  onSelectSlashPrompt?: (item: SlashPromptItem, range: SlashTrigger) => void;
  /** Simple interface: dictation is a labelled button, not a bare icon. */
  simple?: boolean;
}) {
  const controlled = valueProp !== undefined;
  const [draftValue, setDraftValue] = useDraft(controlled ? null : draftKey);
  const value = controlled ? valueProp : draftValue;
  const onChange = useCallback(
    (v: string) => {
      if (controlled) onChangeProp?.(v);
      else setDraftValue(v);
    },
    [controlled, onChangeProp, setDraftValue],
  );
  const ref = useRef<HTMLTextAreaElement>(null);
  const root = useRef<HTMLDivElement>(null);
  const kbPopoverRef = useRef<HTMLDivElement>(null);
  const kbBtnRef = useRef<HTMLButtonElement>(null);
  const kbListRef = useRef<HTMLUListElement>(null);
  const kbManageRef = useRef<HTMLButtonElement>(null);
  const kbDoneRef = useRef<HTMLButtonElement>(null);
  const kbOpenerRef = useRef<"button" | "hash" | "external" | null>(null);
  const wasKbOpen = useRef(false);
  const hintId = useId();
  const kbPopoverId = useId();
  const kbListboxId = useId();
  const slashListboxId = useId();
  const wasRunning = useRef(false);
  const picker = useRef<HTMLInputElement>(null);
  const [dragging, setDragging] = useState(false);
  const [cursor, setCursor] = useState(value.length);
  const [dismissedAt, setDismissedAt] = useState<number | null>(null);
  const [activeSlashIndex, setActiveSlashIndex] = useState(0);
  const [localKbOpen, setLocalKbOpen] = useState(false);
  const [hashMatch, setHashMatch] = useState<HashMatch | null>(null);
  const [kbActiveIndex, setKbActiveIndex] = useState(0);
  const { listRef: kbChipsListRef, markRemoved: markKbChipRemoved } = useListRemovalFocus<HTMLUListElement>(
    knowledge?.selected.length ?? 0,
    {
      selector: "[data-chip-remove]",
      onFallback: () => ref.current?.focus({ preventScroll: true }),
    },
  );

  const slashTrigger = useMemo(() => {
    if (disabled || !slashPrompts || slashPrompts.length === 0 || !onSelectSlashPrompt) return null;
    return detectSlashCommand(value, cursor);
  }, [disabled, slashPrompts, onSelectSlashPrompt, value, cursor]);

  const filteredSlash = useMemo(() => {
    if (!slashTrigger || !slashPrompts) return [];
    const q = slashTrigger.query.toLowerCase();
    // A built-in command acts instead of inserting text: offer it only when the start of its name is typed, so that
    // Enter after an ordinary «/word» (or a lone «/») still sends the message.
    if (!q) return slashPrompts.filter((item) => item.kind !== "builtin").slice(0, 8);
    return slashPrompts
      .filter((item) => {
        if (item.kind === "builtin") return item.slug.startsWith(q);
        if (
          item.slug.toLowerCase().includes(q) ||
          item.title.toLowerCase().includes(q) ||
          item.description.toLowerCase().includes(q)
        ) {
          return true;
        }
        return item.kind === "saved" && item.prompt.tags.some((tag) => tag.toLowerCase().includes(q));
      })
      .slice(0, 8);
  }, [slashTrigger, slashPrompts]);

  const slashOpen = !!slashTrigger && dismissedAt !== slashTrigger.start && filteredSlash.length > 0;
  const clampedSlashIndex = filteredSlash.length > 0 ? Math.min(activeSlashIndex, filteredSlash.length - 1) : -1;
  const isSlashCombobox = slashOpen && !!slashTrigger && !!onSelectSlashPrompt;
  const activeSlashOptionId =
    isSlashCombobox && clampedSlashIndex >= 0 ? slashOptionId(slashListboxId, clampedSlashIndex) : undefined;

  useEffect(() => {
    setActiveSlashIndex(0);
  }, [slashTrigger?.query, filteredSlash.length]);

  useEffect(() => {
    if (!slashTrigger) setDismissedAt(null);
  }, [slashTrigger]);

  const syncCursor = () => {
    const el = ref.current;
    if (el) setCursor(el.selectionStart ?? el.value.length);
  };

  const kbOpen = !!knowledge && !disabled && (knowledge.pickerOpen ?? localKbOpen);
  const setKbOpen = (open: boolean) => {
    if (!open) {
      setHashMatch(null);
      kbOpenerRef.current = null;
    }
    setLocalKbOpen(open);
    knowledge?.onPickerOpenChange?.(open);
  };

  const closeKb = (returnFocus: "opener" | "textarea" | "none" = "none") => {
    const opener = kbOpenerRef.current;
    setKbOpen(false);
    if (returnFocus === "opener") {
      if (opener === "button") kbBtnRef.current?.focus({ preventScroll: true });
      else ref.current?.focus({ preventScroll: true });
    } else if (returnFocus === "textarea") {
      ref.current?.focus({ preventScroll: true });
    }
  };

  const hashUrl = useMemo(
    () => (hashMatch && knowledge?.onAttachUrl ? extractHashUrl(hashMatch.query) : null),
    [hashMatch, knowledge?.onAttachUrl],
  );

  const filteredCollections = useMemo(() => {
    const all = knowledge?.collections ?? [];
    const q = hashMatch?.query.trim().toLowerCase() ?? "";
    if (!q) return all;
    return all.filter((c) => c.name.toLowerCase().includes(q) || (c.description ?? "").toLowerCase().includes(q));
  }, [knowledge?.collections, hashMatch]);

  const urlOffset = hashUrl ? 1 : 0;
  const totalKbOptions = urlOffset + filteredCollections.length;
  const clampedActiveIndex = totalKbOptions > 0 ? Math.min(kbActiveIndex, totalKbOptions - 1) : -1;
  const activeOptionId = clampedActiveIndex >= 0 ? `${kbListboxId}-opt-${clampedActiveIndex}` : undefined;
  const isHashCombobox = kbOpen && hashMatch !== null;
  const kbDialogOpenRef = useRef(false);
  useLayoutEffect(() => {
    kbDialogOpenRef.current = kbOpen && !isHashCombobox;
  }, [kbOpen, isHashCombobox]);
  const isCombobox = isSlashCombobox || isHashCombobox;
  const comboboxControls = isSlashCombobox
    ? slashListboxId
    : isHashCombobox
      ? totalKbOptions > 0
        ? kbListboxId
        : kbPopoverId
      : undefined;
  const comboboxActiveDescendant = isSlashCombobox ? activeSlashOptionId : isHashCombobox ? activeOptionId : undefined;

  useEffect(() => {
    setKbActiveIndex(0);
  }, [kbOpen, hashMatch?.query]);

  useEffect(() => {
    if (kbOpen && !wasKbOpen.current) {
      if (kbOpenerRef.current === null) {
        kbOpenerRef.current = "external";
      }
      if (kbOpenerRef.current !== "hash") {
        if (totalKbOptions > 0) kbListRef.current?.focus({ preventScroll: true });
        else (kbManageRef.current ?? kbDoneRef.current)?.focus({ preventScroll: true });
      }
    }
    wasKbOpen.current = kbOpen;
  }, [kbOpen, totalKbOptions]);

  useEffect(() => {
    if (!kbOpen && !slashOpen) return;
    const onPointerDown = (e: MouseEvent) => {
      if (!root.current?.contains(e.target as Node)) {
        if (kbOpen) setKbOpen(false);
        if (slashOpen && slashTrigger) setDismissedAt(slashTrigger.start);
      }
    };
    document.addEventListener("mousedown", onPointerDown);
    return () => document.removeEventListener("mousedown", onPointerDown);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [kbOpen, slashOpen, slashTrigger?.start]);

  const chooseCollection = (col: KbCollection) => {
    if (!knowledge) return;
    if (hashMatch) {
      const nextValue = stripHashToken(value, hashMatch.start, hashMatch.end);
      onChange(nextValue);
      if (!knowledge.selected.some((s) => s.id === col.id)) {
        knowledge.onToggle(col);
      }
      closeKb("textarea");
    } else {
      knowledge.onToggle(col);
    }
  };

  const chooseHashUrl = (url: string) => {
    if (!knowledge?.onAttachUrl) return;
    if (hashMatch) {
      const nextValue = stripHashToken(value, hashMatch.start, hashMatch.end);
      onChange(nextValue);
    }
    closeKb("textarea");
    void knowledge.onAttachUrl(url);
  };

  const activateKbIndex = (index: number) => {
    if (hashUrl && index === 0) {
      chooseHashUrl(hashUrl);
      return;
    }
    const col = filteredCollections[index - urlOffset];
    if (col) chooseCollection(col);
  };

  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${Math.min(el.scrollHeight, MAX_HEIGHT)}px`;
  }, [value]);

  useEffect(() => {
    if (!disabled && !kbDialogOpenRef.current && finePointer()) ref.current?.focus({ preventScroll: true });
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
  const canQueue = !disabled && running && !waitingPrompt && !!onQueue && hasPayload;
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
      className={`ws-composer${simple ? " is-simple" : ""}${waitingPrompt ? " is-prompt" : ""}${dragging ? " is-dragging" : ""}`}
      ref={root}
      onDragOver={onDragOver}
      onDragLeave={(e) => {
        if (!e.currentTarget.contains(e.relatedTarget as Node | null)) setDragging(false);
      }}
      onDrop={onDrop}
    >
      {attachments && (
        <PendingAttachments items={attachments.items} onRemove={attachments.onRemove} fallbackRef={ref} />
      )}
      {knowledge && knowledge.selected.length > 0 && (
        <ul ref={kbChipsListRef} className="ws-kb-chips" aria-label={t("chat.raccolte_selezionate")}>
          {knowledge.selected.map((col, idx) => (
            <li key={col.id} className="ws-kb-chip">
              <span className="ws-kb-chip-label">{`# ${col.name}`}</span>
              <IconButton
                icon="close"
                size={12}
                className="ws-kb-chip-remove"
                data-chip-remove=""
                aria-label={t("chat.rimuovi_raccolta", { name: col.name })}
                onClick={() => {
                  markKbChipRemoved(idx);
                  knowledge.onRemove(col.id);
                }}
              />
            </li>
          ))}
        </ul>
      )}
      {voice && voice.convo !== "off" && (
        <VoiceBar
          convo={voice.convo}
          level={voice.level}
          waiting={voice.waitingApproval}
          backend={voice.status?.backend}
          onStop={voice.stopConvo}
        />
      )}
      {queue && queue.items.length > 0 && <QueuedMessagesTray {...queue} fallbackRef={ref} />}
      <div
        className="ws-composer-anchor"
        onBlur={(e) => {
          if (!kbOpen && !slashOpen) return;
          const next = e.relatedTarget as Node | null;
          const insidePopover = !!next && !!kbPopoverRef.current?.contains(next);
          if (isHashCombobox) {
            if (!insidePopover && next !== ref.current) {
              setKbOpen(false);
            }
          } else if (!insidePopover) {
            if (kbOpen) setKbOpen(false);
            if (slashOpen && slashTrigger) setDismissedAt(slashTrigger.start);
          }
        }}
      >
        {slashOpen && slashTrigger && onSelectSlashPrompt && (
          <SlashCommandPopover
            listboxId={slashListboxId}
            items={filteredSlash}
            activeIndex={clampedSlashIndex}
            onHover={setActiveSlashIndex}
            onSelect={(item) => {
              onSelectSlashPrompt(item, slashTrigger);
              setDismissedAt(null);
            }}
          />
        )}
        <div className="ws-composer-box">
          {attachments && (
            <>
              <input
                ref={picker}
                type="file"
                multiple
                hidden
                tabIndex={-1}
                aria-hidden="true"
                onChange={(e) => {
                  attachments.onAdd(Array.from(e.target.files ?? []));
                  e.target.value = ""; // the same file can be chosen again
                }}
              />
              <IconButton
                icon="paperclip"
                className="ws-attach"
                aria-label={t("chat.allega_un_file_o_un")}
                title={t("chat.allega_un_file_o_un_2")}
                disabled={disabled}
                onClick={() => picker.current?.click()}
              />
            </>
          )}
          {knowledge && (
            <IconButton
              ref={kbBtnRef}
              icon="folder"
              className={`ws-attach ws-knowledge-btn${kbOpen || knowledge.selected.length > 0 ? " is-on" : ""}`}
              aria-label={t("chat.allega_conoscenza")}
              title={t("chat.allega_conoscenza_hint")}
              aria-haspopup="dialog"
              aria-expanded={kbOpen}
              aria-controls={kbOpen ? kbPopoverId : undefined}
              disabled={disabled}
              onMouseDown={(e) => {
                if (kbOpen) e.preventDefault();
              }}
              onClick={() => {
                if (kbOpen) {
                  setKbOpen(false);
                } else {
                  kbOpenerRef.current = "button";
                  setHashMatch(null);
                  setKbOpen(true);
                }
              }}
              onKeyDown={(e) => {
                if (!kbOpen) return;
                if (e.key === "Escape") {
                  e.preventDefault();
                  closeKb("opener");
                  return;
                }
                if (totalKbOptions === 0) return;
                if (e.key === "ArrowDown") {
                  e.preventDefault();
                  setKbActiveIndex((i) => (i + 1) % totalKbOptions);
                  kbListRef.current?.focus({ preventScroll: true });
                } else if (e.key === "ArrowUp") {
                  e.preventDefault();
                  setKbActiveIndex((i) => (i - 1 + totalKbOptions) % totalKbOptions);
                  kbListRef.current?.focus({ preventScroll: true });
                } else if (e.key === "Home") {
                  e.preventDefault();
                  setKbActiveIndex(0);
                  kbListRef.current?.focus({ preventScroll: true });
                } else if (e.key === "End") {
                  e.preventDefault();
                  setKbActiveIndex(totalKbOptions - 1);
                  kbListRef.current?.focus({ preventScroll: true });
                }
              }}
            />
          )}
          {onOpenPrompts && (
            <Button
              id={PROMPTS_BUTTON_ID}
              variant="default"
              size="sm"
              icon="book"
              className={`ws-prompts-btn${promptsOpen ? " is-on" : ""}`}
              aria-expanded={promptsOpen}
              aria-controls={promptsOpen ? PROMPTS_PANEL_ID : undefined}
              title={t("chat.prompts_button_hint")}
              disabled={disabled}
              onClick={onOpenPrompts}
            >
              <span className="ws-prompts-btn-label">{t("chat.prompts_button")}</span>
            </Button>
          )}
          {onMcpPrompt && (
            <IconButton
              icon="plug"
              aria-label={t("chat.prompt_mcp")}
              title={t("chat.inserisci_un_prompt_di_un")}
              disabled={disabled}
              onClick={onMcpPrompt}
            />
          )}
          {webSearch &&
            (() => {
              const effectiveMode = webSearch.disabled ? "off" : webSearch.value;
              const searchDisabled = disabled || webSearch.disabled === true;
              const isOn = !webSearch.disabled && webSearch.value === "on";
              const isOff = !webSearch.disabled && webSearch.value === "off";
              const title = webSearch.disabled
                ? (webSearch.disabledReason ?? t("chat.ricerca_web_disabilitata"))
                : isOn
                  ? t("chat.ricerca_web_attiva")
                  : isOff
                    ? t("chat.ricerca_web_spenta")
                    : t("chat.ricerca_web_auto");
              return (
                <IconButton
                  icon="globe"
                  className={`ws-attach ws-web-search-btn${isOn ? " is-on" : ""}${isOff ? " is-off" : ""}`}
                  aria-label={`${t("chat.ricerca_web")}: ${WEB_SEARCH_LABEL[effectiveMode]}`}
                  title={title}
                  disabled={searchDisabled}
                  onClick={() => webSearch.onChange(webSearch.value === "on" ? "auto" : "on")}
                />
              );
            })()}
          <textarea
            ref={ref}
            id="composer"
            role={isCombobox ? "combobox" : undefined}
            aria-autocomplete={isCombobox ? "list" : undefined}
            aria-expanded={isCombobox ? true : undefined}
            aria-controls={comboboxControls}
            aria-activedescendant={comboboxActiveDescendant}
            aria-label={t("chat.messaggio")}
            aria-describedby={hintId}
            rows={1}
            placeholder={placeholder}
            value={value}
            disabled={disabled}
            onChange={(e) => {
              const next = e.target.value;
              const nextCursor = e.target.selectionStart ?? next.length;
              onChange(next);
              setCursor(nextCursor);
              setDismissedAt(null);
              if (knowledge) {
                const match = activeHashQuery(next, nextCursor);
                if (match) {
                  kbOpenerRef.current = "hash";
                  setHashMatch(match);
                  setKbOpen(true);
                } else if (hashMatch) {
                  setKbOpen(false);
                }
              }
            }}
            onClick={syncCursor}
            onKeyUp={syncCursor}
            onSelect={syncCursor}
            onPaste={onPaste}
            onKeyDown={(e) => {
              if (e.nativeEvent.isComposing) return;
              if (slashOpen && slashTrigger && onSelectSlashPrompt) {
                if (e.key === "ArrowDown") {
                  e.preventDefault();
                  setActiveSlashIndex((i) => (i + 1) % filteredSlash.length);
                  return;
                }
                if (e.key === "ArrowUp") {
                  e.preventDefault();
                  setActiveSlashIndex((i) => (i - 1 + filteredSlash.length) % filteredSlash.length);
                  return;
                }
                if ((e.key === "Enter" || e.key === "Tab") && !e.shiftKey && !e.ctrlKey && !e.metaKey && !e.altKey) {
                  e.preventDefault();
                  const chosen = filteredSlash[clampedSlashIndex] ?? filteredSlash[0];
                  if (chosen) {
                    onSelectSlashPrompt(chosen, slashTrigger);
                    setDismissedAt(null);
                  }
                  return;
                }
                if (e.key === "Escape") {
                  e.preventDefault();
                  setDismissedAt(slashTrigger.start);
                  return;
                }
              }
              if (kbOpen) {
                if (e.key === "Escape") {
                  e.preventDefault();
                  closeKb("opener");
                  return;
                }
                if (isHashCombobox) {
                  if (e.key === "ArrowDown" && totalKbOptions > 0) {
                    e.preventDefault();
                    setKbActiveIndex((i) => (i + 1) % totalKbOptions);
                    return;
                  }
                  if (e.key === "ArrowUp" && totalKbOptions > 0) {
                    e.preventDefault();
                    setKbActiveIndex((i) => (i - 1 + totalKbOptions) % totalKbOptions);
                    return;
                  }
                  if (
                    (e.key === "Enter" || e.key === "Tab") &&
                    !e.shiftKey &&
                    !e.ctrlKey &&
                    !e.metaKey &&
                    !e.altKey &&
                    totalKbOptions > 0
                  ) {
                    e.preventDefault();
                    activateKbIndex(clampedActiveIndex);
                    return;
                  }
                }
              }
              if (e.key === "Enter" && (e.ctrlKey || e.metaKey) && !e.shiftKey && !e.altKey) {
                if (canBranchSend) {
                  e.preventDefault();
                  if (kbOpen) setKbOpen(false);
                  onBranchSend?.(value);
                }
              } else if (e.key === "Enter" && !e.shiftKey && !e.ctrlKey && !e.metaKey && !e.altKey) {
                e.preventDefault();
                if (canSend) {
                  if (kbOpen) setKbOpen(false);
                  onSend(value);
                } else if (canQueue) {
                  if (kbOpen) setKbOpen(false);
                  onQueue?.(value);
                }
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
                  variant="default"
                  icon={voice.dictation === "busy" ? "more" : "mic"}
                  className={`ws-mic ws-mic-labelled ${voice.dictation}`}
                  aria-pressed={voice.dictation === "rec"}
                  title={
                    !voice.available ? t("chat.voce_non_disponibile", { p: voice.status?.detail ?? "" }) : undefined
                  }
                  disabled={disabled || voice.dictation === "busy" || converse}
                  style={voice.dictation === "rec" ? ({ "--mic-level": voice.level } as CSSProperties) : undefined}
                  onClick={voice.toggleDictation}
                >
                  {voice.dictation === "busy"
                    ? t("chat.trascrivo")
                    : voice.dictation === "rec"
                      ? t("chat.dettatura_ferma")
                      : t("chat.dettatura_detta")}
                </Button>
              ) : (
                <IconButton
                  icon={voice.dictation === "busy" ? "more" : "mic"}
                  className={`ws-mic ${voice.dictation}`}
                  aria-label={
                    voice.dictation === "busy"
                      ? t("chat.trascrivo")
                      : voice.dictation === "rec"
                        ? t("chat.ferma_la_dettatura")
                        : t("chat.detta_il_messaggio")
                  }
                  aria-pressed={voice.dictation === "rec"}
                  title={
                    !voice.available
                      ? t("chat.voce_non_disponibile", { p: voice.status?.detail ?? "" })
                      : voice.dictation === "busy"
                        ? t("chat.trascrivo")
                        : voice.dictation === "rec"
                          ? t("chat.ferma_la_dettatura")
                          : t("chat.detta", { p: voice.status?.backend ?? "trascrizione locale" })
                  }
                  disabled={disabled || voice.dictation === "busy" || converse}
                  style={voice.dictation === "rec" ? ({ "--mic-level": voice.level } as CSSProperties) : undefined}
                  onClick={voice.toggleDictation}
                />
              )}
              {!simple && (
                <IconButton
                  icon="wave"
                  className={`ws-talk ${converse ? "on" : ""}`}
                  aria-label={converse ? t("chat.termina_la_conversazione_a_voce") : t("chat.conversazione_a_voce")}
                  aria-pressed={converse}
                  title={
                    converse
                      ? t("chat.termina_la_conversazione_a_voce_2")
                      : !voice.available
                        ? t("chat.voce_non_disponibile", { p: voice.status?.detail ?? "" })
                        : voice.hasSession === false || (!voice.canConvo && !running)
                          ? t("chat.apri_o_crea_una_sessione")
                          : t("chat.conversazione_a_voce_parli_l")
                  }
                  disabled={disabled || voice.dictation !== "off" || (!converse && !voice.canConvo)}
                  onClick={voice.toggleConvo}
                />
              )}
            </>
          )}
          {onBranchSend && running && !waitingPrompt && (
            <Button
              variant="default"
              icon="branch"
              className="ws-branch-send"
              onClick={() => onBranchSend(value)}
              disabled={!canBranchSend}
              aria-keyshortcuts="Control+Enter Meta+Enter"
              title={t("chat.chiedi_in_nuovo_branch")}
            >
              <span className="ws-branch-send-label">{t("chat.chiedi_in_nuovo_branch")}</span>
            </Button>
          )}
          {running && (
            <Button variant="danger" icon="stop" onClick={onStop} aria-keyshortcuts="Escape">
              {t("chat.ferma")}
            </Button>
          )}
          {running && !waitingPrompt && onQueue && (
            <Button
              variant="primary"
              icon="send"
              className="ws-queue-send"
              onClick={() => onQueue(value)}
              disabled={!canQueue}
            >
              {t("chat.accoda")}
            </Button>
          )}
          {(!running || waitingPrompt) && (
            <Button variant="primary" icon="send" onClick={() => onSend(value)} disabled={!canSend}>
              {t("chat.invia")}
            </Button>
          )}
        </div>
        {kbOpen && knowledge && (
          <div
            ref={kbPopoverRef}
            id={kbPopoverId}
            className="ws-kb-popover"
            role="dialog"
            aria-label={t("chat.scegli_raccolta")}
            onKeyDown={(e) => {
              if (e.key === "Escape") {
                e.preventDefault();
                closeKb("opener");
                return;
              }
              if (e.target === kbManageRef.current || e.target === kbDoneRef.current || totalKbOptions === 0) return;
              if (e.key === "ArrowDown") {
                e.preventDefault();
                setKbActiveIndex((i) => (i + 1) % totalKbOptions);
              } else if (e.key === "ArrowUp") {
                e.preventDefault();
                setKbActiveIndex((i) => (i - 1 + totalKbOptions) % totalKbOptions);
              } else if (e.key === "Home") {
                e.preventDefault();
                setKbActiveIndex(0);
              } else if (e.key === "End") {
                e.preventDefault();
                setKbActiveIndex(totalKbOptions - 1);
              } else if (e.key === "Enter" || e.key === " ") {
                e.preventDefault();
                activateKbIndex(clampedActiveIndex);
              }
            }}
          >
            <div
              role="status"
              aria-live="polite"
              className={totalKbOptions === 0 ? "ws-kb-popover-empty muted text-xs" : "sr-only"}
            >
              {totalKbOptions === 0 ? t("chat.nessuna_raccolta_trovata") : ""}
            </div>
            {totalKbOptions > 0 && (
              <ul
                ref={kbListRef}
                id={kbListboxId}
                className="ws-kb-popover-list"
                role="listbox"
                aria-label={t("chat.scegli_raccolta")}
                aria-multiselectable="true"
                tabIndex={0}
                aria-activedescendant={!hashMatch ? activeOptionId : undefined}
              >
                {hashUrl && (
                  <li
                    key="__hash_url__"
                    id={`${kbListboxId}-opt-0`}
                    role="option"
                    aria-selected={false}
                    className={`ws-kb-popover-item ws-kb-popover-url${clampedActiveIndex === 0 ? " is-active" : ""}`}
                    onMouseDown={(e) => e.preventDefault()}
                    onMouseEnter={() => setKbActiveIndex(0)}
                    onClick={() => chooseHashUrl(hashUrl)}
                  >
                    <Icon name="globe" size={14} className="ws-kb-popover-icon" />
                    <span className="ws-kb-popover-url-body">
                      <span className="ws-kb-popover-name">
                        {knowledge.attachingUrl ? t("chat.recupero_pagina_web") : t("chat.allega_pagina_web")}
                      </span>
                      <span className="ws-kb-popover-url-href faint text-xs">{hashUrl}</span>
                    </span>
                  </li>
                )}
                {filteredCollections.map((col, idx) => {
                  const optIdx = idx + urlOffset;
                  const isSelected = knowledge.selected.some((s) => s.id === col.id);
                  return (
                    <li
                      key={col.id}
                      id={`${kbListboxId}-opt-${optIdx}`}
                      role="option"
                      aria-selected={isSelected}
                      className={`ws-kb-popover-item${optIdx === clampedActiveIndex ? " is-active" : ""}${isSelected ? " is-selected" : ""}`}
                      onMouseDown={(e) => e.preventDefault()}
                      onMouseEnter={() => setKbActiveIndex(optIdx)}
                      onClick={() => chooseCollection(col)}
                    >
                      <span className="ws-kb-popover-name">{`# ${col.name}`}</span>
                      <span className="faint text-xs">{t("documents.n_documents", { n: col.documents })}</span>
                      {isSelected && <Icon name="check" size={14} className="ws-kb-popover-check" />}
                    </li>
                  );
                })}
              </ul>
            )}
            {(knowledge.onManage || !hashMatch) && (
              <div className="ws-kb-popover-foot">
                {knowledge.onManage && (
                  <button
                    ref={kbManageRef}
                    type="button"
                    className="ws-kb-popover-manage"
                    onClick={() => {
                      setKbOpen(false);
                      knowledge.onManage?.();
                    }}
                  >
                    <Icon name="folder" size={14} />
                    <span>{t("chat.gestisci_documenti")}</span>
                  </button>
                )}
                {!hashMatch && (
                  <Button
                    ref={kbDoneRef}
                    variant="primary"
                    size="sm"
                    className="ws-kb-popover-done"
                    onClick={() => closeKb("opener")}
                  >
                    {t("chat.fatto")}
                  </Button>
                )}
              </div>
            )}
          </div>
        )}
      </div>
      <div className="ws-composer-meta">
        {thinking && !simple && (
          <label className="ws-think" title={THINKING_HINT[thinking.value]}>
            <span>{tr("chat.ragionamento_2")}</span>
            <Select
              aria-label={t("chat.ragionamento")}
              value={thinking.value}
              onChange={(e) => isThinkingMode(e.target.value) && thinking.onChange(e.target.value)}
            >
              {THINKING_MODES.map((m) => (
                <option key={m} value={m}>
                  {THINKING_LABEL[m]}
                </option>
              ))}
            </Select>
          </label>
        )}
        {webSearch && !simple && (
          <label
            className="ws-think"
            title={
              webSearch.disabled
                ? (webSearch.disabledReason ?? t("chat.ricerca_web_disabilitata"))
                : WEB_SEARCH_HINT[webSearch.value]
            }
          >
            <span>{tr("chat.ricerca_web_2")}</span>
            <Select
              aria-label={t("chat.opz_ricerca_web")}
              value={webSearch.disabled ? "off" : webSearch.value}
              disabled={disabled || webSearch.disabled === true}
              onChange={(e) => isWebSearchMode(e.target.value) && webSearch.onChange(e.target.value)}
            >
              {WEB_SEARCH_MODES.map((m) => (
                <option key={m} value={m}>
                  {WEB_SEARCH_LABEL[m]}
                </option>
              ))}
            </Select>
          </label>
        )}
        {!simple && (routing || modelLabel) && (
          <span className="ws-composer-route">
            {routing && (
              <Pill
                tone={routing === "cloud" ? "warn" : routing === "hybrid" ? "neutral" : "ok"}
                className="ws-composer-badge"
                title={t(
                  routing === "cloud"
                    ? cloudMasked
                      ? "chat.badge_cloud_masked_hint"
                      : "chat.badge_cloud_hint"
                    : routing === "hybrid"
                      ? "chat.badge_ibrido_hint"
                      : "chat.badge_locale_hint",
                )}
              >
                {routing === "cloud" && cloudMasked && <Icon name="shield" size={12} />}
                {t(
                  routing === "cloud"
                    ? cloudMasked
                      ? "chat.badge_cloud_masked"
                      : "chat.badge_cloud"
                    : routing === "hybrid"
                      ? "chat.badge_ibrido"
                      : "chat.badge_locale",
                )}
              </Pill>
            )}
            {modelLabel && (
              <span className="mono ws-composer-model" title={t("chat.runtime_e_modello_della_sessione")}>
                {modelLabel}
              </span>
            )}
          </span>
        )}
        {simple &&
          (localOnly !== undefined || privacySummary) &&
          (onOpenPrivacy ? (
            <button type="button" className="ws-composer-privacy" aria-haspopup="dialog" onClick={onOpenPrivacy}>
              {localOnly
                ? t("settings.privacy_solo_locale_attivo")
                : (privacySummary ?? t("settings.privacy_solo_locale_spento"))}
            </button>
          ) : (
            <span className="ws-composer-privacy">
              {localOnly
                ? t("settings.privacy_solo_locale_attivo")
                : (privacySummary ?? t("settings.privacy_solo_locale_spento"))}
            </span>
          ))}
        <span id={hintId} className={simple ? "sr-only" : "ws-composer-hint"}>
          {running ? (
            !waitingPrompt && onQueue ? (
              onBranchSend ? (
                <>
                  {trNode("chat.risposta_in_corso_coda_branch", {
                    kbd: <kbd>{tr("chat.invio")}</kbd>,
                    kbd2: <kbd>{tr("chat.ctrl")}</kbd>,
                    kbd3: <kbd>{tr("chat.invio")}</kbd>,
                    kbd4: <kbd>{tr("chat.esc")}</kbd>,
                  })}
                </>
              ) : (
                <>
                  {trNode("chat.risposta_in_corso_coda", {
                    kbd: <kbd>{tr("chat.invio")}</kbd>,
                    kbd2: <kbd>{tr("chat.esc")}</kbd>,
                  })}
                </>
              )
            ) : !waitingPrompt && onBranchSend ? (
              <>
                {trNode("chat.risposta_in_corso_branch", {
                  kbd: <kbd>{tr("chat.esc")}</kbd>,
                  kbd2: <kbd>{tr("chat.ctrl")}</kbd>,
                  kbd3: <kbd>{tr("chat.invio")}</kbd>,
                })}
              </>
            ) : (
              <>{trNode("chat.risposta_in_corso_per_fermarla", { kbd: <kbd>{tr("chat.esc")}</kbd> })}</>
            )
          ) : (
            <>
              {trNode("chat.per_inviare_per_andare_a", {
                kbd: <kbd>{tr("chat.invio")}</kbd>,
                kbd2: <kbd>{tr("chat.maiusc")}</kbd>,
                kbd3: <kbd>{tr("chat.invio")}</kbd>,
              })}
            </>
          )}
        </span>
      </div>
    </div>
  );
});
