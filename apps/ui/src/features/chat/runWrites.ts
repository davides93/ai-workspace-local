import { type Mutation, type QueryClient, useQueryClient } from "@tanstack/react-query";
import { useSyncExternalStore } from "react";
import type { SessionPatchInput } from "../../shared/api/types";

// The server reads who answers, where and with which permissions when a run starts: nothing may start a run of a
// conversation (or copy it) while a change of its approval mode, model profile (which fixes model and runtime) or
// cloud routing, or a reset of them, is still unanswered.

/**
 * Mutation key of the writes that can change what a run of a conversation depends on: `{ id, mode }`, `{ id, profile }`,
 * `{ id, routingMode }` or `{ id, patch }`.
 */
export const RUN_WRITE_KEY = ["session-run-write"] as const;

interface RunWrite {
  id: string;
  patch?: SessionPatchInput;
}

const queues = new WeakMap<QueryClient, Map<string, Promise<unknown>>>();

/**
 * Runs `write` after the earlier writes of the same queue (a conversation), whether they succeed or not: an older save
 * can never land after a newer one or after "Reset to defaults". Other queues are not held back.
 */
export function inSessionOrder<T>(qc: QueryClient, queue: string, write: () => Promise<T>): Promise<T> {
  const tails = queues.get(qc) ?? new Map<string, Promise<unknown>>();
  queues.set(qc, tails);
  const before = tails.get(queue);
  const result = before ? before.then(write) : write();
  const tail: Promise<unknown> = result
    .catch(() => undefined)
    .then(() => {
      if (tails.get(queue) === tail) tails.delete(queue);
    });
  tails.set(queue, tail);
  return result;
}

/** A patch of parameters, prompt or title alone changes nothing of what a run depends on. */
function decidesRun({ patch }: RunWrite): boolean {
  return !patch || patch.mode !== undefined || patch.profile !== undefined || patch.routing_mode !== undefined;
}

function changesRunOf(write: Pick<Mutation, "options" | "state">, sessionId: string): boolean {
  if (write.options.mutationKey?.[0] !== RUN_WRITE_KEY[0]) return false;
  const v = write.state.variables as RunWrite | undefined;
  return v?.id === sessionId && decidesRun(v);
}

/** A start (or a copy) waiting for the writes of a conversation: the failure that stops it is its to report. */
interface Waiter {
  sessionId: string;
  failure?: unknown;
}

const waiters = new WeakMap<QueryClient, Set<Waiter>>();
const claimed = new WeakSet<object>();

/**
 * For a write that failed: `true` when something waiting for it reports `error`, so that the write stays silent and
 * the failure is shown once.
 */
export function claimRunFailure(qc: QueryClient, write: RunWrite, error: unknown): boolean {
  if (!decidesRun(write)) return false;
  let taken = false;
  for (const waiter of waiters.get(qc) ?? []) {
    if (waiter.sessionId !== write.id) continue;
    waiter.failure ??= error;
    if (waiter.failure === error) taken = true;
  }
  if (taken && typeof error === "object" && error) claimed.add(error);
  return taken;
}

/** Whether something that was waiting has taken this failure: whoever else gets it says nothing outside its own place. */
export function isRunFailureClaimed(error: unknown): boolean {
  return typeof error === "object" && !!error && claimed.has(error);
}

/**
 * `null` when no such change of this conversation is unanswered (the caller goes on at once). Otherwise resolves once
 * all of them are saved, including the ones asked for while waiting, and rejects with the error of the first that
 * failed: the caller reports it.
 */
export function openRunWrites(qc: QueryClient, sessionId: string): Promise<void> | null {
  const cache = qc.getMutationCache();
  const watched = new Set(cache.findAll({ status: "pending", predicate: (w) => changesRunOf(w, sessionId) }));
  if (watched.size === 0) return null;
  const first = Math.min(...[...watched].map((w) => w.mutationId));
  const waiting = waiters.get(qc) ?? new Set<Waiter>();
  waiters.set(qc, waiting);
  const waiter: Waiter = { sessionId };
  waiting.add(waiter);
  return new Promise((resolve, reject) => {
    const stop = cache.subscribe(({ mutation }) => {
      if (mutation && mutation.mutationId >= first && changesRunOf(mutation, sessionId)) watched.add(mutation);
      const all = [...watched];
      if (all.some((w) => w.state.status === "pending")) return;
      stop();
      waiting.delete(waiter);
      const failure = waiter.failure ?? all.find((w) => w.state.status === "error")?.state.error;
      if (failure) reject(failure);
      else resolve();
    });
  });
}

/**
 * Call before reading the files of a message: a choice made meanwhile is part of it, even when its save has already
 * failed by the time they are read. The function returned then says `true` and nothing must start; the failed write
 * has reported itself. Saves that had failed before do not count.
 */
export function watchRunFailures(qc: QueryClient, sessionId: string): () => boolean {
  const failed = () => qc.getMutationCache().findAll({ status: "error", predicate: (w) => changesRunOf(w, sessionId) });
  const before = new Set(failed());
  return () => failed().some((w) => !before.has(w));
}

const held = new WeakMap<QueryClient, Set<string>>();
const listeners = new Set<() => void>();
const changed = () => {
  for (const listener of listeners) listener();
};
const subscribe = (listener: () => void) => {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
};

/**
 * Call right before starting a run. `null`: go on now. A promise: go on once it resolves; it rejects when a choice
 * could not be saved, and then nothing must start. `false`: another start of this conversation is already waiting,
 * drop this one.
 */
export function holdStart(qc: QueryClient, sessionId: string): Promise<void> | false | null {
  const starts = held.get(qc) ?? new Set<string>();
  held.set(qc, starts);
  if (starts.has(sessionId)) return false;
  const saving = openRunWrites(qc, sessionId);
  if (!saving) return null;
  starts.add(sessionId);
  changed();
  return saving.finally(() => {
    starts.delete(sessionId);
    changed();
  });
}

/** Whether a start of this conversation is waiting for its choices to be saved. */
export function useStartHeld(sessionId: string | null): boolean {
  const qc = useQueryClient();
  return useSyncExternalStore(subscribe, () => !!sessionId && !!held.get(qc)?.has(sessionId));
}
