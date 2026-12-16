import type { ProactiveLevel } from "../../shared/api/types";
import { useApproveProposal, useDismissProposal, useProactiveStatus, useProactiveTick, useProposals } from "./api";

/**
 * Shared proactive inbox data and mutations used by both the full `#/inbox` page and the
 * Simple-mode slide-over drawer. Exposes raw `proposals` and `status` queries so callers keep
 * their exact loading and refresh-button guards.
 */
export function useProactiveProposals() {
  const proposals = useProposals();
  const status = useProactiveStatus();
  const approveMutation = useApproveProposal();
  const dismissMutation = useDismissProposal();
  const tickMutation = useProactiveTick();

  const busyId = approveMutation.isPending
    ? approveMutation.variables?.id
    : dismissMutation.isPending
      ? dismissMutation.variables
      : undefined;
  const level: ProactiveLevel = status.data?.level ?? "off";
  const killed = status.data?.stopped_by_kill_switch === true;

  return {
    proposals,
    status,
    busyId,
    level,
    killed,
    approve: (id: string, instruction?: string) => approveMutation.mutate({ id, instruction }),
    dismiss: (id: string) => dismissMutation.mutate(id),
    tick: () => tickMutation.mutate(),
    isTicking: tickMutation.isPending,
  };
}
