import type { QueryClient } from "@tanstack/react-query";
import type { RuntimeInfo } from "../api/types";
import { qk } from "./keys";

/** How many times what decides the masking has been written (or found changed), for each client. */
const changes = new WeakMap<QueryClient, number>();

const unknownMasking = (list: RuntimeInfo[]): RuntimeInfo[] => list.map((r) => ({ ...r, cloud_masking: "unknown" }));

/**
 * What decides the masking is being written: until the runtimes are read again, the masking in the cache says nothing, even
 * if that read fails. Call it before the write too: the server applies it before the answer arrives.
 */
export function forgetMasking(qc: QueryClient) {
  changes.set(qc, (changes.get(qc) ?? 0) + 1);
  qc.setQueryData<RuntimeInfo[]>(qk.runtimes.list(), (list) => list && unknownMasking(list));
}

/** After the write: the masking is unknown until the runtimes, asked for again here, arrive. */
export function reloadMasking(qc: QueryClient) {
  forgetMasking(qc);
  void qc.invalidateQueries({ queryKey: qk.runtimes.all() });
}

/** Reads the runtimes. A list asked for before a change and arrived after it does not say the masking of now. */
export async function readRuntimes(qc: QueryClient, read: () => Promise<RuntimeInfo[]>): Promise<RuntimeInfo[]> {
  const before = changes.get(qc);
  const list = await read();
  return changes.get(qc) === before ? list : unknownMasking(list);
}
