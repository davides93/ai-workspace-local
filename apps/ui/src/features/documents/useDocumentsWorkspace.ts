import { useState } from "react";
import { useKbCollections, useKbStatus, useKbSync } from "./api";
import { pickCollection, runningJobs } from "./model/kb";

/**
 * Shared state orchestration for the documents surfaces (`DocumentsView` and `DocumentsDrawer`):
 * queries collections and indexing status, tracks the active selection, and syncs lists when jobs finish.
 */
export function useDocumentsWorkspace() {
  const collections = useKbCollections();
  const status = useKbStatus();
  const [wanted, setWanted] = useState<string | null>(null);
  useKbSync(runningJobs(status.data).length);

  const selectedId = pickCollection(collections.data, wanted);
  const selected = collections.data?.find((c) => c.id === selectedId);
  const jobs = status.data?.jobs ?? [];
  const local = status.data?.local ?? true;
  const keywordsOnly = status.data !== undefined && !status.data.embedding_model;

  return { collections, status, jobs, local, selectedId, selected, setWanted, keywordsOnly };
}
