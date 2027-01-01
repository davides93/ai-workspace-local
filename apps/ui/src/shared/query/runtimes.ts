import type { QueryClient } from "@tanstack/react-query";
import type { RuntimeInfo } from "../api/types";
import { qk } from "./keys";

/** For each client: the writes of what decides the masking still open, and how many times it changed or may have. */
const clients = new WeakMap<QueryClient, { open: number; changes: number }>();

function stateOf(qc: QueryClient) {
  let state = clients.get(qc);
  if (!state) {
    state = { open: 0, changes: 0 };
    clients.set(qc, state);
  }
  return state;
}

const unknownMasking = (list: RuntimeInfo[]): RuntimeInfo[] => list.map((r) => ({ ...r, cloud_masking: "unknown" }));

/** What decides the masking has changed: what the cache says is old, and stays unknown even if the next read fails. */
export function maskingChanged(qc: QueryClient) {
  const state = stateOf(qc);
  state.changes += 1;
  qc.setQueryData<RuntimeInfo[]>(qk.runtimes.list(), (list) => list && unknownMasking(list));
  // While a write is open no answer counts: its end asks again.
  if (state.open === 0) void qc.invalidateQueries({ queryKey: qk.runtimes.all() });
}

/** Before a write of what decides the masking: the server applies it before its answer arrives. */
export function openMaskingWrite(qc: QueryClient) {
  stateOf(qc).open += 1;
  maskingChanged(qc);
}

/** After that write, also a failed one: the server may have applied it. */
export function closeMaskingWrite(qc: QueryClient) {
  stateOf(qc).open -= 1;
  maskingChanged(qc);
}

/**
 * Reads the runtimes. Their masking counts only if nothing that decides it was written or changed from the request to the
 * answer: otherwise it is unknown, or, with `repeat`, they are asked for again (a write still open asks by itself).
 */
export async function readRuntimes(qc: QueryClient, read: () => Promise<RuntimeInfo[]>, repeat = true) {
  const state = stateOf(qc);
  for (;;) {
    const before = state.changes;
    const list = await read();
    if (state.open === 0 && state.changes === before) return list;
    if (state.open > 0 || !repeat) return unknownMasking(list);
  }
}
