import { type Query, type QueryClient, useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useSyncExternalStore } from "react";
import { useApi } from "../api/context";
import type { WorkspaceEvent, WorkspaceTopic } from "../api/types";
import { qk } from "./keys";

let connectedState = false;
const statusListeners = new Set<() => void>();

function setConnectedState(next: boolean) {
  if (connectedState === next) return;
  connectedState = next;
  for (const listener of statusListeners) listener();
}

function subscribeConnected(listener: () => void) {
  statusListeners.add(listener);
  return () => {
    statusListeners.delete(listener);
  };
}

function getConnectedSnapshot(): boolean {
  return connectedState;
}

/** Shared live status of the workspace event stream; hooks disable idle `refetchInterval` while `true`. */
export function useWorkspaceEventsConnected(): boolean {
  return useSyncExternalStore(subscribeConnected, getConnectedSnapshot, () => false);
}

/** Poll of the pages that also show things no event announces (network address, models installed elsewhere). */
export const LIVE_POLL_MS = 60_000;

/** Query keys invalidated for each workspace event topic. */
export const WORKSPACE_TOPIC_KEYS: Record<Exclude<WorkspaceTopic, "*">, readonly (readonly unknown[])[]> = {
  approvals: [qk.approvals()],
  questions: [qk.questions()],
  secret_requests: [qk.secretRequests()],
  mcp_elicitations: [qk.mcpElicitations()],
  browser: [qk.browser()],
  browser_view: [qk.browserView()],
  email_drafts: [qk.emailDrafts.all()],
  channels: [qk.channels.all(), qk.contexts.all()],
  lessons: [qk.lessons.all()],
  system: [qk.system()],
  proposals: [qk.proposals.all(), qk.proactive()],
  tasks: [qk.tasks.all()],
  update: [qk.update()],
  audit: [qk.audit()],
  contexts: [qk.contexts.all()],
  mesh: [qk.mesh()],
  memories: [qk.memories.all()],
  kb: [qk.kb.all()],
  train: [qk.training.jobs()],
};

export function invalidateWorkspaceTopic(qc: QueryClient, topic: WorkspaceTopic) {
  if (topic === "*") {
    invalidateAllWorkspaceTopics(qc);
    return;
  }
  const keys = WORKSPACE_TOPIC_KEYS[topic];
  if (!keys) return;
  for (const queryKey of keys) {
    void qc.invalidateQueries({ queryKey });
  }
}

export function invalidateAllWorkspaceTopics(qc: QueryClient, predicate?: (query: Query) => boolean) {
  for (const keys of Object.values(WORKSPACE_TOPIC_KEYS)) {
    for (const queryKey of keys) {
      void qc.invalidateQueries({ queryKey, predicate });
    }
  }
}

const alreadyLoaded = (query: Query) => query.state.dataUpdatedAt > 0;

/**
 * Mounts a single workspace event stream subscription for the active transport and maps received topics
 * to `queryClient.invalidateQueries`. On reconnect or `topic: "*"` (lagged recovery), invalidates all
 * subscribed workspace query keys once. The first connection does it only for what was read before it:
 * a change made in between was announced to nobody.
 */
export function useWorkspaceEvents(enabled = true): boolean {
  const api = useApi();
  const qc = useQueryClient();
  const connected = useWorkspaceEventsConnected();
  const everConnected = useRef(false);
  const needsResync = useRef(false);

  useEffect(() => {
    if (!enabled || !api.subscribeWorkspaceEvents) {
      setConnectedState(false);
      return;
    }
    everConnected.current = false;
    needsResync.current = false;

    const unsubscribe = api.subscribeWorkspaceEvents(
      (event: WorkspaceEvent) => {
        invalidateWorkspaceTopic(qc, event.topic);
      },
      (isConnected: boolean) => {
        if (isConnected) {
          if (needsResync.current) invalidateAllWorkspaceTopics(qc);
          else if (!everConnected.current) invalidateAllWorkspaceTopics(qc, alreadyLoaded);
          needsResync.current = false;
          everConnected.current = true;
        } else {
          needsResync.current = true;
        }
        setConnectedState(isConnected);
      },
    );

    return () => {
      unsubscribe();
      setConnectedState(false);
    };
  }, [api, qc, enabled]);

  return connected;
}
