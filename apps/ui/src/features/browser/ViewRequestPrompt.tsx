import { lazy, Suspense } from "react";
import { ErrorBoundary } from "../../app/shell/ErrorBoundary";
import { useSystem } from "../../shared/query/system";
import { useViewRequests } from "./viewRequests";

const ViewRequestPromptContent = lazy(() =>
  import("./ViewRequestPromptContent").then((m) => ({ default: m.ViewRequestPromptContent })),
);

/**
 * On the computer: a paired phone asks to look at the browser of the agent. Nothing is shown to it until the person says yes here;
 * the yes is for ten minutes, for that phone, and shows images only. While a phone looks, a bar says so with «Basta».
 * Not asked on a screen that talks to another computer (that is the phone), and silent when this engine has no such request.
 */
export function ViewRequestPrompt() {
  const { data: system } = useSystem();
  const asking = system !== undefined && system.mode !== "daemon";
  const q = useViewRequests(asking);
  const first = q.data?.requests[0];
  const viewers = q.data?.viewers ?? [];
  if (!first && viewers.length === 0) return null;
  return (
    <ErrorBoundary fallback={null}>
      <Suspense fallback={null}>
        <ViewRequestPromptContent first={first} viewers={viewers} />
      </Suspense>
    </ErrorBoundary>
  );
}
