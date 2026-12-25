import { lazy, Suspense } from "react";
import { ErrorBoundary } from "../../app/shell/ErrorBoundary";
import { useQuestions, useSecretRequests } from "./api";

const AskCenterBanner = lazy(() => import("./AskCenterBanner").then((m) => ({ default: m.AskCenterBanner })));

/**
 * The questions and the requests for a secret of agents that wait while the person is somewhere else: a banner that leads to
 * the conversation they belong to. The questions of the open conversation are cards in the conversation itself, so they are
 * left out here; the banner never has a field for a secret, only a way to the card that has it.
 */
export function AskCenter() {
  const questions = useQuestions().data;
  const secrets = useSecretRequests().data;
  if (!questions?.length && !secrets?.length) return null;
  return (
    <ErrorBoundary scope="overlay">
      <Suspense fallback={null}>
        <AskCenterBanner questions={questions} secrets={secrets} />
      </Suspense>
    </ErrorBoundary>
  );
}
