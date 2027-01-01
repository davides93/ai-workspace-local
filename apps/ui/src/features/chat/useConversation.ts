import { useQueryClient } from "@tanstack/react-query";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useApi } from "../../shared/api/context";
import {
  type AgEvent,
  type ApprovalRequest,
  type AttachmentUpload,
  CLOUD_NOTICE_MESSAGE,
  type CompareGroup,
  type CompareStats,
  type QueuedMessage,
  type RunState,
  type ThinkingMode,
  type TurnVersionsResponse,
  type WebSearchMode,
} from "../../shared/api/types";
import { t } from "../../shared/i18n";
import { errorMessage, isNotFound } from "../../shared/lib/errors";
import { rememberRun } from "../../shared/lib/runIndex";
import { toast } from "../../shared/lib/toast";
import { qk } from "../../shared/query/keys";
import { useRespondApproval } from "../approvals/api";
import { type A2uiAction, actionText } from "./a2ui";
import { useCancelRun, useStartRun } from "./api";
import { historyToItems } from "./model/history";
import { imagesFor, rememberImage, rememberSessionImages } from "./model/imageCache";
import {
  type ApprovalItem,
  CLOUD_BUDGET_EVENT,
  ESCALATION_EVENT,
  HANDOFF,
  type Item,
  PRIVACY_EVENT,
  type QuestionItem,
  type SecretItem,
  type ToolImage,
} from "./model/items";
import { localAttachments, type PendingFile, toUploads } from "./model/pending";
import { parseImageEvent, reduceBatch, settle } from "./model/reduce";
import { holdStart, watchRunFailures } from "./runWrites";
export type HistoryState = { status: "loading" | "ready" | "error"; error?: unknown; title?: string };
export type StreamStatus = "idle" | "connected" | "reconnecting" | "disconnected";
type ReconcileOutcome = "cleared" | "switched" | "active" | "unreachable" | "stale";

/** Invokes a secondary fetch synchronously so it starts in the same turn, falling back on sync throw or rejection. */
function callSafely<T>(fn: () => Promise<T>, fallback: T): Promise<T> {
  try {
    return Promise.resolve(fn()).catch(() => fallback);
  } catch {
    return Promise.resolve(fallback);
  }
}

/** Settles any unresolved approval items belonging to finished or cancelled compare runs. */
function settleApprovalsForRuns(prev: Item[], runIds: ReadonlySet<string>): Item[] {
  if (runIds.size === 0) return prev;
  let changed = false;
  const next = prev.map((it) => {
    if (it.kind === "approval" && it.resolved === undefined && runIds.has(it.req.run_id)) {
      changed = true;
      return { ...it, resolved: false };
    }
    return it;
  });
  return changed ? next : prev;
}

/** Patches newly loaded screenshots onto matching tool cards in place without touching live stream rows. */
function patchToolImages(prev: Item[], lookup: (toolCallId: string) => ToolImage[] | undefined): Item[] {
  let changed = false;
  const next = prev.map((it) => {
    if (it.kind !== "tool") return it;
    const imgs = lookup(it.id);
    if (!imgs || imgs.length === 0) return it;
    const existing = it.images;
    if (!existing || existing.length === 0) {
      changed = true;
      return { ...it, images: imgs };
    }
    const seen = new Set(existing.map((img) => img.data));
    const additions = imgs.filter((img) => !seen.has(img.data));
    if (additions.length === 0) return it;
    changed = true;
    return { ...it, images: [...existing, ...additions] };
  });
  return changed ? next : prev;
}

/**
 * State of the open conversation: the rows (stored history first, then the live AG-UI events of the
 * run), the run that is going on, its state snapshot, and the actions on it. Opening a session
 * loads its history and re-attaches to a run that is still going; switching session drops the
 * old subscription (the run keeps going on the backend).
 *
 * `onGone` runs when the backend answers 404 for the open session (it was deleted from another client):
 * loading its history, or sending to it. The view then leaves the conversation.
 */
export function useConversation(
  sessionId: string | null,
  opts: {
    onGone?: (
      sessionId: string,
    ) => void /** Reasoning for the next runs of this conversation (the "Ragionamento" selector). */;
    thinking?: ThinkingMode /** Per-chat web search override for the next runs of this conversation. */;
    webSearch?: WebSearchMode /** Sees every event of the open conversation's runs (the Insegna page refreshes what it shows). */;
    onEvent?: (e: AgEvent) => void;
  } = {},
) {
  const api = useApi();
  const qc = useQueryClient();
  const startRun = useStartRun();
  const cancelRun = useCancelRun();
  const respondApproval = useRespondApproval({ silent: true });

  const [items, setItems] = useState<Item[]>([]);
  const [versions, setVersions] = useState<Record<string, TurnVersionsResponse>>({});
  const [compares, setCompares] = useState<CompareGroup[]>([]);
  const [compareResolving, setCompareResolving] = useState<{
    groupId: string;
    candidateId?: string;
    merging?: boolean;
  } | null>(null);
  const [runId, setRunId] = useState<string | null>(null);
  const [streamStatus, setStreamStatus] = useState<StreamStatus>("idle");
  const [runState, setRunState] = useState<RunState>({});
  const [queuedMessages, setQueuedMessages] = useState<QueuedMessage[]>([]);
  const [queueBusyId, setQueueBusyId] = useState<string | null>(null);
  const [history, setHistory] = useState<HistoryState>({ status: "loading" });
  const [readySessionId, setReadySessionId] = useState<string | null>(null);
  const [reloadTick, setReloadTick] = useState(0);
  const unsub = useRef<(() => void) | null>(null);
  const compareUnsubs = useRef<Map<string, () => void>>(new Map());
  const mounted = useRef(true);
  const activeRunRef = useRef<string | null>(null);
  const lastSeqRef = useRef<{ runId: string; seq: number } | null>(null);
  const inFlightReconcile = useRef<{ id: number; key: string; promise: Promise<ReconcileOutcome> } | null>(null);
  const reconcileSeq = useRef(0);
  const attachRef = useRef<
    ((id: string, forSession: string, initialStatus?: StreamStatus, afterSeq?: number) => void) | null
  >(null);
  const queueRef = useRef<AgEvent[]>([]);
  const rafRef = useRef<number | null>(null);
  // The run asked to hand the conversation over: the engine starts the next agent's run once this one is stored.
  const handoffSeen = useRef(false);
  const follow = useRef<((forSession: string) => Promise<void>) | null>(null);
  const queuedMessagesRef = useRef<QueuedMessage[]>([]);
  queuedMessagesRef.current = queuedMessages;
  const followQueuedRef = useRef<((forSession: string) => Promise<void>) | null>(null);
  /** Did the last run followed here end on its own, neither stopped nor failed? Only then the queue goes on by itself. */
  const finishedRef = useRef(false);
  /** The session whose queue `followQueued` is following right now. */
  const followingQueue = useRef<string | null>(null);
  /** Counts the messages added from here: a list of the queue asked for before one of them is out of date. */
  const queueChanges = useRef(0);
  const sendQueuedNowRef = useRef<((itemId: string) => Promise<boolean>) | null>(null);
  const current = useRef(sessionId);
  current.current = sessionId;
  const onGone = useRef(opts.onGone);
  onGone.current = opts.onGone;
  const thinking = useRef(opts.thinking);
  thinking.current = opts.thinking;
  const webSearch = useRef(opts.webSearch);
  webSearch.current = opts.webSearch;
  const onEvent = useRef(opts.onEvent);
  onEvent.current = opts.onEvent;

  const cancelPendingFlush = useCallback(() => {
    if (rafRef.current !== null) {
      cancelAnimationFrame(rafRef.current);
      rafRef.current = null;
    }
    queueRef.current = [];
  }, []);

  const flush = useCallback(() => {
    if (rafRef.current !== null) {
      cancelAnimationFrame(rafRef.current);
      rafRef.current = null;
    }
    const batch = queueRef.current;
    if (batch.length === 0) return;
    queueRef.current = [];
    setItems((prev) => reduceBatch(prev, batch));
  }, []);

  const handle = useCallback(
    (forSession: string, e: AgEvent) => {
      // An event of a subscription that was dropped while it was being delivered.
      if (current.current !== forSession) return;
      onEvent.current?.(e);
      if (e.type === "TEXT_MESSAGE_CONTENT" || e.type === "REASONING_MESSAGE_CONTENT" || e.type === "TOOL_CALL_ARGS") {
        const q = queueRef.current;
        const last = q[q.length - 1];
        if (last && last.type === e.type) {
          if (
            e.type === "TEXT_MESSAGE_CONTENT" &&
            last.type === "TEXT_MESSAGE_CONTENT" &&
            last.messageId === e.messageId
          ) {
            q[q.length - 1] = { ...last, delta: last.delta + e.delta };
          } else if (
            e.type === "REASONING_MESSAGE_CONTENT" &&
            last.type === "REASONING_MESSAGE_CONTENT" &&
            last.messageId === e.messageId
          ) {
            q[q.length - 1] = { ...last, delta: last.delta + e.delta };
          } else if (
            e.type === "TOOL_CALL_ARGS" &&
            last.type === "TOOL_CALL_ARGS" &&
            last.toolCallId === e.toolCallId
          ) {
            q[q.length - 1] = { ...last, delta: last.delta + e.delta };
          } else {
            q.push(e);
          }
        } else {
          q.push(e);
        }
        if (rafRef.current === null) {
          if (typeof requestAnimationFrame === "function") {
            rafRef.current = requestAnimationFrame(() => {
              rafRef.current = null;
              flush();
            });
          } else {
            flush();
          }
        }
        return;
      }
      if (e.type === "RUN_STARTED") rememberRun(e.runId, forSession);
      // A member of a team sends a snapshot with only the shared state: merge, so the plan and usage stay.
      // Avoid reverting an already-resolved concrete runtime back to "auto" on subsequent usage/todo snapshots.
      if (e.type === "STATE_SNAPSHOT") {
        setRunState((prev) => {
          const next = { ...prev, ...e.snapshot };
          if (e.snapshot.runtime === "auto" && prev.runtime && prev.runtime !== "auto") {
            next.runtime = prev.runtime;
            if (prev.model) next.model = prev.model;
          }
          return next;
        });
      }
      if (e.type === "CUSTOM" && (e.name === "aiw.runtime" || e.name === ESCALATION_EVENT)) {
        const v = (e.value ?? {}) as { runtime?: unknown; model?: unknown };
        const runtime = typeof v.runtime === "string" && v.runtime.trim() ? v.runtime.trim() : undefined;
        const model = typeof v.model === "string" && v.model.trim() ? v.model.trim() : undefined;
        if (runtime || model) {
          setRunState((prev) => ({
            ...prev,
            ...(runtime ? { runtime } : {}),
            ...(model ? { model } : {}),
          }));
        }
      }
      if (e.type === "CUSTOM" && e.name === HANDOFF) handoffSeen.current = true;
      if (e.type === "CUSTOM" && e.name === "aiw.image") {
        const img = parseImageEvent(e.value);
        if (img) rememberImage(forSession, img.toolCallId, img.image);
      }
      if (e.type === "RUN_FINISHED" || e.type === "RUN_ERROR") {
        // The run is over: nothing more is expected from it (a carrier that keeps the stream open must not feed a stopped run).
        unsub.current?.();
        unsub.current = null;
        activeRunRef.current = null;
        lastSeqRef.current = null;
        finishedRef.current = e.type === "RUN_FINISHED";
        setRunId(null);
        setStreamStatus("idle");
        void qc.invalidateQueries({ queryKey: qk.sessions.all() });
        void qc.invalidateQueries({ queryKey: qk.approvals() });
        if (e.type === "RUN_FINISHED" && handoffSeen.current) void follow.current?.(forSession);
        else if (e.type === "RUN_FINISHED" && queuedMessagesRef.current.length > 0)
          void followQueuedRef.current?.(forSession);
        else {
          // Refresh persisted message IDs and turn version metadata once the backend finishes persisting,
          // preserving transient live tool-card approval badges on the current items list.
          const queueSeen = queueChanges.current;
          void Promise.all([
            api.messages(forSession).catch(() => null),
            api.sessionVersions(forSession).catch(() => null),
            callSafely(() => api.sessionQueue?.(forSession) ?? Promise.resolve(null), null),
          ]).then(([msgs, vers, q]) => {
            if (current.current !== forSession) return;
            if (msgs) {
              const userIds = msgs.filter((m) => m.role === "user").map((m) => m.id);
              const assistantIds = msgs
                .filter((m) => m.role === "assistant" && m.content.trim().length > 0)
                .map((m) => m.id);
              setItems((prev) => {
                let u = 0;
                let a = 0;
                let changed = false;
                const next = prev.map((it) => {
                  if (it.kind === "user") {
                    const id = userIds[u++];
                    if (id && id !== it.id) {
                      changed = true;
                      return { ...it, id };
                    }
                  } else if (it.kind === "text") {
                    const id = assistantIds[a++];
                    if (id && id !== it.id) {
                      changed = true;
                      return { ...it, id };
                    }
                  }
                  return it;
                });
                return changed ? next : prev;
              });
            }
            if (vers) setVersions(vers);
            if (q && queueSeen === queueChanges.current) setQueuedMessages(q);
          });
        }
      }
      if (
        e.type === "RUN_STARTED" ||
        e.type === "STATE_SNAPSHOT" ||
        e.type === "STEP_STARTED" ||
        e.type === "STEP_FINISHED"
      ) {
        return;
      }
      // Structural or terminal event: flush any buffered deltas synchronously before applying this event.
      if (rafRef.current !== null) {
        cancelAnimationFrame(rafRef.current);
        rafRef.current = null;
      }
      const batch = queueRef.current;
      queueRef.current = [];
      batch.push(e);
      setItems((prev) => reduceBatch(prev, batch));
    },
    [api, qc, flush],
  );

  const runReconcile = useCallback(
    (forSession: string, expectedRunId: string): Promise<ReconcileOutcome> => {
      const key = `${forSession}:${expectedRunId}`;
      if (inFlightReconcile.current?.key === key) return inFlightReconcile.current.promise;
      const reconcileId = ++reconcileSeq.current;
      const promise: Promise<ReconcileOutcome> = (async () => {
        try {
          const live = await api.activeRun(forSession);
          if (!mounted.current || current.current !== forSession || activeRunRef.current !== expectedRunId)
            return "stale";
          if (live === null) {
            flush();
            unsub.current?.();
            unsub.current = null;
            activeRunRef.current = null;
            lastSeqRef.current = null;
            setItems((prev) => settle(prev));
            setRunId(null);
            setStreamStatus("idle");
            void qc.invalidateQueries({ queryKey: qk.sessions.all() });
            void qc.invalidateQueries({ queryKey: qk.approvals() });
            void (async () => {
              try {
                const [msgs, stored, vers, q] = await Promise.all([
                  qc.fetchQuery({
                    queryKey: qk.sessions.messages(forSession),
                    queryFn: () => api.messages(forSession),
                    staleTime: 0,
                  }),
                  Promise.resolve()
                    .then(() => api.sessionImages(forSession))
                    .catch(() => []),
                  Promise.resolve()
                    .then(() => api.sessionVersions(forSession))
                    .catch(() => null),
                  callSafely(() => api.sessionQueue?.(forSession) ?? Promise.resolve(null), null),
                ]);
                if (!mounted.current || current.current !== forSession || activeRunRef.current !== null) return;
                rememberSessionImages(forSession, stored);
                setItems(historyToItems(msgs, { images: imagesFor(forSession) }));
                if (vers) setVersions(vers);
                if (q) setQueuedMessages(q);
              } catch {
                // Keep settled streaming rows visible if the background history refresh fails.
              }
            })();
            return "cleared";
          }
          if (live !== expectedRunId) {
            attachRef.current?.(live, forSession);
            return "switched";
          }
          return "active";
        } catch (e) {
          if (!mounted.current || current.current !== forSession || activeRunRef.current !== expectedRunId)
            return "stale";
          if (isNotFound(e) && onGone.current) {
            onGone.current(forSession);
            return "cleared";
          }
          return "unreachable";
        } finally {
          if (inFlightReconcile.current?.id === reconcileId) inFlightReconcile.current = null;
        }
      })();
      inFlightReconcile.current = { id: reconcileId, key, promise };
      return promise;
    },
    [api, qc, flush],
  );

  const attach = useCallback(
    (id: string, forSession: string, initialStatus: StreamStatus = "connected", afterSeq?: number) => {
      cancelPendingFlush();
      unsub.current?.();
      rememberRun(id, forSession);
      activeRunRef.current = id;
      finishedRef.current = false;
      const resumeAfter = afterSeq !== undefined && afterSeq >= 0 ? afterSeq : undefined;
      lastSeqRef.current = resumeAfter !== undefined ? { runId: id, seq: resumeAfter } : null;
      setRunId(id);
      setStreamStatus(initialStatus);
      unsub.current = api.subscribeRun(id, (e) => handle(forSession, e), {
        ...(resumeAfter !== undefined ? { afterSeq: resumeAfter } : {}),
        onSeq: (seq) => {
          if (!mounted.current || current.current !== forSession || activeRunRef.current !== id) return;
          if (lastSeqRef.current && lastSeqRef.current.runId === id && seq <= lastSeqRef.current.seq) return;
          lastSeqRef.current = { runId: id, seq };
        },
        onStatus: (status) => {
          if (!mounted.current || current.current !== forSession || activeRunRef.current !== id) return;
          if (status === "connected") {
            setStreamStatus("connected");
            return;
          }
          if (status === "reconnecting") {
            setStreamStatus("reconnecting");
            void runReconcile(forSession, id);
            return;
          }
          setStreamStatus("disconnected");
          void runReconcile(forSession, id);
        },
        onError: () => {
          if (!mounted.current || current.current !== forSession || activeRunRef.current !== id) return;
          setStreamStatus("disconnected");
          void runReconcile(forSession, id);
        },
      });
    },
    [api, handle, runReconcile, cancelPendingFlush],
  );
  attachRef.current = attach;

  /** After a handoff: waits for the run of the agent the conversation moved to, and follows it. */
  const followHandoff = useCallback(
    async (forSession: string) => {
      handoffSeen.current = false;
      for (let i = 0; i < 24 && current.current === forSession; i++) {
        await new Promise((r) => setTimeout(r, 250));
        const next = await api.activeRun(forSession).catch(() => null);
        if (current.current !== forSession) return;
        if (next) {
          void qc.invalidateQueries({ queryKey: qk.sessions.all() });
          return attach(next, forSession);
        }
      }
      void qc.invalidateQueries({ queryKey: qk.sessions.all() });
      setReloadTick((n) => n + 1);
    },
    [api, qc, attach],
  );
  follow.current = followHandoff;

  /**
   * After a normal run finishes while queued messages exist: polls briefly for the auto-drained run and attaches.
   * A message that reached the queue just after the server had looked at it starts from here.
   */
  const pollQueued = useCallback(
    async (forSession: string) => {
      for (let i = 0; i < 20 && current.current === forSession; i++) {
        if (i > 0) await new Promise((r) => setTimeout(r, 80));
        if (!mounted.current || current.current !== forSession) return;
        const next = await api.activeRun(forSession).catch(() => null);
        if (!mounted.current || current.current !== forSession) return;
        if (next && next !== activeRunRef.current) {
          const [msgs, q, vers] = await Promise.all([
            api.messages(forSession).catch(() => null),
            callSafely(() => api.sessionQueue?.(forSession) ?? Promise.resolve([]), []),
            api.sessionVersions(forSession).catch(() => null),
          ]);
          if (!mounted.current || current.current !== forSession) return;
          if (msgs) setItems(historyToItems(msgs, { images: imagesFor(forSession) }));
          setQueuedMessages(q);
          if (vers) setVersions(vers);
          void qc.invalidateQueries({ queryKey: qk.sessions.all() });
          return attach(next, forSession);
        }
      }
      const [msgs, q, vers] = await Promise.all([
        api.messages(forSession).catch(() => null),
        callSafely(() => api.sessionQueue?.(forSession) ?? Promise.resolve([]), []),
        api.sessionVersions(forSession).catch(() => null),
      ]);
      if (!mounted.current || current.current !== forSession) return;
      if (msgs) setItems(historyToItems(msgs, { images: imagesFor(forSession) }));
      setQueuedMessages(q);
      if (vers) setVersions(vers);
      void qc.invalidateQueries({ queryKey: qk.sessions.all() });
      const next = q[0];
      if (next && finishedRef.current && activeRunRef.current === null) await sendQueuedNowRef.current?.(next.id);
    },
    [api, qc, attach],
  );
  const followQueued = useCallback(
    async (forSession: string) => {
      // One at a time: a second one would send the same message again.
      if (followingQueue.current === forSession) return;
      followingQueue.current = forSession;
      try {
        await pollQueued(forSession);
      } finally {
        if (followingQueue.current === forSession) followingQueue.current = null;
      }
    },
    [pollQueued],
  );
  followQueuedRef.current = followQueued;

  const clearCompareUnsubs = useCallback(() => {
    for (const stopSub of compareUnsubs.current.values()) stopSub();
    compareUnsubs.current.clear();
  }, []);

  const handleCompareEvent = useCallback(
    (forSession: string, groupId: string, candidateId: string, candidateRunId: string, e: AgEvent) => {
      if (current.current !== forSession) return;
      if (e.type === "CUSTOM") {
        if (e.name === "aiw.approval_request" || e.name === "aiw.approval_resolved") {
          setItems((prev) => reduceBatch(prev, [e]));
          void qc.invalidateQueries({ queryKey: qk.approvals() });
        } else if (
          e.name === PRIVACY_EVENT ||
          e.name === CLOUD_NOTICE_MESSAGE ||
          e.name === ESCALATION_EVENT ||
          e.name === CLOUD_BUDGET_EVENT
        ) {
          setItems((prev) => reduceBatch(prev, [e]));
        } else if (
          e.name === "aiw.runtime" &&
          typeof e.value === "object" &&
          e.value !== null &&
          (e.value as { escalated?: unknown }).escalated === true
        ) {
          setItems((prev) => reduceBatch(prev, [{ type: "CUSTOM", name: CLOUD_NOTICE_MESSAGE, value: e.value }]));
        }
      }
      if (e.type === "RUN_FINISHED" || e.type === "RUN_ERROR") {
        compareUnsubs.current.get(candidateId)?.();
        compareUnsubs.current.delete(candidateId);
        setItems((prev) => settleApprovalsForRuns(prev, new Set([candidateRunId])));
        void qc.invalidateQueries({ queryKey: qk.approvals() });
      }
      setCompares((prev) =>
        prev.map((g) => {
          if (g.id !== groupId) return g;
          let changed = false;
          const candidates = g.candidates.map((c) => {
            if (c.id !== candidateId) return c;
            if (e.type === "TEXT_MESSAGE_CONTENT") {
              changed = true;
              return { ...c, status: "running", content: c.content + e.delta };
            }
            if (e.type === "CUSTOM" && e.name === "aiw.compare_status") {
              const st =
                typeof e.value === "object" && e.value !== null ? (e.value as { status?: unknown }).status : null;
              if (typeof st === "string" && st !== c.status) {
                changed = true;
                return { ...c, status: st };
              }
            }
            if (
              e.type === "CUSTOM" &&
              e.name === "aiw.message_stats" &&
              typeof e.value === "object" &&
              e.value !== null
            ) {
              const v = e.value as Record<string, unknown>;
              const stats: CompareStats = {
                ...(typeof v.prompt_tokens === "number" ? { prompt_tokens: v.prompt_tokens } : {}),
                ...(typeof v.completion_tokens === "number" ? { completion_tokens: v.completion_tokens } : {}),
                ...(typeof v.tokens_per_s === "number" ? { tokens_per_s: v.tokens_per_s } : {}),
                ...(typeof v.ttft_ms === "number" ? { ttft_ms: v.ttft_ms } : {}),
                ...(typeof v.finish_reason === "string" ? { finish_reason: v.finish_reason } : {}),
              };
              changed = true;
              return { ...c, stats: { ...c.stats, ...stats } };
            }
            if (e.type === "RUN_FINISHED") {
              changed = true;
              return { ...c, status: c.status === "cancelled" || c.status === "failed" ? c.status : "succeeded" };
            }
            if (e.type === "RUN_ERROR") {
              changed = true;
              const cancelled = e.code === "cancelled";
              return { ...c, status: cancelled ? "cancelled" : "failed", error: cancelled ? undefined : e.message };
            }
            return c;
          });
          if (!changed) return g;
          const anyActive = candidates.some((c) => c.status === "queued" || c.status === "running");
          const nextStatus = anyActive ? "running" : g.status === "running" ? "completed" : g.status;
          return { ...g, status: nextStatus, candidates };
        }),
      );
    },
    [qc],
  );

  const attachCompareGroup = useCallback(
    (group: CompareGroup, forSession: string) => {
      for (const cand of group.candidates) {
        if (cand.status !== "queued" && cand.status !== "running") continue;
        if (compareUnsubs.current.has(cand.id)) continue;
        rememberRun(cand.run_id, forSession);
        const stopSub = api.subscribeRun(cand.run_id, (e) =>
          handleCompareEvent(forSession, group.id, cand.id, cand.run_id, e),
        );
        compareUnsubs.current.set(cand.id, stopSub);
      }
    },
    [api, handleCompareEvent],
  );

  useEffect(() => {
    handoffSeen.current = false;
    finishedRef.current = false;
    followingQueue.current = null;
    inFlightReconcile.current = null;
    cancelPendingFlush();
    unsub.current?.();
    unsub.current = null;
    clearCompareUnsubs();
    activeRunRef.current = null;
    lastSeqRef.current = null;
    setRunId(null);
    setStreamStatus("idle");
    setRunState({});
    setQueuedMessages([]);
    setQueueBusyId(null);
    setItems([]);
    setVersions({});
    setCompares([]);
    setCompareResolving(null);
    setReadySessionId(null);
    if (!sessionId) {
      setHistory({ status: "ready" });
      return;
    }
    setHistory({ status: "loading" });
    let alive = true;
    // Launch all independent session-open fetches concurrently in the same turn.
    const messagesPromise = qc.fetchQuery({
      queryKey: qk.sessions.messages(sessionId),
      queryFn: () => api.messages(sessionId),
      staleTime: 0,
    });
    // A run may still be going on (started elsewhere, or before switching session): re-attach once messages settle.
    // The screenshots of earlier runs come from the stored run events. An old server, a 404 or a network
    // error only means the cards show no image: it must not stop the conversation from opening.
    const activeRunPromise = callSafely(() => api.activeRun(sessionId), null);
    const imagesPromise = callSafely(() => api.sessionImages(sessionId), []);
    const versionsPromise = callSafely(() => api.sessionVersions(sessionId), {});
    const comparesPromise = callSafely(() => api.sessionCompares(sessionId), []);
    const queuePromise = callSafely(() => api.sessionQueue?.(sessionId) ?? Promise.resolve([]), []);

    void queuePromise.then((storedQueue) => {
      if (!alive || current.current !== sessionId) return;
      setQueuedMessages(storedQueue);
    });

    void versionsPromise.then((storedVersions) => {
      if (!alive || current.current !== sessionId) return;
      setVersions(storedVersions);
    });

    void imagesPromise.then((stored) => {
      if (!alive || current.current !== sessionId) return;
      if (!Array.isArray(stored) || stored.length === 0) return;
      rememberSessionImages(sessionId, stored);
      setItems((prev) => patchToolImages(prev, imagesFor(sessionId)));
    });

    (async () => {
      try {
        const msgs = await messagesPromise;
        if (!alive || current.current !== sessionId) return;
        // The history already holds the prompt of the running turn; the events rebuild the rest.
        setItems(historyToItems(msgs, { images: imagesFor(sessionId) }));
        setReadySessionId(sessionId);
        setHistory({ status: "ready" });
        void activeRunPromise.then((running) => {
          if (!alive || current.current !== sessionId) return;
          if (running && !activeRunRef.current) attach(running, sessionId);
        });
        void comparesPromise.then((stored) => {
          if (!alive || current.current !== sessionId || stored.length === 0) return;
          // A comparison started while this list was loading stays.
          setCompares((prev) => [...stored.filter((g) => !prev.some((p) => p.id === g.id)), ...prev]);
          for (const group of stored) attachCompareGroup(group, sessionId);
        });
      } catch (e) {
        if (!alive || current.current !== sessionId) return;
        alive = false;
        // Deleted from another client: nothing to retry, the view moves away (and says why).
        if (isNotFound(e) && onGone.current) return void onGone.current(sessionId);
        setHistory({ status: "error", error: e });
      }
    })();
    return () => {
      alive = false;
    };
  }, [sessionId, api, qc, attach, attachCompareGroup, clearCompareUnsubs, reloadTick, cancelPendingFlush]);

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      unsub.current?.();
      clearCompareUnsubs();
      cancelPendingFlush();
    };
  }, [cancelPendingFlush, clearCompareUnsubs]);

  const openQuestion = useMemo(() => {
    for (let i = items.length - 1; i >= 0; i--) {
      const it = items[i];
      if (it.kind === "question" && it.outcome === undefined) return it;
    }
    return null;
  }, [items]);
  const openSecret = useMemo(() => {
    for (let i = items.length - 1; i >= 0; i--) {
      const it = items[i];
      if (it.kind === "secret" && it.outcome === undefined) return it;
    }
    return null;
  }, [items]);
  const openPrompt: QuestionItem | SecretItem | null = openQuestion ?? openSecret;

  // The actions below keep a stable identity (rows are memoized) and read the latest state from here.
  const latest = useRef({ sessionId, runId, startRun, cancelRun, respondApproval, attach, openQuestion, openSecret });
  latest.current = { sessionId, runId, startRun, cancelRun, respondApproval, attach, openQuestion, openSecret };

  /**
   * Sends a message, with the files chosen for it. `onRejected` runs when the run could not start
   * (to give the text and the files back). When a run is paused on an open prompt (`aiw.question` or
   * `aiw.secret_request`), answers a free-text-capable question directly or supersedes the paused run
   * (declining the prompt first — never forwarding a secret through chat history).
   */
  const send = useCallback(
    async (text: string, onRejected?: () => void, files: PendingFile[] = [], knowledgeCollections: string[] = []) => {
      const {
        sessionId: sid,
        runId: rid,
        startRun: start,
        attach: join,
        openQuestion: oq,
        openSecret: os,
      } = latest.current;
      if (!sid) return;
      if (rid) {
        if (!oq && !os) return;
        // Free-text answer to an open choice question that accepts «Altro» (no attachments): resume the active run directly.
        if (oq && !os && oq.q.kind === "choice" && oq.q.allow_other && files.length === 0 && text) {
          try {
            await api.answerQuestion(oq.q.id, {
              action: "answer",
              selected: null,
              other: text,
              confirmed: null,
              values: null,
            });
            void qc.invalidateQueries({ queryKey: qk.questions() });
            return;
          } catch (e) {
            onRejected?.();
            return void toast(t("ask.risposta_non_inviata", { error: errorMessage(e) }), "crit");
          }
        }
      }
      let uploads: AttachmentUpload[] = [];
      if (files.length > 0) {
        const choiceFailed = watchRunFailures(qc, sid);
        try {
          uploads = await toUploads(files);
        } catch (e) {
          onRejected?.();
          return void toast(t("chat.non_riesco_a_leggere_gli", { error: errorMessage(e) }), "crit");
        }
        // The conversation changed while the files were read, or a choice made meanwhile could not be saved.
        if (current.current !== sid || choiceFailed()) return void onRejected?.();
      }
      // Last before starting: the approval mode just chosen must be saved, the server reads it now.
      const hold = holdStart(qc, sid);
      if (hold === false) return void onRejected?.();
      if (hold) {
        try {
          await hold;
        } catch (e) {
          onRejected?.();
          return void toast(t("chat.impossibile_avviare_il_run", { error: errorMessage(e) }), "crit");
        }
        if (!mounted.current || current.current !== sid) return void onRejected?.();
      }
      const superseding = !!rid && (!!oq || !!os);
      const tempId = `u-${Date.now()}`;
      setItems((prev) => {
        const base = superseding
          ? settle(
              prev.map((it) => {
                if (oq && it.kind === "question" && it.id === oq.id && it.outcome === undefined)
                  return { ...it, outcome: "declined" as const, answer: null };
                if (os && it.kind === "secret" && it.id === os.id && it.outcome === undefined)
                  return { ...it, outcome: "declined" as const };
                return it;
              }),
            )
          : prev;
        return [
          ...base,
          {
            kind: "user",
            id: tempId,
            text,
            ...(files.length > 0 ? { attachments: localAttachments(files, uploads) } : {}),
          },
        ];
      });
      // The promise, not `onError`: that one is skipped once the page is left or another message is sent, and a
      // refused message would be lost.
      const starting = start.mutateAsync(
        {
          sessionId: sid,
          input: text,
          thinking: thinking.current,
          webSearch: webSearch.current,
          ...(uploads.length > 0 ? { attachments: uploads } : {}),
          ...(knowledgeCollections.length > 0 ? { knowledgeCollections } : {}),
        },
        {
          onSuccess: ({ run_id }) => {
            if (superseding) {
              void qc.invalidateQueries({ queryKey: qk.questions() });
              void qc.invalidateQueries({ queryKey: qk.secretRequests() });
            }
            join(run_id, sid);
          },
        },
      );
      void starting.catch((e) => {
        setItems((prev) => prev.filter((i) => !(i.kind === "user" && i.id === tempId)));
        onRejected?.();
        if (isNotFound(e) && mounted.current && onGone.current) return void onGone.current(sid);
        toast(t("chat.impossibile_avviare_il_run", { error: errorMessage(e) }), "crit");
      });
    },
    [api, qc],
  );

  const sendAction = useCallback(
    (a: A2uiAction) => {
      const { sessionId: sid, runId: rid, startRun: start, attach: join } = latest.current;
      if (!sid || rid) return;
      const failed = (e: unknown) => {
        if (isNotFound(e) && onGone.current) return void onGone.current(sid);
        toast(t("chat.impossibile_inviare_l_azione", { error: errorMessage(e) }), "crit");
      };
      const go = () => {
        setItems((prev) => [...prev, { kind: "action", id: `a-${Date.now()}`, name: a.name, context: a.context }]);
        start.mutate(
          { sessionId: sid, input: actionText(a), kind: "a2ui.action", thinking: thinking.current },
          { onSuccess: ({ run_id }) => join(run_id, sid), onError: failed },
        );
      };
      const hold = holdStart(qc, sid);
      if (hold === false) return;
      if (!hold) return go();
      void hold.then(() => {
        if (mounted.current && current.current === sid) go();
      }, failed);
    },
    [qc],
  );

  const stop = useCallback(() => {
    const { sessionId: sid, runId: rid, cancelRun: cancel } = latest.current;
    if (!rid || !sid) return;
    cancel.mutate(rid, {
      onError: (e) => {
        if (!mounted.current || current.current !== sid || activeRunRef.current !== rid) return;
        const notFound = isNotFound(e);
        void runReconcile(sid, rid).then((outcome) => {
          if (!mounted.current || current.current !== sid) return;
          if (outcome === "unreachable" || (!notFound && outcome === "active")) {
            if (outcome === "unreachable") setStreamStatus("disconnected");
            toast(t("chat.impossibile_fermare_il_run", { error: errorMessage(e) }), "crit");
          }
        });
      },
    });
  }, [runReconcile]);

  const retryStream = useCallback(() => {
    const { sessionId: sid, runId: rid, attach: join } = latest.current;
    if (sid && rid) {
      const afterSeq = lastSeqRef.current?.runId === rid ? lastSeqRef.current.seq : undefined;
      join(rid, sid, "reconnecting", afterSeq);
    } else {
      setReloadTick((n) => n + 1);
    }
  }, []);

  const respond = useCallback((req: ApprovalRequest, decision: "allow" | "deny", remember = false) => {
    latest.current.respondApproval.mutate(
      { request: req, decision, remember },
      {
        onSuccess: () =>
          setItems((prev) =>
            prev.map((i) =>
              i.kind === "approval" && i.req.id === req.id ? { ...i, resolved: decision === "allow" } : i,
            ),
          ),
      },
    );
  }, []);

  const pendingRef = useRef<ApprovalItem[]>([]);
  const pending = useMemo(() => {
    const next = items.filter((i): i is ApprovalItem => i.kind === "approval" && i.resolved === undefined);
    const prev = pendingRef.current;
    if (next.length === prev.length && next.every((item, idx) => item === prev[idx])) return prev;
    pendingRef.current = next;
    return next;
  }, [items]);
  const respondingId = respondApproval.isPending ? (respondApproval.variables?.request.id ?? null) : null;
  const reload = useCallback(() => setReloadTick((n) => n + 1), []);

  /** Attaches to a run already started by `/api/sessions/route` on the currently open session. */
  const attachRouted = useCallback(
    (rid: string, sid: string, text: string, files: PendingFile[] = [], uploads: AttachmentUpload[] = []) => {
      const tempId = `u-${Date.now()}`;
      setItems((prev) => [
        ...prev,
        {
          kind: "user",
          id: tempId,
          text,
          ...(files.length > 0 ? { attachments: localAttachments(files, uploads) } : {}),
        },
      ]);
      latest.current.attach(rid, sid);
    },
    [],
  );

  /** Edits a persisted user message in place, truncates later rows, and streams the replacement reply. */
  const editMessage = useCallback(
    async (messageId: string, content: string): Promise<boolean> => {
      const { sessionId: sid, runId: rid, attach: join } = latest.current;
      if (!sid || rid) return false;
      try {
        const hold = holdStart(qc, sid);
        if (hold === false) return false;
        if (hold) {
          await hold;
          if (!mounted.current || current.current !== sid) return false;
        }
        const { run_id } = await api.editMessage(sid, messageId, content, thinking.current, webSearch.current);
        if (current.current !== sid) return false;
        setItems((prev) => {
          const idx = prev.findIndex((i) => i.kind === "user" && i.id === messageId);
          if (idx < 0) return prev;
          const updated = { ...(prev[idx] as Extract<Item, { kind: "user" }>), text: content };
          return [...prev.slice(0, idx), updated];
        });
        join(run_id, sid);
        return true;
      } catch (e) {
        if (isNotFound(e) && onGone.current) {
          onGone.current(sid);
          return false;
        }
        toast(t("chat.impossibile_modificare_messaggio", { error: errorMessage(e) }), "crit");
        return false;
      }
    },
    [api, qc],
  );

  /** Regenerates an assistant reply in place and streams a new variant. */
  const regenerateMessage = useCallback(
    async (messageId: string): Promise<boolean> => {
      const { sessionId: sid, runId: rid, attach: join } = latest.current;
      if (!sid || rid) return false;
      try {
        const hold = holdStart(qc, sid);
        if (hold === false) return false;
        if (hold) {
          await hold;
          if (!mounted.current || current.current !== sid) return false;
        }
        const { run_id } = await api.regenerateMessage(sid, messageId, thinking.current, webSearch.current);
        if (current.current !== sid) return false;
        setItems((prev) => {
          const idx = prev.findIndex((i) => i.kind === "text" && i.id === messageId);
          if (idx < 0) return prev;
          let anchorIdx = idx;
          for (let i = idx - 1; i >= 0; i--) {
            if (prev[i].kind === "user") {
              anchorIdx = i;
              break;
            }
          }
          return prev.slice(0, anchorIdx + 1);
        });
        join(run_id, sid);
        return true;
      } catch (e) {
        if (isNotFound(e) && onGone.current) {
          onGone.current(sid);
          return false;
        }
        toast(t("chat.impossibile_rigenerare_risposta", { error: errorMessage(e) }), "crit");
        return false;
      }
    },
    [api, qc],
  );

  /** Clears trailing errors/partial output and restarts the last user prompt in place. */
  const retryRun = useCallback(async (): Promise<boolean> => {
    const { sessionId: sid, runId: rid, attach: join } = latest.current;
    if (!sid || rid) return false;
    try {
      const hold = holdStart(qc, sid);
      if (hold === false) return false;
      if (hold) {
        await hold;
        if (!mounted.current || current.current !== sid) return false;
      }
      const { run_id } = await api.retryRun(sid, thinking.current, webSearch.current);
      if (current.current !== sid) return false;
      setItems((prev) => {
        let lastUser = -1;
        for (let i = prev.length - 1; i >= 0; i--) {
          if (prev[i].kind === "user") {
            lastUser = i;
            break;
          }
        }
        return lastUser >= 0 ? prev.slice(0, lastUser + 1) : prev;
      });
      join(run_id, sid);
      return true;
    } catch (e) {
      if (isNotFound(e) && onGone.current) {
        onGone.current(sid);
        return false;
      }
      toast(t("chat.impossibile_riprovare_run", { error: errorMessage(e) }), "crit");
      return false;
    }
  }, [api, qc]);

  /** Switches a turn to a saved version snapshot and reloads the conversation. */
  const switchVersion = useCallback(
    async (messageId: string, versionId: string): Promise<boolean> => {
      const { sessionId: sid, runId: rid } = latest.current;
      if (!sid || rid) return false;
      try {
        await api.activateMessageVersion(sid, messageId, versionId);
        const [msgs, vers] = await Promise.all([api.messages(sid), api.sessionVersions(sid).catch(() => ({}))]);
        if (current.current !== sid) return false;
        setItems(historyToItems(msgs, { images: imagesFor(sid) }));
        setVersions(vers);
        void qc.invalidateQueries({ queryKey: qk.sessions.all() });
        return true;
      } catch (e) {
        toast(t("chat.impossibile_cambiare_versione", { error: errorMessage(e) }), "crit");
        return false;
      }
    },
    [api, qc],
  );

  const compareRunning = useMemo(
    () =>
      compares.some(
        (g) => g.status === "running" || g.candidates.some((c) => c.status === "queued" || c.status === "running"),
      ),
    [compares],
  );
  const comparesRef = useRef(compares);
  comparesRef.current = compares;

  /** Starts a multi-model compare turn across 2 or 3 selected inference profiles. */
  const sendCompare = useCallback(
    async (
      text: string,
      profileIds: string[],
      onRejected?: () => void,
      files: PendingFile[] = [],
      knowledgeCollections: string[] = [],
    ) => {
      const { sessionId: sid, runId: rid } = latest.current;
      if (!sid || rid) return;
      let uploads: AttachmentUpload[] = [];
      if (files.length > 0) {
        try {
          uploads = await toUploads(files);
        } catch (e) {
          onRejected?.();
          return void toast(t("chat.non_riesco_a_leggere_gli", { error: errorMessage(e) }), "crit");
        }
        if (current.current !== sid) return void onRejected?.();
      }
      const tempId = `u-${Date.now()}`;
      setItems((prev) => [
        ...prev,
        {
          kind: "user",
          id: tempId,
          text,
          ...(files.length > 0 ? { attachments: localAttachments(files, uploads) } : {}),
        },
      ]);
      try {
        const group = await api.startCompare(
          sid,
          text,
          profileIds,
          thinking.current,
          uploads.length > 0 ? uploads : undefined,
          knowledgeCollections.length > 0 ? knowledgeCollections : undefined,
          webSearch.current,
        );
        if (current.current !== sid) return;
        setItems((prev) =>
          prev.map((it) => (it.kind === "user" && it.id === tempId ? { ...it, id: group.anchor_message_id } : it)),
        );
        setCompares((prev) => [...prev, group]);
        attachCompareGroup(group, sid);
      } catch (e) {
        setItems((prev) => prev.filter((i) => !(i.kind === "user" && i.id === tempId)));
        onRejected?.();
        if (isNotFound(e) && onGone.current) return void onGone.current(sid);
        toast(t("chat.impossibile_avviare_il_run", { error: errorMessage(e) }), "crit");
      }
    },
    [api, attachCompareGroup],
  );

  const stopCompareCandidate = useCallback(
    (candidateRunId: string) => {
      void api.cancelRun(candidateRunId).catch(() => {});
      setCompares((prev) =>
        prev.map((g) => {
          const hit = g.candidates.some((c) => c.run_id === candidateRunId);
          if (!hit) return g;
          const candidates = g.candidates.map((c) =>
            c.run_id === candidateRunId && (c.status === "queued" || c.status === "running")
              ? { ...c, status: "cancelled" }
              : c,
          );
          const anyActive = candidates.some((c) => c.status === "queued" || c.status === "running");
          return { ...g, status: anyActive ? "running" : "completed", candidates };
        }),
      );
    },
    [api],
  );

  const stopAllCompares = useCallback(() => {
    for (const g of comparesRef.current) {
      for (const c of g.candidates) {
        if (c.status === "queued" || c.status === "running") stopCompareCandidate(c.run_id);
      }
    }
  }, [stopCompareCandidate]);

  const selectCompareCandidate = useCallback(
    async (groupId: string, candidateId: string): Promise<boolean> => {
      const sid = latest.current.sessionId;
      if (!sid) return false;
      setCompareResolving({ groupId, candidateId });
      try {
        const res = await api.selectCompareCandidate(sid, groupId, candidateId);
        if (current.current !== sid) return false;
        const groupRunIds = new Set(res.group.candidates.map((c) => c.run_id));
        for (const c of res.group.candidates) {
          compareUnsubs.current.get(c.id)?.();
          compareUnsubs.current.delete(c.id);
        }
        setCompares((prev) => prev.map((g) => (g.id === groupId ? res.group : g)));
        setItems((prev) => [
          ...settleApprovalsForRuns(prev, groupRunIds),
          { kind: "text", id: res.message.id, text: res.message.content, streaming: false },
        ]);
        setVersions((prev) => ({ ...prev, [res.message.id]: res.versions }));
        void qc.invalidateQueries({ queryKey: qk.sessions.all() });
        void qc.invalidateQueries({ queryKey: qk.approvals() });
        toast(t("chat.confronta_promossa"));
        return true;
      } catch (e) {
        toast(errorMessage(e), "crit");
        return false;
      } finally {
        setCompareResolving((cur) => (cur?.groupId === groupId ? null : cur));
      }
    },
    [api, qc],
  );

  const mergeCompareResponses = useCallback(
    async (groupId: string): Promise<boolean> => {
      const sid = latest.current.sessionId;
      if (!sid) return false;
      setCompareResolving({ groupId, merging: true });
      // Merge runs execute server-side without a dedicated SSE subscription; invalidate approvals
      // while the request is in flight so cloud_escalation confirmations surface immediately.
      void qc.invalidateQueries({ queryKey: qk.approvals() });
      const approvalPoll = setInterval(() => {
        void qc.invalidateQueries({ queryKey: qk.approvals() });
      }, 600);
      try {
        const res = await api.mergeCompareResponses(sid, groupId);
        if (current.current !== sid) return false;
        const groupRunIds = new Set(res.group.candidates.map((c) => c.run_id));
        for (const c of res.group.candidates) {
          compareUnsubs.current.get(c.id)?.();
          compareUnsubs.current.delete(c.id);
        }
        setCompares((prev) => prev.map((g) => (g.id === groupId ? res.group : g)));
        setItems((prev) => [
          ...settleApprovalsForRuns(prev, groupRunIds),
          { kind: "text", id: res.message.id, text: res.message.content, streaming: false },
        ]);
        setVersions((prev) => ({ ...prev, [res.message.id]: res.versions }));
        void qc.invalidateQueries({ queryKey: qk.sessions.all() });
        toast(t("chat.confronta_unita"));
        return true;
      } catch (e) {
        toast(errorMessage(e), "crit");
        return false;
      } finally {
        clearInterval(approvalPoll);
        void qc.invalidateQueries({ queryKey: qk.approvals() });
        setCompareResolving((cur) => (cur?.groupId === groupId ? null : cur));
      }
    },
    [api, qc],
  );

  /** Enqueues a follow-up message in the current session's FIFO queue while a run is active. */
  const enqueue = useCallback(
    async (
      text: string,
      onRejected?: () => void,
      files: PendingFile[] = [],
      knowledgeCollections: string[] = [],
    ): Promise<QueuedMessage | null> => {
      const { sessionId: sid } = latest.current;
      if (!sid || !api.enqueueMessage) {
        onRejected?.();
        return null;
      }
      let uploads: AttachmentUpload[] = [];
      if (files.length > 0) {
        try {
          uploads = await toUploads(files);
        } catch (e) {
          onRejected?.();
          toast(t("chat.non_riesco_a_leggere_gli", { error: errorMessage(e) }), "crit");
          return null;
        }
        if (current.current !== sid) {
          onRejected?.();
          return null;
        }
      }
      try {
        const item = await api.enqueueMessage(sid, {
          input: text,
          thinking: thinking.current,
          web_search: webSearch.current,
          ...(uploads.length > 0 ? { attachments: uploads } : {}),
          ...(knowledgeCollections.length > 0 ? { knowledge_collections: knowledgeCollections } : {}),
        });
        if (!mounted.current || current.current !== sid) return item;
        queueChanges.current++;
        setQueuedMessages((prev) => [...prev.filter((x) => x.id !== item.id), item]);
        // The run ended while the message was on its way: nobody else would start it.
        if (finishedRef.current && activeRunRef.current === null) void followQueuedRef.current?.(sid);
        return item;
      } catch (e) {
        onRejected?.();
        if (isNotFound(e) && mounted.current && onGone.current) {
          onGone.current(sid);
          return null;
        }
        toast(t("chat.coda_errore_accoda", { error: errorMessage(e) }), "crit");
        return null;
      }
    },
    [api],
  );

  /** Updates the text of a queued message in place. */
  const updateQueued = useCallback(
    async (itemId: string, input: string): Promise<boolean> => {
      const { sessionId: sid } = latest.current;
      if (!sid || !api.updateQueuedMessage) return false;
      setQueueBusyId(itemId);
      try {
        const updated = await api.updateQueuedMessage(sid, itemId, { input });
        if (!mounted.current || current.current !== sid) return true;
        setQueuedMessages((prev) => prev.map((x) => (x.id === updated.id ? updated : x)));
        return true;
      } catch (e) {
        if (isNotFound(e) && mounted.current && onGone.current) {
          const refreshed = await callSafely(() => api.sessionQueue?.(sid) ?? Promise.resolve(null), null);
          if (refreshed && current.current === sid) setQueuedMessages(refreshed);
        }
        toast(t("chat.coda_errore_aggiorna", { error: errorMessage(e) }), "crit");
        return false;
      } finally {
        setQueueBusyId((cur) => (cur === itemId ? null : cur));
      }
    },
    [api],
  );

  /** Deletes a queued message from the session's FIFO queue. */
  const deleteQueued = useCallback(
    async (itemId: string): Promise<boolean> => {
      const { sessionId: sid } = latest.current;
      if (!sid || !api.deleteQueuedMessage) return false;
      setQueueBusyId(itemId);
      try {
        await api.deleteQueuedMessage(sid, itemId);
        if (!mounted.current || current.current !== sid) return true;
        setQueuedMessages((prev) => prev.filter((x) => x.id !== itemId));
        return true;
      } catch (e) {
        if (isNotFound(e) && mounted.current) {
          const refreshed = await callSafely(() => api.sessionQueue?.(sid) ?? Promise.resolve(null), null);
          if (refreshed && current.current === sid) setQueuedMessages(refreshed);
        }
        toast(t("chat.coda_errore_elimina", { error: errorMessage(e) }), "crit");
        return false;
      } finally {
        setQueueBusyId((cur) => (cur === itemId ? null : cur));
      }
    },
    [api],
  );

  /** Cancels any active run, pops the selected queued item, and starts it immediately. */
  const sendQueuedNow = useCallback(
    async (itemId: string): Promise<boolean> => {
      const { sessionId: sid, attach: join } = latest.current;
      if (!sid || !api.sendQueuedMessageNow) return false;
      setQueueBusyId(itemId);
      try {
        const { run_id } = await api.sendQueuedMessageNow(sid, itemId);
        if (!mounted.current || current.current !== sid) return true;
        unsub.current?.();
        unsub.current = null;
        const [msgs, q, vers] = await Promise.all([
          api.messages(sid).catch(() => null),
          callSafely(() => api.sessionQueue?.(sid) ?? Promise.resolve([]), []),
          api.sessionVersions(sid).catch(() => null),
        ]);
        if (!mounted.current || current.current !== sid) return true;
        if (msgs) setItems(historyToItems(msgs, { images: imagesFor(sid) }));
        setQueuedMessages(q);
        if (vers) setVersions(vers);
        void qc.invalidateQueries({ queryKey: qk.sessions.all() });
        join(run_id, sid);
        return true;
      } catch (e) {
        if (isNotFound(e) && mounted.current && onGone.current) {
          const refreshed = await callSafely(() => api.sessionQueue?.(sid) ?? Promise.resolve(null), null);
          if (refreshed && current.current === sid) setQueuedMessages(refreshed);
        }
        toast(t("chat.coda_errore_invia_ora", { error: errorMessage(e) }), "crit");
        return false;
      } finally {
        setQueueBusyId((cur) => (cur === itemId ? null : cur));
      }
    },
    [api, qc],
  );

  sendQueuedNowRef.current = sendQueuedNow;

  const effectiveHistory: HistoryState =
    sessionId && history.status === "ready" && readySessionId !== sessionId ? { status: "loading" } : history;

  return {
    items,
    versions,
    compares,
    compareRunning,
    compareResolving,
    queuedMessages,
    queueBusyId,
    runId,
    running: runId !== null,
    streamStatus,
    runState,
    history: effectiveHistory,
    readySessionId,
    pending,
    respondingId,
    openQuestion,
    openSecret,
    openPrompt,
    hasOpenPrompt: openPrompt !== null,
    reload,
    retryStream,
    send,
    enqueue,
    updateQueued,
    deleteQueued,
    sendQueuedNow,
    sendCompare,
    attachRouted,
    sendAction,
    stop,
    stopCompareCandidate,
    stopAllCompares,
    selectCompareCandidate,
    mergeCompareResponses,
    respond,
    editMessage,
    regenerateMessage,
    retryRun,
    switchVersion,
  };
}
