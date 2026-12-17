import { useEffect } from "react";
import { type QueryClient, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useApi } from "../api/context";
import { isUnauthorized } from "../lib/errors";
import { toast } from "../lib/toast";
import { qk } from "./keys";
import { useWorkspaceEventsConnected } from "./workspaceEvents";

import { t } from "../i18n";
/** Polling interval of the system snapshot (device, version, pairing code, peers). */
export const SYSTEM_POLL_MS = 15_000;

const wasLostByClient = new WeakMap<QueryClient, boolean>();

function refetchActiveErroredQueries(qc: QueryClient) {
  return qc.refetchQueries({
    type: "active",
    predicate: (query) => query.state.status === "error" && query.state.fetchStatus === "idle",
  });
}

export function useSystem() {
  const api = useApi();
  const live = useWorkspaceEventsConnected();
  return useQuery({ queryKey: qk.system(), queryFn: () => api.system(), refetchInterval: live ? false : SYSTEM_POLL_MS });
}

/**
 * Connection state derived from the system query: a 401 means "pair this device first", any
 * other failure means the workspace is unreachable (the shell shows the connection banner).
 */
export function useConnection() {
  const qc = useQueryClient();
  const q = useSystem();
  const unauthorized = q.isError && isUnauthorized(q.error);
  const lost = q.isError && !unauthorized;

  useEffect(() => {
    const prevLost = wasLostByClient.get(qc) ?? false;
    if (lost) {
      wasLostByClient.set(qc, true);
    } else if (prevLost && q.isSuccess) {
      wasLostByClient.set(qc, false);
      void refetchActiveErroredQueries(qc);
    }
  }, [lost, q.isSuccess, qc]);

  return {
    system: q.data,
    needsPairing: unauthorized,
    lost,
    retry: () => {
      void q.refetch().then((result) => {
        if (!result.isError) {
          wasLostByClient.set(qc, false);
          return refetchActiveErroredQueries(qc);
        }
      });
    },
    retrying: q.isFetching,
  };
}

/** Emergency stop: runs, sidecars started by runs and the controlled browser. */
export function useKill() {
  const api = useApi();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: () => api.kill(),
    onSuccess: () => {
      toast(t("lib.kill_switch_attivato_per_run"));
      void qc.invalidateQueries({ queryKey: qk.runtimes.all() });
      void qc.invalidateQueries({ queryKey: qk.sessions.all() });
      void qc.invalidateQueries({ queryKey: qk.approvals() });
      void qc.invalidateQueries({ queryKey: qk.training.all() });
      void qc.invalidateQueries({ queryKey: qk.proactive() });
      void qc.invalidateQueries({ queryKey: qk.tasks.all() });
      void qc.invalidateQueries({ queryKey: qk.workflows.runs() });
    },
    onError: (e) => toast(t("lib.kill_switch_non_riuscito", { error: String(e instanceof Error ? e.message : e) }), "crit"),
  });
}
