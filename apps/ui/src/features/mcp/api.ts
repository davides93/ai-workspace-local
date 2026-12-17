import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useApi } from "../../shared/api/context";
import type { McpElicitationAnswer } from "../../shared/api/types";
import { t } from "../../shared/i18n";
import { toast } from "../../shared/lib/toast";
import { qk } from "../../shared/query/keys";
import { useWorkspaceEventsConnected } from "../../shared/query/workspaceEvents";

const ELICITATION_POLL_MS = 2_500;

/** The prompts of the connected MCP servers (only asked when `enabled`: developer mode). */
export function useMcpPrompts(enabled: boolean) {
  const api = useApi();
  return useQuery({ queryKey: qk.mcpPrompts(), queryFn: () => api.mcpPrompts(), enabled, staleTime: 30_000 });
}

/** Questions that MCP servers asked the person during a run. */
export function useMcpElicitations() {
  const api = useApi();
  const live = useWorkspaceEventsConnected();
  return useQuery({
    queryKey: qk.mcpElicitations(),
    queryFn: () => api.mcpElicitations(),
    refetchInterval: live ? false : ELICITATION_POLL_MS,
  });
}

export function useRespondMcpElicitation() {
  const api = useApi();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (v: { id: string; answer: McpElicitationAnswer }) => api.respondMcpElicitation(v.id, v.answer),
    onError: (e) => toast(e instanceof Error ? e.message : t("mcp.risposta_non_inviata"), "crit"),
    onSettled: () => void qc.invalidateQueries({ queryKey: qk.mcpElicitations() }),
  });
}
