import { useQuery } from "@tanstack/react-query";
import { useApi } from "../../shared/api/context";
import type { BrowserViewRequests } from "../../shared/api/types";
import { errorStatus } from "../../shared/lib/errors";
import { qk } from "../../shared/query/keys";
import { useWorkspaceEventsConnected } from "../../shared/query/workspaceEvents";

/**
 * The computer: who asks to look, and who looks now. `null` when this screen may not know (a phone: 403; an older engine: 404);
 * a screen that talks to another computer does not ask at all.
 */
export function useViewRequests(enabled: boolean) {
  const api = useApi();
  const live = useWorkspaceEventsConnected();
  return useQuery({
    queryKey: [...qk.browserView(), "requests"],
    queryFn: async (): Promise<BrowserViewRequests | null> => {
      try {
        return await api.browserViewRequests();
      } catch (e) {
        const s = errorStatus(e);
        if (s === 403 || s === 404) return null;
        throw e;
      }
    },
    enabled,
    refetchInterval: (q) => (live || q.state.data === null ? false : 4_000),
    retry: false,
  });
}
