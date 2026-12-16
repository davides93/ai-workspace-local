import type { ProactiveLevel } from "../../shared/api/types";
import { useApproveProposal, useDismissProposal, useProactiveStatus, useProactiveTick, useProposals } from "./api";

/**
 * Shared proactive proposals queries, mutations, and derived status flags used by both `InboxView` and `ProactiveDrawer`.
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
