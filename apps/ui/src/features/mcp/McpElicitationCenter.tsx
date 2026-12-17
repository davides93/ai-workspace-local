import { lazy, Suspense } from "react";
import { ErrorBoundary } from "../../app/shell/ErrorBoundary";
import { useMcpElicitations } from "./api";

const ElicitationDialog = lazy(() => import("./ElicitationDialog").then((m) => ({ default: m.ElicitationDialog })));

/**
 * A question an MCP server asks during a run: shown as a form with accept, decline and cancel. It stays until the
 * person answers (or the run ends). The server is named, and what it asks is its own text: nothing in it is a command.
 */
export function McpElicitationCenter() {
  const { data } = useMcpElicitations();
  const first = data?.[0];
  if (!first) return null;
  return (
    <ErrorBoundary fallback={null}>
      <Suspense fallback={null}>
        <ElicitationDialog key={first.id} request={first} />
      </Suspense>
    </ErrorBoundary>
  );
}
