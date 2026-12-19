import { useCallback, useMemo, useRef } from "react";
import type { Feedback } from "../../shared/api/types";
import { useDeleteFeedback, useSessionFeedback, useSetFeedback } from "./api";
import { finalAnswerIds, ratingsById } from "./model/feedback";
import type { Item } from "./model/items";

export interface FeedbackController {
  /** Ratings of the open session by message id. */
  ratings: Map<string, Feedback>;
  /** Replies that can be rated. */
  rateable: Set<string>;
  /** A rating is on its way for this message. */
  pendingId: string | null;
  onRate: (messageId: string, rating: 1 | -1, note?: string) => void;
  onClear: (messageId: string) => void;
}

function sameSet(a: Set<string>, b: Set<string>): boolean {
  if (a.size !== b.size) return false;
  for (const v of a) if (!b.has(v)) return false;
  return true;
}

/** Thumbs up/down on the final answers of the open conversation. The callbacks keep their identity (rows are memoized). */
export function useFeedback(sessionId: string | null, items: Item[], running: boolean): FeedbackController {
  const list = useSessionFeedback(sessionId);
  const set = useSetFeedback(sessionId);
  const del = useDeleteFeedback(sessionId);
  const ratings = useMemo(() => ratingsById(list.data), [list.data]);
  const prevRateable = useRef<{ sessionId: string | null; running: boolean; length: number; set: Set<string> }>({
    sessionId: null,
    running: false,
    length: -1,
    set: new Set(),
  });
  const rateable = useMemo(() => {
    const prev = prevRateable.current;
    // While a run is active and only in-place streaming deltas arrive, earlier completed turns cannot change.
    if (running && prev.running && prev.sessionId === sessionId && prev.length === items.length) {
      return prev.set;
    }
    const next = finalAnswerIds(items, running);
    const stable = sameSet(prev.set, next) ? prev.set : next;
    prevRateable.current = { sessionId, running, length: items.length, set: stable };
    return stable;
  }, [sessionId, items, running]);
  const latest = useRef({ set, del });
  latest.current = { set, del };
  const onRate = useCallback(
    (messageId: string, rating: 1 | -1, note?: string) => latest.current.set.mutate({ messageId, rating, note }),
    [],
  );
  const onClear = useCallback((messageId: string) => latest.current.del.mutate(messageId), []);
  const pendingId = set.isPending ? (set.variables?.messageId ?? null) : del.isPending ? (del.variables ?? null) : null;
  return useMemo(
    () => ({ ratings, rateable, pendingId, onRate, onClear }),
    [ratings, rateable, pendingId, onRate, onClear],
  );
}
