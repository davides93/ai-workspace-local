import { type QueryClient, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useState } from "react";
import { useApi, useOptionalApi } from "../api/context";
import type { KillResult } from "../api/types";
import { t } from "../i18n";
import { isUnauthorized } from "../lib/errors";
import { toast } from "../lib/toast";
import { qk } from "./keys";
import { useWorkspaceEventsConnected } from "./workspaceEvents";
/** Polling interval of the system snapshot (device, version, pairing code, peers). */
export const SYSTEM_POLL_MS = 15_000;
/** Polling interval of the lightweight live RAM/VRAM telemetry endpoint. */
export const TELEMETRY_POLL_MS = 3_000;

function useDocumentVisible(): boolean {
  const [visible, setVisible] = useState(() =>
    typeof document === "undefined" ? true : document.visibilityState !== "hidden",
  );
  useEffect(() => {
    if (typeof document === "undefined") return;
    const onChange = () => setVisible(document.visibilityState !== "hidden");
    document.addEventListener("visibilitychange", onChange);
    return () => document.removeEventListener("visibilitychange", onChange);
  }, []);
  return visible;
}

const wasLostByClient = new WeakMap<QueryClient, boolean>();

function refetchActiveErroredQueries(qc: QueryClient) {
  return qc.refetchQueries({
    type: "active",
    predicate: (query) => query.state.status === "error" && query.state.fetchStatus === "idle",
  });
}

export function useSystem() {
  const api = useOptionalApi();
  const live = useWorkspaceEventsConnected();
  return useQuery({
    queryKey: qk.system(),
    queryFn: () => api!.system(),
    enabled: api !== null,
    refetchInterval: live ? false : SYSTEM_POLL_MS,
  });
}

/**
 * Live host RAM and GPU VRAM telemetry (`GET /api/system/telemetry`).
 * Keeps polling every 3 s even while workspace SSE is connected, and pauses when the tab is hidden
 * or when `enabled` is false (e.g. while offline or waiting for pairing).
 */
export function useSystemTelemetry(options?: { enabled?: boolean }) {
  const api = useOptionalApi();
  const visible = useDocumentVisible();
  const enabled = api !== null && (options?.enabled ?? true);
  return useQuery({
    queryKey: qk.telemetry(),
    queryFn: () => api!.telemetry(),
    enabled,
    refetchInterval: visible ? TELEMETRY_POLL_MS : false,
    refetchIntervalInBackground: false,
  });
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

/** Builds a human-readable summary of the subsystems stopped by `POST /api/kill`. */
export function formatKillSummary(result?: KillResult): string {
  if (!result) return t("lib.kill_switch_attivato_per_run");
  const parts: string[] = [];
  if (result.runs > 0) parts.push(t("lib.kill_count_runs", { n: result.runs }));
  if (result.workflows > 0) parts.push(t("lib.kill_count_workflows", { n: result.workflows }));
  if (result.approvals > 0) parts.push(t("lib.kill_count_approvals", { n: result.approvals }));
  if (result.questions > 0) parts.push(t("lib.kill_count_questions", { n: result.questions }));
  if (result.secret_requests > 0) parts.push(t("lib.kill_count_secret_requests", { n: result.secret_requests }));
  if (result.training > 0) parts.push(t("lib.kill_count_training", { n: result.training }));
  if (result.channels > 0) parts.push(t("lib.kill_count_channels", { n: result.channels }));
  if (result.sidecars > 0) parts.push(t("lib.kill_count_sidecars", { n: result.sidecars }));
  if (result.browser) parts.push(t("lib.kill_count_browser"));
  return parts.length > 0 ? t("lib.kill_summary", { items: parts.join(", ") }) : t("lib.kill_summary_idle");
}

/** Emergency stop: runs, workflows, approvals, prompts, training, channels, proactive automation, sidecars and the controlled browser. */
export function useKill() {
  const api = useApi();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: () => api.kill(),
    onSuccess: (result) => {
      toast(formatKillSummary(result));
      void qc.invalidateQueries({ queryKey: qk.runtimes.all() });
      void qc.invalidateQueries({ queryKey: qk.sessions.all() });
      void qc.invalidateQueries({ queryKey: qk.approvals() });
      void qc.invalidateQueries({ queryKey: qk.training.all() });
      void qc.invalidateQueries({ queryKey: qk.proactive() });
      void qc.invalidateQueries({ queryKey: qk.tasks.all() });
      void qc.invalidateQueries({ queryKey: qk.workflows.runs() });
      void qc.invalidateQueries({ queryKey: qk.channels.all() });
      void qc.invalidateQueries({ queryKey: qk.telemetry() });
      void qc.invalidateQueries({ queryKey: qk.questions() });
      void qc.invalidateQueries({ queryKey: qk.secretRequests() });
      void qc.invalidateQueries({ queryKey: qk.browser() });
    },
    onError: (e) =>
      toast(t("lib.kill_switch_non_riuscito", { error: String(e instanceof Error ? e.message : e) }), "crit"),
  });
}
