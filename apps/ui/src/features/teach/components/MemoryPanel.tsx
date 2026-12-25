import { type FocusEvent, type KeyboardEvent, useCallback, useEffect, useRef, useState } from "react";
import { useApi } from "../../../shared/api/context";
import type { Memory } from "../../../shared/api/types";
import { t as tr } from "../../../shared/i18n";
import { downloadFile } from "../../../shared/lib/download";
import { errorMessage } from "../../../shared/lib/errors";
import { useLiveAnnouncement } from "../../../shared/lib/liveStatus";
import { toast } from "../../../shared/lib/toast";
import { useDismissFocus } from "../../../shared/lib/useDismissFocus";
import { useListRemovalFocus } from "../../../shared/lib/useListRemovalFocus";
import {
  Button,
  DecisionDialog,
  EmptyState,
  ErrorState,
  Field,
  Icon,
  IconButton,
  Input,
  LiveStatus,
  Pill,
  SkeletonLines,
} from "../../../shared/ui";
import {
  useApproveMemory,
  useDeleteAllMemories,
  useForgetMemory,
  useMemories,
  useRejectMemory,
  useRestoreMemory,
  useUpdateMemory,
} from "../api";
import { exportFileName, exportJson, splitMemories } from "../model/memories";
import { MemoryItem } from "./MemoryItem";

/** How long "Dimenticato… Annulla" stays on screen (paused while hovered or focused). */
const UNDO_MS = 8000;

interface UndoTimerState {
  timer: ReturnType<typeof setTimeout> | null;
  remaining: number;
  startedAt: number | null;
  paused: boolean;
  hovered: boolean;
  focused: boolean;
}

/**
 * "Cosa so": what the assistant remembers, by kind. Search, edit in place, "Ricorda sempre", forget with undo,
 * the proposals waiting for a yes or no, and the export / delete-all of everything.
 */
export function MemoryPanel() {
  const api = useApi();
  const [search, setSearch] = useState("");
  const [q, setQ] = useState("");
  const [filtered, setFiltered] = useState(false);
  useEffect(() => {
    const t = setTimeout(() => setQ(search.trim()), 250);
    return () => clearTimeout(t);
  }, [search]);
  const memories = useMemories(q ? { q } : {});
  const update = useUpdateMemory();
  const forget = useForgetMemory();
  const restore = useRestoreMemory();
  const approve = useApproveMemory();
  const reject = useRejectMemory();
  const deleteAll = useDeleteAllMemories();
  const [undo, setUndo] = useState<Memory | null>(null);
  const searchInputRef = useRef<HTMLInputElement>(null);
  const undoTimer = useRef<UndoTimerState>({
    timer: null,
    remaining: UNDO_MS,
    startedAt: null,
    paused: false,
    hovered: false,
    focused: false,
  });
  const [confirmAll, setConfirmAll] = useState(false);
  const [exporting, setExporting] = useState(false);

  const clearUndoTimer = useCallback(() => {
    if (undoTimer.current.timer !== null) {
      clearTimeout(undoTimer.current.timer);
      undoTimer.current.timer = null;
    }
    undoTimer.current.startedAt = null;
  }, []);

  const scheduleUndoDismiss = useCallback(() => {
    const entry = undoTimer.current;
    if (entry.remaining <= 0) {
      setUndo(null);
      return;
    }
    entry.startedAt = Date.now();
    entry.timer = setTimeout(() => {
      entry.timer = null;
      entry.startedAt = null;
      setUndo(null);
    }, entry.remaining);
  }, []);

  const pauseUndo = useCallback(() => {
    const entry = undoTimer.current;
    if (entry.paused) return;
    if (entry.timer !== null) {
      clearTimeout(entry.timer);
      entry.timer = null;
    }
    const elapsed = entry.startedAt !== null ? Date.now() - entry.startedAt : 0;
    entry.remaining = Math.max(0, entry.remaining - elapsed);
    entry.startedAt = null;
    entry.paused = true;
  }, []);

  const resumeUndo = useCallback(() => {
    const entry = undoTimer.current;
    if (!entry.paused || entry.hovered || entry.focused) return;
    entry.paused = false;
    scheduleUndoDismiss();
  }, [scheduleUndoDismiss]);

  useEffect(() => () => clearUndoTimer(), [clearUndoTimer]);

  const { proposed, groups, known } = splitMemories(memories.data);
  const searching = q !== "";
  const totalMatches = known + proposed.length;
  const filterStatus = filtered
    ? totalMatches === 0
      ? tr("teach.nessun_ricordo_corrisponde")
      : tr("ui.risultati_trovati", { n: totalMatches })
    : null;
  const live = useLiveAnnouncement(filterStatus, {
    enabled: !memories.isPending && !memories.isFetching && memories.data !== undefined && q === search.trim(),
  });

  const { listRef: knownListRef, markRemoved: markKnownRemoved } = useListRemovalFocus<HTMLDivElement>(known, {
    selector: "[data-memory-forget]",
    onFallback: () => searchInputRef.current?.focus(),
  });

  const focusListOrSearch = useCallback(() => {
    const firstKnown = knownListRef.current?.querySelector<HTMLElement>("[data-memory-forget]");
    if (firstKnown) {
      firstKnown.focus();
      return;
    }
    searchInputRef.current?.focus();
  }, [knownListRef]);

  const { listRef: proposedListRef, markRemoved: markProposedRemoved } = useListRemovalFocus<HTMLUListElement>(
    proposed.length,
    {
      selector: "[data-memory-approve]",
      onFallback: focusListOrSearch,
    },
  );

  const { regionRef: undoBarRef, markDismissed: markUndoDismissed } = useDismissFocus<HTMLDivElement>({
    active: undo !== null,
    onFallback: focusListOrSearch,
  });

  const resetUndoState = useCallback(() => {
    clearUndoTimer();
    undoTimer.current.hovered = false;
    undoTimer.current.focused = false;
    undoTimer.current.paused = false;
    undoTimer.current.remaining = UNDO_MS;
  }, [clearUndoTimer]);

  const onForget = (m: Memory, index: number) => {
    markKnownRemoved(index);
    forget.mutate(m.id);
    clearUndoTimer();
    undoTimer.current.remaining = UNDO_MS;
    undoTimer.current.paused = false;
    setUndo(m);
    if (undoTimer.current.hovered || undoTimer.current.focused) {
      undoTimer.current.paused = true;
    } else {
      scheduleUndoDismiss();
    }
  };
  const onUndo = () => {
    if (!undo) return;
    markUndoDismissed();
    restore.mutate(undo);
    resetUndoState();
    setUndo(null);
  };
  const onDismissUndo = () => {
    markUndoDismissed();
    resetUndoState();
    setUndo(null);
  };
  const onUndoMouseEnter = () => {
    undoTimer.current.hovered = true;
    pauseUndo();
  };
  const onUndoMouseLeave = () => {
    undoTimer.current.hovered = false;
    resumeUndo();
  };
  const onUndoFocus = () => {
    undoTimer.current.focused = true;
    pauseUndo();
  };
  const onUndoBlur = (e: FocusEvent<HTMLDivElement>) => {
    if (!e.currentTarget.contains(e.relatedTarget as Node | null)) {
      undoTimer.current.focused = false;
      resumeUndo();
    }
  };
  const onUndoKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    if (e.key === "Escape") {
      e.stopPropagation();
      onDismissUndo();
    }
  };
  // Export what the assistant knows right now, whatever the search box says.
  const onExport = async () => {
    setExporting(true);
    try {
      const all = await api.memories();
      downloadFile(exportFileName(), exportJson(all));
    } catch (e) {
      toast(tr("teach.non_sono_riuscito_a_esportare", { p: errorMessage(e) }), "crit");
    } finally {
      setExporting(false);
    }
  };
  const busyId = (id: string) =>
    (update.isPending && update.variables?.id === id) ||
    (approve.isPending && approve.variables?.id === id) ||
    (reject.isPending && reject.variables === id);

  let knownIndex = 0;

  return (
    <div className="th-mems">
      <header className="th-mems-head">
        <h2>{tr("teach.cosa_so")}</h2>
        {memories.data && <Pill tone={known ? "info" : "neutral"}>{known}</Pill>}
        <span className="grow" />
        <Button
          size="sm"
          variant="ghost"
          icon="download"
          disabled={exporting || !memories.data?.length}
          onClick={() => void onExport()}
        >
          {tr("teach.esporta")}
        </Button>
        <Button
          size="sm"
          variant="ghost"
          icon="trash"
          disabled={!memories.data?.length}
          onClick={() => setConfirmAll(true)}
        >
          {tr("teach.cancella_tutto")}
        </Button>
      </header>
      <p className="faint text-sm">{tr("teach.resta_tutto_su_questo_dispositivo")}</p>

      <Field label={tr("teach.cerca_tra_i_ricordi")} htmlFor="th-search" className="th-search">
        <Input
          ref={searchInputRef}
          id="th-search"
          type="search"
          placeholder={tr("teach.per_esempio_caffe")}
          value={search}
          onChange={(e) => {
            setFiltered(true);
            setSearch(e.target.value);
          }}
        />
      </Field>
      <LiveStatus message={live.message} />

      {memories.isPending && <SkeletonLines lines={4} />}
      {memories.isError && !memories.data && (
        <ErrorState
          title={tr("teach.non_riesco_a_leggere_i")}
          error={memories.error}
          onRetry={() => void memories.refetch()}
        />
      )}

      {memories.data && proposed.length > 0 && (
        <section className="th-group proposals" aria-label={tr("teach.da_confermare")}>
          <h3>
            <Icon name="alert" size={14} /> {tr("teach.da_confermare")} <Pill tone="warn">{proposed.length}</Pill>
          </h3>
          <ul ref={proposedListRef}>
            {proposed.map((m, idx) => (
              <MemoryItem
                key={m.id}
                memory={m}
                busy={busyId(m.id)}
                onSave={(patch) => update.mutate({ id: m.id, patch })}
                onForget={() => onForget(m, idx)}
                onApprove={() => {
                  markProposedRemoved(idx);
                  approve.mutate(m);
                }}
                onReject={() => {
                  markProposedRemoved(idx);
                  reject.mutate(m.id);
                }}
              />
            ))}
          </ul>
        </section>
      )}

      {memories.data && groups.length > 0 && (
        <div ref={knownListRef}>
          {groups.map((g) => (
            <section key={g.kind} className="th-group" aria-label={g.label}>
              <h3>
                {g.label} <span className="faint text-xs">{g.items.length}</span>
              </h3>
              <ul>
                {g.items.map((m) => {
                  const idx = knownIndex++;
                  return (
                    <MemoryItem
                      key={m.id}
                      memory={m}
                      busy={busyId(m.id)}
                      onSave={(patch) => update.mutate({ id: m.id, patch })}
                      onForget={() => onForget(m, idx)}
                      onApprove={() => approve.mutate(m)}
                      onReject={() => reject.mutate(m.id)}
                    />
                  );
                })}
              </ul>
            </section>
          ))}
        </div>
      )}

      {memories.data &&
        known === 0 &&
        proposed.length === 0 &&
        (searching ? (
          <EmptyState
            icon="search"
            title={tr("teach.nessun_ricordo_corrisponde")}
            description={tr("teach.prova_con_un_altra_parola")}
            action={
              <Button
                onClick={() => {
                  setFiltered(true);
                  setSearch("");
                }}
              >
                {tr("teach.cancella_la_ricerca")}
              </Button>
            }
          />
        ) : (
          <EmptyState
            icon="bulb"
            title={tr("teach.non_so_ancora_nulla")}
            description={tr("teach.racconta_qualcosa_nella_chat_quello")}
          />
        ))}

      {undo && (
        <div
          ref={undoBarRef}
          className="th-undo"
          role="status"
          data-own-keys=""
          onMouseEnter={onUndoMouseEnter}
          onMouseLeave={onUndoMouseLeave}
          onFocus={onUndoFocus}
          onBlur={onUndoBlur}
          onKeyDown={onUndoKeyDown}
        >
          <span>
            {tr("teach.dimenticato", { p: undo.text.length > 48 ? `${undo.text.slice(0, 48)}…` : undo.text })}
          </span>
          <Button size="sm" onClick={onUndo}>
            {tr("teach.annulla")}
          </Button>
          <IconButton icon="close" size={14} aria-label={tr("ui.chiudi")} onClick={onDismissUndo} />
        </div>
      )}

      {confirmAll && (
        <DecisionDialog
          title={tr("teach.cancellare_tutti_i_ricordi")}
          confirmLabel={tr("teach.cancella_tutto")}
          icon="trash"
          pending={deleteAll.isPending}
          error={deleteAll.error}
          onCancel={() => {
            setConfirmAll(false);
            deleteAll.reset();
          }}
          onConfirm={() =>
            deleteAll.mutate(undefined, {
              onSuccess: () => {
                setConfirmAll(false);
                resetUndoState();
                setUndo(null);
              },
            })
          }
        >
          <p>
            {tr("teach.l_assistente_dimentichera_tutto_quello", {
              p: known ? ` (${known} ${known === 1 ? "ricordo" : "ricordi"})` : "",
            })}
          </p>
        </DecisionDialog>
      )}
    </div>
  );
}
