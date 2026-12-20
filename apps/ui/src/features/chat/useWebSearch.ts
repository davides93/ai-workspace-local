import { useCallback, useEffect, useState } from "react";
import type { WebSearchMode } from "../../shared/api/types";
import { effectiveWebSearch } from "../../shared/lib/webSearch";
import { getWebSearchChoice, setWebSearchChoice } from "./model/webSearchChoice";

/**
 * Per-chat web search preference: what was chosen here (remembered per session), else automatic;
 * and a setter.
 */
export function useWebSearch(sessionId: string | null): [WebSearchMode, (mode: WebSearchMode) => void] {
  const [chosen, setChosen] = useState<WebSearchMode | undefined>(() => getWebSearchChoice(sessionId));
  useEffect(() => setChosen(getWebSearchChoice(sessionId)), [sessionId]);
  const set = useCallback(
    (mode: WebSearchMode) => {
      setWebSearchChoice(sessionId, mode);
      setChosen(mode);
    },
    [sessionId],
  );
  return [effectiveWebSearch(chosen), set];
}
