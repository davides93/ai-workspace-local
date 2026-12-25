import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import { useApi, useOptionalApi } from "../../shared/api/context";
import type {
  AttachmentUpload,
  BranchSessionInput,
  ChatImportRequest,
  Feedback,
  PolicyMode,
  RoutingMode,
  SavedPrompt,
  SavedPromptCreate,
  SavedPromptPatch,
  Session,
  SessionPatchInput,
  SessionSearchHit,
  SessionsQuery,
  ThinkingMode,
  WebSearchMode,
} from "../../shared/api/types";
import { t } from "../../shared/i18n";
import { errorMessage, ignoreNotFound } from "../../shared/lib/errors";
import { toast } from "../../shared/lib/toast";
import { qk } from "../../shared/query/keys";
import { withoutRating, withRating } from "./model/feedback";
import { claimRunFailure, inSessionOrder, openRunWrites, RUN_WRITE_KEY } from "./runWrites";

export function useSessions(query?: SessionsQuery) {
  const api = useApi();
  return useQuery({
    queryKey: qk.sessions.list(query),
    queryFn: () => api.sessions(query),
    placeholderData: (prev) => prev,
  });
}

export interface UseSessionSearchOptions {
  limit?: number;
  includeArchived?: boolean;
  debounceMs?: number;
  enabled?: boolean;
}

export interface SessionSearchState {
  hits: SessionSearchHit[];
  isLoading: boolean;
  debouncedQuery: string;
}

/**
 * Debounced full-text message search hook backed by `GET /api/sessions/search`.
 * Uses `useOptionalApi()` and an `AbortController` + monotonic request ID so stale responses are
 * dropped and isolated unit tests without `ApiProvider` remain safe.
 */
export function useSessionSearch(query: string, opts: UseSessionSearchOptions = {}): SessionSearchState {
  const api = useOptionalApi();
  const { limit = 20, includeArchived = false, debounceMs = 180, enabled = true } = opts;
  const trimmed = query.trim();
  const [debouncedQuery, setDebouncedQuery] = useState(trimmed);
  const [hits, setHits] = useState<SessionSearchHit[]>([]);
  const [isLoading, setIsLoading] = useState(false);
  const seqRef = useRef(0);

  useEffect(() => {
    if (!enabled || !api || !trimmed) {
      setDebouncedQuery("");
      setHits([]);
      setIsLoading(false);
      return;
    }
    const timer = setTimeout(() => setDebouncedQuery(trimmed), debounceMs);
    return () => clearTimeout(timer);
  }, [trimmed, debounceMs, enabled, api]);

  useEffect(() => {
    if (!enabled || !api || !debouncedQuery) {
      setHits([]);
      setIsLoading(false);
      return;
    }
    const seq = ++seqRef.current;
    const controller = new AbortController();
    setIsLoading(true);
    api
      .searchSessions(
        { q: debouncedQuery, limit, ...(includeArchived ? { include_archived: true } : {}) },
        { signal: controller.signal },
      )
      .then((res) => {
        if (seq !== seqRef.current || controller.signal.aborted) return;
        setHits(res);
        setIsLoading(false);
      })
      .catch(() => {
        if (seq !== seqRef.current || controller.signal.aborted) return;
        setHits([]);
        setIsLoading(false);
      });
    return () => {
      controller.abort();
    };
  }, [api, debouncedQuery, limit, includeArchived, enabled]);

  return { hits, isLoading, debouncedQuery };
}

export function useSession(id: string | null) {
  const api = useApi();
  return useQuery({
    queryKey: qk.sessions.detail(id ?? ""),
    queryFn: () => api.getSession(id!),
    enabled: !!id,
    retry: false,
  });
}

export function useCreateSession() {
  const api = useApi();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (input: { agent_id: string; title?: string; isolation?: "none" | "worktree"; temporary?: boolean }) =>
      api.createSession(input),
    onSuccess: (s) => {
      qc.setQueryData<Session>(qk.sessions.detail(s.id), s);
      if (s.ephemeral) return;
      qc.setQueryData<Session[]>(qk.sessions.list(), (list) => [s, ...(list ?? []).filter((x) => x.id !== s.id)]);
      void qc.invalidateQueries({ queryKey: qk.sessions.all() });
    },
  });
}

export function useSaveSession() {
  const api = useApi();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (id: string) => api.saveSession(id),
    onSuccess: (s) => {
      qc.setQueryData<Session>(qk.sessions.detail(s.id), s);
      qc.setQueryData<Session[]>(qk.sessions.list(), (list) => [s, ...(list ?? []).filter((x) => x.id !== s.id)]);
      void qc.invalidateQueries({ queryKey: qk.sessions.all() });
    },
  });
}

export function useRenameSession() {
  const api = useApi();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (v: { id: string; title: string }) => api.renameSession(v.id, v.title),
    onSuccess: (s) => {
      qc.setQueryData<Session>(qk.sessions.detail(s.id), s);
      // The list shows the new title at once; the refetch confirms it.
      qc.setQueryData<Session[]>(qk.sessions.list(), (list) => list?.map((x) => (x.id === s.id ? { ...x, ...s } : x)));
      void qc.invalidateQueries({ queryKey: qk.sessions.all() });
    },
  });
}

/** Switches the model of an open conversation (`null`: back to the agent's own); the next runs use it. */
export function useSetSessionProfile() {
  const api = useApi();
  const qc = useQueryClient();
  return useMutation({
    mutationKey: RUN_WRITE_KEY,
    mutationFn: (v: { id: string; profile: string | null }) =>
      inSessionOrder(qc, v.id, () => api.setSessionProfile(v.id, v.profile)),
    // A start waiting for this save reports the failure in its own words.
    onError: (error, v) => void claimRunFailure(qc, v, error),
    onSuccess: (s) => {
      qc.setQueryData<Session>(qk.sessions.detail(s.id), s);
      qc.setQueryData<Session[]>(qk.sessions.list(), (list) =>
        list?.map((x) => (x.id === s.id ? { ...x, ...s, profile: s.profile } : x)),
      );
      void qc.invalidateQueries({ queryKey: qk.sessions.all() });
    },
    // Session controls render their own errors: skip the duplicate global toast.
    meta: { handled: true },
  });
}

export function usePinSession() {
  const api = useApi();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (v: { id: string; pinned: boolean }) => api.patchSession(v.id, { pinned: v.pinned }),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: qk.sessions.all() });
    },
  });
}

export function useArchiveSession() {
  const api = useApi();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (v: { id: string; archived: boolean }) => api.patchSession(v.id, { archived: v.archived }),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: qk.sessions.all() });
    },
  });
}

export function useDismissTopicSuggestion() {
  const api = useApi();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (id: string) => api.patchSession(id, { dismiss_topic_suggestion: true }),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: qk.sessions.all() });
    },
  });
}

export function useBranchSession() {
  const api = useApi();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (v: { id: string } & BranchSessionInput) => {
      const branch = () =>
        api.branchSession(v.id, { fork_message_id: v.fork_message_id, title: v.title, mode: v.mode, topic: v.topic });
      // The branch copies mode, model and routing: not before the ones just chosen are saved.
      return openRunWrites(qc, v.id)?.then(branch) ?? branch();
    },
    onSuccess: (s) => {
      qc.setQueryData<Session>(qk.sessions.detail(s.id), s);
      if (s.ephemeral) return;
      qc.setQueryData<Session[]>(qk.sessions.list(), (list) => [s, ...(list ?? []).filter((x) => x.id !== s.id)]);
      void qc.invalidateQueries({ queryKey: qk.sessions.all() });
    },
  });
}

/** Overrides the approval mode of an open conversation (`null`: back to the agent's own); the next runs use it. */
export function useSetSessionMode() {
  const api = useApi();
  const qc = useQueryClient();
  return useMutation({
    mutationKey: RUN_WRITE_KEY,
    mutationFn: (v: { id: string; mode: PolicyMode | null }) =>
      inSessionOrder(qc, v.id, () => api.setSessionMode(v.id, v.mode)),
    // A start waiting for this save reports the failure in its own words.
    onError: (error, v) => void claimRunFailure(qc, v, error),
    onSuccess: (s) => {
      qc.setQueryData<Session>(qk.sessions.detail(s.id), s);
      qc.setQueryData<Session[]>(qk.sessions.list(), (list) =>
        list?.map((x) => (x.id === s.id ? { ...x, ...s, mode: s.mode } : x)),
      );
      void qc.invalidateQueries({ queryKey: qk.sessions.all() });
    },
    // Session controls render their own errors: skip the duplicate global toast.
    meta: { handled: true },
  });
}

/** Sets or clears the hybrid routing override of an open conversation (`null`: inherit the effective mode). */
export function useSetSessionRoutingMode() {
  const api = useApi();
  const qc = useQueryClient();
  return useMutation({
    mutationKey: RUN_WRITE_KEY,
    // A queue of its own: the running answer reads the routing as it goes, a restriction must not wait for other saves.
    mutationFn: (v: { id: string; routingMode: RoutingMode | null }) =>
      inSessionOrder(qc, `${v.id}/routing`, () => api.setSessionRoutingMode(v.id, v.routingMode)),
    // Nothing else shows this failure when no start is waiting for it.
    onError: (error, v) => {
      if (!claimRunFailure(qc, v, error)) toast(errorMessage(error), "crit");
    },
    onSuccess: (s) => {
      qc.setQueryData<Session>(qk.sessions.detail(s.id), s);
      qc.setQueryData<Session[]>(qk.sessions.list(), (list) =>
        list?.map((x) => (x.id === s.id ? { ...x, ...s, routing_mode: s.routing_mode } : x)),
      );
      void qc.invalidateQueries({ queryKey: qk.sessions.all() });
    },
  });
}

/** Updates one or more per-session overrides (profile, mode, inference_overrides, system_prompt) via PATCH /api/sessions/:id. */
export function usePatchSession() {
  const api = useApi();
  const qc = useQueryClient();
  return useMutation({
    mutationKey: RUN_WRITE_KEY,
    mutationFn: (v: { id: string; patch: SessionPatchInput }) =>
      inSessionOrder(qc, v.id, () => api.patchSession(v.id, v.patch)),
    // A start waiting for this save reports the failure in its own words.
    onError: (error, v) => void claimRunFailure(qc, v, error),
    onSuccess: (s) => {
      // Temporary chats are not in the list: their controls read the detail.
      qc.setQueryData<Session>(qk.sessions.detail(s.id), s);
      qc.setQueryData<Session[]>(qk.sessions.list(), (list) => list?.map((x) => (x.id === s.id ? s : x)));
      void qc.invalidateQueries({ queryKey: qk.sessions.all() });
    },
    // Session controls render their own errors: skip the duplicate global toast.
    meta: { handled: true },
  });
}

export function useDeleteSession() {
  const api = useApi();
  const qc = useQueryClient();
  return useMutation({
    // Already deleted from another client (404): the session is gone, which is what was asked.
    mutationFn: (id: string) => ignoreNotFound(api.deleteSession(id)),
    onSuccess: (_r, id) => {
      toast(t("chat.sessione_eliminata"));
      // Out of the list at once, so the view never navigates back to a session that is gone.
      qc.setQueryData<Session[]>(qk.sessions.list(), (list) => list?.filter((x) => x.id !== id));
      void qc.invalidateQueries({ queryKey: qk.sessions.all() });
    },
  });
}

export function useImportSessions() {
  const api = useApi();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (req: ChatImportRequest) => api.importSessions(req),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: qk.sessions.all() });
    },
  });
}

/** The ratings (thumbs up/down) given in a session. */
export function useSessionFeedback(sessionId: string | null) {
  const api = useApi();
  return useQuery({
    queryKey: qk.sessions.feedback(sessionId ?? ""),
    queryFn: () => api.sessionFeedback(sessionId!),
    enabled: !!sessionId,
  });
}

/** Rates (or re-rates) a reply; the list shows it at once, the failure comes back as the usual toast. */
export function useSetFeedback(sessionId: string | null) {
  const api = useApi();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (v: { messageId: string; rating: 1 | -1; note?: string }) =>
      api.setFeedback(sessionId!, v.messageId, v.rating, v.note),
    onSuccess: (f) => qc.setQueryData<Feedback[]>(qk.sessions.feedback(f.session_id), (list) => withRating(list, f)),
  });
}

export function useDeleteFeedback(sessionId: string | null) {
  const api = useApi();
  const qc = useQueryClient();
  return useMutation({
    // Already gone (404 on the message or the session) is what was asked for.
    mutationFn: (messageId: string) => ignoreNotFound(api.deleteFeedback(sessionId!, messageId)),
    onSuccess: (_r, messageId) =>
      qc.setQueryData<Feedback[]>(qk.sessions.feedback(sessionId ?? ""), (list) => withoutRating(list, messageId)),
  });
}

/** Starts a run (a user message or an A2UI action); the caller subscribes to its events. */
export function useStartRun() {
  const api = useApi();
  return useMutation({
    mutationFn: (v: {
      sessionId: string;
      input: string;
      kind?: "a2ui.action";
      thinking?: ThinkingMode;
      attachments?: AttachmentUpload[];
      knowledgeCollections?: string[];
      webSearch?: WebSearchMode;
    }) =>
      v.webSearch !== undefined
        ? api.startRun(
            v.sessionId,
            v.input,
            v.kind,
            v.thinking,
            v.attachments,
            v.knowledgeCollections?.length ? v.knowledgeCollections : undefined,
            v.webSearch,
          )
        : v.knowledgeCollections?.length
          ? api.startRun(v.sessionId, v.input, v.kind, v.thinking, v.attachments, v.knowledgeCollections)
          : api.startRun(v.sessionId, v.input, v.kind, v.thinking, v.attachments),
    // The chat reports the failure itself (with the right wording): skip the generic toast.
    meta: { handled: true },
  });
}

export function useCancelRun() {
  const api = useApi();
  return useMutation({
    mutationFn: (runId: string) => api.cancelRun(runId),
    // `useConversation.stop()` reconciles 404s and surfaces network errors directly.
    meta: { handled: true },
  });
}

/** Which speech-to-text backend voice mode would use here (and why not, when none is available). */
export function useVoiceStatus() {
  const api = useApi();
  return useQuery({ queryKey: qk.voice(), queryFn: () => api.voice() });
}

/** Speech to text of a recorded WAV. The voice flow reports its own failures, with the right wording. */
export function useTranscribe() {
  const api = useApi();
  return useMutation({
    mutationFn: (v: { wav: Blob; language?: string }) => api.transcribe(v.wav, v.language),
    meta: { handled: true },
  });
}

/** Changes of an isolated session; refetched by the panel whenever a run ends. */
export function useWorktree(sessionId: string, enabled: boolean) {
  const api = useApi();
  return useQuery({
    queryKey: qk.sessions.worktree(sessionId),
    queryFn: () => api.worktreeStatus(sessionId),
    enabled,
    staleTime: 0,
  });
}

/** Checkpoints of the runs of a session: what each run changed, so it can be put back. */
export function useCheckpoints(sessionId: string, enabled: boolean) {
  const api = useApi();
  return useQuery({
    queryKey: qk.sessions.checkpoints(sessionId),
    queryFn: () => api.sessionCheckpoints(sessionId),
    enabled,
    staleTime: 0,
  });
}

export function useRewind(sessionId: string) {
  const api = useApi();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (runId: string) => api.rewindRun(runId),
    onSuccess: (r) => {
      toast(
        r.failed.length > 0
          ? t("chat.ripristino_incompleto_file_non_ripristinati", { count: r.failed.length })
          : t("chat.file_ripristinati_eliminati", { restored: r.restored.length, deleted: r.deleted.length }),
      );
      void qc.invalidateQueries({ queryKey: qk.sessions.checkpoints(sessionId) });
      void qc.invalidateQueries({ queryKey: qk.sessions.worktree(sessionId) });
    },
  });
}

export function useWorktreeApply() {
  const api = useApi();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (sessionId: string) => api.worktreeApply(sessionId),
    onSuccess: (st, sessionId) => {
      qc.setQueryData(qk.sessions.worktree(sessionId), st);
      toast(t("chat.modifiche_applicate_al_workspace_non"));
    },
  });
}

export function useWorktreeDiscard() {
  const api = useApi();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (v: { sessionId: string; branch: string }) => api.worktreeDiscard(v.sessionId),
    onSuccess: (_r, v) => {
      toast(t("chat.worktree_eliminato", { branch: v.branch }));
      void qc.invalidateQueries({ queryKey: qk.sessions.all() });
    },
  });
}

/** The bytes of a stored attachment (a thumbnail, a download). Kept for a while: they never change. */
export function useAttachmentData(sessionId: string | undefined, attachmentId: string, enabled: boolean) {
  const api = useApi();
  return useQuery({
    queryKey: qk.sessions.attachment(sessionId ?? "", attachmentId),
    queryFn: () => api.getAttachment(sessionId!, attachmentId),
    enabled: enabled && !!sessionId,
    staleTime: Infinity,
    gcTime: 10 * 60_000,
    retry: false,
  });
}

export function useSavedPrompts() {
  const api = useApi();
  return useQuery({
    queryKey: qk.prompts(),
    queryFn: () => api.prompts(),
  });
}

export function useCreatePrompt() {
  const api = useApi();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (input: SavedPromptCreate) => api.createPrompt(input),
    onSuccess: (created) => {
      qc.setQueryData<SavedPrompt[]>(qk.prompts(), (list) => [
        created,
        ...(list ?? []).filter((p) => p.id !== created.id),
      ]);
      void qc.invalidateQueries({ queryKey: qk.prompts() });
    },
  });
}

export function useUpdatePrompt() {
  const api = useApi();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: ({ id, patch }: { id: string; patch: SavedPromptPatch }) => api.updatePrompt(id, patch),
    onSuccess: (updated) => {
      qc.setQueryData<SavedPrompt[]>(qk.prompts(), (list) => list?.map((p) => (p.id === updated.id ? updated : p)));
      void qc.invalidateQueries({ queryKey: qk.prompts() });
    },
  });
}

export function useDeletePrompt() {
  const api = useApi();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (id: string) => api.deletePrompt(id),
    onSuccess: (_r, id) => {
      qc.setQueryData<SavedPrompt[]>(qk.prompts(), (list) => list?.filter((p) => p.id !== id));
      void qc.invalidateQueries({ queryKey: qk.prompts() });
    },
  });
}
