import { useQuery } from "@tanstack/react-query";
import { useApi } from "../../shared/api/context";
import { qk } from "../../shared/query/keys";
import { useWorkspaceEventsConnected } from "../../shared/query/workspaceEvents";

const AUDIT_POLL_MS = 5_000;

export function useAudit() {
  const api = useApi();
  const live = useWorkspaceEventsConnected();
  return useQuery({
    queryKey: qk.audit(),
    queryFn: () => api.audit(),
    refetchInterval: live ? false : AUDIT_POLL_MS,
  });
}
