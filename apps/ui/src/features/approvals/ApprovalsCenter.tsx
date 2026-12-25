import { lazy, Suspense, useEffect, useState } from "react";
import { ErrorBoundary } from "../../app/shell/ErrorBoundary";
import { useApprovals } from "./api";

const ApprovalsBanner = lazy(() =>
  import("./components/ApprovalsBanner").then((m) => ({ default: m.ApprovalsBanner })),
);
const ApprovalDrawer = lazy(() => import("./components/ApprovalDrawer").then((m) => ({ default: m.ApprovalDrawer })));

/**
 * Global inbox of pending confirmations (agents, sub-agents and unattended workflows): a banner
 * under the shell header with the count, and the drawer to decide. The banner's live region is
 * always mounted so a new request is announced to screen readers when it appears.
 */
export function ApprovalsCenter() {
  const { data } = useApprovals();
  const items = data ?? [];
  const [open, setOpen] = useState(false);

  // The drawer closes with its last request and does not pop up again for the next one.
  useEffect(() => {
    if (items.length === 0) setOpen(false);
  }, [items.length]);

  return (
    <>
      <div role="status" aria-live="polite" aria-atomic="true">
        {items.length > 0 && (
          <ErrorBoundary scope="overlay">
            <Suspense fallback={null}>
              <ApprovalsBanner items={items} onOpen={() => setOpen(true)} />
            </Suspense>
          </ErrorBoundary>
        )}
      </div>
      {open && items.length > 0 && (
        <ErrorBoundary scope="overlay">
          <Suspense fallback={null}>
            <ApprovalDrawer items={items} onClose={() => setOpen(false)} />
          </Suspense>
        </ErrorBoundary>
      )}
    </>
  );
}
