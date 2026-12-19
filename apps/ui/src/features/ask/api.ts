import { useQuery } from "@tanstack/react-query";
import { useApi } from "../../shared/api/context";
import type { Question, SecretRequest } from "../../shared/api/types";
import { isNotFound } from "../../shared/lib/errors";
import { qk } from "../../shared/query/keys";
import { useWorkspaceEventsConnected } from "../../shared/query/workspaceEvents";

const ASK_POLL_MS = 2_500;

/**
 * Questions of the agent waiting for the person. A 404 means this backend does not have the route (yet):
 * cache `null` so fallback polling stops instead of retrying an unsupported route.
 */
export function useQuestions() {
  const api = useApi();
  const live = useWorkspaceEventsConnected();
  return useQuery({
    queryKey: qk.questions(),
    queryFn: (): Promise<Question[] | null> =>
      api.questions().catch((e: unknown) => (isNotFound(e) ? null : Promise.reject(e))),
    refetchInterval: (q) => (live || q.state.data === null ? false : ASK_POLL_MS),
    refetchOnWindowFocus: (q) => q.state.data !== null,
  });
}

/** Requests for a secret waiting for the person: the list never carries a value. */
export function useSecretRequests() {
  const api = useApi();
  const live = useWorkspaceEventsConnected();
  return useQuery({
    queryKey: qk.secretRequests(),
    queryFn: (): Promise<SecretRequest[] | null> =>
      api.secretRequests().catch((e: unknown) => (isNotFound(e) ? null : Promise.reject(e))),
    refetchInterval: (q) => (live || q.state.data === null ? false : ASK_POLL_MS),
    refetchOnWindowFocus: (q) => q.state.data !== null,
  });
}
